//! Java（及其他 JVM 语言），直接使用 JDWP 协议：连接、断点、停下与恢复、单步。
//! 状态的含义见设计文档第 3 至 5 节。
pub mod attach;
mod conn;
mod eval;
pub mod expr;
mod jvm;
mod swap;
mod value;
mod wire;

use super::points::{self, Breakpoint, ExceptionPoint};
use super::session::{self, At, Base, Debugger, FrameInfo, Fut, Lang, Origin, Phase, Reason, Step, Var};
use crate::engine::Engine;
use crate::error::{Result, RpcError};
use crate::modules::files::index::{self, Owner};
use crate::types::FileId;
use crate::util;
use conn::Conn;
use eval::{Cx, Names};
use jvm::{event, readable, short, Class, Depth, Event, Jvm, Modifier, Suspend};
use parking_lot::Mutex;
use serde_json::{json, Value as Json};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::sync::mpsc::UnboundedReceiver;
use wire::Location;

/// 程序启动到调试端口可连，最多等多久。
const CONNECT: Duration = Duration::from_secs(1200);
/// 断点所在的行没有代码时，往下最多找这么多行。
const SLIDE: i32 = 10;
/// 单步进入时跳过的类。
const SKIP: [&str; 13] = ["java.*", "javax.*", "jdk.*", "sun.*", "com.sun.*", "kotlin.*", "kotlinx.*", "groovy.*", "org.codehaus.groovy.*", "org.springframework.cglib.*", "org.springframework.aop.*", "org.springframework.util.*", "net.bytebuddy.*"];

#[derive(Default, Clone)]
struct Bound {
    thread_only: bool,
    /// (请求编号, 位置, 实际行, 是否正好是要求的行)
    at: Vec<(i32, Location, i32, bool)>,
}

#[derive(Default)]
struct State {
    bound: HashMap<String, Bound>,
    exceptions: HashMap<i32, ExceptionPoint>,
    /// 已登记加载事件的类名模式。
    patterns: HashSet<String>,
    /// 已加载的类，按包名（`a/b`）。
    classes: HashMap<String, Vec<Class>>,
    hits: HashMap<String, u32>,
    step: Option<i32>,
    /// 单步要把哪些类当透明的；用户在库代码里单步时不再跳过。
    temp: Vec<i32>,
    swapped: i64,
}

pub struct Session {
    pub base: Base,
    host: String,
    port: u16,
    me: Mutex<Weak<Session>>,
    jvm: Mutex<Option<Arc<Jvm>>>,
    st: Mutex<State>,
    pub busy: Mutex<HashSet<u64>>,
    pub pins: Mutex<Vec<u64>>,
    /// 事件逐个处理。
    handling: tokio::sync::Mutex<()>,
    /// 读栈帧与变量要排队：显示值会调用 toString，线程因此短暂运行，别的请求手里的栈帧编号随即失效。
    reading: tokio::sync::Mutex<()>,
    /// 设断点要排队：用户在改、类也在加载，同时做会重复登记，多出来的那个再也清不掉。
    binding: tokio::sync::Mutex<()>,
    sources: Mutex<HashMap<String, Option<FileId>>>,
    started: std::time::Instant,
}

/// 开始一次调试。有 `origin` 时程序由本应用以 suspend=y 启动，配置好断点后要放它运行。
pub fn start(eng: &Arc<Engine>, project: &str, origin: Option<Origin>, title: String, host: String, port: u16) -> Arc<Session> {
    let s = Arc::new(Session {
        base: Base::new(eng, project, origin, title, format!("{host}:{port}"), Lang::Java),
        host, port, me: Default::default(), jvm: Default::default(), st: Mutex::new(State { swapped: util::now_ms(), ..Default::default() }),
        busy: Default::default(), pins: Default::default(), handling: Default::default(), reading: Default::default(), binding: Default::default(), sources: Default::default(), started: std::time::Instant::now(),
    });
    *s.me.lock() = Arc::downgrade(&s);
    session::register(eng, s.clone());
    let me = s.clone();
    tokio::spawn(async move {
        let r = tokio::select! {
            r = me.drive() => r,
            _ = me.base.end.cancelled() => Ok(()),
        };
        me.finish(r.err());
    });
    s
}

/// 文件名，以及去掉后缀的部分。
fn file_and_stem(f: &FileId) -> (&str, &str) {
    let file = f.path.rsplit('/').next().unwrap_or(&f.path);
    (file, file.rsplit_once('.').map_or(file, |x| x.0))
}
/// 这个类是不是从名叫 `f` 的源文件编译来的（不看目录）。没有 SourceFile 属性时按类名猜。
fn compiled_from(c: &Class, source: &Result<Option<String>>, f: &FileId) -> bool {
    let (file, stem) = file_and_stem(f);
    match source {
        Ok(Some(s)) => s == file,
        Ok(None) => c.signature.trim_end_matches(';').rsplit('/').next().is_some_and(|n| n.trim_start_matches('L').split('$').next() == Some(stem)),
        Err(_) => false,
    }
}

impl Session {
    fn finish(&self, error: Option<RpcError>) {
        if !self.base.finish(error) {
            return;
        }
        if let Some(j) = self.jvm.lock().take() {
            j.conn.closed.cancel();
        }
        self.base.changed();
    }
    fn jvm(&self) -> Result<Arc<Jvm>> {
        self.jvm.lock().clone().ok_or_else(|| RpcError::new("debuggeeGone", "The debugged program is not connected"))
    }

    // ── 连接 ──

    async fn drive(self: &Arc<Self>) -> Result<()> {
        // Maven、Gradle 要先编译才会启动真正要调试的程序；进程退出时会话随之结束，不会一直等。
        let end = tokio::time::Instant::now() + if self.base.run.is_some() { CONNECT } else { Duration::from_secs(5) };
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
            self.base.connected();
            if self.base.run.is_some() {
                jvm.resume().await?;
            }
            Ok::<_, RpcError>(())
        };
        let ready = setup.await;
        drop(guard);
        ready?;
        self.base.changed();
        conn.closed.cancelled().await;
        Ok(())
    }

    async fn pump(self: Arc<Self>, mut events: UnboundedReceiver<Vec<u8>>, jvm: Arc<Jvm>) {
        while let Some(b) = events.recv().await {
            let (me, jvm) = (self.clone(), jvm.clone());
            let (policy, list) = match jvm.events(&b) {
                Ok(x) => x,
                Err(e) => {
                    self.base.say(&e.message);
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
                    me.base.complain(&e);
                    // 没有停下来给人看，就不能让它一直挂着。
                    let _ = me.release(&jvm, policy, thread).await;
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
                    let bp = points::get(&*self.base.project()?).breakpoints.into_iter().find(|b| b.id == id);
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
                self.base.halt(t, policy == Suspend::All, reason);
                Ok(())
            }
            _ => self.release(jvm, policy, thread).await,
        }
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
            self.base.log(b, r.map_err(|e| e.message));
            return None;
        }
        stop(None)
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
        let _g = self.binding.lock().await;
        let (Ok(p), Ok(mine)) = (self.base.project(), self.base.breakpoints()) else { return };
        let all = points::get(&p);
        if all.muted {
            return;
        }
        let name = readable(&c.signature);
        for e in all.exceptions.iter().filter(|e| e.enabled && e.class == name) {
            let _ = self.watch_exception(jvm, e, c.id).await;
        }
        // 只管这个类所在的源文件里的断点：一个包里可能有上千个类陆续加载。
        let source = jvm.source(c.id).await;
        let mut any = false;
        for b in mine.iter().filter(|b| compiled_from(&c, &source, &b.file)) {
            let _ = self.bind(jvm, b).await;
            any = true;
        }
        if any {
            self.base.changed();
        }
    }

    /// 让 JVM 里的断点与设置一致：用户改动断点后、连接时调用。没有变化的不动，免得正好在这时经过它们就漏掉。
    pub async fn sync(&self) -> Result<()> {
        let _g = self.binding.lock().await;
        let jvm = self.jvm()?;
        let all = self.base.points()?;
        let mine = self.base.breakpoints()?;
        let (old, gone) = {
            let mut st = self.st.lock();
            let old: Vec<Bound> = st.bound.extract_if(|id, x| !mine.iter().any(|b| b.id == *id && b.thread_only == x.thread_only)).map(|x| x.1).collect();
            let gone: Vec<i32> = st.exceptions.extract_if(|_, x| all.muted || !all.exceptions.contains(x)).map(|x| x.0).collect();
            (old, gone)
        };
        for (r, ..) in old.iter().flat_map(|b| &b.at) {
            jvm.clear(event::BREAKPOINT, *r).await;
        }
        for r in gone {
            jvm.clear(event::EXCEPTION, r).await;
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
        for b in &mine {
            self.bind(&jvm, b).await?;
        }
        Ok(())
    }

    async fn watch_exception(&self, jvm: &Jvm, e: &ExceptionPoint, class: u64) -> Result<()> {
        if !e.caught && !e.uncaught || self.st.lock().exceptions.values().any(|x| x == e) {
            return Ok(());
        }
        let r = jvm.request(event::EXCEPTION, Suspend::All, &[Modifier::Exception { class, caught: e.caught, uncaught: e.uncaught }]).await?;
        self.st.lock().exceptions.insert(r, e.clone());
        Ok(())
    }
    /// 登记类加载事件；同一个模式只登记一次。
    async fn watch_class(&self, jvm: &Jvm, pattern: &str) -> Result<()> {
        if self.st.lock().patterns.insert(pattern.to_string()) {
            jvm.request(event::CLASS_PREPARE, Suspend::Thread, &[Modifier::ClassMatch(pattern.into())]).await?;
            // 程序跑了一阵才在这个包里打第一个断点：登记之前加载的类没有通知过，补上。
            for c in jvm.classes().await? {
                self.remember(c);
            }
        }
        Ok(())
    }

    /// 源文件里某一行对应的位置：先找正好这一行的，没有再往下找最近的。
    async fn locate(&self, jvm: &Jvm, f: &FileId, line: u32) -> Result<Vec<(Location, i32, bool)>> {
        let names = self.names(f);
        let stem = file_and_stem(f).1;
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
            if !compiled_from(&c, &jvm.source(c.id).await, f) {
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
        self.st.lock().bound.insert(b.id.clone(), Bound { thread_only: b.thread_only, at });
        Ok(())
    }

    // ── 控制 ──

    pub async fn resume(&self) -> Result<()> {
        let jvm = self.jvm()?;
        let Some(stop) = self.base.take_stop() else { return Ok(()) };
        let pins = std::mem::take(&mut *self.pins.lock());
        for id in pins {
            jvm.unpin(id).await;
        }
        let r = if stop.whole { jvm.resume().await } else { jvm.resume_thread(stop.thread).await };
        self.busy.lock().clear();
        if r.is_ok() {
            self.base.next_stop();
        }
        self.base.changed();
        r
    }

    pub async fn pause(&self) -> Result<()> {
        let jvm = self.jvm()?;
        if self.base.phase() != Phase::Running {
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
            Some(t) => self.base.halt(t, true, Reason::Pause),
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
        let s = self.base.current(None)?;
        self.request_step(&jvm, s.thread, depth, if s.whole { Suspend::All } else { Suspend::Thread }).await?;
        self.resume().await
    }
    pub async fn run_to(&self, f: &FileId, line: u32) -> Result<()> {
        let jvm = self.jvm()?;
        let s = self.base.current(None)?;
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
        let s = self.base.current(None)?;
        let f = jvm.frame(s.thread, index).await?;
        jvm.pop_frame(s.thread, f.id).await?;
        self.base.moved(Reason::Goto);
        self.base.changed();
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
        let found = self.base.project().ok().and_then(|p| {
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
        let current = self.base.current(None).ok().map(|s| s.thread);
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
        self.base.current(Some(seq))?;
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
        self.base.current(Some(seq))?;
        let jvm = self.jvm()?;
        let at = jvm.frame(thread, frame).await?;
        let names = self.source_of(&jvm, at.at.class).await.1.map(|f| self.names(&f)).unwrap_or_default();
        let r = f(self.cx(&jvm, thread, frame, names)).await;
        self.base.current(Some(seq))?;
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
            // 被替换的类里的断点已经失效，重新设。
            let old = std::mem::take(&mut self.st.lock().bound);
            for (r, ..) in old.values().flat_map(|b| &b.at) {
                jvm.clear(event::BREAKPOINT, *r).await;
            }
            self.sync().await?;
        }
        self.st.lock().swapped = util::now_ms();
        self.base.changed();
        Ok(names)
    }
    pub fn swapped_at(&self) -> i64 {
        self.st.lock().swapped
    }
}

impl Debugger for Session {
    fn base(&self) -> &Base {
        &self.base
    }
    fn capabilities(&self) -> Option<Json> {
        self.jvm.lock().as_ref().map(|j| json!({"popFrames": j.caps.pop_frames, "hotSwap": j.caps.redefine, "version": j.version}))
    }
    fn bound_line(&self, id: &str) -> Option<i32> {
        self.st.lock().bound.get(id)?.at.first().map(|b| b.2 - 1)
    }
    fn sync(&self) -> Fut<'_, ()> {
        Box::pin(self.sync())
    }
    fn resume(&self) -> Fut<'_, ()> {
        Box::pin(self.resume())
    }
    fn pause(&self) -> Fut<'_, ()> {
        Box::pin(self.pause())
    }
    fn step(&self, kind: Step) -> Fut<'_, ()> {
        Box::pin(self.step(match kind {
            Step::Into => Depth::Into,
            Step::Over => Depth::Over,
            Step::Out => Depth::Out,
        }))
    }
    fn run_to<'a>(&'a self, f: &'a FileId, line: u32) -> Fut<'a, ()> {
        Box::pin(self.run_to(f, line))
    }
    fn pop(&self, frame: usize) -> Fut<'_, ()> {
        Box::pin(self.pop(frame))
    }
    fn detach(&self) -> Fut<'_, ()> {
        Box::pin(async {
            self.detach().await;
            Ok(())
        })
    }
    fn gone(&self) {
        self.gone();
    }
    fn threads(&self) -> Fut<'_, Json> {
        Box::pin(self.threads())
    }
    fn frames(&self, stop: u64, thread: u64, start: usize, count: usize) -> Fut<'_, Json> {
        Box::pin(self.frames(stop, thread, start, count))
    }
    fn variables(&self, at: At) -> Fut<'_, Vec<Var>> {
        Box::pin(self.with(at.stop, at.thread, at.frame, |cx| Box::pin(async move { cx.variables().await })))
    }
    fn children<'a>(&'a self, at: At, reference: &'a str) -> Fut<'a, Vec<Var>> {
        let r = reference.to_string();
        Box::pin(self.with(at.stop, at.thread, at.frame, |cx| Box::pin(async move { cx.children(&r).await })))
    }
    fn evaluate<'a>(&'a self, at: At, expression: &'a str, pure: bool) -> Fut<'a, Var> {
        Box::pin(async move {
            let e = expr::parse(expression)?;
            if pure && !e.harmless() {
                return Err(RpcError::new("notPure", "The expression calls methods"));
            }
            let name = expression.to_string();
            self.with(at.stop, at.thread, at.frame, |mut cx| {
                Box::pin(async move {
                    cx.load = !pure;
                    let v = cx.eval(&e).await?;
                    Ok(cx.show(&v).await?.var(name, "local"))
                })
            })
            .await
        })
    }
    fn set_value<'a>(&'a self, at: At, target: &'a str, expression: &'a str) -> Fut<'a, Var> {
        Box::pin(async move {
            let e = expr::parse(expression)?;
            let target = target.to_string();
            self.with(at.stop, at.thread, at.frame, |cx| {
                Box::pin(async move {
                    let v = cx.eval(&e).await?;
                    let v = cx.store(&target, v).await?;
                    Ok(cx.show(&v).await?.var("", "local"))
                })
            })
            .await
        })
    }
    fn text<'a>(&'a self, at: At, reference: &'a str) -> Fut<'a, String> {
        Box::pin(async move {
            let id: u64 = reference.strip_prefix("obj:").and_then(|s| s.parse().ok()).ok_or_else(|| RpcError::invalid("Bad reference"))?;
            self.with(at.stop, at.thread, at.frame, |cx| Box::pin(async move { cx.object_text(id).await })).await
        })
    }
    fn hot_swap(&self, build: bool) -> Fut<'_, Json> {
        Box::pin(async move { Ok(json!({"classes": swap::run(self, build).await?})) })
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
