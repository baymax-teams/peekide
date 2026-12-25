//! 断点调试。目前支持 Java（及其他 JVM 语言），直接使用 JDWP 协议。设计见 docs/08。
pub mod attach;
mod conn;
mod eval;
mod expr;
mod jvm;
pub mod points;
pub mod session;
mod swap;
mod value;
mod wire;

use crate::engine::{Engine, Project};
use crate::error::{Result, RpcError, RpcResult};
use crate::modules::files::check_root;
use crate::rpc;
use crate::types::FileId;
use jvm::Depth;
use points::{Breakpoint, ExceptionPoint};
use serde::Deserialize;
use serde_json::{json, Value};
use session::{Phase, Session};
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
    fn thread(&self) -> Result<u64> {
        self.thread.parse().map_err(|_| RpcError::invalid("Bad thread"))
    }
}

/// 断点改动之后：通知界面，并让所有正在进行的调试跟上。
fn apply(eng: &Arc<Engine>, p: &Arc<Project>) {
    eng.emit("debug.breakpoints", json!({"project": p.id}));
    for s in session::of_project(eng, &p.id).into_iter().filter(|s| matches!(s.phase(), Phase::Running | Phase::Suspended)) {
        let (eng, id) = (eng.clone(), p.id.clone());
        tokio::spawn(async move {
            if s.sync().await.is_ok() {
                eng.emit("debug.breakpoints", json!({"project": id}));
            }
        });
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
            for e in [&a.breakpoint.condition, &a.breakpoint.log].into_iter().flatten().filter(|e| !e.trim().is_empty()) {
                expr::parse(e)?;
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
                apply(eng, &p);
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
                apply(eng, &p);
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
                apply(eng, &p);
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
                apply(eng, &p);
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
            Ok(Value::Array(session::of_project(eng, &p.id).iter().map(|s| s.info()).collect()))
        }
        "debug.jvms" => {
            let p = eng.project(&rpc::args::<ProjectArgs>(a)?.project)?;
            rpc::ok(attach::list(eng, &p).await?)
        }
        "debug.attach" => {
            #[derive(Deserialize)]
            struct A {
                project: String,
                host: String,
                port: u16,
                title: Option<String>,
            }
            let a: A = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            let host = a.host.trim().to_string();
            let title = a.title.unwrap_or_else(|| format!("{host}:{}", a.port));
            Ok(session::start(eng, &p.id, None, title, host, a.port, None).info())
        }
        "debug.detach" => {
            session::get(eng, &rpc::args::<SessionArgs>(a)?.session)?.detach().await;
            Ok(Value::Null)
        }
        // 从列表移除已结束的。
        "debug.forget" => {
            let a: SessionArgs = rpc::args(a)?;
            let s = session::get(eng, &a.session)?;
            eng.state.get::<session::Sessions>().0.lock().retain(|x| x.id != a.session || x.phase() != Phase::Ended);
            eng.emit("debug.changed", json!({"project": s.project}));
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
                "into" => Depth::Into,
                "over" => Depth::Over,
                "out" => Depth::Out,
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
            session::get(eng, &a.at.session)?.frames(a.at.stop, a.at.thread()?, a.start, a.count.unwrap_or(100)).await
        }
        "debug.variables" => {
            let a: FrameArgs = rpc::args(a)?;
            let v = session::get(eng, &a.session)?.with(a.stop, a.thread()?, a.frame, |cx| Box::pin(async move { cx.variables().await })).await?;
            rpc::ok(v)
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
            let v = session::get(eng, &a.at.session)?.with(a.at.stop, a.at.thread()?, a.at.frame, |cx| Box::pin(async move { cx.children(&a.reference).await })).await?;
            rpc::ok(v)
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
            let e = expr::parse(&a.expression)?;
            if a.pure && !harmless(&e) {
                return Err(RpcError::new("notPure", "The expression calls methods"));
            }
            let v = session::get(eng, &a.at.session)?
                .with(a.at.stop, a.at.thread()?, a.at.frame, |mut cx| {
                    Box::pin(async move {
                        cx.load = !a.pure;
                        let v = cx.eval(&e).await?;
                        Ok(cx.show(&v).await?.var(a.expression.clone(), "local"))
                    })
                })
                .await?;
            rpc::ok(v)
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
            let e = expr::parse(&a.expression)?;
            let v = session::get(eng, &a.at.session)?
                .with(a.at.stop, a.at.thread()?, a.at.frame, |cx| {
                    Box::pin(async move {
                        let v = cx.eval(&e).await?;
                        let v = cx.store(&a.target, v).await?;
                        Ok(cx.show(&v).await?.var("", "local"))
                    })
                })
                .await?;
            rpc::ok(v)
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
            let id: u64 = a.reference.strip_prefix("obj:").and_then(|s| s.parse().ok()).ok_or_else(|| RpcError::invalid("Bad reference"))?;
            let v = session::get(eng, &a.at.session)?.with(a.at.stop, a.at.thread()?, a.at.frame, |cx| Box::pin(async move { cx.object_text(id).await })).await?;
            rpc::ok(v)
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
            let s = session::get(eng, &a.session)?;
            rpc::ok(swap::run(eng, &s, a.build).await?)
        }
        _ => rpc::unknown(cmd),
    }
}

fn harmless(e: &expr::Expr) -> bool {
    use expr::Expr::*;
    match e {
        Lit(_) | Name(_) | This => true,
        Field(a, _) | Unary(_, a) | InstanceOf(a, _) | Cast(_, a) => harmless(a),
        Index(a, b) | Binary(_, a, b) => harmless(a) && harmless(b),
        Cond(a, b, c) => harmless(a) && harmless(b) && harmless(c),
        Call(..) | New(..) | Assign(..) => false,
    }
}

fn points(eng: &Arc<Engine>, p: &Arc<Project>) -> Value {
    let x = points::get(p);
    let live: Vec<Arc<Session>> = session::of_project(eng, &p.id).into_iter().filter(|s| matches!(s.phase(), Phase::Running | Phase::Suspended)).collect();
    let list: Vec<Value> = x
        .breakpoints
        .iter()
        .map(|b| {
            let mut v = json!(b);
            // 有调试在进行时才说得出断点有没有生效。
            if !live.is_empty() {
                let at = live.iter().find_map(|s| s.bound_line(&b.id));
                v["bound"] = json!(at.is_some());
                v["actual"] = json!(at);
            }
            v
        })
        .collect();
    json!({"breakpoints": list, "exceptions": x.exceptions, "muted": x.muted, "watches": x.watches})
}

/// 运行会话要停止程序之前调用：停在断点上的程序收到停止信号也动不了。
pub async fn let_go(eng: &Engine, run: &str) {
    let s = eng.state.get::<session::Sessions>().0.lock().iter().find(|s| s.run.as_deref() == Some(run) && s.phase() != Phase::Ended).cloned();
    if let Some(s) = s {
        s.detach().await;
    }
}
/// 运行会话的程序已经退出。
pub fn ended(eng: &Engine, run: &str) {
    for s in eng.state.get::<session::Sessions>().0.lock().iter().filter(|s| s.run.as_deref() == Some(run)) {
        s.gone();
    }
}
/// 应用退出：附加上去的程序恢复运行。
pub async fn shutdown(eng: &Engine) {
    let all: Vec<_> = eng.state.get::<session::Sessions>().0.lock().iter().filter(|s| s.phase() != Phase::Ended).cloned().collect();
    // 每个最多等两秒，几个一起断开。
    let mut set = tokio::task::JoinSet::new();
    for s in all {
        set.spawn(async move { s.detach().await });
    }
    while set.join_next().await.is_some() {}
}
