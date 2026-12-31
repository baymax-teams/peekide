//! 经由 DAP 协议调试的会话，Python、Go、Rust 共用；各语言不同的地方由 [`Dialect`] 说明。
//!
//! 每条连接对应一个被调试的进程。Python 的子进程各有一条连接，Go 与 Rust 只有一条。
//! 界面上的线程编号由“第几条连接”与调试器给的线程号拼成。
pub mod wire;

use super::points::{self, Breakpoint, ExceptionPoint};
use super::session::{self, At, Base, Debugger, FrameInfo, Fut, Lang, Origin, Reason, Rows, Step, Var};
use crate::engine::Engine;
use crate::error::{Result, RpcError};
use crate::modules::files::index::Owner;
use crate::types::FileId;
use crate::util;
use parking_lot::Mutex;
use serde_json::{json, Value as Json};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::net::TcpStream;
use wire::{Dap, Events};

/// 程序启动到调试端口可连，最多等多久。
const CONNECT: Duration = Duration::from_secs(120);
pub const TEXT: usize = 500;
/// 数组、列表一次列出的项数。
const PAGE: usize = 100;
/// 求值最多等这么久；超过通常是在等别的线程持有的锁。
const EVALUATE: Duration = Duration::from_secs(10);
/// 线程号占的位数。协程的编号会一直增长，32 位不够。
const TID: u32 = 48;

/// 某一组变量怎样显示。
pub enum Scope {
    /// 直接列出来。
    List,
    /// 收成一项，用这个名字，点开再取。
    Group(String),
    Skip,
}

/// 一种语言与它的调试器特有的部分。
pub trait Dialect: Send + Sync {
    fn lang(&self) -> Lang;
    fn adapter(&self) -> &'static str;
    /// 端口有应答，却不是这种调试器。
    fn wrong(&self) -> RpcError;
    /// 调试器是程序的父进程，断开连接会让程序一起结束。
    fn hosts(&self) -> bool {
        false
    }

    /// 线程各跑各的：停一个，别的照常；暂停要指明是哪一个。
    fn own_pace(&self) -> bool {
        false
    }

    /// 单步一次走一行。为假的，一行里每个调用都会停一次，由我们接着走到换行。
    fn by_line(&self) -> bool {
        true
    }

    /// 断点 → 请求里的一项。
    fn request(&self, b: &Breakpoint) -> Json;
    /// 设置要不要在异常处停下。
    fn exceptions<'a>(&'a self, c: &'a Conn, caught: bool, uncaught: bool) -> Fut<'a, ()>;
    /// 几个线程同时到达一个断点时，真正命中的是哪个；`tid` 是调试器说的那个。
    fn hit_by<'a>(&'a self, _c: &'a Conn, tid: u64, _b: &'a Breakpoint) -> Fut<'a, u64> {
        Box::pin(async move { Ok(tid) })
    }
    /// 停下的原因；None 为不该停，继续运行。`mine` 是命中的断点。
    fn reason<'a>(&'a self, s: &'a Session, c: &'a Conn, tid: u64, event: &'a Json, mine: Option<Breakpoint>) -> Fut<'a, Option<Reason>>;
    /// 调试器的一条输出，日志断点除外。
    fn output(&self, _c: &Conn, _body: &Json) {}

    /// 调试器给的变量 → 界面上的一项；用不着的返回 None。
    fn var(&self, v: &Json, kind: &'static str) -> Option<Var>;
    fn scope(&self, name: &str) -> Scope;
    /// 调试器总是一次给出全部成员，要在这边分页。
    fn unpaged(&self) -> bool {
        false
    }
    /// 是不是库里的代码。
    fn library(&self, p: &Path) -> bool;
    /// 栈帧的名字 → (所在的类或包, 函数)。
    fn place(&self, name: &str, file: Option<&str>) -> (String, String);
    /// 所在的函数从哪一行开始。
    fn enclosing(&self, lines: &[String], line: usize) -> Option<usize>;

    fn evaluate<'a>(&'a self, c: &'a Conn, frame: i64, expression: &'a str) -> Fut<'a, Json>;
    /// 见 [`Debugger::table`]。`stop`：这是第几次停下。
    fn table<'a>(&'a self, _c: &'a Conn, _frame: i64, _stop: u64, _of: Rows<'a>, _from: usize, _count: usize) -> Fut<'a, (String, String)> {
        session::unsupported()
    }
    fn drop_table<'a>(&'a self, _c: &'a Conn, _frame: i64, _kept: &'a str) -> Fut<'a, ()> {
        session::unsupported()
    }
    /// 修改 [`Var::set`] 指的那一处。
    fn assign<'a>(&'a self, c: &'a Conn, frame: i64, target: &'a str, expression: &'a str) -> Fut<'a, Json>;
}

#[derive(Default)]
struct State {
    /// 断点编号 → (调试器给的编号, 实际行)。
    points: HashMap<String, (i64, Option<i32>)>,
    /// 事件里说的实际行。可能抢在 `points` 记下之前到。
    late: HashMap<i64, Option<i32>>,
    /// 停着的线程；None 表示在运行。
    stopped: Option<u64>,
    /// 停下期间各线程的栈帧编号，按需取得。
    frames: HashMap<u64, Vec<i64>>,
    /// 运行到光标处用的临时断点。
    temp: Option<i64>,
    stride: Option<Stride>,
}

/// 正在走的一步，见 [`Dialect::by_line`]。
#[derive(Clone)]
struct Stride {
    command: String,
    from: Json,
    /// 最多再走几次：一行写完的循环，走多少次都还在这一行。
    left: u32,
}

pub struct Conn {
    id: u64,
    name: Mutex<String>,
    pub dap: Arc<Dap>,
    st: Mutex<State>,
    /// 设过断点的文件。
    files: Mutex<Vec<PathBuf>>,
    syncing: tokio::sync::Mutex<()>,
    /// 断开之后程序会继续运行。
    leaves: AtomicBool,
}

pub struct Session {
    pub base: Base,
    how: Arc<dyn Dialect>,
    me: Mutex<Weak<Session>>,
    conns: Mutex<Vec<Arc<Conn>>>,
    next: AtomicU64,
    /// 用户已经断开，但程序要靠这条连接活着：去掉断点让它自己跑完。
    released: AtomicBool,
    /// 用户点了暂停，正等着停下。有的调试器说不清停下是因为暂停。
    pausing: AtomicBool,
    exit: Mutex<Option<i32>>,
}

/// 连上之后怎样开始：`attach` 或 `launch`，以及它的参数。
pub struct Opening {
    pub command: &'static str,
    pub args: Json,
}

/// 连上调试器，得到一条连接和开始的请求。
pub type Link = Fut<'static, (Arc<Dap>, Events, Opening)>;

/// 在 `host:port` 上听着的调试器；`limit`：程序可能还没启动好，最多等多久。
fn port_link(host: String, port: u16, open: Opening, limit: Duration) -> Link {
    Box::pin(async move {
        let end = tokio::time::Instant::now() + limit;
        loop {
            match TcpStream::connect((&*host, port)).await {
                Ok(s) => {
                    let (dap, events) = Dap::tcp(s);
                    return Ok((dap, events, open));
                }
                Err(e) if tokio::time::Instant::now() > end => return Err(RpcError::new("noConnection", format!("Cannot connect to {host}:{port}: {e}"))),
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        }
    })
}

#[allow(clippy::too_many_arguments)]
pub fn start(eng: &Arc<Engine>, project: &str, origin: Option<Origin>, title: String, host: String, port: u16, how: Arc<dyn Dialect>, open: Opening) -> Arc<Session> {
    let limit = if origin.is_some() { CONNECT } else { Duration::from_secs(5) };
    start_over(eng, project, origin, title, format!("{host}:{port}"), how, port_link(host, port, open, limit))
}

pub fn start_over(eng: &Arc<Engine>, project: &str, origin: Option<Origin>, title: String, address: String, how: Arc<dyn Dialect>, link: Link) -> Arc<Session> {
    let base = Base::new(eng, project, origin, title, address, how.lang());
    let s = Arc::new(Session { base, how, me: Default::default(), conns: Default::default(), next: AtomicU64::new(1), released: Default::default(), pausing: Default::default(), exit: Default::default() });
    *s.me.lock() = Arc::downgrade(&s);
    session::register(eng, s.clone());
    let me = s.clone();
    tokio::spawn(async move {
        let r = async {
            let c = me.join(link).await?;
            c.closed.cancelled().await;
            // 主进程先退出时，子进程可能还在被调试。
            while !me.conns.lock().is_empty() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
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

/// 日志断点的输出带着这个开头，后面是断点编号。
const MARK: &str = "\u{1}peekide\u{1}";
/// `value` 是调试器会换成值的那一段。
pub fn log_message(b: &Breakpoint, value: &str) -> String {
    format!("{MARK}{}\u{1}{value}\u{1}", b.id)
}
/// 填了内容的一栏。
pub fn filled(s: &Option<String>) -> Option<&str> {
    s.as_deref().map(str::trim).filter(|s| !s.is_empty())
}
/// 太长的只留开头：(要显示的, 有没有截断)。
pub fn short(value: &str) -> (String, bool) {
    match value.char_indices().nth(TEXT) {
        Some((i, _)) => (value[..i].to_string() + "…", true),
        None => (value.to_string(), false),
    }
}
/// 往上找第一行满足条件的、缩进更浅的；`skip` 是不算数的行。
pub fn outer(lines: &[String], line: usize, comment: &str, is: impl Fn(&str) -> bool) -> Option<usize> {
    let indent = |l: &str| l.len() - l.trim_start().len();
    let mut depth = indent(lines.get(line)?);
    for i in (0..=line).rev() {
        let l = &lines[i];
        let t = l.trim_start();
        if t.is_empty() || t.starts_with(comment) || (indent(l) >= depth && i != line) {
            continue;
        }
        if is(t) {
            return Some(i);
        }
        depth = indent(l);
    }
    None
}
/// 只由名字、属性与下标组成，取值不会改变程序。
fn harmless(e: &str) -> bool {
    !e.is_empty() && e.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '[' | ']' | '\'' | '"'))
}
/// 赋值不是表达式，要换一种方式执行。返回等号左右两边；`x += 1` 这类的左边带着运算符。
pub fn assignment(e: &str) -> Option<(&str, &str)> {
    let i = e.find('=')?;
    let (a, b) = (&e[..i], &e[i + 1..]);
    (!b.starts_with('=') && !a.ends_with(['!', '<', '>', '=', ':']) && !a.contains(['(', '\'', '"'])).then(|| (a.trim(), b.trim()))
}

/// `x += 1` 写成 `x = x + (1)`；返回要改的一处与新的值。
pub fn plain_assignment<'a>(path: &'a str, value: &str) -> (&'a str, String) {
    match path.strip_suffix(['+', '-', '*', '/', '%', '&', '|', '^']) {
        Some(p) => (p.trim(), format!("{path} ({value})")),
        None => (path, value.to_string()),
    }
}
/// [`Var::set`] 里写的一处：(所在的一组, 名字)。
pub fn target(set: &str) -> Result<(u64, String)> {
    set.split_once('\u{1}').and_then(|(g, n)| Some((g.parse().ok()?, n.to_string()))).ok_or_else(|| RpcError::invalid("Bad target"))
}
/// 用户写的 `a.b[2].c` 是哪一处：先算出它前面的部分，再说是其中的哪一项。
pub async fn locate(how: &dyn Dialect, c: &Conn, frame: i64, path: &str) -> Result<(u64, String)> {
    let (group, name) = match path.rfind(['.', '[']) {
        Some(i) if i > 0 => {
            let owner = how.evaluate(c, frame, &path[..i]).await?;
            (owner["variablesReference"].as_u64(), path[i..].trim_start_matches('.').to_string())
        }
        _ => {
            let s = c.dap.call("scopes", json!({"frameId": frame})).await?;
            (s["scopes"][0]["variablesReference"].as_u64(), path.to_string())
        }
    };
    Ok((group.filter(|g| *g > 0).ok_or_else(|| RpcError::new("eval", "This cannot be changed"))?, name))
}

impl Conn {
    /// 停在哪个函数、哪一行、第几层。
    async fn spot(&self, tid: u64) -> Result<Json> {
        let r = self.dap.call("stackTrace", json!({"threadId": tid, "startFrame": 0, "levels": 1})).await?;
        let f = &r["stackFrames"][0];
        Ok(json!([f["name"], f["source"]["path"], f["line"], r["totalFrames"]]))
    }
    /// 断点实际在哪一行。
    pub fn bound(&self, id: &str) -> Option<i32> {
        self.st.lock().points.get(id).and_then(|p| p.1)
    }
    fn thread(&self, tid: u64) -> u64 {
        self.id << TID | tid
    }
    pub async fn frame(&self, tid: u64, index: usize) -> Result<i64> {
        let have = self.st.lock().frames.get(&tid).and_then(|f| f.get(index).copied());
        if let Some(f) = have {
            return Ok(f);
        }
        let r = self.dap.call("stackTrace", json!({"threadId": tid, "startFrame": 0, "levels": index + 1})).await?;
        let ids: Vec<i64> = r["stackFrames"].as_array().into_iter().flatten().filter_map(|f| f["id"].as_i64()).collect();
        let id = ids.get(index).copied().ok_or_else(|| RpcError::new("resumed", "The stack frame no longer exists"))?;
        self.st.lock().frames.insert(tid, ids);
        Ok(id)
    }
    pub async fn evaluate(&self, frame: i64, expression: &str, context: &str) -> Result<Json> {
        let call = self.dap.call("evaluate", json!({"expression": expression, "frameId": frame, "context": context}));
        tokio::time::timeout(EVALUATE, call).await.map_err(|_| RpcError::new("invokeTimeout", "The method did not return in time; it may be waiting for a lock held by another suspended thread"))?
    }
}

impl Session {
    fn finish(&self, error: Option<RpcError>) {
        if !self.base.finish(error) {
            return;
        }
        // 断开之后还靠这条连接活着的程序，由 `pump` 等到它自己退出。
        if !self.released.load(Relaxed) {
            for c in std::mem::take(&mut *self.conns.lock()) {
                c.dap.closed.cancel();
            }
        }
        self.base.changed();
    }
    /// 用户要不要在这个异常处停下。`names`：它的几种写法。
    pub fn wants(&self, names: &[&str], caught: bool) -> Result<bool> {
        let on = |e: &ExceptionPoint| e.enabled && if caught { e.caught } else { e.uncaught } && (e.class.is_empty() || names.contains(&e.class.as_str()));
        Ok(points::get(&*self.base.project()?).exceptions.iter().any(on))
    }

    // ── 连接 ──

    /// 子进程的连接由父进程的连接引出，装箱以免类型互相包含。
    fn join_child(self: Arc<Self>, host: String, port: u16, open: Opening) -> Fut<'static, Arc<Dap>> {
        Box::pin(async move { self.join(port_link(host, port, open, Duration::from_secs(5))).await })
    }

    async fn join(self: &Arc<Self>, link: Link) -> Result<Arc<Dap>> {
        let (dap, mut events, open) = link.await?;
        let c = Arc::new(Conn { id: self.next.fetch_add(1, Relaxed), name: Default::default(), dap: dap.clone(), st: Default::default(), files: Default::default(), syncing: Default::default(), leaves: AtomicBool::new(!self.how.hosts()) });
        // 别的服务也可能在听这个端口，等不到应答。
        let hello = dap.call("initialize", json!({"clientID": "peekide", "adapterID": self.how.adapter(), "linesStartAt1": true, "columnsStartAt1": true, "pathFormat": "path", "supportsVariableType": true, "supportsRunInTerminalRequest": true}));
        tokio::time::timeout(Duration::from_secs(20), hello).await.map_err(|_| self.how.wrong())??;
        let ready = async {
            // 配置完成之后才会应答。
            let opened = dap.send(open.command, open.args)?;
            loop {
                tokio::select! {
                    e = events.recv() => match e {
                        Some((n, _)) if n == "initialized" => break,
                        Some((n, b)) if n == "capabilities" => {
                            if b["capabilities"]["supportTerminateDebuggee"] == true {
                                c.leaves.store(true, Relaxed);
                            }
                        }
                        Some((_, b)) => self.how.output(&c, &b),
                        None => return Err(RpcError::new("debuggeeGone", "The debugged program is no longer connected")),
                    },
                }
            }
            self.sync_conn(&c).await?;
            dap.call("configurationDone", json!({})).await?;
            Dap::finish(opened).await
        };
        let r = tokio::time::timeout(Duration::from_secs(60), ready).await.map_err(|_| self.how.wrong()).and_then(|r| r);
        if let Err(e) = r {
            // 还连着的话，调试器会一直等下去。
            dap.closed.cancel();
            return Err(e);
        }
        self.conns.lock().push(c.clone());
        tokio::spawn(self.clone().pump(c, events));
        self.base.connected();
        self.base.changed();
        Ok(dap)
    }

    async fn pump(self: Arc<Self>, c: Arc<Conn>, mut events: Events) {
        while let Some((name, b)) = events.recv().await {
            match name.as_str() {
                "stopped" => {
                    let (me, c) = (self.clone(), c.clone());
                    tokio::spawn(async move {
                        if let Err(e) = me.stopped(&c, &b).await {
                            me.base.complain(&e);
                            // 没有停下来给人看，就不能让它一直挂着。
                            let tid = c.st.lock().stopped.take().or(b["threadId"].as_u64()).unwrap_or(1);
                            let _ = c.dap.call("continue", json!({"threadId": tid})).await;
                        }
                    });
                }
                "process" => {
                    let main = b["name"].as_str().unwrap_or_default().replace('\\', "/");
                    *c.name.lock() = format!("{} [{}]", main.rsplit('/').next().unwrap_or_default(), b["systemProcessId"]);
                }
                "output" => {
                    if !self.logged(b["output"].as_str().unwrap_or_default()) {
                        self.how.output(&c, &b);
                    }
                }
                "breakpoint" => {
                    let (id, line) = (b["breakpoint"]["id"].as_i64(), b["breakpoint"]["line"].as_i64());
                    let line = line.filter(|_| b["breakpoint"]["verified"] == true).map(|l| l as i32 - 1);
                    let Some(id) = id else { continue };
                    let mut st = c.st.lock();
                    st.late.insert(id, line);
                    let mut known = false;
                    for p in st.points.values_mut().filter(|p| p.0 == id) {
                        (p.1, known) = (line, true);
                    }
                    drop(st);
                    if known {
                        self.base.changed();
                    }
                }
                // Python 新的子进程：按给出的配置再连一条。
                "debugpyAttach" => {
                    let me = self.clone();
                    tokio::spawn(async move {
                        let (host, port) = (b["connect"]["host"].as_str().unwrap_or("127.0.0.1").to_string(), b["connect"]["port"].as_u64().unwrap_or(0) as u16);
                        if let Err(e) = me.clone().join_child(host, port, Opening { command: "attach", args: b }).await {
                            if e.code != "debuggeeGone" {
                                me.base.say(&e.message);
                            }
                        }
                    });
                }
                // 线程没了，停在它上面的那一次也就过去了，例如重新启动应用。
                "thread" if b["reason"] == "exited" => {
                    let Some(tid) = b["threadId"].as_u64() else { continue };
                    {
                        let mut st = c.st.lock();
                        if st.stopped == Some(tid) {
                            st.stopped = None;
                            st.frames.clear();
                        }
                    }
                    self.base.drop_threads(|t| t == c.thread(tid));
                    self.base.changed();
                }
                "exited" if self.how.hosts() => *self.exit.lock() = b["exitCode"].as_i64().map(|c| c as i32),
                "terminated" | "exited" => {
                    if self.how.hosts() {
                        // 程序已经退出，请调试器也退出。
                        let _ = tokio::time::timeout(Duration::from_secs(3), c.dap.call("disconnect", json!({}))).await;
                    }
                    c.dap.closed.cancel();
                }
                _ => {}
            }
        }
        c.dap.closed.cancel();
        self.conns.lock().retain(|x| x.id != c.id);
        self.base.drop_threads(|t| t >> TID == c.id);
        self.base.changed();
    }

    /// 日志断点的一行；返回 false 表示不是。
    fn logged(&self, text: &str) -> bool {
        // Delve 会在前面加上协程的编号。
        let Some((id, value)) = text.split_once(MARK).and_then(|r| r.1.split_once('\u{1}')) else { return false };
        let Ok(p) = self.base.project() else { return true };
        if let Some(b) = points::get(&p).breakpoints.iter().find(|b| b.id == id) {
            self.base.log(b, Ok(value.split('\u{1}').next().unwrap_or_default().to_string()));
        }
        true
    }

    // ── 停下 ──

    async fn stopped(&self, c: &Arc<Conn>, b: &Json) -> Result<()> {
        let pausing = self.pausing.swap(false, Relaxed) && self.how.hosts() && b["hitBreakpointIds"].as_array().is_none_or(Vec::is_empty);
        let tid = match b["threadId"].as_u64() {
            Some(t) if t > 0 && !pausing => t,
            // 暂停时给出的可能是调试器插进来的线程，也可能说不出是哪个。
            t => self.own_thread(c).await?.or(t).unwrap_or(1),
        };
        if self.released.load(Relaxed) {
            return c.dap.call("continue", json!({"threadId": tid})).await.map(drop);
        }
        let stride = c.st.lock().stride.take().filter(|s| b["reason"] == "step" && s.left > 0);
        if let Some(s) = stride {
            if c.spot(tid).await? == s.from {
                let command = s.command.clone();
                c.st.lock().stride = Some(Stride { left: s.left - 1, ..s });
                return c.dap.call(&command, json!({"threadId": tid})).await.map(drop);
            }
        }
        let ids: Vec<i64> = b["hitBreakpointIds"].as_array().into_iter().flatten().filter_map(|i| i.as_i64()).collect();
        let mine = {
            let mut st = c.st.lock();
            st.stopped = Some(tid);
            st.frames.clear();
            // “运行到光标处”的那一行恰好有断点时，两者是同一个编号。
            st.points.iter().find(|p| ids.contains(&p.1.0) && Some(p.1.0) != st.temp).map(|p| p.0.clone())
        };
        let point = match mine {
            Some(id) => points::get(&*self.base.project()?).breakpoints.into_iter().find(|b| b.id == id),
            None => None,
        };
        let tid = match &point {
            Some(p) => self.how.hit_by(c, tid, p).await?,
            None => tid,
        };
        c.st.lock().stopped = Some(tid);
        let reason = if pausing { Some(Reason::Pause) } else { self.how.reason(self, c, tid, b, point).await? };
        let Some(reason) = reason else {
            c.st.lock().stopped = None;
            return c.dap.call("continue", json!({"threadId": tid})).await.map(drop);
        };
        // 途中经过不该停的地方，不能把光标处的那一个撤掉。
        let temp = c.st.lock().temp.take();
        if temp.is_some() {
            self.sync_conn(c).await?;
        }
        self.base.halt(c.thread(tid), true, reason);
        Ok(())
    }

    /// 第一个正在执行项目里的代码的线程；都不是时取第一个。
    async fn own_thread(&self, c: &Conn) -> Result<Option<u64>> {
        let r = c.dap.call("threads", json!({})).await?;
        let mut all: Vec<(u64, String)> = r["threads"].as_array().into_iter().flatten().filter_map(|t| Some((t["id"].as_u64()?, t["name"].as_str().unwrap_or_default().to_string()))).collect();
        // CodeLLDB 的名字以序号开头，主线程是 1；Go 的主协程编号是 1。
        all.sort_by_key(|(id, name)| (name.split(':').next().and_then(|n| n.parse::<u64>().ok()).unwrap_or(*id), *id));
        let owner = Owner::new(&*self.base.project()?);
        for (id, _) in all.iter().take(32) {
            let Ok(r) = c.dap.call("stackTrace", json!({"threadId": id, "startFrame": 0, "levels": 50})).await else { continue };
            let own = |f: &Json| f["source"]["path"].as_str().map(Path::new).is_some_and(|p| !self.how.library(p) && p.is_file() && owner.file_id(p).is_some());
            if r["stackFrames"].as_array().into_iter().flatten().any(own) {
                return Ok(Some(*id));
            }
        }
        Ok(all.first().map(|t| t.0))
    }

    // ── 断点 ──

    async fn sync_conn(&self, c: &Conn) -> Result<()> {
        let _g = c.syncing.lock().await;
        self.set_points(c, None).await?;
        let all = self.base.points()?;
        // 带点的完整类名也可能是 Python 的（`requests.exceptions.Timeout`），Java 的只会一直对不上。
        let on = |f: &dyn Fn(&ExceptionPoint) -> bool| !all.muted && !self.released.load(Relaxed) && all.exceptions.iter().any(|e| e.enabled && f(e));
        self.how.exceptions(c, on(&|e| e.caught), on(&|e| e.uncaught)).await
    }

    /// 每个文件的断点一次设全。`extra`：额外的一处，返回它的编号。
    async fn set_points(&self, c: &Conn, extra: Option<(&Path, u32)>) -> Result<Option<i64>> {
        let mut files: BTreeMap<PathBuf, Vec<Breakpoint>> = BTreeMap::new();
        for b in if self.released.load(Relaxed) { vec![] } else { self.base.breakpoints()? } {
            if let Ok(p) = util::join_repo_path(&b.file.root, &b.file.path) {
                files.entry(p).or_default().push(b);
            }
        }
        // 断点全删掉的文件也要说一声。
        let known: Vec<PathBuf> = std::mem::take(&mut *c.files.lock());
        for f in known {
            files.entry(f).or_default();
        }
        if let Some((p, _)) = extra {
            files.entry(p.into()).or_default();
        }
        let mut found = HashMap::new();
        let mut temp = None;
        c.st.lock().late.clear();
        for (path, list) in &files {
            let mut want: Vec<Json> = list.iter().map(|b| self.how.request(b)).collect();
            let here = extra.filter(|e| e.0 == path);
            // 恰好有一个断点的行不能再设一次。
            let same = here.and_then(|e| list.iter().position(|b| b.line == e.1));
            match (here, same) {
                (Some(e), Some(i)) => want[i] = json!({"line": e.1 + 1}),
                (Some(e), None) => want.push(json!({"line": e.1 + 1})),
                _ => {}
            }
            let r = c.dap.call("setBreakpoints", json!({"source": {"path": path}, "breakpoints": want})).await?;
            let got = r["breakpoints"].as_array().cloned().unwrap_or_default();
            for (b, g) in list.iter().zip(&got) {
                let line = (g["verified"] == true).then(|| g["line"].as_i64()).flatten().map(|l| l as i32 - 1);
                if let Some(id) = g["id"].as_i64() {
                    found.insert(b.id.clone(), (id, line));
                }
            }
            if here.is_some() {
                temp = same.map_or(got.last(), |i| got.get(i)).and_then(|g| Some((g["id"].as_i64()?, g["verified"] == true)));
            }
        }
        *c.files.lock() = files.into_iter().filter(|f| !f.1.is_empty()).map(|f| f.0).collect();
        {
            let mut st = c.st.lock();
            for p in found.values_mut() {
                p.1 = p.1.or_else(|| st.late.get(&p.0).copied().flatten());
            }
            st.points = found;
        }
        let Some((id, sure)) = temp else { return Ok(None) };
        // 有的先答应下来，落实了再用事件通知；这一行没有代码就一直等不到。
        for _ in 0..if sure || self.how.by_line() { 0 } else { 50 } {
            if c.st.lock().late.get(&id).is_some_and(Option::is_some) {
                return Ok(Some(id));
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        Ok(sure.then_some(id))
    }

    // ── 查看 ──

    fn conn(&self, thread: u64) -> Result<(Arc<Conn>, u64)> {
        let c = self.conns.lock().iter().find(|c| c.id == thread >> TID).cloned();
        c.map(|c| (c, thread & ((1 << TID) - 1))).ok_or_else(|| RpcError::new("resumed", "The program is running"))
    }
    async fn at(&self, at: At) -> Result<(Arc<Conn>, i64)> {
        self.base.current(Some(at.stop))?;
        let (c, tid) = self.conn(at.thread)?;
        let f = c.frame(tid, at.frame).await?;
        Ok((c, f))
    }
    /// `reference`：调试器给的编号；数组后面跟着 `/总数/从第几项起`。
    async fn list(&self, c: &Conn, reference: &str, kind: &'static str) -> Result<Vec<Var>> {
        let mut parts = reference.split('/').map(|n| n.parse::<u64>().map_err(|_| RpcError::invalid("Bad reference")));
        let (id, total, start) = (parts.next().transpose()?.unwrap_or(0), parts.next().transpose()?, parts.next().transpose()?.unwrap_or(0));
        let mut args = json!({"variablesReference": id});
        if total.is_some() {
            args["filter"] = json!("indexed");
            args["start"] = json!(start);
            args["count"] = json!(PAGE);
        }
        let r = c.dap.call("variables", args).await?;
        let mut out: Vec<Var> = r["variables"].as_array().into_iter().flatten().filter_map(|v| self.how.var(v, kind)).collect();
        let mut count = out.len() as u64;
        let mut total = total.unwrap_or(0);
        if self.how.unpaged() && out.len() > PAGE {
            total = count;
            out = out.into_iter().skip(start as usize).take(PAGE).collect();
            count = out.len() as u64;
        }
        for v in &mut out {
            // 有些调试器只能按“哪一组里的哪一项”来改。
            v.set = v.set.take().map(|s| s.replace('\u{2}', &id.to_string()));
        }
        let next = start + count;
        if next < total && count > 0 {
            out.push(Var { name: format!("{} more", total - next), kind: "more", reference: Some(format!("{id}/{total}/{next}")), ..Default::default() });
        }
        Ok(out)
    }

    async fn read_variables(&self, at: At) -> Result<Vec<Var>> {
        let (c, f) = self.at(at).await?;
        let scopes = c.dap.call("scopes", json!({"frameId": f})).await?;
        let mut out = vec![];
        for s in scopes["scopes"].as_array().into_iter().flatten() {
            let Some(reference) = s["variablesReference"].as_u64().map(|r| r.to_string()) else { continue };
            match self.how.scope(s["name"].as_str().unwrap_or_default()) {
                Scope::List => out = self.list(&c, &reference, "local").await?,
                Scope::Group(name) => out.push(Var { name, kind: "scope", reference: Some(reference), ..Default::default() }),
                Scope::Skip => {}
            }
        }
        self.base.current(Some(at.stop))?;
        Ok(out)
    }

    async fn read_frames(&self, stop: u64, thread: u64, start: usize, count: usize) -> Result<Json> {
        self.base.current(Some(stop))?;
        let (c, tid) = self.conn(thread)?;
        let r = c.dap.call("stackTrace", json!({"threadId": tid, "startFrame": 0, "levels": start + count})).await?;
        let list = r["stackFrames"].as_array().cloned().unwrap_or_default();
        c.st.lock().frames.insert(tid, list.iter().filter_map(|f| f["id"].as_i64()).collect());
        let owner = Owner::new(&*self.base.project()?);
        let mut texts: HashMap<PathBuf, Vec<String>> = HashMap::new();
        let mut v = vec![];
        for (i, f) in list.iter().enumerate().skip(start) {
            let path = f["source"]["path"].as_str().filter(|p| !p.is_empty()).map(PathBuf::from);
            let source = path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
            let file = path.as_ref().filter(|p| !self.how.library(p) && p.is_file()).and_then(|p| owner.file_id(p));
            // 没有源码的帧给的是汇编里的行号，没有意义。
            let line = f["line"].as_i64().filter(|l| path.is_some() && *l > 0).map(|l| l as i32 - 1);
            let from = match (&file, &path, line) {
                (Some(_), Some(p), Some(l)) => {
                    let lines = texts.entry(p.clone()).or_insert_with(|| std::fs::read(p).map(|b| util::decode_text(&b).text.lines().map(String::from).collect()).unwrap_or_default());
                    self.how.enclosing(lines, l as usize).map(|n| n as i32)
                }
                _ => None,
            };
            let (class, method) = self.how.place(f["name"].as_str().unwrap_or_default(), source.as_deref());
            v.push(FrameInfo { index: i, class, method, line, source, from, file });
        }
        Ok(json!({"frames": v, "total": r["totalFrames"].as_u64().unwrap_or(list.len() as u64)}))
    }

    // ── 控制 ──

    async fn go(&self, command: &str) -> Result<()> {
        let s = self.base.current(None)?;
        let (c, tid) = self.conn(s.thread)?;
        self.go_on(&c, tid, command).await
    }
    async fn go_on(&self, c: &Conn, tid: u64, command: &str) -> Result<()> {
        let stride = match command {
            "next" | "stepIn" if !self.how.by_line() => Some(Stride { command: command.into(), from: c.spot(tid).await?, left: 20 }),
            _ => None,
        };
        self.base.take_stop();
        {
            let mut st = c.st.lock();
            st.stride = stride;
            st.stopped = None;
            st.frames.clear();
        }
        let r = c.dap.call(command, json!({"threadId": tid})).await;
        if r.is_ok() {
            self.base.next_stop();
        }
        self.base.changed();
        r.map(drop)
    }
}

impl Debugger for Session {
    fn base(&self) -> &Base {
        &self.base
    }
    fn capabilities(&self) -> Option<Json> {
        self.base.live().then(|| json!({"popFrames": false, "hotSwap": false, "version": ""}))
    }
    fn bound_line(&self, id: &str) -> Option<i32> {
        self.conns.lock().iter().find_map(|c| c.bound(id))
    }
    fn sync(&self) -> Fut<'_, ()> {
        Box::pin(async {
            let all = self.conns.lock().clone();
            for c in all {
                self.sync_conn(&c).await?;
            }
            Ok(())
        })
    }
    fn resume(&self) -> Fut<'_, ()> {
        Box::pin(async {
            if self.base.current(None).is_err() {
                return Ok(());
            }
            self.go("continue").await
        })
    }
    fn pause(&self) -> Fut<'_, ()> {
        Box::pin(async {
            let all = self.conns.lock().clone();
            for c in all.iter() {
                // 恰好在处理一次不给用户看的停下，等它放行；这一下不能丢。
                for _ in 0..100 {
                    if c.st.lock().stopped.is_none() || self.base.current(None).is_ok() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                if c.st.lock().stopped.is_some() {
                    continue;
                }
                self.pausing.store(true, Relaxed);
                let first = if self.how.own_pace() { c.dap.call("threads", json!({})).await?["threads"][0]["id"].as_u64() } else { None };
                c.dap.call("pause", json!({"threadId": first.unwrap_or(1)})).await?;
            }
            Ok(())
        })
    }
    fn step(&self, kind: Step) -> Fut<'_, ()> {
        Box::pin(self.go(match kind {
            Step::Into => "stepIn",
            Step::Over => "next",
            Step::Out => "stepOut",
        }))
    }
    fn run_to<'a>(&'a self, f: &'a FileId, line: u32) -> Fut<'a, ()> {
        Box::pin(async move {
            let s = self.base.current(None)?;
            let (c, tid) = self.conn(s.thread)?;
            let path = util::join_repo_path(&f.root, &f.path)?;
            let id = {
                let _g = c.syncing.lock().await;
                self.set_points(&c, Some((&path, line))).await?
            };
            let Some(id) = id else {
                self.sync_conn(&c).await?;
                return Err(RpcError::new("noCode", "There is no executable code on this line, or its class is not loaded yet"));
            };
            c.st.lock().temp = Some(id);
            self.go_on(&c, tid, "continue").await
        })
    }
    fn detach(&self) -> Fut<'_, ()> {
        Box::pin(async {
            let all = self.conns.lock().clone();
            if self.how.hosts() {
                self.released.store(true, Relaxed);
            }
            for c in all {
                let _ = tokio::time::timeout(Duration::from_secs(2), async {
                    if self.how.hosts() {
                        self.sync_conn(&c).await?;
                        let stopped = c.st.lock().stopped.take();
                        if let Some(t) = stopped {
                            c.dap.call("continue", json!({"threadId": t})).await?;
                        }
                    }
                    if c.leaves.load(Relaxed) {
                        c.dap.call("disconnect", json!({"restart": false, "terminateDebuggee": false})).await?;
                        c.dap.closed.cancel();
                    }
                    Ok::<_, RpcError>(())
                })
                .await;
            }
            self.finish(None);
            Ok(())
        })
    }
    fn exit_code(&self) -> Option<i32> {
        *self.exit.lock()
    }
    fn gone(&self) {
        let me = self.me.lock().upgrade();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            if let Some(s) = me {
                s.finish(None);
                for c in std::mem::take(&mut *s.conns.lock()) {
                    c.dap.closed.cancel();
                }
            }
        });
    }
    fn threads(&self) -> Fut<'_, Json> {
        Box::pin(async {
            let current = self.base.current(None).ok().map(|s| s.thread);
            let all = self.conns.lock().clone();
            let mut v = vec![];
            for c in &all {
                let Ok(r) = c.dap.call("threads", json!({})).await else { continue };
                let stopped = c.st.lock().stopped;
                for t in r["threads"].as_array().into_iter().flatten() {
                    let tid = t["id"].as_u64().unwrap_or(0);
                    let (id, suspended) = (c.thread(tid), if self.how.own_pace() { stopped == Some(tid) } else { stopped.is_some() });
                    let name = t["name"].as_str().unwrap_or_default();
                    let name = if all.len() > 1 { format!("{name} · {}", c.name.lock()) } else { name.to_string() };
                    v.push(json!({"id": id.to_string(), "name": name, "state": "running", "suspended": suspended, "current": Some(id) == current}));
                }
            }
            Ok(Json::Array(v))
        })
    }
    fn frames(&self, stop: u64, thread: u64, start: usize, count: usize) -> Fut<'_, Json> {
        Box::pin(self.read_frames(stop, thread, start, count))
    }
    fn variables(&self, at: At) -> Fut<'_, Vec<Var>> {
        Box::pin(self.read_variables(at))
    }
    fn children<'a>(&'a self, at: At, reference: &'a str) -> Fut<'a, Vec<Var>> {
        Box::pin(async move {
            let (c, _) = self.at(at).await?;
            let v = self.list(&c, reference, "field").await?;
            self.base.current(Some(at.stop))?;
            Ok(v)
        })
    }
    fn evaluate<'a>(&'a self, at: At, expression: &'a str, pure: bool) -> Fut<'a, Var> {
        Box::pin(async move {
            let e = expression.trim();
            if pure && !harmless(e) {
                return Err(RpcError::new("notPure", "The expression calls methods"));
            }
            let (c, f) = self.at(at).await?;
            let r = self.how.evaluate(&c, f, e).await?;
            self.base.current(Some(at.stop))?;
            let mut v = r;
            (v["name"], v["value"], v["evaluateName"]) = (json!(e), v["result"].take(), json!(e));
            Ok(self.how.var(&v, "local").map(|v| Var { name: e.into(), kind: "local", set: None, ..v }).unwrap_or_default())
        })
    }
    fn set_value<'a>(&'a self, at: At, target: &'a str, expression: &'a str) -> Fut<'a, Var> {
        Box::pin(async move {
            let (c, f) = self.at(at).await?;
            let r = self.how.assign(&c, f, target, expression.trim()).await?;
            Ok(Var { value: r["value"].as_str().unwrap_or_default().into(), type_: r["type"].as_str().unwrap_or_default().into(), kind: "local", ..Default::default() })
        })
    }
    fn text<'a>(&'a self, at: At, reference: &'a str) -> Fut<'a, String> {
        Box::pin(async move {
            let (c, f) = self.at(at).await?;
            Ok(c.evaluate(f, reference, "clipboard").await?["result"].as_str().unwrap_or_default().to_string())
        })
    }
    fn table<'a>(&'a self, at: At, of: Rows<'a>, from: usize, count: usize) -> Fut<'a, (String, String)> {
        Box::pin(async move {
            let (c, f) = self.at(at).await?;
            self.how.table(&c, f, at.stop, of, from, count).await
        })
    }
    fn drop_table<'a>(&'a self, at: At, kept: &'a str) -> Fut<'a, ()> {
        Box::pin(async move {
            let (c, f) = self.at(at).await?;
            self.how.drop_table(&c, f, kept).await
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_assignments_from_comparisons() {
        assert_eq!(assignment("x = 1"), Some(("x", "1")));
        assert_eq!(assignment("a.b += 2"), Some(("a.b +", "2")));
        assert_eq!(assignment("d[0]=3"), Some(("d[0]", "3")));
        for e in ["x == 1", "x != 1", "a <= b", "f(a=1)", "'a=b'", "x"] {
            assert_eq!(assignment(e), None, "{e}");
        }
        assert_eq!(plain_assignment("a.b +", "2"), ("a.b", "a.b + (2)".into()));
        assert_eq!(target("7\u{1}[0]").unwrap(), (7, "[0]".into()));
        assert!(harmless("a.b[0]") && harmless("d['k']") && !harmless("f()") && !harmless("a + b"));
    }
}
