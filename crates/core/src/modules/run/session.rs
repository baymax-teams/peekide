//! 运行中的配置：依次执行启动前任务、准备步骤与主程序，跟踪状态，负责停止。
use super::build::{self, package_manager, upward, Command, Context};
use super::config::{self, Config, Item, Step, Target};
use super::{cargo, debugger, declared, golang};
use super::java;
use crate::engine::{Engine, Project};
use crate::error::{Result, RpcError};
use crate::modules::debug;
use crate::modules::sdk::{self, Kind, Resolved};
use crate::ports;
use crate::proc::{self, Output, Proc, Stream};
use crate::util;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::ffi::OsString;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// 未指定时给程序自行退出的时间。Spring Boot 优雅停机默认最多等 30 秒。
const GRACE: u32 = 10;
const GRACE_JAVA: u32 = 30;
const MAX_DEPTH: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    /// 正在执行启动前任务或编译。
    Preparing,
    Running,
    /// 端口已能连上。
    Ready,
    Stopping,
    Exited,
}

struct State {
    phase: Phase,
    pid: Option<u32>,
    code: Option<i32>,
    error: Option<RpcError>,
    ended: Option<i64>,
    command: String,
    debug_port: Option<u16>,
    /// 用到的 SDK 与选它的依据，每种语言一份。
    sdks: Vec<Resolved>,
    /// 用户临时选的，例如哪台设备。
    choices: Vec<declared::Chosen>,
}

pub struct Session {
    pub id: String,
    pub project: String,
    pub config: Config,
    shared: bool,
    /// 由同一个复合配置启动的一组。
    group: Option<String>,
    /// 停掉其中一个时全组停止。
    linked: bool,
    port: Option<u16>,
    /// 端口本来就被占着也照样启动的：连得上说明不了它好了没有，跑起来就算。
    any_port: bool,
    url: Option<String>,
    debug: bool,
    started: i64,
    pub out: Arc<Output>,
    st: Mutex<State>,
    current: Mutex<Option<Arc<Proc>>>,
    stop: CancellationToken,
}

impl Session {
    pub fn phase(&self) -> Phase {
        self.st.lock().phase
    }
    pub fn ended(&self) -> bool {
        self.phase() == Phase::Exited
    }
    /// 毫秒。
    pub fn started(&self) -> i64 {
        self.started
    }
    pub fn debug_port(&self) -> Option<u16> {
        self.st.lock().debug_port
    }
    pub fn info(&self) -> Value {
        let s = self.st.lock();
        json!({
            "id": self.id, "configId": self.config.id, "name": self.config.name, "config": self.config, "shared": self.shared, "group": self.group,
            "phase": s.phase, "pid": s.pid, "port": self.port, "url": self.url, "debug": self.debug, "debugPort": s.debug_port,
            "exitCode": s.code, "error": s.error, "started": self.started, "ended": s.ended, "command": s.command, "sdks": s.sdks,
            "choices": s.choices, "controls": declared::controls(&self.config).iter().map(|c| &c.id).collect::<Vec<_>>(),
        })
    }
    pub fn write(&self, data: &[u8]) {
        if let Some(p) = &*self.current.lock() {
            p.write(data);
        }
    }
    /// 主程序现在听不听按键。启动前任务期间、还没准备好时，写进去的会丢掉或者被别的程序收到。
    fn listening(&self) -> bool {
        match self.phase() {
            Phase::Ready => true,
            Phase::Running => declared::ready(&self.config).is_none(),
            _ => false,
        }
    }
    /// 点了清单里说明的按钮。
    pub fn control(&self, id: &str) -> Result<()> {
        let c = declared::controls(&self.config).into_iter().find(|c| c.id == id).ok_or_else(|| RpcError::invalid(format!("Unknown control {id}")))?;
        if !self.listening() {
            return Err(RpcError::new("notRunning", "The program is not running"));
        }
        self.write(c.send.as_bytes());
        Ok(())
    }
    pub fn close_input(&self) {
        if let Some(p) = &*self.current.lock() {
            p.close_input();
        }
    }
    pub fn resize(&self, cols: u16, rows: u16) {
        if let Some(p) = &*self.current.lock() {
            p.resize(cols, rows);
        }
    }
    /// JVM 里各线程此刻在做什么。只对直接启动的 Java 程序有效。
    pub async fn thread_dump(&self) -> Result<String> {
        let pid = {
            let s = self.st.lock();
            s.pid.filter(|_| s.phase != Phase::Exited)
        };
        let pid = pid.ok_or_else(|| RpcError::new("notRunning", "The program is not running"))?;
        let java = crate::platform::process_path(pid).map(PathBuf::from).filter(|p| p.file_stem().is_some_and(|s| s.eq_ignore_ascii_case("java")));
        let java = java.ok_or_else(|| RpcError::new("notJava", "The program is not a Java process"))?;
        // JRE 里没有 jstack；JDK 8 的 jre/bin/java 旁边也没有，再往上找一层。
        let name = if cfg!(windows) { "jstack.exe" } else { "jstack" };
        let tool = java.ancestors().skip(1).take(3).map(|d| if d.ends_with("bin") { d.join(name) } else { d.join("bin").join(name) }).find(|p| p.is_file());
        let tool = tool.ok_or_else(|| RpcError::new("noJstack", "This Java runtime has no jstack; use a JDK"))?;
        let mut c = tokio::process::Command::new(tool);
        c.arg("-l").arg(pid.to_string()).stdin(std::process::Stdio::null()).kill_on_drop(true);
        crate::platform::hide_console(&mut c);
        let o = tokio::time::timeout(Duration::from_secs(20), c.output()).await.map_err(|_| RpcError::new("timeout", "The program did not respond"))??;
        let text = crate::util::decode_text(&o.stdout).text;
        if o.status.success() && text.contains("Full thread dump") { Ok(text) } else { Err(RpcError::new("dumpFailed", crate::util::decode_text(&o.stderr).text.trim().to_string())) }
    }
    fn grace(&self) -> Duration {
        let d = if matches!(self.config.target, Target::Java { .. } | Target::Jar { .. }) { GRACE_JAVA } else { declared::patience(&self.config).unwrap_or(GRACE) };
        Duration::from_secs(self.config.stop_timeout.unwrap_or(d).into())
    }
    fn update(&self, eng: &Engine, f: impl FnOnce(&mut State)) {
        f(&mut self.st.lock());
        self.out.touch();
        emit(eng, &self.project);
    }
}

#[derive(Default)]
struct Sessions(Mutex<Vec<Arc<Session>>>);

fn all(eng: &Engine) -> Vec<Arc<Session>> {
    eng.state.get::<Sessions>().0.lock().clone()
}
/// 还在跑的各属于哪个项目。
pub fn alive(eng: &Engine) -> Vec<String> {
    all(eng).into_iter().filter(|s| !s.ended()).map(|s| s.project.clone()).collect()
}
pub fn of_project(eng: &Engine, project: &str) -> Vec<Arc<Session>> {
    all(eng).into_iter().filter(|s| s.project == project).collect()
}
pub fn get(eng: &Engine, id: &str) -> Result<Arc<Session>> {
    all(eng).into_iter().find(|s| s.id == id).ok_or_else(|| RpcError::not_found(format!("Unknown session {id}")))
}
pub fn infos(eng: &Engine, project: &str) -> Vec<Value> {
    of_project(eng, project).iter().map(|s| s.info()).collect()
}
fn emit(eng: &Engine, project: &str) {
    eng.emit("run.sessions", json!({"project": project, "sessions": infos(eng, project)}));
}

/// 用户对各种询问的回答。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Options {
    pub debug: bool,
    /// 端口被占用也照样启动。
    pub ignore_port: bool,
    /// 先安装依赖。
    pub install: bool,
    /// 依赖没装也照样启动。
    pub ignore_dependencies: bool,
    /// 先下载调试器。
    pub install_debugger: bool,
}

/// 每项配置一把锁，从停旧的一直拿到新的登记好。
#[derive(Default)]
struct Starting(Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>);

/// 启动一项配置，返回新会话的编号。同一配置正在运行时先停掉旧的，除非允许多开。
pub async fn start(eng: &Arc<Engine>, p: &Arc<Project>, item: Item, o: Options) -> Result<Vec<String>> {
    let asked = util::now_ms();
    let mut plan = vec![];
    collect(p, item, None, false, &mut vec![], &mut plan)?;
    super::trust::check(p, plan.iter().map(|x| &x.0))?;
    // 先全部检查一遍，免得组合里前几个已经启动、后面的才报缺东西。
    // 这时还不能停旧的：用户在询问里点了取消，原来在跑的应当接着跑。
    for (item, ..) in &plan {
        crate::languages::check(eng, &item.config)?;
        if !o.install && !o.ignore_dependencies {
            check_dependencies(eng, p, &item.config).await?;
        }
        declared::check(eng, p, &item.config).await?;
        if o.debug && !o.install_debugger {
            debugger::check(eng, p, &item.config).await?;
        }
    }
    // 旧的停得慢时用户会再点一次。排着队来，不然旧的被当成“第二次停止”强杀，新的跑出两份。按编号排序，几组有重叠时不会互相等。
    let mut keys: Vec<String> = plan.iter().filter(|x| !x.0.config.allow_parallel).map(|x| format!("{}/{}", p.id, x.0.config.id)).collect();
    keys.sort();
    keys.dedup();
    let mut held = vec![];
    for k in keys {
        let lock = eng.state.get::<Starting>().0.lock().entry(k).or_default().clone();
        held.push(lock.lock_owned().await);
    }
    // 端口要等旧的停了才知道空不空。
    let mut ready = vec![];
    let mut ids = vec![];
    for (item, group, linked) in plan {
        // 排队期间前一次已经把它启动好了，这就是用户要的。
        let debug = o.debug && debugger::debuggable(&item.config.target);
        if let Some(s) = of_project(eng, &p.id).into_iter().find(|s| !item.config.allow_parallel && s.config.id == item.config.id && s.started >= asked && s.debug == debug && !s.ended() && !s.stop.is_cancelled()) {
            ids.push(s.id.clone());
            continue;
        }
        let port = stop_old_and_pick_port(eng, p, &item.config, &o).await?;
        ready.push((item, group, linked, port));
    }
    for (item, group, linked, port) in ready {
        let debug = o.debug && debugger::debuggable(&item.config.target);
        let env = proc::environment(true, []);
        let taken = port;
        let port = port.map(|p| p.0);
        let vars = super::vars::Vars { project: &p.path, port, env: &env };
        let url = item.config.url.as_deref().filter(|u| !u.trim().is_empty()).map(|u| vars.expand(u)).or_else(|| port.map(|p| format!("http://localhost:{p}")));
        let s = Arc::new(Session {
            id: util::random_id(),
            project: p.id.clone(),
            shared: item.shared,
            group,
            linked,
            port,
            any_port: taken.is_some_and(|p| p.1),
            url,
            debug,
            started: util::now_ms(),
            out: Default::default(),
            st: Mutex::new(State { phase: Phase::Preparing, pid: None, code: None, error: None, ended: None, command: String::new(), debug_port: None, sdks: vec![], choices: vec![] }),
            current: Default::default(),
            stop: CancellationToken::new(),
            config: item.config,
        });
        {
            let list = eng.state.get::<Sessions>();
            let mut l = list.0.lock();
            // 新的接替旧的位置，列表不会越来越长。
            match l.iter().position(|x| x.project == p.id && x.config.id == s.config.id && x.ended()) {
                Some(i) => {
                    let _ = std::fs::remove_dir_all(scratch(eng, &l[i].id));
                    l[i] = s.clone();
                }
                None => l.push(s.clone()),
            }
        }
        ids.push(s.id.clone());
        emit(eng, &p.id);
        let (eng, p, o) = (eng.clone(), p.clone(), o.clone());
        tokio::spawn(async move {
            let r = drive(&eng, &p, &s, &o).await;
            *s.current.lock() = None;
            if s.debug {
                let _ = std::fs::remove_dir_all(eng.data_dir.join("tmp").join("debug-build").join(&s.id));
            }
            s.update(&eng, |st| {
                st.phase = Phase::Exited;
                st.ended = Some(util::now_ms());
                match r {
                    Ok(code) => st.code = code,
                    // 用户主动停止时不算出错。
                    Err(e) if e.code == "canceled" => {}
                    Err(e) => st.error = Some(e),
                }
            });
            if s.linked {
                // 已经在收尾的不能再催，再催一次就是强杀。
                for x in of_project(&eng, &s.project).iter().filter(|x| x.group == s.group && !x.ended() && !x.stop.is_cancelled()) {
                    stop(&eng, x, false);
                }
            }
        });
    }
    Ok(ids)
}

type Planned = (Item, Option<String>, bool);

/// 展开复合配置。
fn collect(p: &Project, item: Item, group: Option<String>, linked: bool, path: &mut Vec<String>, out: &mut Vec<Planned>) -> Result<()> {
    let name = item.config.name.clone();
    if path.contains(&name) || path.len() > MAX_DEPTH {
        return Err(RpcError::new("cycle", format!("“{name}” refers to itself")).with(json!({"name": name})));
    }
    let Target::Compound { configurations, stop_all } = &item.config.target else {
        if !out.iter().any(|x| x.0.config.id == item.config.id) || item.config.allow_parallel {
            out.push((item, group, linked));
        }
        return Ok(());
    };
    if configurations.is_empty() {
        return Err(build::missing("configurations"));
    }
    path.push(name);
    let group = group.or_else(|| Some(util::random_id()));
    for n in configurations {
        collect(p, config::by_name(p, n)?, group.clone(), linked || *stop_all, path, out)?;
    }
    path.pop();
    Ok(())
}

/// 端口，以及它是不是被别的程序占着（用户选了照样启动）：那样的话连得上也不说明它就绪了。
async fn stop_old_and_pick_port(eng: &Arc<Engine>, p: &Project, c: &Config, o: &Options) -> Result<Option<(u16, bool)>> {
    if !c.allow_parallel {
        for old in of_project(eng, &p.id).into_iter().filter(|s| s.config.id == c.id && !s.ended()) {
            if !old.stop.is_cancelled() {
                stop(eng, &old, false);
            }
            let limit = old.grace() + Duration::from_secs(5);
            let _ = tokio::time::timeout(limit, async {
                while !old.ended() {
                    tokio::time::sleep(Duration::from_millis(30)).await;
                }
            })
            .await;
        }
    }
    let Some(port) = c.port else { return Ok(None) };
    let busy = tokio::task::spawn_blocking(move || ports::is_open(port)).await.unwrap_or(false);
    if !busy || o.ignore_port {
        return Ok(Some((port, busy)));
    }
    if c.auto_port {
        if let Some(n) = ports::free_from(port.saturating_add(1)) {
            return Ok(Some((n, false)));
        }
    }
    let owner = tokio::task::spawn_blocking(move || ports::owner(port)).await.ok().flatten();
    Err(RpcError::new("portBusy", format!("Port {port} is already in use")).with(json!({"port": port, "owner": owner, "name": c.name})))
}

fn context<'a>(eng: &'a Arc<Engine>, p: &'a Arc<Project>, c: &Config, port: Option<u16>) -> Result<Context<'a>> {
    Context::new(eng, p, c, port, None)
}

struct Install {
    kind: &'static str,
    dir: PathBuf,
    /// 显示给用户的命令。
    text: String,
}

/// 依赖明显没有安装时给出安装办法，好过启动后等它报错。
async fn install_plan(eng: &Arc<Engine>, p: &Arc<Project>, c: &Config) -> Result<Option<Install>> {
    let ctx = context(eng, p, c, None)?;
    match &c.target {
        Target::Npm { command, .. } if command.as_deref().is_none_or(|c| c.trim().is_empty() || c == "run") => {}
        Target::Node { .. } => {}
        Target::Python { sdk, .. } => {
            let Some((dir, _)) = upward(&ctx.cwd, &p.path, &["requirements.txt"]) else { return Ok(None) };
            let r = sdk::resolve(eng, p, &ctx.cwd, Kind::Python, sdk.as_deref()).await?;
            // 自己指定过解释器，或已经在用虚拟环境，都说明用户有自己的安排。
            let own = matches!(r.origin.as_str(), "config" | "project") || r.sdk.as_ref().is_none_or(|s| s.vendor.is_some());
            return Ok((!own).then(|| Install { kind: "python", dir: dir.to_path_buf(), text: "python -m venv .venv && pip install -r requirements.txt".into() }));
        }
        _ => return Ok(None),
    }
    let Some((dir, file)) = upward(&ctx.cwd, &p.path, &["package.json"]) else { return Ok(None) };
    let v: Value = std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let needs = ["dependencies", "devDependencies"].iter().any(|k| v[k].as_object().is_some_and(|o| !o.is_empty()));
    // 工作空间把依赖装在上层；Yarn 的 PnP 模式没有 node_modules。
    let installed = dir.ancestors().take_while(|d| d.starts_with(&p.path)).any(|d| d.join("node_modules").is_dir() || d.join(".pnp.cjs").is_file());
    Ok((needs && !installed).then(|| Install { kind: "npm", dir: dir.to_path_buf(), text: format!("{} install", package_manager(dir, &p.path)) }))
}

async fn check_dependencies(eng: &Arc<Engine>, p: &Arc<Project>, c: &Config) -> Result<()> {
    match install_plan(eng, p, c).await {
        Ok(Some(i)) => Err(RpcError::new("dependenciesMissing", format!("Dependencies are not installed in {}", i.dir.display())).with(json!({"kind": i.kind, "path": i.dir, "command": i.text, "name": c.name}))),
        // 检查本身出错不妨碍启动，真正的问题稍后会如实报告。
        _ => Ok(()),
    }
}

async fn install(eng: &Arc<Engine>, p: &Arc<Project>, s: &Arc<Session>, c: &Config) -> Result<()> {
    let Some(i) = install_plan(eng, p, c).await? else { return Ok(()) };
    let mut ctx = context(eng, p, c, None)?;
    ctx.terminal = false;
    ctx.cwd = i.dir.clone();
    if i.kind == "npm" {
        let sdk = match &c.target {
            Target::Npm { sdk, .. } | Target::Node { sdk, .. } => sdk.clone(),
            _ => None,
        };
        ctx.sdk(Kind::Node, &sdk, &i.dir).await?;
        let cmd = Command::new(package_manager(&i.dir, &p.path), vec!["install".into()], &ctx);
        return step(eng, s, cmd).await;
    }
    let py = ctx.sdk(Kind::Python, &None, &i.dir).await?;
    let venv = i.dir.join(".venv");
    let args = |a: &[&str]| a.iter().map(OsString::from).collect::<Vec<_>>();
    step(eng, s, Command::new(py.program().unwrap_or("python".into()), args(&["-m", "venv", ".venv"]), &ctx)).await?;
    let own = sdk::detect::main_program(Kind::Python, &venv).ok_or_else(|| RpcError::new("startFailed", "Virtual environment was not created"))?;
    step(eng, s, Command::new(own, args(&["-m", "pip", "install", "-r", "requirements.txt"]), &ctx)).await
}

fn canceled(s: &Session) -> Result<()> {
    if s.stop.is_cancelled() { Err(RpcError::canceled()) } else { Ok(()) }
}

/// 启动一个进程并接上控制台。
async fn launch(eng: &Arc<Engine>, s: &Arc<Session>, cmd: Command) -> Result<Arc<Proc>> {
    let cmd = cmd.without_batch().await;
    canceled(s)?;
    let display = cmd.display.clone();
    s.out.push(Stream::Info, &format!("{display}\n"));
    let proc = proc::spawn(cmd.spec(), s.out.clone(), &eng.helper.exe)?;
    *s.current.lock() = Some(proc.clone());
    // 停止的请求可能恰好在启动的同时到来。
    if s.stop.is_cancelled() {
        proc.kill();
    }
    Ok(proc)
}

/// 说明用了哪份 SDK。JDK 选错时编译往往卡住或报看不懂的错，因此在第一条命令之前就写进控制台。
fn report(eng: &Engine, s: &Session, ctx: &mut Context<'_>) {
    if !ctx.chosen.is_empty() {
        s.st.lock().choices = std::mem::take(&mut ctx.chosen);
    }
    let new: Vec<Resolved> = std::mem::take(&mut ctx.used).into_iter().filter(|r| !s.st.lock().sdks.contains(r)).collect();
    if new.is_empty() {
        return;
    }
    for r in &new {
        if let Some(j) = r.sdk.as_ref().filter(|_| r.kind == Kind::Java) {
            s.out.push(Stream::Info, &format!("JDK {}  {}\n", j.version, j.home.display()));
        }
    }
    s.update(eng, |st| {
        st.sdks.retain(|o| new.iter().all(|r| r.kind != o.kind));
        st.sdks.extend(new);
    });
}

/// 执行一步准备工作；失败则整个启动终止。
pub async fn step(eng: &Arc<Engine>, s: &Arc<Session>, cmd: Command) -> Result<()> {
    let display = cmd.display.clone();
    let exit = launch(eng, s, cmd).await?.wait().await;
    canceled(s)?;
    if exit.code == Some(0) {
        return Ok(());
    }
    Err(RpcError::new("stepFailed", format!("Command failed: {display}")).with(json!({"command": display, "code": exit.code})))
}

async fn drive(eng: &Arc<Engine>, p: &Arc<Project>, s: &Arc<Session>, o: &Options) -> Result<Option<i32>> {
    if o.install {
        install(eng, p, s, &s.config).await?;
    }
    let tool = if s.debug { debugger::provide(eng, p, s).await? } else { None };
    before(eng, p, s, &s.config, &mut vec![s.config.name.clone()]).await?;
    // 从挑好端口到程序真正监听，中间可能要编译几分钟；同时启动的几个程序不能挑中同一个。
    let (how, _held) = if s.debug { debugger::launch(eng, &s.config, tool).map(|(l, h)| (Some(Arc::new(l)), h))? } else { (None, None) };
    let mut ctx = Context::new(eng, p, &s.config, s.port, how.clone())?;
    let cmd = assemble(eng, s, &mut ctx, &s.config).await?;
    report(eng, s, &mut ctx);
    let command = cmd.display.clone();
    if let Some(l) = &how {
        s.out.hide(l.noise());
    }
    let from = s.out.end();
    let proc = launch(eng, s, cmd).await?;
    s.update(eng, |st| {
        if st.phase == Phase::Preparing {
            st.phase = Phase::Running;
        }
        st.pid = Some(proc.pid);
        st.command = command;
        st.debug_port = how.as_ref().and_then(|h| h.jvm());
    });
    if let Some(l) = &how {
        debug::begin(eng, &p.id, l, debug::session::Origin { run: s.id.clone(), out: s.out.clone() }, s.config.name.clone(), from);
    }
    if let Some(port) = s.port.filter(|_| !s.any_port) {
        let (eng, s, proc) = (eng.clone(), s.clone(), proc.clone());
        tokio::spawn(async move {
            while proc.exit().is_none() && s.phase() == Phase::Running {
                if tokio::task::spawn_blocking(move || ports::answers(port)).await.unwrap_or(false) {
                    s.update(&eng, |st| {
                        if st.phase == Phase::Running {
                            st.phase = Phase::Ready;
                        }
                    });
                    return;
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        });
    }
    if let Some(words) = declared::ready(&s.config) {
        let (eng, s, proc) = (eng.clone(), s.clone(), proc.clone());
        tokio::spawn(async move {
            let (mut at, mut tail) = (from, String::new());
            while proc.exit().is_none() && s.phase() == Phase::Running {
                let page = s.out.wait(at, Duration::from_secs(20), || proc.exit().is_some()).await;
                at = page.next;
                tail.extend(page.chunks.iter().filter(|c| c.stream == Stream::Out).map(|c| c.text.as_str()));
                if tail.contains(words) {
                    return s.update(&eng, |st| {
                        if st.phase == Phase::Running {
                            st.phase = Phase::Ready;
                        }
                    });
                }
                // 这句话可能分两次才到齐。
                let keep = tail.char_indices().rev().nth(words.len()).map_or(0, |x| x.0);
                tail.drain(..keep);
            }
        });
    }
    let code = proc.wait().await.code;
    // 还没连上就退出的，调试不必再等。
    Ok(debug::ended(eng, &s.id).or(code))
}

/// 得到主程序的命令；Java 需要先编译并取得 classpath。
async fn assemble(eng: &Arc<Engine>, s: &Arc<Session>, ctx: &mut Context<'_>, c: &Config) -> Result<Command> {
    match ctx.debug.clone().as_deref() {
        Some(debug::Launch::Go { port, dlv }) => return golang::debug(eng, s, ctx, c, dlv, *port, &debugger::scratch(eng, &s.id)?).await,
        Some(debug::Launch::Rust { port, adapter, open }) => return cargo::debug(eng, s, ctx, c, adapter, *port, open, &debugger::scratch(eng, &s.id)?).await,
        _ => {}
    }
    if let Target::Declared { .. } = &c.target {
        return declared::command(ctx, c, &scratch(eng, &s.id)).await;
    }
    if let Target::Maven { update_snapshots: true, .. } = &c.target {
        java::forget(&ctx.eng.data_dir, &ctx.cwd);
    }
    let Target::Java { main_class, module, .. } = &c.target else { return build::command(ctx, c).await };
    if main_class.trim().is_empty() {
        return Err(build::missing("mainClass"));
    }
    if main_class.trim().ends_with(".java") {
        return java::command(ctx, c, vec![], None).await;
    }
    let Some(m) = java::find_module(ctx, main_class.trim(), module)? else {
        return Err(RpcError::new("noModule", format!("Cannot find the module of {main_class}")).with(json!({"mainClass": main_class})));
    };
    let env = ctx.env.clone();
    let plan = java::plan(ctx, c, &m).await?;
    report(eng, s, ctx);
    let classpath = match plan {
        java::Plan::Ready(cp) => cp,
        java::Plan::Run(mut prepare) => {
            let from = s.out.end();
            let cmd = std::mem::replace(&mut prepare.command, Command::new("", vec![], ctx));
            step(eng, s, cmd).await?;
            prepare.finish(&m, &s.out.text_since(from))?
        }
    };
    // 编译时为 Maven 设置的变量不带给程序。
    ctx.env = env;
    java::command(ctx, c, classpath, Some(&m)).await
}

type BoxFuture<'a> = Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>>;

/// 依次执行启动前任务。`path` 是正在展开的配置名，用来发现循环引用。
fn before<'a>(eng: &'a Arc<Engine>, p: &'a Arc<Project>, s: &'a Arc<Session>, c: &'a Config, path: &'a mut Vec<String>) -> BoxFuture<'a> {
    Box::pin(async move {
        for x in &c.before {
            canceled(s)?;
            match x {
                Step::Command { command } => {
                    let mut ctx = context(eng, p, c, s.port)?;
                    ctx.terminal = false;
                    step(eng, s, build::shell_command(&ctx, command, None)?).await?;
                }
                Step::Config { config: name } => {
                    if path.contains(name) || path.len() > MAX_DEPTH {
                        return Err(RpcError::new("cycle", format!("“{name}” refers to itself")).with(json!({"name": name})));
                    }
                    let item = config::by_name(p, name)?;
                    super::trust::check(p, std::iter::once(&item))?;
                    if item.config.port.is_some() || matches!(item.config.target, Target::Compound { .. }) {
                        service(eng, p, s, item).await?;
                        continue;
                    }
                    path.push(name.clone());
                    before(eng, p, s, &item.config, path).await?;
                    path.pop();
                    let mut ctx = context(eng, p, &item.config, None)?;
                    ctx.terminal = false;
                    let cmd = assemble(eng, s, &mut ctx, &item.config).await?;
                    step(eng, s, cmd).await?;
                }
            }
        }
        Ok(())
    })
}

/// 依赖的是一个服务：没在运行就启动它，等端口就绪再继续，不等它结束。
async fn service(eng: &Arc<Engine>, p: &Arc<Project>, s: &Arc<Session>, item: Item) -> Result<()> {
    let name = item.config.name.clone();
    let running = of_project(eng, &p.id).into_iter().find(|x| x.config.id == item.config.id && !x.ended()).map(|x| x.id.clone());
    let ids = match running {
        Some(id) => vec![id],
        None => Box::pin(start(eng, p, item, Options::default())).await?,
    };
    for id in ids {
        let mut told = false;
        for n in 0u32.. {
            canceled(s)?;
            let x = get(eng, &id)?;
            match (x.phase(), x.port.filter(|_| !x.any_port)) {
                (Phase::Ready, _) | (Phase::Running, None) => break,
                (Phase::Exited | Phase::Stopping, _) => return Err(RpcError::new("stepFailed", format!("“{name}” did not start")).with(json!({"command": name}))),
                (Phase::Running, Some(port)) if n > 20 && !told => {
                    told = true;
                    s.out.push(Stream::Info, &format!("Waiting for “{name}” to listen on port {port}…\n"));
                }
                _ => {}
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    Ok(())
}

/// 用了程序自己的办法还不退出，再发信号之后等多久。加上宽限时间，要在 [`stop_old_and_pick_port`] 肯等的上限之内。
const LAST_CALL: Duration = Duration::from_secs(4);

/// 请程序退出：能用它自己的办法就先用，`grace` 之内还没退出再发信号。它正在收尾时不能去催，手机上的应用就停得慢，一催反而成了异常退出。
fn leave(s: &Session, p: Arc<Proc>, grace: Duration, listening: bool) {
    let Some(word) = declared::farewell(&s.config).filter(|_| listening) else { return p.stop(grace) };
    p.write(word.as_bytes());
    tokio::spawn(async move {
        if tokio::time::timeout(grace, p.wait()).await.is_err() {
            p.stop(LAST_CALL);
        }
    });
}

/// 这次运行专用的目录，例如放测试结果。
pub(super) fn scratch(eng: &Engine, id: &str) -> PathBuf {
    eng.data_dir.join("tmp").join("run").join(id)
}

/// 请求停止。已经在停止时再次请求（或 `force`）就立即强制结束。
pub fn stop(eng: &Arc<Engine>, s: &Arc<Session>, force: bool) {
    if s.ended() {
        return;
    }
    let again = s.stop.is_cancelled();
    let listening = s.listening();
    s.stop.cancel();
    s.update(eng, |st| {
        // 它可能恰好在这一刻自己退出了，不能再改回“正在停止”。
        if st.phase != Phase::Exited {
            st.phase = Phase::Stopping;
        }
    });
    let p = s.current.lock().clone();
    if let Some(p) = p {
        if force || again {
            p.kill();
        } else if s.debug {
            // 停在断点上时收到信号也动不了，先放开。
            let (eng, s) = (eng.clone(), s.clone());
            tokio::spawn(async move {
                debug::let_go(&eng, &s.id).await;
                leave(&s, p, s.grace(), listening);
            });
        } else {
            leave(s, p, s.grace(), listening);
        }
    }
    if s.linked && !again {
        for x in of_project(eng, &s.project).iter().filter(|x| x.id != s.id && x.group == s.group && !x.ended() && !x.stop.is_cancelled()) {
            stop(eng, x, force);
        }
    }
}

/// 重新编译某个会话的程序所在的模块，供热替换使用。编译输出不进控制台，失败时整段返回。
pub async fn rebuild(eng: &Arc<Engine>, p: &Arc<Project>, id: &str) -> Result<()> {
    let c = get(eng, id)?.config.clone();
    let Target::Java { main_class, module, .. } = &c.target else { return Ok(()) };
    let mut ctx = Context::new(eng, p, &c, None, None)?;
    let Some(m) = java::find_module(&ctx, main_class.trim(), module)? else { return Ok(()) };
    let java::Plan::Run(mut prepare) = java::plan(&mut ctx, &c, &m).await? else { return Ok(()) };
    let out = Arc::new(Output::default());
    let cmd = std::mem::replace(&mut prepare.command, Command::new("", vec![], &ctx));
    let exit = proc::spawn(cmd.spec(), out.clone(), &eng.helper.exe)?.wait().await;
    if exit.code != Some(0) {
        return Err(RpcError::new("buildFailed", out.text().trim().to_string()));
    }
    prepare.finish(&m, &out.text()).map(drop)
}

/// 项目关掉了：已经结束的会话连同输出（每个最多 10 MB）不再留着。
pub fn project_closed(eng: &Engine, project: &str) {
    eng.state.get::<Sessions>().0.lock().retain(|s| s.project != project || !s.ended());
}

/// 从列表移除已结束的会话。
pub fn remove(eng: &Engine, id: &str) {
    let list = eng.state.get::<Sessions>();
    let mut project = None;
    list.0.lock().retain(|s| {
        let gone = s.id == id && s.ended();
        if gone {
            project = Some(s.project.clone());
        }
        !gone
    });
    if let Some(p) = project {
        let _ = std::fs::remove_dir_all(scratch(eng, id));
        emit(eng, &p);
    }
}

/// 应用退出：不再等程序慢慢收尾。
pub async fn shutdown(eng: &Engine) {
    let live: Vec<_> = all(eng).into_iter().filter(|s| !s.ended()).collect();
    for s in &live {
        let listening = s.listening();
        s.stop.cancel();
        if let Some(p) = s.current.lock().clone() {
            leave(s, p, Duration::from_secs(3), listening);
        }
    }
    for _ in 0..100 {
        if live.iter().all(|s| s.ended()) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
