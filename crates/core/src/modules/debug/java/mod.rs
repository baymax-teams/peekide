//! 一次调试：连接、断点、停下与恢复、单步。状态的含义见设计文档第 3 至 5 节。
use super::conn::Conn;
use super::eval::{Cx, Names};
use super::expr;
use super::jvm::{event, readable, short, Class, Depth, Event, Jvm, Modifier, Suspend};
use super::points::{self, Breakpoint, ExceptionPoint};
use super::wire::Location;
use crate::engine::{Engine, Project};
use crate::error::{Result, RpcError};
use crate::modules::files::index::{self, Owner};
use crate::proc::{Output, Stream};
use crate::types::FileId;
use crate::util;
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{json, Value as Json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio_util::sync::CancellationToken;

/// 程序启动到调试端口可连，最多等多久。
const CONNECT: Duration = Duration::from_secs(1200);
/// 断点所在的行没有代码时，往下最多找这么多行。
const SLIDE: i32 = 10;
/// 单步进入时跳过的类。
const SKIP: [&str; 13] = ["java.*", "javax.*", "jdk.*", "sun.*", "com.sun.*", "kotlin.*", "kotlinx.*", "groovy.*", "org.codehaus.groovy.*", "org.springframework.cglib.*", "org.springframework.aop.*", "org.springframework.util.*", "net.bytebuddy.*"];
const LOG_LINES: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    Connecting,
    Running,
    Suspended,
    Ended,
}

/// 为什么停下。
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Reason {
    #[serde(rename_all = "camelCase")]
    Breakpoint { id: String, #[serde(skip_serializing_if = "Option::is_none")] error: Option<String> },
    Exception { class: String, message: String, caught: bool },
    Step,
    /// 运行到光标处、丢弃帧。
    Goto,
    Pause,
}

#[derive(Clone)]
struct Stop {
    seq: u64,
    thread: u64,
    whole: bool,
    reason: Reason,
}

#[derive(Default, Clone)]
struct Bound {
    /// (请求编号, 位置, 实际行, 是否正好是要求的行)
    at: Vec<(i32, Location, i32, bool)>,
}

struct State {
    phase: Phase,
    error: Option<RpcError>,
    seq: u64,
    stop: Option<Stop>,
    queue: VecDeque<Stop>,
    bound: HashMap<String, Bound>,
    exceptions: HashMap<i32, String>,
    /// 已登记加载事件的类名模式。
    patterns: HashSet<String>,
    /// 已加载的类，按包名（`a/b`）。
    classes: HashMap<String, Vec<Class>>,
    hits: HashMap<String, u32>,
    step: Option<i32>,
    /// 单步要把哪些类当透明的；用户在库代码里单步时不再跳过。
    temp: Vec<i32>,
    log: VecDeque<String>,
    swapped: i64,
}

pub struct Session {
    pub id: String,
    pub project: String,
    /// 对应的运行会话；附加的没有。
    pub run: Option<String>,
    pub title: String,
    host: String,
    port: u16,
    eng: Weak<Engine>,
    me: Mutex<Weak<Session>>,
    out: Option<Arc<Output>>,
    jvm: Mutex<Option<Arc<Jvm>>>,
    st: Mutex<State>,
    pub busy: Mutex<HashSet<u64>>,
    pub pins: Mutex<Vec<u64>>,
    /// 事件逐个处理。
    handling: tokio::sync::Mutex<()>,
    /// 读栈帧与变量要排队：显示值会调用 toString，线程因此短暂运行，别的请求手里的栈帧编号随即失效。
    reading: tokio::sync::Mutex<()>,
    end: CancellationToken,
    sources: Mutex<HashMap<String, Option<FileId>>>,
    started: std::time::Instant,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameInfo {
    pub index: usize,
    pub class: String,
    pub method: String,
    /// 0 起；没有行号信息时为空。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// 所在方法的第一行（0 起），用来决定行尾的变量值从哪里开始显示。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<i32>,
    /// 项目里的源文件；库里的代码为空。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<FileId>,
}

#[derive(Default)]
pub struct Sessions(pub Mutex<Vec<Arc<Session>>>);

pub fn of_project(eng: &Engine, project: &str) -> Vec<Arc<Session>> {
    eng.state.get::<Sessions>().0.lock().iter().filter(|s| s.project == project).cloned().collect()
}
pub fn get(eng: &Engine, id: &str) -> Result<Arc<Session>> {
    eng.state.get::<Sessions>().0.lock().iter().find(|s| s.id == id).cloned().ok_or_else(|| RpcError::not_found("The debug session has ended"))
}
fn emit(eng: &Engine, project: &str) {
    eng.emit("debug.changed", json!({"project": project}));
}

/// 开始一次调试。`launched` 为真时程序由本应用以 suspend=y 启动，配置好断点后要放它运行。
pub fn start(eng: &Arc<Engine>, project: &str, run: Option<String>, title: String, host: String, port: u16, out: Option<Arc<Output>>) -> Arc<Session> {
    let s = Arc::new(Session {
        id: util::random_id(), project: project.into(), run, title, host, port, eng: Arc::downgrade(eng), me: Default::default(), out, jvm: Default::default(),
        st: Mutex::new(State {
            phase: Phase::Connecting, error: None, seq: 0, stop: None, queue: Default::default(), bound: Default::default(), exceptions: Default::default(), patterns: Default::default(), classes: Default::default(),
            hits: Default::default(), step: None, temp: vec![], log: Default::default(), swapped: util::now_ms(),
        }),
        busy: Default::default(), pins: Default::default(), handling: Default::default(), reading: Default::default(), end: CancellationToken::new(), sources: Default::default(), started: std::time::Instant::now(),
    });
    *s.me.lock() = Arc::downgrade(&s);
    {
        let all = eng.state.get::<Sessions>();
        let mut all = all.0.lock();
        // 上一次已经结束的同名会话不再留着。
        all.retain(|x| x.phase() != Phase::Ended || x.project != s.project || x.title != s.title);
        all.push(s.clone());
    }
    emit(eng, project);
    let me = s.clone();
    tokio::spawn(async move {
        let r = tokio::select! {
            r = me.drive() => r,
            _ = me.end.cancelled() => Ok(()),
        };
        me.finish(r.err());
    });
    s
}

impl Session {
    pub fn phase(&self) -> Phase {
        self.st.lock().phase
    }
    fn changed(&self) {
        if let Some(e) = self.eng.upgrade() {
            emit(&e, &self.project);
        }
    }
    fn project(&self) -> Result<Arc<Project>> {
        self.eng.upgrade().ok_or_else(RpcError::canceled)?.project(&self.project)
    }
    fn finish(&self, error: Option<RpcError>) {
        {
            let mut st = self.st.lock();
            if st.phase == Phase::Ended {
                return;
            }
            st.phase = Phase::Ended;
            // 程序自己退出引起的断开不是错误。
            st.error = error.filter(|e| e.code != "debuggeeGone" && e.code != "canceled");
            st.stop = None;
            st.queue.clear();
        }
        self.end.cancel();
        if let Some(j) = self.jvm.lock().take() {
            j.conn.closed.cancel();
        }
        self.changed();
    }
    pub fn info(&self) -> Json {
        let st = self.st.lock();
        let caps = self.jvm.lock().as_ref().map(|j| json!({"popFrames": j.caps.pop_frames, "hotSwap": j.caps.redefine, "version": j.version}));
        json!({
            "id": self.id, "run": self.run, "title": self.title, "address": format!("{}:{}", self.host, self.port), "phase": st.phase, "error": st.error, "capabilities": caps,
            "stop": st.stop.as_ref().map(|s| json!({"seq": s.seq, "thread": s.thread.to_string(), "whole": s.whole, "reason": s.reason})),
            "log": if self.out.is_none() { st.log.iter().cloned().collect::<Vec<_>>() } else { vec![] },
        })
    }
    /// 某个断点在这次调试里的情况：实际行号；None 表示类还没加载或这里放不了。
    pub fn bound_line(&self, id: &str) -> Option<i32> {
        let st = self.st.lock();
        st.bound.get(id)?.at.first().map(|b| b.2 - 1)
    }
    fn jvm(&self) -> Result<Arc<Jvm>> {
        self.jvm.lock().clone().ok_or_else(|| RpcError::new("debuggeeGone", "The debugged program is not connected"))
    }

    // ── 连接 ──

    async fn drive(self: &Arc<Self>) -> Result<()> {
        // Maven、Gradle 要先编译才会启动真正要调试的程序；进程退出时会话随之结束，不会一直等。
        let end = tokio::time::Instant::now() + if self.run.is_some() { CONNECT } else { Duration::from_secs(5) };
        let (conn, events) = loop {
            match Conn::open(&self.host, self.port).await {
                Ok(c) => break c,
                Err(e) if tokio::time::Instant::now() > end || e.code == "noHandshake" => return Err(if e.code == "noHandshake" { e } else { RpcError::new("noConnection", format!("Cannot connect to {}:{}: {}", self.host, self.port, e.message)) }),
                Err(_) => tokio::time::sleep(Duration::from_millis(80)).await,
            }
        };
        let jvm = Arc::new(Jvm::new(conn.clone()).await?);
        *self.jvm.lock() = Some(jvm.clone());
        // 准备期间到达的事件先排队，准备好了再处理。
        let guard = self.handling.lock().await;
        tokio::spawn(self.clone().pump(events, jvm.clone()));
        let setup = async {
            for c in jvm.classes().await? {
                self.remember(c);
            }
            self.sync().await?;
            self.st.lock().phase = Phase::Running;
            if self.run.is_some() {
                jvm.resume().await?;
            }
            Ok::<_, RpcError>(())
        };
        let ready = setup.await;
        drop(guard);
        ready?;
        self.changed();
        conn.closed.cancelled().await;
        Ok(())
    }

    async fn pump(self: Arc<Self>, mut events: UnboundedReceiver<Vec<u8>>, jvm: Arc<Jvm>) {
        while let Some(b) = events.recv().await {
            let (me, jvm) = (self.clone(), jvm.clone());
            let (policy, list) = match jvm.events(&b) {
                Ok(x) => x,
                Err(e) => {
                    self.say(&e.message);
                    continue;
                }
            };
            if list.contains(&Event::Death) {
                jvm.conn.closed.cancel();
                return;
            }
            // 求值调用的方法里碰到的断点：直接放过，不能等正在进行的那次处理。
            let thread = list.iter().find_map(thread_of);
            let nested = thread.is_some_and(|t| self.busy.lock().contains(&t));
            tokio::spawn(async move {
                if nested {
                    for e in &list {
                        if let Event::ClassPrepare { class, signature, .. } = e {
                            me.remember(Class { id: *class, kind: 1, signature: signature.clone() });
                        }
                    }
                    let _ = me.release(&jvm, policy, thread).await;
                    return;
                }
                let _g = me.handling.lock().await;
                if let Err(e) = me.handle(&jvm, policy, list, thread).await {
                    if e.code != "debuggeeGone" {
                        me.say(&e.message);
                    }
                }
            });
        }
    }

    /// 事件带来的挂起，由处理完的一方恢复。
    async fn release(&self, jvm: &Jvm, policy: Suspend, thread: Option<u64>) -> Result<()> {
        match (policy, thread) {
            (Suspend::All, _) => jvm.resume().await,
            (Suspend::Thread, Some(t)) => jvm.resume_thread(t).await,
            _ => Ok(()),
        }
    }

    // ── 事件 ──

    async fn handle(self: &Arc<Self>, jvm: &Arc<Jvm>, policy: Suspend, list: Vec<Event>, thread: Option<u64>) -> Result<()> {
        let mut stop: Option<Reason> = None;
        let mut fresh = vec![];
        for e in list {
            match e {
                // 启动时的挂起由 `drive` 在准备好之后解除。
                Event::Start { .. } => return Ok(()),
                Event::ClassPrepare { class, signature, .. } => fresh.push(Class { id: class, kind: 1, signature }),
                Event::Breakpoint { request, thread, .. } => {
                    if self.st.lock().temp.contains(&request) {
                        stop = Some(Reason::Goto);
                        continue;
                    }
                    let id = self.st.lock().bound.iter().find(|(_, b)| b.at.iter().any(|a| a.0 == request)).map(|x| x.0.clone());
                    let Some(id) = id else { continue };
                    let bp = points::get(&*self.project()?).breakpoints.into_iter().find(|b| b.id == id);
                    if let Some(r) = match bp {
                        Some(b) => self.decide(jvm, &b, thread).await,
                        None => None,
                    } {
                        stop = Some(r);
                    }
                }
                Event::Step { thread, at, .. } => {
                    // 落在没有行号的代码里（代理类、桥接方法）时继续走出去。
                    if jvm.lines(at.class, at.method).await?.is_empty() {
                        self.request_step(jvm, thread, Depth::Out, policy).await?;
                        continue;
                    }
                    stop.get_or_insert(Reason::Step);
                }
                Event::Exception { exception, caught, .. } => {
                    let c = jvm.class_of(exception).await?;
                    let cx = self.cx(jvm, thread.unwrap_or(0), 0, Names::default());
                    let line = jvm.lineage(c.id).await?;
                    let message = match cx.field_named(exception, &line, "detailMessage").await?.and_then(|v| v.object()) {
                        Some(m) if m != 0 => jvm.string(m).await?,
                        _ => String::new(),
                    };
                    stop = Some(Reason::Exception { class: readable(&c.signature), message, caught });
                }
                Event::Death | Event::Other => {}
            }
        }
        if !fresh.is_empty() {
            for c in fresh {
                self.prepared(jvm, c).await;
            }
        }
        match (stop, thread) {
            (Some(reason), Some(t)) => {
                self.clear_step(jvm).await;
                self.halt(t, policy == Suspend::All, reason);
                Ok(())
            }
            _ => self.release(jvm, policy, thread).await,
        }
    }

    fn halt(&self, thread: u64, whole: bool, reason: Reason) {
        let mut st = self.st.lock();
        st.seq += 1;
        let s = Stop { seq: st.seq, thread, whole, reason };
        if st.stop.is_some() {
            // 几个线程几乎同时停下：依次给用户看。
            st.queue.push_back(s);
            return;
        }
        st.stop = Some(s);
        st.phase = Phase::Suspended;
        drop(st);
        self.changed();
    }

    /// 命中断点后要不要停。日志断点在这里输出。
    async fn decide(&self, jvm: &Arc<Jvm>, b: &Breakpoint, thread: u64) -> Option<Reason> {
        let stop = |error: Option<String>| Some(Reason::Breakpoint { id: b.id.clone(), error });
        let names = self.names(&b.file);
        let cx = self.cx(jvm, thread, 0, names);
        if let Some(c) = b.condition.as_deref().filter(|c| !c.trim().is_empty()) {
            let r = match expr::parse(c) {
                Ok(e) => cx.truth(&e).await,
                Err(e) => Err(e),
            };
            match r {
                Ok(true) => {}
                Ok(false) => return None,
                // 悄悄跳过会让人以为程序没走到这里。
                Err(e) => return stop(Some(e.message)),
            }
        }
        let n = {
            let mut st = self.st.lock();
            let n = st.hits.entry(b.id.clone()).or_default();
            *n += 1;
            *n
        };
        if b.hits.is_some_and(|h| n < h) {
            return None;
        }
        if let Some(l) = b.log.as_deref().filter(|l| !l.trim().is_empty()) {
            let r = match expr::parse(l) {
                Ok(e) => match cx.eval(&e).await {
                    Ok(v) => cx.text(&v).await,
                    Err(e) => Err(e),
                },
                Err(e) => Err(e),
            };
            self.say(&format!("{}:{}  {}", b.file.path.rsplit('/').next().unwrap_or(""), b.line + 1, r.unwrap_or_else(|e| format!("({})", e.message))));
            return None;
        }
        stop(None)
    }

    /// 写进程序的控制台；附加的程序没有控制台，留在会话里显示。
    fn say(&self, text: &str) {
        match &self.out {
            Some(o) => o.push(Stream::Info, &format!("{text}\n")),
            None => {
                let mut st = self.st.lock();
                st.log.push_back(text.to_string());
                if st.log.len() > LOG_LINES {
                    st.log.pop_front();
                }
                drop(st);
                self.changed();
            }
        }
    }

    pub fn cx<'a>(&'a self, jvm: &'a Jvm, thread: u64, frame: usize, names: Names) -> Cx<'a> {
        Cx { jvm, thread, frame, busy: &self.busy, pins: &self.pins, names, load: true }
    }
    fn names(&self, f: &FileId) -> Names {
        util::join_repo_path(&f.root, &f.path).ok().and_then(|p| std::fs::read(p).ok()).map(|b| Names::of(&util::decode_text(&b).text)).unwrap_or_default()
    }

    // ── 断点 ──

    fn remember(&self, c: Class) {
        let Some(n) = c.signature.strip_prefix('L') else { return };
        let package = n.rfind('/').map_or("", |i| &n[..i]).to_string();
        let mut st = self.st.lock();
        let v = st.classes.entry(package).or_default();
        if !v.iter().any(|x| x.id == c.id) {
            v.push(c);
        }
    }

    async fn prepared(&self, jvm: &Arc<Jvm>, c: Class) {
        self.remember(c.clone());
        let Ok(p) = self.project() else { return };
        let all = points::get(&p);
        if all.muted {
            return;
        }
        let name = readable(&c.signature);
        for e in all.exceptions.iter().filter(|e| e.enabled && e.class == name) {
            let _ = self.watch_exception(jvm, e, c.id).await;
        }
        for b in all.breakpoints.iter().filter(|b| b.enabled) {
            let _ = self.bind(jvm, b).await;
        }
        self.changed();
    }

    /// 让 JVM 里的断点与设置一致：用户改动断点后、连接时调用。
    pub async fn sync(&self) -> Result<()> {
        let jvm = self.jvm()?;
        let all = points::get(&*self.project()?);
        let (old, gone) = {
            let mut st = self.st.lock();
            (std::mem::take(&mut st.bound), std::mem::take(&mut st.exceptions))
        };
        for (r, ..) in old.values().flat_map(|b| &b.at) {
            jvm.clear(event::BREAKPOINT, *r).await;
        }
        for r in gone.keys() {
            jvm.clear(event::EXCEPTION, *r).await;
        }
        if all.muted {
            return Ok(());
        }
        for e in all.exceptions.iter().filter(|e| e.enabled) {
            if e.class.is_empty() {
                self.watch_exception(&jvm, e, 0).await?;
            } else {
                self.watch_class(&jvm, &e.class).await?;
                if let Some(c) = jvm.find_class(&format!("L{};", e.class.replace('.', "/"))).await? {
                    self.watch_exception(&jvm, e, c.id).await?;
                }
            }
        }
        for b in all.breakpoints.iter().filter(|b| b.enabled) {
            self.bind(&jvm, b).await?;
        }
        Ok(())
    }

    async fn watch_exception(&self, jvm: &Jvm, e: &ExceptionPoint, class: u64) -> Result<()> {
        if !e.caught && !e.uncaught || self.st.lock().exceptions.values().any(|x| *x == e.id) {
            return Ok(());
        }
        let r = jvm.request(event::EXCEPTION, Suspend::All, &[Modifier::Exception { class, caught: e.caught, uncaught: e.uncaught }]).await?;
        self.st.lock().exceptions.insert(r, e.id.clone());
        Ok(())
    }
    /// 登记类加载事件；同一个模式只登记一次。
    async fn watch_class(&self, jvm: &Jvm, pattern: &str) -> Result<()> {
        if self.st.lock().patterns.insert(pattern.to_string()) {
            jvm.request(event::CLASS_PREPARE, Suspend::Thread, &[Modifier::ClassMatch(pattern.into())]).await?;
        }
        Ok(())
    }

    /// 源文件里某一行对应的位置：先找正好这一行的，没有再往下找最近的。
    async fn locate(&self, jvm: &Jvm, f: &FileId, line: u32) -> Result<Vec<(Location, i32, bool)>> {
        let names = self.names(f);
        let file = f.path.rsplit('/').next().unwrap_or(&f.path);
        let stem = file.rsplit_once('.').map_or(file, |x| x.0);
        if names.package.is_empty() {
            for p in [stem.to_string(), format!("{stem}$*"), format!("{stem}Kt")] {
                self.watch_class(jvm, &p).await?;
            }
        } else {
            self.watch_class(jvm, &format!("{}.*", names.package)).await?;
        }
        let list = self.st.lock().classes.get(&names.package.replace('.', "/")).cloned().unwrap_or_default();
        let want = line as i32 + 1;
        let (mut exact, mut near): (Vec<_>, Option<(Location, i32)>) = (vec![], None);
        for c in list {
            // 没有 SourceFile 属性时按类名猜。
            let own = match jvm.source(c.id).await {
                Ok(Some(s)) => s == file,
                Ok(None) => c.signature.trim_end_matches(';').rsplit('/').next().is_some_and(|n| n.trim_start_matches('L').split('$').next() == Some(stem)),
                Err(_) => false,
            };
            if !own {
                continue;
            }
            for m in jvm.methods(c.id).await?.iter() {
                let lines = jvm.lines(c.id, m.id).await?;
                let at = |index| Location { kind: c.kind, class: c.id, method: m.id, index };
                if let Some(x) = lines.iter().find(|x| x.1 == want) {
                    exact.push((at(x.0), want, true));
                    continue;
                }
                let starts = lines.iter().any(|x| x.1 < want);
                if let Some(x) = lines.iter().filter(|x| starts && x.1 > want && x.1 <= want + SLIDE).min_by_key(|x| x.1) {
                    if near.is_none_or(|n| x.1 < n.1) {
                        near = Some((at(x.0), x.1));
                    }
                }
            }
        }
        Ok(if exact.is_empty() { near.into_iter().map(|n| (n.0, n.1, false)).collect() } else { exact })
    }

    async fn bind(&self, jvm: &Jvm, b: &Breakpoint) -> Result<()> {
        let want = self.locate(jvm, &b.file, b.line).await?;
        let have = self.st.lock().bound.get(&b.id).cloned().unwrap_or_default();
        // 内部类加载之后才出现正好的行，先前凑合的位置就不要了。
        let (keep, drop): (Vec<_>, Vec<_>) = have.at.into_iter().partition(|h| want.iter().any(|w| w.0 == h.1));
        for d in drop {
            jvm.clear(event::BREAKPOINT, d.0).await;
        }
        let mut at = keep;
        for (l, line, exact) in want {
            if !at.iter().any(|a| a.1 == l) {
                let r = jvm.request(event::BREAKPOINT, if b.thread_only { Suspend::Thread } else { Suspend::All }, &[Modifier::Location(l)]).await?;
                at.push((r, l, line, exact));
            }
        }
        self.st.lock().bound.insert(b.id.clone(), Bound { at });
        Ok(())
    }

    // ── 控制 ──

    fn current(&self, seq: Option<u64>) -> Result<Stop> {
        let st = self.st.lock();
        st.stop.clone().filter(|s| seq.is_none_or(|q| q == s.seq)).ok_or_else(|| RpcError::new("resumed", "The program is running"))
    }

    pub async fn resume(&self) -> Result<()> {
        let jvm = self.jvm()?;
        let stop = {
            let mut st = self.st.lock();
            let Some(s) = st.stop.take() else { return Ok(()) };
            st.phase = Phase::Running;
            s
        };
        let pins = std::mem::take(&mut *self.pins.lock());
        for id in pins {
            jvm.unpin(id).await;
        }
        let r = if stop.whole { jvm.resume().await } else { jvm.resume_thread(stop.thread).await };
        self.busy.lock().clear();
        if r.is_ok() {
            let mut st = self.st.lock();
            if let Some(next) = st.queue.pop_front() {
                st.stop = Some(next);
                st.phase = Phase::Suspended;
            }
        }
        self.changed();
        r
    }

    pub async fn pause(&self) -> Result<()> {
        let jvm = self.jvm()?;
        if self.phase() != Phase::Running {
            return Ok(());
        }
        jvm.suspend().await?;
        // 优先停在正在跑项目代码的线程上，其次是 main。
        let mut pick = None;
        for t in jvm.threads().await? {
            if pick.is_none() || jvm.thread_name(t).await.is_ok_and(|n| n == "main") {
                pick = Some(t);
            }
            let frames = jvm.frames(t, 0, 30).await.unwrap_or_default();
            let mut own = false;
            for f in frames {
                own |= self.source_of(&jvm, f.at.class).await.1.is_some();
            }
            if own {
                pick = Some(t);
                break;
            }
        }
        match pick {
            Some(t) => self.halt(t, true, Reason::Pause),
            None => jvm.resume().await?,
        }
        Ok(())
    }

    async fn clear_step(&self, jvm: &Jvm) {
        let (step, temp) = {
            let mut st = self.st.lock();
            (st.step.take(), std::mem::take(&mut st.temp))
        };
        if let Some(r) = step {
            jvm.clear(event::STEP, r).await;
        }
        for r in temp {
            jvm.clear(event::BREAKPOINT, r).await;
        }
    }
    async fn request_step(&self, jvm: &Jvm, thread: u64, depth: Depth, policy: Suspend) -> Result<()> {
        self.clear_step(jvm).await;
        let mut m = vec![Modifier::Step { thread, depth }];
        if depth == Depth::Into {
            // 已经在库代码里时照常进入，否则每一步都会跳走。
            let here = jvm.frame(thread, 0).await?.at.class;
            let name = readable(&jvm.signature(here).await?);
            m.extend(SKIP.iter().filter(|s| !matches(s, &name)).map(|s| Modifier::ClassExclude(s.to_string())));
        }
        m.push(Modifier::Count(1));
        let r = jvm.request(event::STEP, policy, &m).await?;
        self.st.lock().step = Some(r);
        Ok(())
    }
    pub async fn step(&self, depth: Depth) -> Result<()> {
        let jvm = self.jvm()?;
        let s = self.current(None)?;
        self.request_step(&jvm, s.thread, depth, if s.whole { Suspend::All } else { Suspend::Thread }).await?;
        self.resume().await
    }
    pub async fn run_to(&self, f: &FileId, line: u32) -> Result<()> {
        let jvm = self.jvm()?;
        let s = self.current(None)?;
        let at = self.locate(&jvm, f, line).await?;
        if at.is_empty() {
            return Err(RpcError::new("noCode", "There is no executable code on this line, or its class is not loaded yet"));
        }
        self.clear_step(&jvm).await;
        for (l, ..) in at {
            let r = jvm.request(event::BREAKPOINT, if s.whole { Suspend::All } else { Suspend::Thread }, &[Modifier::Location(l)]).await?;
            self.st.lock().temp.push(r);
        }
        self.resume().await
    }
    /// 回到某一帧的调用处。
    pub async fn pop(&self, index: usize) -> Result<()> {
        let jvm = self.jvm()?;
        let s = self.current(None)?;
        let f = jvm.frame(s.thread, index).await?;
        jvm.pop_frame(s.thread, f.id).await?;
        {
            let mut st = self.st.lock();
            st.seq += 1;
            let seq = st.seq;
            if let Some(x) = &mut st.stop {
                x.seq = seq;
                x.reason = Reason::Goto;
            }
        }
        self.changed();
        Ok(())
    }
    /// 程序已经退出：不再等它的调试端口。稍等片刻，让最后的事件处理完。
    pub fn gone(&self) {
        let me = self.me.lock().upgrade();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            if let Some(s) = me {
                s.finish(None);
            }
        });
    }
    /// 断开：程序继续运行。
    pub async fn detach(&self) {
        if let Ok(j) = self.jvm() {
            let _ = tokio::time::timeout(Duration::from_secs(2), j.dispose()).await;
        }
        self.finish(None);
    }

    // ── 查看 ──

    /// 类所在的源文件名，以及它在项目里的位置。
    async fn source_of(&self, jvm: &Jvm, class: u64) -> (Option<String>, Option<FileId>) {
        let (Ok(sig), Ok(source)) = (jvm.signature(class).await, jvm.source(class).await) else { return (None, None) };
        let n = sig.trim_start_matches('L');
        let guess = || format!("{}.java", n.trim_end_matches(';').rsplit('/').next().unwrap_or_default().split('$').next().unwrap_or_default());
        let file = source.clone().unwrap_or_else(guess);
        let path = n.rfind('/').map_or(file.clone(), |i| format!("{}/{file}", &n[..i]));
        if let Some(hit) = self.sources.lock().get(&path) {
            return (source, hit.clone());
        }
        let found = self.project().ok().and_then(|p| {
            // 要开始调试之后扫描的列表：刚建好就调试的类也要能找到源码。每次调试最多多扫一遍。
            let i = index::files(&p, self.started.elapsed());
            // Kotlin 允许目录与包名不一致，只凭文件名唯一时也认。
            let hits: Vec<_> = i.named(&file).collect();
            let hit = hits.iter().filter(|f| f.ends_with(&path)).min_by_key(|f| f.components().count()).or(if file.ends_with(".kt") && hits.len() == 1 { hits.first() } else { None })?;
            Owner::new(&p).file_id(hit)
        });
        self.sources.lock().insert(path, found.clone());
        (source, found)
    }

    pub async fn threads(&self) -> Result<Json> {
        let jvm = self.jvm()?;
        let current = self.st.lock().stop.as_ref().map(|s| s.thread);
        let mut v = vec![];
        for t in jvm.threads().await? {
            let Ok(name) = jvm.thread_name(t).await else { continue };
            let (status, suspended) = jvm.thread_status(t).await.unwrap_or((0, false));
            let state = ["finished", "running", "sleeping", "blocked", "waiting"].get(status as usize).copied().unwrap_or("running");
            v.push(json!({"id": t.to_string(), "name": name, "state": state, "suspended": suspended, "current": Some(t) == current}));
        }
        Ok(Json::Array(v))
    }

    pub async fn frames(&self, seq: u64, thread: u64, start: usize, count: usize) -> Result<Json> {
        let _g = self.reading.lock().await;
        self.current(Some(seq))?;
        let jvm = self.jvm()?;
        let total = jvm.frame_count(thread).await?;
        let mut v = vec![];
        for (i, f) in jvm.frames(thread, start, count).await?.into_iter().enumerate() {
            let (source, file) = self.source_of(&jvm, f.at.class).await;
            let methods = jvm.methods(f.at.class).await?;
            let method = methods.iter().find(|m| m.id == f.at.method).map(|m| m.name.clone()).unwrap_or_default();
            v.push(FrameInfo { index: start + i, class: short(&readable(&jvm.signature(f.at.class).await?)), method, line: jvm.line_of(&f.at).await.map(|l| l - 1), from: jvm.lines(f.at.class, f.at.method).await?.iter().map(|x| x.1 - 1).min(), source, file });
        }
        Ok(json!({"frames": v, "total": total}))
    }

    /// 在某一帧的环境里做事；程序在此期间恢复了就报告 `resumed`。
    pub async fn with<T>(&self, seq: u64, thread: u64, frame: usize, f: impl for<'x> FnOnce(Cx<'x>) -> Pin<Box<dyn Future<Output = Result<T>> + Send + 'x>>) -> Result<T> {
        let _g = self.reading.lock().await;
        self.current(Some(seq))?;
        let jvm = self.jvm()?;
        let at = jvm.frame(thread, frame).await?;
        let names = self.source_of(&jvm, at.at.class).await.1.map(|f| self.names(&f)).unwrap_or_default();
        let r = f(self.cx(&jvm, thread, frame, names)).await;
        self.current(Some(seq))?;
        r
    }

    // ── 热替换 ──

    /// 把 `files`（类名签名 → 字节）换进程序。返回换了几个类。
    pub async fn redefine(&self, files: Vec<(String, Vec<u8>)>) -> Result<Vec<String>> {
        let jvm = self.jvm()?;
        if !jvm.caps.redefine {
            return Err(RpcError::new("noHotSwap", "This Java runtime does not support replacing classes"));
        }
        let mut list = vec![];
        let mut names = vec![];
        for (sig, bytes) in files {
            // 同名的类可能由几个类加载器各加载了一份。
            let ids: Vec<u64> = self.st.lock().classes.get(sig[1..].rfind('/').map_or("", |i| &sig[1..=i])).into_iter().flatten().filter(|c| c.signature == sig).map(|c| c.id).collect();
            if !ids.is_empty() {
                names.push(readable(&sig));
            }
            list.extend(ids.into_iter().map(|i| (i, bytes.clone())));
        }
        if !list.is_empty() {
            jvm.redefine(&list).await?;
            // 被替换的方法里的断点已经失效，重新设。
            self.sync().await?;
        }
        self.st.lock().swapped = util::now_ms();
        self.changed();
        Ok(names)
    }
    pub fn swapped_at(&self) -> i64 {
        self.st.lock().swapped
    }
}

fn thread_of(e: &Event) -> Option<u64> {
    match e {
        Event::Start { thread } | Event::Step { thread, .. } | Event::Breakpoint { thread, .. } | Event::Exception { thread, .. } | Event::ClassPrepare { thread, .. } => Some(*thread),
        _ => None,
    }
}
/// 类名是否符合 `a.b.*` 这样的模式。
fn matches(pattern: &str, name: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(p) => name.starts_with(p),
        None => name == pattern,
    }
}
