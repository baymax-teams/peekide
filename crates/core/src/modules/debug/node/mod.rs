//! Node.js：直接使用它自带的调试协议（与 Chrome 相同）。
//!
//! 一次运行可能有好几个 Node 进程（npm 启动的脚本、监视重启、子进程），每个各有一条连接，
//! 在界面上各占一个“线程”。它们由引导脚本（boot.cjs）在启动时登记到一个目录里。
mod cdp;
mod maps;
mod value;

use super::points::{self, Breakpoint};
use super::session::{self, At, Base, Debugger, FrameInfo, Fut, Lang, Origin, Reason, Rows, Step, Var, TABLE_COLUMNS};
use crate::engine::Engine;
use crate::error::{Result, RpcError};
use crate::modules::files::index::Owner;
use crate::types::FileId;
use crate::util;
use cdp::{Cdp, Events};
use maps::Map;
use parking_lot::Mutex;
use serde_json::{json, Value as Json};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Weak};
use std::time::Duration;

/// 多久看一次有没有新的进程登记。
const POLL: Duration = Duration::from_millis(40);
/// 单步进入时跳过的代码。
const LIBRARY: [&str; 4] = ["^node:", "^internal/", "[\\\\/]node_modules[\\\\/]", "[\\\\/]tmp[\\\\/]debug[\\\\/]boot\\.cjs$"];
/// 运行时自己打印的，与程序无关。
pub const NOISE: [&str; 3] = ["Debugger attached.", "Waiting for the debugger to disconnect...", "Debugger ending on "];

/// `file:` 地址 → 本机路径。
pub fn path_of_url(url: &str) -> Option<PathBuf> {
    maps::url_to_path(url)
}

/// 准备好引导脚本与登记用的目录。返回 (目录, 要加进 NODE_OPTIONS 的内容)。
pub fn prepare(eng: &Engine) -> Result<(PathBuf, OsString)> {
    let base = eng.data_dir.join("tmp").join("debug");
    let dir = base.join(util::random_id());
    std::fs::create_dir_all(&dir)?;
    let boot = base.join("boot.cjs");
    let text = include_bytes!("boot.cjs");
    if !std::fs::read(&boot).is_ok_and(|b| b == text) {
        util::write_atomic(&boot, text)?;
    }
    // 引号里的反斜杠会被当成转义。
    let path = boot.to_string_lossy().replace('\\', "/").replace('"', "\\\"");
    Ok((dir, format!("--inspect-publish-uid=http --require \"{path}\"").into()))
}

struct Script {
    path: Option<PathBuf>,
    map_url: String,
    /// 外层 None 表示还没读过。
    map: Option<Option<Arc<Map>>>,
}
impl Script {
    fn library(&self) -> bool {
        self.path.as_ref().is_none_or(|p| p.components().any(|c| c.as_os_str() == "node_modules"))
    }
}

struct Bound {
    /// 按哪一份设置设的；没变过就不用重设。
    point: Breakpoint,
    /// 按文件地址设的，对之后加载的脚本同样有效。
    direct: Option<String>,
    /// 经 source map 换算后设在某个脚本里的：(脚本, 断点)。
    mapped: Vec<(String, String)>,
    /// 实际停下的行（源文件，从 0 起）。
    line: Option<i32>,
}

/// 单步途中先要停下来读 source map，读完得接着走。
#[derive(Clone)]
struct Stepping {
    kind: Step,
    /// 出发时所在的函数与行。
    from: (String, i64),
    /// 已经走进别的脚本，正要回到出发的地方。
    returning: bool,
    /// 出发时就在库代码里，照常逐句走。
    library: bool,
}

#[derive(Default)]
struct State {
    scripts: HashMap<String, Script>,
    points: HashMap<String, Bound>,
    /// 停下时的调用栈。
    frames: Option<Arc<Vec<Json>>>,
    step: Option<Stepping>,
    /// 用户点了暂停。
    pausing: bool,
    /// 停下之后求过值、改过变量：作用域里的值是停下那一刻的，要重新取。
    touched: bool,
}
impl State {
    fn bound(&mut self, b: &Breakpoint) -> &mut Bound {
        self.points.entry(b.id.clone()).or_insert_with(|| Bound { point: b.clone(), direct: None, mapped: vec![], line: None })
    }
}

struct Target {
    id: u64,
    name: String,
    cdp: Arc<Cdp>,
    st: Mutex<State>,
    /// 设断点要好几个来回，同时改几次时逐个来。
    syncing: tokio::sync::Mutex<()>,
}
impl Target {
    fn frame(&self, i: usize) -> Result<Json> {
        self.st.lock().frames.as_ref().and_then(|f| f.get(i).cloned()).ok_or_else(|| RpcError::new("resumed", "The program is running"))
    }
}

pub struct Session {
    base: Base,
    me: Mutex<Weak<Session>>,
    /// 登记用的目录；附加的没有。
    dir: Option<PathBuf>,
    targets: Mutex<Vec<Arc<Target>>>,
    next: AtomicU64,
}

/// 与 Java 不同，断点改动之后每个进程各自跟上。
pub fn start(eng: &Arc<Engine>, project: &str, origin: Origin, title: String, dir: PathBuf) -> Arc<Session> {
    let s = create(eng, project, Some(origin), title, String::new(), Some(dir));
    let me = s.clone();
    tokio::spawn(async move { me.watch().await });
    s
}
pub fn attach(eng: &Arc<Engine>, project: &str, title: String, host: String, port: u16) -> Arc<Session> {
    let s = create(eng, project, None, title, format!("{host}:{port}"), None);
    let me = s.clone();
    tokio::spawn(async move {
        let r = async {
            let (url, name) = cdp::discover(&host, port).await?;
            me.join(&url, name).await?.closed.cancelled().await;
            Ok(())
        };
        let r = tokio::select! {
            r = r => r,
            _ = me.base.end.cancelled() => Ok(()),
        };
        me.finish(r.err());
    });
    s
}
fn create(eng: &Arc<Engine>, project: &str, origin: Option<Origin>, title: String, address: String, dir: Option<PathBuf>) -> Arc<Session> {
    let s = Arc::new(Session { base: Base::new(eng, project, origin, title, address, Lang::Node), me: Default::default(), dir, targets: Default::default(), next: AtomicU64::new(1) });
    *s.me.lock() = Arc::downgrade(&s);
    session::register(eng, s.clone());
    s
}

/// 求值的结果；程序抛了异常就是出错。
fn outcome(mut r: Json, pure: bool) -> Result<Json> {
    let x = &r["exceptionDetails"];
    if x.is_object() {
        let d = x["exception"]["description"].as_str().or(x["exception"]["value"].as_str()).or(x["text"].as_str()).unwrap_or_default();
        let line = d.lines().next().unwrap_or_default().to_string();
        return Err(match line {
            l if pure && l.contains("side-effect") => RpcError::new("notPure", "The expression calls methods"),
            l if ["SyntaxError", "ReferenceError"].iter().any(|k| l.starts_with(k)) => RpcError::new("eval", l),
            l => RpcError::new("threw", l),
        });
    }
    Ok(r["result"].take())
}

impl Session {
    fn finish(&self, error: Option<RpcError>) {
        if !self.base.finish(error) {
            return;
        }
        // 目录不在了，之后启动的进程就不会再等调试器。
        if let Some(d) = &self.dir {
            let _ = std::fs::remove_dir_all(d);
        }
        for t in std::mem::take(&mut *self.targets.lock()) {
            t.cdp.closed.cancel();
        }
        self.base.changed();
    }

    // ── 连接 ──

    /// 等着各个进程登记，逐个连上。
    async fn watch(self: Arc<Self>) {
        let Some(dir) = self.dir.clone() else { return };
        let mut seen = HashSet::new();
        while !self.base.end.is_cancelled() {
            for (file, url, name) in registered(&dir, &seen) {
                seen.insert(file);
                let me = self.clone();
                tokio::spawn(async move {
                    if let Err(e) = me.join(&url, name).await {
                        me.base.complain(&e);
                    }
                });
            }
            tokio::time::sleep(POLL).await;
        }
    }

    async fn join(self: &Arc<Self>, url: &str, name: String) -> Result<Arc<Cdp>> {
        let (cdp, events) = Cdp::open(url).await?;
        let t = Arc::new(Target { id: self.next.fetch_add(1, Relaxed), name, cdp: cdp.clone(), st: Default::default(), syncing: Default::default() });
        self.targets.lock().push(t.clone());
        tokio::spawn(self.clone().pump(t.clone(), events));
        // 不等断开，进程退出时就会一直挂着。
        let _ = cdp.call("NodeRuntime.notifyWhenWaitingForDisconnect", json!({"enabled": true})).await;
        let ready = self.prepare(&t).await;
        self.base.connected();
        self.base.changed();
        // 进程正等着这一句才开始执行，断点设不上也要放它走。
        cdp.call("Runtime.runIfWaitingForDebugger", json!({})).await?;
        ready.map(|_| cdp)
    }

    async fn prepare(&self, t: &Arc<Target>) -> Result<()> {
        let cdp = &t.cdp;
        cdp.call("Debugger.enable", json!({})).await?;
        cdp.call("Debugger.setBlackboxPatterns", json!({"patterns": LIBRARY})).await?;
        // 有 source map 的脚本在执行第一行之前先停一下，好把断点换算过去。很旧的 Node 没有这个功能。
        let _ = cdp.call("Debugger.setInstrumentationBreakpoint", json!({"instrumentation": "beforeScriptWithSourceMapExecution"})).await;
        let _ = cdp.call("Runtime.addBinding", json!({"name": TELL})).await;
        self.sync_target(t).await
    }

    async fn pump(self: Arc<Self>, t: Arc<Target>, mut events: Events) {
        while let Some((name, p)) = events.recv().await {
            match name.as_str() {
                "Debugger.scriptParsed" => {
                    let url = p["url"].as_str().unwrap_or_default().to_string();
                    if !url.is_empty() && !url.starts_with("node:") {
                        let s = Script { path: maps::url_to_path(&url), map_url: p["sourceMapURL"].as_str().unwrap_or_default().into(), map: None };
                        t.st.lock().scripts.insert(p["scriptId"].as_str().unwrap_or_default().into(), s);
                    }
                }
                "Debugger.breakpointResolved" => {
                    let id = p["breakpointId"].as_str().unwrap_or_default();
                    let mut st = t.st.lock();
                    let hit = st.points.values_mut().find(|b| b.direct.as_deref() == Some(id));
                    if let Some(b) = hit {
                        b.line = p["location"]["lineNumber"].as_i64().map(|l| l as i32);
                        drop(st);
                        self.base.changed();
                    }
                }
                "Debugger.paused" => {
                    let (me, t) = (self.clone(), t.clone());
                    tokio::spawn(async move {
                        if let Err(e) = me.paused(&t, p).await {
                            me.base.complain(&e);
                            let _ = t.cdp.call("Debugger.resume", json!({})).await;
                        }
                    });
                }
                "Runtime.bindingCalled" => {
                    let Ok(v) = serde_json::from_str::<Json>(p["payload"].as_str().unwrap_or_default()) else { continue };
                    let (Some(file), Some(map), Some(done)) = (v["load"].as_str(), v["map"].as_str(), v["done"].as_str()) else {
                        self.logged(&v);
                        continue;
                    };
                    // 程序正等着：不论成不成都要放它走。只在登记的目录里写。
                    let (me, t, file, map, done) = (self.clone(), t.clone(), PathBuf::from(file), map.to_string(), PathBuf::from(done));
                    tokio::spawn(async move {
                        let _ = me.bind_file(&t, &file, &map).await;
                        if done.parent().is_some_and(|d| me.dir.as_deref().is_some_and(|x| maps::key(x) == maps::key(d))) {
                            let _ = std::fs::write(&done, "");
                        }
                    });
                }
                // 程序已经执行完，正等调试器断开。
                "NodeRuntime.waitingForDisconnect" => t.cdp.closed.cancel(),
                _ => {}
            }
        }
        t.cdp.closed.cancel();
        self.targets.lock().retain(|x| x.id != t.id);
        self.base.drop_threads(|x| x == t.id);
        self.base.changed();
    }

    fn logged(&self, v: &Json) {
        let Ok(p) = self.base.project() else { return };
        if let Some(b) = points::get(&p).breakpoints.iter().find(|b| v["id"] == b.id) {
            let text = v["text"].as_str().unwrap_or_default().to_string();
            self.base.log(b, if v["failed"] == true { Err(text) } else { Ok(text) });
        }
    }

    // ── 停下 ──

    async fn paused(self: &Arc<Self>, t: &Arc<Target>, p: Json) -> Result<()> {
        let frames: Vec<Json> = p["callFrames"].as_array().cloned().unwrap_or_default();
        let reason = p["reason"].as_str().unwrap_or_default();
        // 几个原因同时成立时逐个列出。
        let reasons: Vec<(&str, &Json)> = match reason {
            "ambiguous" => p["data"]["reasons"].as_array().into_iter().flatten().map(|r| (r["reason"].as_str().unwrap_or_default(), &r["auxData"])).collect(),
            r => vec![(r, &p["data"])],
        };
        let step = t.st.lock().step.clone();

        let hits: Vec<&str> = p["hitBreakpoints"].as_array().into_iter().flatten().filter_map(|h| h.as_str()).collect();
        let instrumentation = reasons.iter().find(|r| r.0 == "instrumentation");
        if let Some((_, data)) = instrumentation {
            if let Some(id) = data["scriptId"].as_str() {
                self.bind_script(t, id).await?;
            }
            if reasons.len() == 1 && hits.iter().all(|h| h.contains("beforeScript")) {
                return self.go_on(t, step).await;
            }
        }
        let mine: Option<String> = {
            let st = t.st.lock();
            hits.iter().find_map(|h| st.points.iter().find(|(_, b)| b.direct.as_deref() == Some(*h) || b.mapped.iter().any(|m| m.1 == *h)).map(|x| x.0.clone()))
        };
        if let Some(id) = mine {
            let project = self.base.project()?;
            let point = points::get(&project).breakpoints.into_iter().find(|b| b.id == id);
            let mut error = None;
            if let Some(c) = point.as_ref().and_then(|b| b.condition.as_deref()).filter(|c| !c.trim().is_empty()) {
                // 条件本身已由程序判断过；停下来可能是因为它出错了，要说明。
                error = self.eval(t, &frames[0], c, false).await.err().map(|e| e.message);
            }
            self.halt(t, frames, Reason::Breakpoint { id, error });
            return Ok(());
        }
        if let Some((kind, data)) = reasons.iter().find(|r| matches!(r.0, "exception" | "promiseRejection")) {
            let class = data["className"].as_str().filter(|_| data["type"] == "object").unwrap_or("Error").to_string();
            let caught = data["uncaught"] != true;
            let wanted = points::get(&*self.base.project()?).exceptions.iter().any(|e| e.enabled && if caught { e.caught } else { e.uncaught } && (e.class.is_empty() || e.class == class));
            if !wanted {
                return t.cdp.call("Debugger.resume", json!({})).await.map(drop);
            }
            let text = data["description"].as_str().map(String::from).unwrap_or_else(|| value::show("", data, "local", None).value);
            // 描述里带着整个调用栈，第一行是“类名: 说明”。
            let first = text.lines().next().unwrap_or_default();
            let message = first.strip_prefix(&class).map_or(first, |m| m.trim_start_matches(':').trim_start()).to_string();
            let class = if data["type"] == "object" { class } else if *kind == "promiseRejection" { "Promise".into() } else { "throw".into() };
            self.halt(t, frames, Reason::Exception { class, message, caught });
            return Ok(());
        }
        if let Some(s) = step {
            // 从加载模块的途中出来时，会先经过运行时自己的代码。
            if s.returning && !s.library && frames.first().is_some_and(|f| self.is_library(t, f)) {
                return self.go_on(t, Some(s)).await;
            }
            if s.returning && position(&frames) == s.from {
                t.st.lock().step = Some(Stepping { returning: false, ..s });
                return t.cdp.call("Debugger.stepOver", json!({})).await.map(drop);
            }
            self.halt(t, frames, Reason::Step);
            return Ok(());
        }
        let pausing = std::mem::take(&mut t.st.lock().pausing);
        // 其余是运行到光标处，或代码里的 debugger 语句。
        self.halt(t, frames, if pausing || reason == "debugCommand" { Reason::Pause } else { Reason::Goto });
        Ok(())
    }

    fn is_boot(&self, t: &Target, frame: &Json) -> bool {
        let id = frame["location"]["scriptId"].as_str().unwrap_or_default();
        let Some(boot) = self.dir.as_ref().and_then(|d| d.parent()).map(|d| maps::key(&d.join("boot.cjs"))) else { return false };
        t.st.lock().scripts.get(id).and_then(|s| s.path.as_ref()).is_some_and(|p| maps::key(p) == boot)
    }

    fn is_library(&self, t: &Target, frame: &Json) -> bool {
        let id = frame["location"]["scriptId"].as_str().unwrap_or_default();
        t.st.lock().scripts.get(id).is_none_or(|s| s.library())
    }

    /// 停下来做完自己的事，接着刚才的运行或单步。
    async fn go_on(&self, t: &Target, step: Option<Stepping>) -> Result<()> {
        let next = match step {
            None => "Debugger.resume",
            Some(s) if s.kind == Step::Into => "Debugger.stepInto",
            Some(s) => {
                t.st.lock().step = Some(Stepping { returning: true, ..s });
                "Debugger.stepOut"
            }
        };
        t.cdp.call(next, json!({})).await.map(drop)
    }

    fn halt(&self, t: &Target, frames: Vec<Json>, reason: Reason) {
        {
            let mut st = t.st.lock();
            st.frames = Some(Arc::new(frames));
            st.touched = false;
            st.step = None;
            st.pausing = false;
        }
        self.base.halt(t.id, false, reason);
    }

    // ── 断点 ──

    async fn sync_target(&self, t: &Arc<Target>) -> Result<()> {
        let _g = t.syncing.lock().await;
        let all = self.base.points()?;
        let names = |x: &&points::ExceptionPoint| x.enabled && !x.class.contains('.');
        let state = if all.muted {
            "none"
        } else if all.exceptions.iter().filter(names).any(|e| e.caught) {
            "all"
        } else if all.exceptions.iter().filter(names).any(|e| e.uncaught) {
            "uncaught"
        } else {
            "none"
        };
        t.cdp.call("Debugger.setPauseOnExceptions", json!({"state": state})).await?;
        let want = self.base.breakpoints()?;
        // 没变过的一直留着：先删后加的话，这期间程序可能正好经过。
        let old: Vec<Bound> = {
            let mut st = t.st.lock();
            let ids: Vec<String> = st.points.iter().filter(|(_, x)| !want.contains(&x.point)).map(|x| x.0.clone()).collect();
            ids.iter().filter_map(|i| st.points.remove(i)).collect()
        };
        for id in old.into_iter().flat_map(|b| b.direct.into_iter().chain(b.mapped.into_iter().map(|m| m.1))) {
            let _ = t.cdp.call("Debugger.removeBreakpoint", json!({"breakpointId": id})).await;
        }
        let have: HashSet<String> = t.st.lock().points.keys().cloned().collect();
        for b in want.into_iter().filter(|b| !have.contains(&b.id)) {
            let Ok(path) = util::join_repo_path(&b.file.root, &b.file.path) else { continue };
            // 源文件与运行的脚本同名、又经过转换（tsx、vite-node）时，按地址设会落在错的行上。
            let scripts: Vec<String> = t.st.lock().scripts.iter().filter(|(_, s)| !s.map_url.is_empty() && !s.library()).map(|(i, _)| i.clone()).collect();
            let mut mapped = false;
            for s in scripts {
                mapped |= self.bind_mapped(t, &s, &b, &path).await?;
            }
            if !mapped {
                let r = t.cdp.call("Debugger.setBreakpointByUrl", json!({"lineNumber": b.line, "urlRegex": maps::url_pattern(&path), "condition": condition(&b)})).await;
                // 同一处已经有断点时会失败，不影响其余的。
                if let Ok(r) = r {
                    let mut st = t.st.lock();
                    let p = st.bound(&b);
                    p.direct = r["breakpointId"].as_str().map(String::from);
                    p.line = r["locations"][0]["lineNumber"].as_i64().map(|l| l as i32).or(p.line);
                }
            }
        }
        Ok(())
    }

    fn map_of(&self, t: &Target, script: &str) -> Option<Arc<Map>> {
        let (url, path) = {
            let st = t.st.lock();
            let s = st.scripts.get(script)?;
            if let Some(m) = &s.map {
                return m.clone();
            }
            (s.map_url.clone(), s.path.clone())
        };
        let project = self.base.project().ok()?;
        let m = path.filter(|_| !url.is_empty()).and_then(|p| Map::load(&url, &p, &project.path)).map(Arc::new);
        if let Some(s) = t.st.lock().scripts.get_mut(script) {
            s.map = Some(m.clone());
        }
        m
    }

    /// 脚本就要开始执行：把落在它的源文件里的断点换算过去。
    async fn bind_script(&self, t: &Arc<Target>, script: &str) -> Result<()> {
        if t.st.lock().scripts.get(script).is_none_or(|s| s.library()) {
            return Ok(());
        }
        let mut any = false;
        for b in self.base.breakpoints()? {
            let Ok(path) = util::join_repo_path(&b.file.root, &b.file.path) else { continue };
            any |= self.bind_mapped(t, script, &b, &path).await?;
        }
        if any {
            self.base.changed();
        }
        Ok(())
    }

    /// 模块就要编译：脚本还不存在，按文件地址设在换算后的位置。
    async fn bind_file(&self, t: &Arc<Target>, script: &Path, map: &str) -> Result<()> {
        let project = self.base.project()?;
        let points = self.base.breakpoints()?;
        if points.is_empty() {
            return Ok(());
        }
        let Some(m) = Map::load(map, script, &project.path) else { return Ok(()) };
        let _g = t.syncing.lock().await;
        let name = maps::key(script);
        // 同一个文件可能重新编译过，旧的位置不再对。
        let mut stale = vec![];
        for b in t.st.lock().points.values_mut() {
            stale.extend(b.mapped.extract_if(.., |x| x.0 == name).map(|x| x.1));
        }
        for id in stale {
            let _ = t.cdp.call("Debugger.removeBreakpoint", json!({"breakpointId": id})).await;
        }
        for b in points {
            let Ok(path) = util::join_repo_path(&b.file.root, &b.file.path) else { continue };
            let file = maps::key(&path);
            if !m.sources().any(|s| maps::key(s) == file) {
                continue;
            }
            if file == name {
                self.drop_direct(t, &b).await;
            }
            let Some((at, line)) = m.generated(&file, b.line) else { continue };
            for (l, c) in at {
                let r = t.cdp.call("Debugger.setBreakpointByUrl", json!({"urlRegex": maps::url_pattern(script), "lineNumber": l, "columnNumber": c, "condition": condition(&b)})).await;
                if let Some(id) = r.ok().and_then(|r| r["breakpointId"].as_str().map(String::from)) {
                    let mut st = t.st.lock();
                    let p = st.bound(&b);
                    p.mapped.push((name.clone(), id));
                    p.line = Some(line as i32);
                }
            }
        }
        self.base.changed();
        Ok(())
    }

    /// 先前按地址设的那个，行号是按源文件算的，在转换后的脚本里不对。
    async fn drop_direct(&self, t: &Target, b: &Breakpoint) {
        let old = t.st.lock().points.get_mut(&b.id).and_then(|p| p.direct.take());
        if let Some(id) = old {
            let _ = t.cdp.call("Debugger.removeBreakpoint", json!({"breakpointId": id})).await;
        }
    }

    /// 返回这个脚本是不是由 `path` 转换来的。
    async fn bind_mapped(&self, t: &Arc<Target>, script: &str, b: &Breakpoint, path: &Path) -> Result<bool> {
        let Some(m) = self.map_of(t, script) else { return Ok(false) };
        let file = maps::key(path);
        if !m.sources().any(|s| maps::key(s) == file) {
            return Ok(false);
        }
        let own = t.st.lock().scripts.get(script).and_then(|s| s.path.as_deref().map(maps::key));
        let same = own.as_ref() == Some(&file);
        if same {
            self.drop_direct(t, b).await;
        }
        // 编译之前已经设好了。
        if own.is_some_and(|o| t.st.lock().points.get(&b.id).is_some_and(|p| p.mapped.iter().any(|m| m.0 == o))) {
            return Ok(true);
        }
        let Some((at, line)) = m.generated(&file, b.line) else { return Ok(same) };
        for (l, c) in at {
            let r = t.cdp.call("Debugger.setBreakpoint", json!({"location": {"scriptId": script, "lineNumber": l, "columnNumber": c}, "condition": condition(b)})).await;
            if let Some(id) = r.ok().and_then(|r| r["breakpointId"].as_str().map(String::from)) {
                let mut st = t.st.lock();
                let p = st.bound(b);
                p.mapped.push((script.to_string(), id));
                p.line = Some(line as i32);
            }
        }
        Ok(true)
    }

    // ── 查看 ──

    fn target(&self, thread: u64) -> Result<Arc<Target>> {
        self.targets.lock().iter().find(|t| t.id == thread).cloned().ok_or_else(|| RpcError::new("resumed", "The program is running"))
    }
    fn at(&self, at: At) -> Result<(Arc<Target>, Json)> {
        self.base.current(Some(at.stop))?;
        let t = self.target(at.thread)?;
        let f = t.frame(at.frame)?;
        Ok((t, f))
    }
    /// 协议里的位置 → (源文件, 行)。
    fn place(&self, t: &Target, at: &Json) -> (Option<PathBuf>, i32) {
        let (script, line, column) = (at["scriptId"].as_str().unwrap_or_default(), at["lineNumber"].as_u64().unwrap_or(0) as u32, at["columnNumber"].as_u64().unwrap_or(0) as u32);
        let library = t.st.lock().scripts.get(script).is_none_or(|s| s.library());
        if !library {
            if let Some((p, l)) = self.map_of(t, script).as_ref().and_then(|m| m.original(line, column)) {
                if p.is_file() {
                    return (Some(p.to_path_buf()), l as i32);
                }
            }
        }
        (t.st.lock().scripts.get(script).and_then(|s| s.path.clone()), line as i32)
    }

    async fn eval(&self, t: &Target, frame: &Json, text: &str, pure: bool) -> Result<Json> {
        let text = text.trim().trim_end_matches(';');
        // 以花括号开头的是对象，不是语句块。
        let text = if text.starts_with('{') { format!("({text})") } else { text.to_string() };
        let r = t.cdp.call("Debugger.evaluateOnCallFrame", json!({"callFrameId": frame["callFrameId"], "expression": text, "objectGroup": "backtrace", "silent": true, "generatePreview": true, "throwOnSideEffect": pure, "timeout": 5000})).await;
        outcome(r.map_err(|e| if e.message.contains("terminated") { RpcError::new("eval", "The expression did not finish in time") } else { e })?, pure)
    }

    async fn properties(&self, t: &Target, id: &str) -> Result<Json> {
        t.cdp.call("Runtime.getProperties", json!({"objectId": id, "ownProperties": true, "generatePreview": true})).await
    }

    /// 作用域里的变量。停下之后动过什么的话，逐个换成现在的值；`hidden` 里的名字被内层挡住，取不到。
    async fn scope(&self, t: &Target, frame: &Json, id: &str, hidden: &HashSet<String>) -> Result<Vec<Var>> {
        let mut vars = value::members(&self.properties(t, id).await?, id, "\u{1}");
        vars.retain(|v| v.kind == "field");
        vars.iter_mut().for_each(top);
        if !t.st.lock().touched {
            return Ok(vars);
        }
        let names: Vec<&str> = vars.iter().map(|v| v.name.as_str()).filter(|n| !hidden.contains(*n) && value::is_name(n)).collect();
        // 还没执行到声明的变量一读就出错，各自兜住。
        let text = format!("({{{}}})", names.iter().map(|n| format!("{n}: (() => {{ try {{ return {n} }} catch {{}} }})()")).collect::<Vec<_>>().join(", "));
        let Ok(now) = self.eval(t, frame, &text, true).await else { return Ok(vars) };
        let Some(now) = now["objectId"].as_str() else { return Ok(vars) };
        let mut fresh: HashMap<String, Var> = value::members(&self.properties(t, now).await?, now, "\u{1}").into_iter().map(|v| (v.name.clone(), v)).collect();
        for v in &mut vars {
            if let Some(mut f) = fresh.remove(&v.name) {
                top(&mut f);
                *v = f;
            }
        }
        Ok(vars)
    }

    async fn read_variables(&self, at: At) -> Result<Vec<Var>> {
        let (t, f) = self.at(at)?;
        let mut out = vec![];
        if !matches!(f["this"]["type"].as_str(), None | Some("undefined")) {
            out.push(value::show("this", &f["this"], "this", Some("this".into())));
        }
        let mut names = HashSet::new();
        for s in f["scopeChain"].as_array().into_iter().flatten() {
            let Some(id) = s["object"]["objectId"].as_str() else { continue };
            match s["type"].as_str() {
                Some("local" | "block" | "catch" | "eval" | "with") => {
                    for v in self.scope(&t, &f, id, &names).await? {
                        // 内层的同名变量挡住外层的。
                        if names.insert(v.name.clone()) {
                            out.push(Var { kind: "local", ..v });
                        }
                    }
                }
                // 全局作用域里都是运行时自带的东西。
                Some("closure" | "module" | "script") => {
                    let name = match (s["type"].as_str(), s["name"].as_str().filter(|n| !n.is_empty())) {
                        (Some("closure"), Some(n)) => format!("closure {n}"),
                        (Some("closure"), None) => "closure".into(),
                        _ => "module".into(),
                    };
                    out.push(Var { name, kind: "scope", reference: Some(format!("scope\t{id}")), ..Default::default() });
                }
                _ => {}
            }
        }
        self.base.current(Some(at.stop))?;
        Ok(out)
    }

    async fn read_children(&self, at: At, reference: &str) -> Result<Vec<Var>> {
        let (t, f) = self.at(at)?;
        let bad = || RpcError::invalid("Bad reference");
        let (kind, rest) = reference.split_once('\t').ok_or_else(bad)?;
        let out = match kind {
            "scope" => {
                // 外层同名的变量取不到现在的值，照旧显示。
                let inner = self.inner_names(&t, &f, rest).await?;
                let mut v = self.scope(&t, &f, rest, &inner).await?;
                v.retain(|v| !matches!(v.name.as_str(), "exports" | "require" | "module" | "__filename" | "__dirname"));
                v
            }
            "entries" => value::entries(&self.properties(&t, rest).await?),
            "obj" => {
                let (id, path) = rest.split_once('\t').ok_or_else(bad)?;
                let mut v = value::members(&self.properties(&t, id).await?, id, path);
                // 数组的元素不是字段。
                v.iter_mut().filter(|v| v.name.bytes().all(|b| b.is_ascii_digit())).for_each(|v| v.kind = "element");
                v
            }
            "arr" => {
                let mut p = rest.splitn(4, '\t');
                let (id, start, total, path) = (p.next().ok_or_else(bad)?, p.next().and_then(|n| n.parse::<usize>().ok()).ok_or_else(bad)?, p.next().and_then(|n| n.parse::<usize>().ok()).ok_or_else(bad)?, p.next().unwrap_or_default());
                let part = "function(s,n){const o={};for(let i=s;i<this.length&&i<s+n;i++)if(i in this)o[i]=this[i];return o}";
                let r = t.cdp.call("Runtime.callFunctionOn", json!({"objectId": id, "functionDeclaration": part, "arguments": [{"value": start}, {"value": value::PAGE}], "objectGroup": "backtrace"})).await?;
                let copy = r["result"]["objectId"].as_str().ok_or_else(bad)?.to_string();
                let mut v = value::members(&self.properties(&t, &copy).await?, id, path);
                v.retain(|v| v.kind == "field");
                v.iter_mut().for_each(|v| v.kind = "element");
                let next = start + value::PAGE;
                if next < total {
                    v.push(Var { name: format!("{} more", total - next), kind: "more", reference: Some(format!("arr\t{id}\t{next}\t{total}\t{path}")), ..Default::default() });
                }
                v
            }
            _ => return Err(bad()),
        };
        self.base.current(Some(at.stop))?;
        Ok(out)
    }

    /// 比 `scope` 更靠里的作用域里都有哪些名字。
    async fn inner_names(&self, t: &Target, frame: &Json, scope: &str) -> Result<HashSet<String>> {
        let mut names = HashSet::new();
        if t.st.lock().touched {
            for s in frame["scopeChain"].as_array().into_iter().flatten() {
                let Some(id) = s["object"]["objectId"].as_str().filter(|i| *i != scope) else { break };
                names.extend(self.properties(t, id).await?["result"].as_array().into_iter().flatten().filter_map(|p| p["name"].as_str().map(String::from)));
            }
        }
        Ok(names)
    }

    async fn write(&self, at: At, target: &str, expression: &str) -> Result<Var> {
        let (t, f) = self.at(at)?;
        t.st.lock().touched = true;
        if let Some(name) = target.strip_prefix("var\t") {
            let v = self.eval(&t, &f, &format!("{name} = ({expression})"), false).await?;
            return Ok(value::show("", &v, "local", None));
        }
        let (id, name) = target.strip_prefix("prop\t").and_then(|r| r.split_once('\t')).ok_or_else(|| RpcError::invalid("Bad target"))?;
        let v = self.eval(&t, &f, expression, false).await?;
        let arg = match v["objectId"].as_str() {
            Some(o) => json!({"objectId": o}),
            None if v["unserializableValue"].is_string() => json!({"unserializableValue": v["unserializableValue"]}),
            None => json!({"value": v["value"]}),
        };
        let r = t.cdp.call("Runtime.callFunctionOn", json!({"objectId": id, "functionDeclaration": "function(k,v){'use strict';this[k]=v;return this[k]}", "arguments": [{"value": name}, arg], "generatePreview": true, "objectGroup": "backtrace"})).await?;
        if let Some(d) = r["exceptionDetails"]["exception"]["description"].as_str() {
            return Err(RpcError::new("threw", d.lines().next().unwrap_or_default()));
        }
        Ok(value::show("", &r["result"], "local", None))
    }

    async fn read_frames(&self, stop: u64, thread: u64, start: usize, count: usize) -> Result<Json> {
        self.base.current(Some(stop))?;
        let t = self.target(thread)?;
        let frames = t.st.lock().frames.clone().ok_or_else(|| RpcError::new("resumed", "The program is running"))?;
        // 引导脚本与 Node 内部的几帧不属于用户的程序；序号仍按原来的算。
        let inside = |f: &Json| {
            let id = f["location"]["scriptId"].as_str().unwrap_or_default();
            !t.st.lock().scripts.contains_key(id)
        };
        let own: Vec<(usize, &Json)> = frames.iter().enumerate().filter(|(i, f)| *i == 0 || !self.is_boot(&t, f) && !inside(f)).collect();
        let owner = Owner::new(&*self.base.project()?);
        let mut v = vec![];
        for &(i, f) in own.iter().skip(start).take(count) {
            let (path, line) = self.place(&t, &f["location"]);
            let from = f["functionLocation"].is_object().then(|| self.place(&t, &f["functionLocation"])).filter(|x| x.0 == path).map(|x| x.1);
            let source = path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
            let own = path.as_ref().filter(|p| !p.components().any(|c| c.as_os_str() == "node_modules") && p.is_file());
            let top = f["functionLocation"]["lineNumber"] == 0 && f["functionLocation"]["columnNumber"] == 0;
            let name = f["functionName"].as_str().filter(|n| !n.is_empty()).unwrap_or(if top { "(module)" } else { "(anonymous)" });
            v.push(FrameInfo { index: i, class: source.clone().unwrap_or_else(|| f["url"].as_str().unwrap_or_default().into()), method: name.into(), line: Some(line), source, from, file: own.and_then(|p| owner.file_id(p)) });
        }
        Ok(json!({"frames": v, "total": own.len()}))
    }

    // ── 控制 ──

    /// 让停着的那个进程继续；`how` 为协议里的命令。
    async fn go(&self, t: &Target, how: &str, params: Json) -> Result<()> {
        self.base.take_stop();
        t.st.lock().frames = None;
        let r = t.cdp.call(how, params).await;
        if r.is_ok() {
            self.base.next_stop();
        }
        self.base.changed();
        r.map(drop)
    }

    async fn run_to_line(&self, f: &FileId, line: u32) -> Result<()> {
        let s = self.base.current(None)?;
        let t = self.target(s.thread)?;
        let path = util::join_repo_path(&f.root, &f.path)?;
        let file = maps::key(&path);
        let scripts: Vec<(String, bool)> = t.st.lock().scripts.iter().filter(|(_, s)| !s.library()).map(|(i, s)| (i.clone(), s.path.as_ref().is_some_and(|p| maps::key(p) == file))).collect();
        let mut at = None;
        for (id, same) in scripts {
            match self.map_of(&t, &id) {
                Some(m) => {
                    if let Some((l, c)) = m.generated(&file, line).and_then(|x| x.0.first().copied()) {
                        at = Some(json!({"scriptId": id, "lineNumber": l, "columnNumber": c}));
                    }
                }
                None if same => {
                    let r = t.cdp.call("Debugger.getPossibleBreakpoints", json!({"start": {"scriptId": id, "lineNumber": line, "columnNumber": 0}, "end": {"scriptId": id, "lineNumber": line + 10, "columnNumber": 0}})).await?;
                    at = r["locations"].get(0).map(|l| json!({"scriptId": id, "lineNumber": l["lineNumber"], "columnNumber": l["columnNumber"]}));
                }
                None => {}
            }
        }
        let at = at.ok_or_else(|| RpcError::new("noCode", "There is no executable code on this line, or its class is not loaded yet"))?;
        self.go(&t, "Debugger.continueToLocation", json!({"location": at, "targetCallFrames": "any"})).await
    }
}

/// 程序里用来通知调试器的函数：日志断点的内容、就要编译的模块。
const TELL: &str = "__peekide";

/// 条件、次数、日志都交给程序自己判断，不符合时根本不停，循环里也不会变慢。
fn condition(b: &Breakpoint) -> String {
    let cond = b.condition.as_deref().map(str::trim).filter(|c| !c.is_empty());
    let log = b.log.as_deref().map(str::trim).filter(|c| !c.is_empty());
    if cond.is_none() && log.is_none() && b.hits.is_none() {
        return String::new();
    }
    let id = json!(b.id);
    let mut s = String::from("(() => { ");
    if let Some(c) = cond {
        // 条件出错时停下来说明，不悄悄跳过。
        s += &format!("try {{ if (!({c})) return false; }} catch {{ return true; }} ");
    }
    if let Some(n) = b.hits {
        s += &format!("const h = globalThis[Symbol.for('peekide.hits')] ??= new Map(); h.set({id}, (h.get({id}) ?? 0) + 1); if (h.get({id}) < {n}) return false; ");
    }
    if let Some(l) = log {
        let text = "typeof v === 'object' && v !== null && !(v instanceof Error) ? JSON.stringify(v) ?? String(v) : String(v)";
        s += &format!("let v, t, failed = false; try {{ v = ({l}); t = {text}; }} catch (e) {{ failed = true; t = String(e?.message ?? e); }} globalThis.{TELL}?.(JSON.stringify({{ id: {id}, text: t, failed }})); return false; ");
    }
    s + "return true; })()"
}

/// 所在的函数与行，用来判断有没有回到出发的地方。
fn position(frames: &[Json]) -> (String, i64) {
    let f = &frames.first().cloned().unwrap_or_default();
    (f["functionLocation"].to_string(), f["location"]["lineNumber"].as_i64().unwrap_or(-1))
}

/// 作用域里的变量：名字本身就是表达式，改它就是赋值。
fn top(v: &mut Var) {
    let name = v.name.clone();
    v.path = v.path.take().map(|_| name.clone());
    v.long = v.long.take().map(|_| name.clone());
    v.lazy = v.lazy.take().map(|_| name.clone());
    if let Some(r) = &mut v.reference {
        // 占位的路径换成名字。
        let at = r.find('\u{1}').unwrap_or(r.len());
        r.truncate(at);
        r.push_str(&name);
    }
    v.set = v.set.take().map(|_| format!("var\t{name}"));
}

/// 新登记的进程：(文件名, 地址, 显示的名字)。每秒要看几十次，见过的不再打开；`nodemon` 之类重启上百次后差别很大。
fn registered(dir: &Path, seen: &HashSet<OsString>) -> Vec<(OsString, String, String)> {
    let Ok(list) = std::fs::read_dir(dir) else { return vec![] };
    list.flatten()
        .filter(|e| !seen.contains(&e.file_name()) && e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| {
            let v: Json = serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok()?;
            let main = v["main"].as_str().unwrap_or_default().replace('\\', "/");
            let name = main.rsplit('/').next().filter(|n| !n.is_empty()).unwrap_or("node");
            Some((e.file_name(), v["url"].as_str()?.to_string(), format!("{name} [{}]", v["pid"])))
        })
        .collect()
}

impl Debugger for Session {
    fn base(&self) -> &Base {
        &self.base
    }
    fn capabilities(&self) -> Option<Json> {
        self.base.live().then(|| json!({"popFrames": false, "hotSwap": false, "version": ""}))
    }
    fn bound_line(&self, id: &str) -> Option<i32> {
        self.targets.lock().iter().find_map(|t| t.st.lock().points.get(id).and_then(|b| b.line))
    }
    fn sync(&self) -> Fut<'_, ()> {
        Box::pin(async {
            let all = self.targets.lock().clone();
            for t in all {
                self.sync_target(&t).await?;
            }
            Ok(())
        })
    }
    fn resume(&self) -> Fut<'_, ()> {
        Box::pin(async {
            let Ok(s) = self.base.current(None) else { return Ok(()) };
            self.go(&*self.target(s.thread)?, "Debugger.resume", json!({})).await
        })
    }
    fn pause(&self) -> Fut<'_, ()> {
        Box::pin(async {
            let all = self.targets.lock().clone();
            for t in all.iter().filter(|t| t.st.lock().frames.is_none()) {
                t.st.lock().pausing = true;
                t.cdp.call("Debugger.pause", json!({})).await?;
            }
            Ok(())
        })
    }
    fn step(&self, kind: Step) -> Fut<'_, ()> {
        Box::pin(async move {
            let s = self.base.current(None)?;
            let t = self.target(s.thread)?;
            let library = self.is_library(&t, &t.frame(0)?);
            {
                let mut st = t.st.lock();
                let from = position(st.frames.as_deref().map(Vec::as_slice).unwrap_or_default());
                st.step = Some(Stepping { kind, from, returning: false, library });
            }
            let how = match kind {
                Step::Into => "Debugger.stepInto",
                Step::Over => "Debugger.stepOver",
                Step::Out => "Debugger.stepOut",
            };
            self.go(&t, how, json!({})).await
        })
    }
    fn run_to<'a>(&'a self, f: &'a FileId, line: u32) -> Fut<'a, ()> {
        Box::pin(self.run_to_line(f, line))
    }
    fn detach(&self) -> Fut<'_, ()> {
        Box::pin(async {
            // 先拿掉目录：此后启动的进程不再等调试器。
            if let Some(d) = &self.dir {
                let waiting = registered(d, &HashSet::new());
                let _ = std::fs::remove_dir_all(d);
                let known: Vec<String> = self.targets.lock().iter().map(|t| t.name.clone()).collect();
                // 刚登记、还没连上的，连一下放它走。
                for (_, url, _) in waiting.into_iter().filter(|w| !known.contains(&w.2)) {
                    if let Ok((c, _events)) = Cdp::open(&url).await {
                        let _ = tokio::time::timeout(Duration::from_secs(1), c.call("Runtime.runIfWaitingForDebugger", json!({}))).await;
                        c.closed.cancel();
                    }
                }
            }
            let all = self.targets.lock().clone();
            for t in all {
                // 关掉调试会清除断点并恢复运行。
                let _ = tokio::time::timeout(Duration::from_secs(2), t.cdp.call("Debugger.disable", json!({}))).await;
            }
            self.finish(None);
            Ok(())
        })
    }
    fn gone(&self) {
        let me = self.me.lock().upgrade();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            if let Some(s) = me {
                s.finish(None);
            }
        });
    }
    fn threads(&self) -> Fut<'_, Json> {
        Box::pin(async {
            let current = self.base.current(None).ok().map(|s| s.thread);
            Ok(self.targets.lock().iter().map(|t| json!({"id": t.id.to_string(), "name": t.name, "state": "running", "suspended": t.st.lock().frames.is_some(), "current": Some(t.id) == current})).collect())
        })
    }
    fn frames(&self, stop: u64, thread: u64, start: usize, count: usize) -> Fut<'_, Json> {
        Box::pin(self.read_frames(stop, thread, start, count))
    }
    fn variables(&self, at: At) -> Fut<'_, Vec<Var>> {
        Box::pin(self.read_variables(at))
    }
    fn children<'a>(&'a self, at: At, reference: &'a str) -> Fut<'a, Vec<Var>> {
        Box::pin(self.read_children(at, reference))
    }
    fn evaluate<'a>(&'a self, at: At, expression: &'a str, pure: bool) -> Fut<'a, Var> {
        Box::pin(async move {
            let (t, f) = self.at(at)?;
            if !pure {
                t.st.lock().touched = true;
            }
            let v = self.eval(&t, &f, expression, pure).await?;
            Ok(value::show(expression, &v, "local", Some(expression.trim().to_string())))
        })
    }
    fn set_value<'a>(&'a self, at: At, target: &'a str, expression: &'a str) -> Fut<'a, Var> {
        Box::pin(self.write(at, target, expression))
    }
    fn text<'a>(&'a self, at: At, reference: &'a str) -> Fut<'a, String> {
        Box::pin(async move {
            let (t, f) = self.at(at)?;
            let v = self.eval(&t, &f, reference, false).await?;
            Ok(v["value"].as_str().map(String::from).unwrap_or_else(|| value::show("", &v, "local", None).value))
        })
    }
    fn table<'a>(&'a self, at: At, of: Rows<'a>, from: usize, count: usize) -> Fut<'a, (String, String)> {
        Box::pin(async move {
            let (t, f) = self.at(at)?;
            let id = match of {
                Rows::Kept(id) => id.to_string(),
                Rows::Of(e) => {
                    t.st.lock().touched = true;
                    let v = self.eval(&t, &f, &format!("(\n{e}\n)"), false).await?;
                    v["objectId"].as_str().ok_or_else(|| RpcError::new("notTable", value::kind_of(&v)))?.to_string()
                }
            };
            let args = json!([{"objectId": id}, {"value": from}, {"value": count}, {"value": TABLE_COLUMNS}]);
            let r = t.cdp.call("Runtime.callFunctionOn", json!({"objectId": id, "functionDeclaration": include_str!("table.js").trim_end(), "arguments": args, "silent": true})).await?;
            Ok((outcome(r, false)?["value"].as_str().unwrap_or_default().to_string(), id))
        })
    }
    fn drop_table<'a>(&'a self, at: At, kept: &'a str) -> Fut<'a, ()> {
        Box::pin(async move { self.at(at)?.0.cdp.call("Runtime.releaseObject", json!({"objectId": kept})).await.map(|_| ()) })
    }
}

