//! 断点调试。Java 与 Node.js 直接使用各自的调试协议，Python、Go、Rust 经由 DAP。
pub mod dap;
pub mod declared;
pub mod go;
pub mod java;
pub mod node;
pub mod points;
pub mod python;
pub mod rust;
pub mod session;

use crate::engine::{Engine, Project};
use crate::error::{Result, RpcError, RpcResult};
use crate::modules::files::check_root;
use crate::rpc;
use crate::types::FileId;
use points::{Breakpoint, ExceptionPoint};
use serde::Deserialize;
use serde_json::{json, Value};
use session::{At, Debugger, Lang, Origin, Phase, Rows, Step};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Deserialize)]
struct ProjectArgs {
    project: String,
}
#[derive(Deserialize)]
struct SessionArgs {
    session: String,
}
/// 停下时的某个线程、某一帧。编号可能超过界面能精确表示的整数，用文字传。
#[derive(Deserialize)]
struct FrameArgs {
    session: String,
    stop: u64,
    thread: String,
    #[serde(default)]
    frame: usize,
}
impl FrameArgs {
    fn at(&self) -> Result<At> {
        Ok(At { stop: self.stop, thread: self.thread.parse().map_err(|_| RpcError::invalid("Bad thread"))?, frame: self.frame })
    }
}

/// 断点改动之后：通知界面，并让所有正在进行的调试跟上。
/// 通常几毫秒就好，等它做完再返回，紧接着按“继续”时才不会还停在刚删掉的断点上。
async fn apply(eng: &Arc<Engine>, p: &Arc<Project>) {
    eng.emit("debug.breakpoints", json!({"project": p.id}));
    let mut all = tokio::task::JoinSet::new();
    for s in session::of_project(eng, &p.id).into_iter().filter(|s| s.base().live()) {
        let (eng, id) = (eng.clone(), p.id.clone());
        all.spawn(async move {
            if s.sync().await.is_ok() {
                eng.emit("debug.breakpoints", json!({"project": id}));
            }
        });
    }
    let done = async { while all.join_next().await.is_some() {} };
    if tokio::time::timeout(std::time::Duration::from_millis(500), done).await.is_err() {
        // 程序没有及时应答：让它们自己慢慢做完。
        all.detach_all();
    }
}

pub async fn dispatch(eng: &Arc<Engine>, cmd: &str, a: Value) -> RpcResult {
    match cmd {
        "debug.points" => {
            let p = eng.project(&rpc::args::<ProjectArgs>(a)?.project)?;
            rpc::ok(points(eng, &p))
        }
        "debug.setBreakpoint" => {
            #[derive(Deserialize)]
            struct A {
                project: String,
                breakpoint: Breakpoint,
            }
            let mut a: A = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            check_root(&p, &a.breakpoint.file.root)?;
            // 其他语言的表达式由程序自己解释，写错了会在命中时说明。
            if Lang::of(&a.breakpoint.file.path) == Some(Lang::Java) {
                for e in [&a.breakpoint.condition, &a.breakpoint.log].into_iter().flatten().filter(|e| !e.trim().is_empty()) {
                    java::expr::parse(e)?;
                }
            }
            if a.breakpoint.id.is_empty() {
                a.breakpoint.id = crate::util::random_id();
            }
            let b = a.breakpoint.clone();
            let changed = points::edit(&p, |x| {
                // 同一行只有一个。
                x.breakpoints.retain(|o| o.id == b.id || (&o.file, o.line) != (&b.file, b.line));
                match x.breakpoints.iter_mut().find(|o| o.id == b.id) {
                    Some(o) => *o = b,
                    None => x.breakpoints.push(b),
                }
            })?;
            if changed {
                apply(eng, &p).await;
            }
            rpc::ok(a.breakpoint)
        }
        "debug.removeBreakpoints" => {
            #[derive(Deserialize)]
            struct A {
                project: String,
                ids: Vec<String>,
            }
            let a: A = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            if points::edit(&p, |x| {
                x.breakpoints.retain(|b| !a.ids.contains(&b.id));
                x.exceptions.retain(|b| !a.ids.contains(&b.id));
            })? {
                apply(eng, &p).await;
            }
            Ok(Value::Null)
        }
        // 编辑文件后断点跟着所在的行走。正在调试的程序仍是旧代码，不重新设置。
        "debug.moveBreakpoints" => {
            #[derive(Deserialize)]
            struct A {
                project: String,
                /// 断点编号 → 新行号；null 为所在的行被删掉了。
                lines: HashMap<String, Option<u32>>,
            }
            let a: A = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            if points::edit(&p, |x| {
                x.breakpoints.retain(|b| a.lines.get(&b.id) != Some(&None));
                for b in &mut x.breakpoints {
                    if let Some(Some(l)) = a.lines.get(&b.id) {
                        b.line = *l;
                    }
                }
            })? {
                eng.emit("debug.breakpoints", json!({"project": p.id}));
            }
            Ok(Value::Null)
        }
        "debug.setException" => {
            #[derive(Deserialize)]
            struct A {
                project: String,
                item: ExceptionPoint,
            }
            let mut a: A = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            if a.item.id.is_empty() {
                a.item.id = crate::util::random_id();
            }
            a.item.class = a.item.class.trim().to_string();
            let i = a.item.clone();
            if points::edit(&p, |x| match x.exceptions.iter_mut().find(|o| o.id == i.id) {
                Some(o) => *o = i,
                None => x.exceptions.push(i),
            })? {
                apply(eng, &p).await;
            }
            rpc::ok(a.item)
        }
        "debug.setMuted" => {
            #[derive(Deserialize)]
            struct A {
                project: String,
                muted: bool,
            }
            let a: A = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            if points::edit(&p, |x| x.muted = a.muted)? {
                apply(eng, &p).await;
            }
            Ok(Value::Null)
        }
        "debug.setWatches" => {
            #[derive(Deserialize)]
            struct A {
                project: String,
                watches: Vec<String>,
            }
            let a: A = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            points::edit(&p, |x| x.watches = a.watches)?;
            Ok(Value::Null)
        }

        "debug.sessions" => {
            let p = eng.project(&rpc::args::<ProjectArgs>(a)?.project)?;
            Ok(Value::Array(session::of_project(eng, &p.id).iter().map(|s| session::info(&**s)).collect()))
        }
        "debug.jvms" => {
            let p = eng.project(&rpc::args::<ProjectArgs>(a)?.project)?;
            rpc::ok(java::attach::list(eng, &p).await?)
        }
        "debug.attach" => {
            #[derive(Deserialize)]
            struct A {
                project: String,
                host: String,
                port: u16,
                title: Option<String>,
                #[serde(default)]
                language: Option<Lang>,
            }
            let a: A = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            let host = a.host.trim().to_string();
            let title = a.title.unwrap_or_else(|| format!("{host}:{}", a.port));
            let s: Arc<dyn Debugger> = match a.language.unwrap_or(Lang::Java) {
                Lang::Java => java::start(eng, &p.id, None, title, host, a.port),
                Lang::Node => node::attach(eng, &p.id, title, host, a.port),
                Lang::Python => python::start(eng, &p.id, None, title, host, a.port),
                Lang::Go => go::start(eng, &p.id, None, title, host, a.port),
                Lang::Rust | Lang::Declared(_) => return Err(RpcError::new("unsupported", "Not supported for this language")),
            };
            Ok(session::info(&*s))
        }
        "debug.detach" => {
            session::get(eng, &rpc::args::<SessionArgs>(a)?.session)?.detach().await?;
            Ok(Value::Null)
        }
        "debug.resume" => rpc::ok(session::get(eng, &rpc::args::<SessionArgs>(a)?.session)?.resume().await?),
        "debug.pause" => rpc::ok(session::get(eng, &rpc::args::<SessionArgs>(a)?.session)?.pause().await?),
        "debug.step" => {
            #[derive(Deserialize)]
            struct A {
                session: String,
                kind: String,
            }
            let a: A = rpc::args(a)?;
            let d = match &*a.kind {
                "into" => Step::Into,
                "over" => Step::Over,
                "out" => Step::Out,
                _ => return Err(RpcError::invalid("Bad step")),
            };
            rpc::ok(session::get(eng, &a.session)?.step(d).await?)
        }
        "debug.runTo" => {
            #[derive(Deserialize)]
            struct A {
                session: String,
                file: FileId,
                line: u32,
            }
            let a: A = rpc::args(a)?;
            rpc::ok(session::get(eng, &a.session)?.run_to(&a.file, a.line).await?)
        }
        "debug.popFrame" => {
            #[derive(Deserialize)]
            struct A {
                session: String,
                frame: usize,
            }
            let a: A = rpc::args(a)?;
            rpc::ok(session::get(eng, &a.session)?.pop(a.frame).await?)
        }
        "debug.threads" => session::get(eng, &rpc::args::<SessionArgs>(a)?.session)?.threads().await,
        "debug.frames" => {
            #[derive(Deserialize)]
            struct A {
                #[serde(flatten)]
                at: FrameArgs,
                #[serde(default)]
                start: usize,
                count: Option<usize>,
            }
            let a: A = rpc::args(a)?;
            let at = a.at.at()?;
            session::get(eng, &a.at.session)?.frames(at.stop, at.thread, a.start, a.count.unwrap_or(100)).await
        }
        "debug.variables" => {
            let a: FrameArgs = rpc::args(a)?;
            rpc::ok(session::get(eng, &a.session)?.variables(a.at()?).await?)
        }
        "debug.children" => {
            #[derive(Deserialize)]
            struct A {
                #[serde(flatten)]
                at: FrameArgs,
                #[serde(rename = "ref")]
                reference: String,
            }
            let a: A = rpc::args(a)?;
            rpc::ok(session::get(eng, &a.at.session)?.children(a.at.at()?, &a.reference).await?)
        }
        "debug.evaluate" => {
            #[derive(Deserialize)]
            struct A {
                #[serde(flatten)]
                at: FrameArgs,
                expression: String,
                /// 只取不会调用方法的部分，供鼠标悬停使用。
                #[serde(default)]
                pure: bool,
            }
            let a: A = rpc::args(a)?;
            rpc::ok(session::get(eng, &a.at.session)?.evaluate(a.at.at()?, &a.expression, a.pure).await?)
        }
        "debug.setValue" => {
            #[derive(Deserialize)]
            struct A {
                #[serde(flatten)]
                at: FrameArgs,
                /// 变量的 `set` 字段。
                target: String,
                expression: String,
            }
            let a: A = rpc::args(a)?;
            rpc::ok(session::get(eng, &a.at.session)?.set_value(a.at.at()?, &a.target, &a.expression).await?)
        }
        // 对象的 toString()，或长字符串的完整内容。
        "debug.text" => {
            #[derive(Deserialize)]
            struct A {
                #[serde(flatten)]
                at: FrameArgs,
                #[serde(rename = "ref")]
                reference: String,
            }
            let a: A = rpc::args(a)?;
            rpc::ok(session::get(eng, &a.at.session)?.text(a.at.at()?, &a.reference).await?)
        }
        // 表格类的值的一页行：第一次给表达式，之后给上次返回的 ref。
        "debug.table" => {
            #[derive(Deserialize)]
            struct A {
                #[serde(flatten)]
                at: FrameArgs,
                #[serde(default)]
                expression: String,
                #[serde(rename = "ref")]
                kept: Option<String>,
                from: usize,
                count: usize,
            }
            let a: A = rpc::args(a)?;
            let of = a.kept.as_deref().map_or(Rows::Of(a.expression.trim()), Rows::Kept);
            session::table(&*session::get(eng, &a.at.session)?, a.at.at()?, of, a.from, a.count).await
        }
        "debug.dropTable" => {
            #[derive(Deserialize)]
            struct A {
                #[serde(flatten)]
                at: FrameArgs,
                #[serde(rename = "ref")]
                kept: String,
            }
            let a: A = rpc::args(a)?;
            rpc::ok(session::get(eng, &a.at.session)?.drop_table(a.at.at()?, &a.kept).await?)
        }
        "debug.hotSwap" => {
            #[derive(Deserialize)]
            struct A {
                session: String,
                /// 先重新编译。
                #[serde(default)]
                build: bool,
            }
            let a: A = rpc::args(a)?;
            session::get(eng, &a.session)?.hot_swap(a.build).await
        }
        _ => rpc::unknown(cmd),
    }
}

fn points(eng: &Arc<Engine>, p: &Arc<Project>) -> Value {
    let x = points::get(p);
    let live: Vec<Arc<dyn Debugger>> = session::of_project(eng, &p.id).into_iter().filter(|s| s.base().live()).collect();
    let list: Vec<Value> = x
        .breakpoints
        .iter()
        .map(|b| {
            let mut v = json!(b);
            // 有同一种语言的调试在进行时才说得出断点有没有生效。
            let lang = Lang::of(&b.file.path);
            if live.iter().any(|s| Some(s.base().lang) == lang) {
                let at = live.iter().filter(|s| Some(s.base().lang) == lang).find_map(|s| s.bound_line(&b.id));
                v["bound"] = json!(at.is_some());
                v["actual"] = json!(at);
            }
            v
        })
        .collect();
    json!({"breakpoints": list, "exceptions": x.exceptions, "muted": x.muted, "watches": x.watches})
}

/// 运行会话怎样配合调试。
pub enum Launch {
    /// 程序启动时开着这个调试端口，等调试器连上才往下走。
    Jvm(u16),
    /// 每个进程启动时到这个目录里登记。
    Node { dir: std::path::PathBuf, options: std::ffi::OsString },
    /// 由 debugpy（所在目录）带着程序启动，听在这个端口上。
    Python { port: u16, debugpy: std::path::PathBuf },
    /// 编译好的程序由 Delve 启动，听在这个端口上。
    Go { port: u16, dlv: std::path::PathBuf },
    /// 由 CodeLLDB 启动。要启动什么，编译之后才知道。
    Rust { port: u16, adapter: std::path::PathBuf, open: parking_lot::Mutex<Option<dap::Opening>> },
    /// 照常启动，再附加上去。用哪个调试器，拼命令时才知道。
    Declared(parking_lot::Mutex<Option<declared::Adapter>>),
}
impl Launch {
    pub fn node(eng: &Engine) -> Result<Self> {
        let (dir, options) = node::prepare(eng)?;
        Ok(Self::Node { dir, options })
    }
    pub fn jvm(&self) -> Option<u16> {
        match self {
            Self::Jvm(p) => Some(*p),
            _ => None,
        }
    }
    /// 因为调试而多打印的行。
    pub fn noise(&self) -> &'static [&'static str] {
        match self {
            Self::Node { .. } => &node::NOISE,
            Self::Go { .. } => &go::NOISE,
            _ => &[],
        }
    }
}
/// 程序已经启动，连上去。`from`：它的输出从哪里开始。
pub fn begin(eng: &Arc<Engine>, project: &str, launch: &Launch, origin: Origin, title: String, from: u64) {
    match launch {
        Launch::Jvm(port) => drop(java::start(eng, project, Some(origin), title, "127.0.0.1".into(), *port)),
        Launch::Node { dir, .. } => drop(node::start(eng, project, origin, title, dir.clone())),
        Launch::Python { port, .. } => drop(python::start(eng, project, Some(origin), title, "127.0.0.1".into(), *port)),
        Launch::Rust { port, open, .. } => {
            if let Some(open) = open.lock().take() {
                rust::start(eng, project, origin, title, *port, open);
            }
        }
        Launch::Declared(adapter) => {
            if let Some(a) = adapter.lock().take() {
                declared::start(eng, project, origin, title, a, from);
            }
        }
        Launch::Go { port, .. } => drop(go::start(eng, project, Some(origin), title, "127.0.0.1".into(), *port)),
    }
}

/// 运行会话要停止程序之前调用：停在断点上的程序收到停止信号也动不了。
pub async fn let_go(eng: &Engine, run: &str) {
    let s = eng.state.get::<session::Sessions>().0.lock().iter().find(|s| s.base().run.as_deref() == Some(run) && s.base().phase() != Phase::Ended).cloned();
    if let Some(s) = s {
        let _ = s.detach().await;
    }
}
/// 运行会话的程序已经退出。返回调试器转告的退出码：由调试器启动的程序，看到的是调试器自己的退出码。
pub fn ended(eng: &Engine, run: &str) -> Option<i32> {
    let all = eng.state.get::<session::Sessions>();
    let all = all.0.lock();
    all.iter().filter(|s| s.base().run.as_deref() == Some(run)).fold(None, |code, s| {
        s.gone();
        code.or(s.exit_code())
    })
}
/// 项目回到窗口里：离开的这段时间里新启动的进程、新加载的类还没有断点，补一次。
pub fn project_opened(eng: &Arc<Engine>, p: &Arc<Project>) {
    let connecting = |eng: &Engine, id: &str| session::of_project(eng, id).iter().any(|s| s.base().phase() == Phase::Connecting);
    if session::of_project(eng, &p.id).iter().any(|s| s.base().live()) || connecting(eng, &p.id) {
        let (eng, p) = (eng.clone(), p.clone());
        tokio::spawn(async move {
            apply(&eng, &p).await;
            // 正在连的可能刚按“没有断点”设过，连上之后再补。Java 要先编译，可能要等上一阵。
            for _ in 0..1200 {
                if !connecting(&eng, &p.id) || eng.project(&p.id).is_err() {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                if !connecting(&eng, &p.id) {
                    return apply(&eng, &p).await;
                }
            }
        });
    }
}

/// 项目关掉了，不会马上回来：停在断点上的放它继续，附加的断开，免得别人在用的程序一直卡着。
pub async fn project_closed(eng: &Engine, project: &str) {
    for s in session::of_project(eng, project) {
        if s.base().run.is_none() {
            let _ = s.detach().await;
        } else {
            // 几个线程可能同时停在断点上，放走一个又轮到下一个。
            for _ in 0..1000 {
                if s.base().phase() != session::Phase::Suspended || s.resume().await.is_err() {
                    break;
                }
            }
        }
    }
}

/// 应用退出：附加上去的程序恢复运行。
pub async fn shutdown(eng: &Engine) {
    let all: Vec<_> = eng.state.get::<session::Sessions>().0.lock().iter().filter(|s| s.base().phase() != Phase::Ended).cloned().collect();
    // 每个最多等两秒，几个一起断开。
    let mut set = tokio::task::JoinSet::new();
    for s in all {
        set.spawn(async move { drop(s.detach().await) });
    }
    while set.join_next().await.is_some() {}
}
