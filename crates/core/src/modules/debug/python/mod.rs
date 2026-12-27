//! Python：经由 debugpy（微软官方的调试器）用 DAP 协议调试。
//!
//! 每个 Python 进程一条连接；子进程（自动重载、multiprocessing）启动时由 debugpy 通知，随即另开一条。
//! 线程编号由“第几条连接”与进程内的线程号拼成。
mod dap;
pub mod setup;

use super::points::{self, Breakpoint, ExceptionPoint};
use super::session::{self, At, Base, Debugger, FrameInfo, Fut, Lang, Origin, Reason, Step, Var};
use crate::engine::Engine;
use crate::error::{Result, RpcError};
use crate::modules::files::index::Owner;
use crate::types::FileId;
use crate::util;
use dap::{Dap, Events};
use parking_lot::Mutex;
use serde_json::{json, Value as Json};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::net::TcpStream;

/// 程序启动到调试端口可连，最多等多久。
const CONNECT: Duration = Duration::from_secs(120);
const TEXT: usize = 500;
/// 求值最多等这么久；超过通常是在等别的线程持有的锁。
const EVALUATE: Duration = Duration::from_secs(10);

#[derive(Default)]
struct State {
    /// 断点编号 → (调试器给的编号, 实际行)。
    points: HashMap<String, (i64, Option<i32>)>,
    /// 停着的线程；None 表示在运行。
    stopped: Option<u32>,
    /// 停下期间各线程的栈帧编号，按需取得。
    frames: HashMap<u32, Vec<i64>>,
    /// 运行到光标处用的临时断点。
    temp: Option<i64>,
}

struct Conn {
    id: u64,
    name: Mutex<String>,
    dap: Arc<Dap>,
    st: Mutex<State>,
    /// 设过断点的文件。
    files: Mutex<Vec<PathBuf>>,
    syncing: tokio::sync::Mutex<()>,
}

pub struct Session {
    base: Base,
    me: Mutex<Weak<Session>>,
    conns: Mutex<Vec<Arc<Conn>>>,
    next: AtomicU64,
}

pub fn start(eng: &Arc<Engine>, project: &str, origin: Option<Origin>, title: String, host: String, port: u16) -> Arc<Session> {
    let launched = origin.is_some();
    let s = Arc::new(Session { base: Base::new(eng, project, origin, title, format!("{host}:{port}"), Lang::Python), me: Default::default(), conns: Default::default(), next: AtomicU64::new(1) });
    *s.me.lock() = Arc::downgrade(&s);
    session::register(eng, s.clone());
    let me = s.clone();
    tokio::spawn(async move {
        let limit = if launched { CONNECT } else { Duration::from_secs(5) };
        let r = async {
            let c = me.join(&host, port, json!({"justMyCode": true, "subProcess": true, "connect": {"host": host, "port": port}}), limit).await?;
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

/// 把用户写的表达式包起来：出错时不抛出，而是按 `failed` 处理。只用表达式语法，任何版本都能用。
fn guarded(expression: &str, result: &str, failed: &str) -> String {
    let hex: String = expression.trim().bytes().map(|b| format!("{b:02x}")).collect();
    format!("(lambda d: (exec(\"try:\\n r = {result}(eval(bytes.fromhex('{hex}').decode(), g, l))\\nexcept Exception as e:\\n r = {failed}\", d), d['r'])[1])(dict(g=globals(), l=locals()))")
}
/// 日志断点的输出带着这个开头，后面是断点编号。
const MARK: &str = "\u{1}slimstudio\u{1}";

fn request(b: &Breakpoint) -> Json {
    let text = |s: &Option<String>| s.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    let mut v = json!({"line": b.line + 1});
    if let Some(c) = text(&b.condition) {
        // 条件出错时停下来说明，不悄悄跳过。
        v["condition"] = json!(guarded(&c, "bool", "True"));
    }
    if let Some(h) = b.hits {
        v["hitCondition"] = json!(format!(">= {h}"));
    }
    if let Some(l) = text(&b.log) {
        v["logMessage"] = json!(format!("{MARK}{}\u{1}{{{}}}\u{1}", b.id, guarded(&l, "str", "'(' + str(e) + ')'")));
    }
    v
}

/// 报错只留最后一行，前面是调试器自己的调用栈。
fn last_line(e: RpcError, code: &str) -> RpcError {
    if e.code != "dap" {
        return e;
    }
    let line = e.message.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default().to_string();
    let code = if ["NameError", "SyntaxError"].iter().any(|k| line.starts_with(k)) { "eval" } else { code };
    RpcError::new(code, line)
}

fn library(p: &Path) -> bool {
    p.components().any(|c| matches!(c.as_os_str().to_str(), Some("site-packages" | "dist-packages")))
}

/// 调试器给的变量 → 界面上的一项；用不着的分组返回 None。
fn var(v: &Json, kind: &'static str) -> Option<Var> {
    let get = |k: &str| v[k].as_str().unwrap_or_default();
    let (name, type_, value, path) = (get("name"), get("type"), get("value"), v["evaluateName"].as_str().map(String::from));
    let reference = v["variablesReference"].as_u64().filter(|r| *r > 0).map(|r| r.to_string());
    if type_.is_empty() && value.is_empty() && name.ends_with(" variables") {
        // 双下划线的属性与方法列出来没有用。
        return (name == "class variables").then(|| Var { name: "class".into(), kind: "scope", reference, ..Default::default() });
    }
    if name == "len()" {
        return None;
    }
    if type_ == "MoreItemsRange" {
        let n = value.trim_matches(['[', ']']).split_once(':').and_then(|(a, b)| Some(b.parse::<usize>().ok()? - a.parse::<usize>().ok()?));
        return Some(Var { name: format!("{} more", n.unwrap_or_default()), kind: "more", reference, ..Default::default() });
    }
    // 列表的序号补了零。
    let index = !name.is_empty() && name.bytes().all(|b| b.is_ascii_digit());
    let short = if index { name.trim_start_matches('0') } else { name };
    let cut = value.char_indices().nth(TEXT).map(|x| x.0);
    let read_only = v["presentationHint"]["attributes"].as_array().is_some_and(|a| a.iter().any(|a| a == "readOnly"));
    Some(Var {
        name: if short.is_empty() { "0".into() } else { short.into() },
        type_: type_.into(),
        value: value[..cut.unwrap_or(value.len())].to_string() + if cut.is_some() { "…" } else { "" },
        kind: if index { "element" } else { kind },
        reference,
        set: path.clone().filter(|_| !read_only),
        long: path.clone().filter(|_| cut.is_some()),
        path,
        ..Default::default()
    })
}

impl Conn {
    fn thread(&self, tid: u32) -> u64 {
        self.id << 32 | tid as u64
    }
    async fn frame(&self, tid: u32, index: usize) -> Result<i64> {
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
    async fn evaluate(&self, frame: i64, expression: &str, context: &str) -> Result<Json> {
        let call = self.dap.call("evaluate", json!({"expression": expression, "frameId": frame, "context": context}));
        tokio::time::timeout(EVALUATE, call).await.map_err(|_| RpcError::new("invokeTimeout", "The method did not return in time; it may be waiting for a lock held by another suspended thread"))?.map_err(|e| last_line(e, "threw"))
    }
}

impl Session {
    fn finish(&self, error: Option<RpcError>) {
        if !self.base.finish(error) {
            return;
        }
        for c in std::mem::take(&mut *self.conns.lock()) {
            c.dap.closed.cancel();
        }
        self.base.changed();
    }

    // ── 连接 ──

    /// 子进程的连接由父进程的连接引出，装箱以免类型互相包含。
    fn join_child(self: Arc<Self>, host: String, port: u16, attach: Json) -> Fut<'static, Arc<Dap>> {
        Box::pin(async move { self.join(&host, port, attach, Duration::from_secs(5)).await })
    }

    async fn join(self: &Arc<Self>, host: &str, port: u16, attach: Json, limit: Duration) -> Result<Arc<Dap>> {
        let end = tokio::time::Instant::now() + limit;
        let stream = loop {
            match TcpStream::connect((host, port)).await {
                Ok(s) => break s,
                Err(e) if tokio::time::Instant::now() > end => return Err(RpcError::new("noConnection", format!("Cannot connect to {host}:{port}: {e}"))),
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        };
        let (dap, mut events) = Dap::new(stream);
        let c = Arc::new(Conn { id: self.next.fetch_add(1, Relaxed), name: Default::default(), dap: dap.clone(), st: Default::default(), files: Default::default(), syncing: Default::default() });
        let ready = async {
            dap.call("initialize", json!({"clientID": "slimstudio", "adapterID": "debugpy", "linesStartAt1": true, "columnsStartAt1": true, "pathFormat": "path", "supportsVariableType": true})).await?;
            // 配置完成之后才会应答。
            let attached = dap.send("attach", attach)?;
            loop {
                match events.recv().await {
                    Some((n, _)) if n == "initialized" => break,
                    Some(_) => {}
                    None => return Err(RpcError::new("debuggeeGone", "The debugged program is no longer connected")),
                }
            }
            self.sync_conn(&c).await?;
            dap.call("configurationDone", json!({})).await?;
            Dap::finish(attached).await
        };
        // 别的服务也可能在听这个端口，等不到应答。
        tokio::time::timeout(Duration::from_secs(20), ready).await.map_err(|_| RpcError::new("notPython", "The port does not answer as a debugpy port"))??;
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
                            if e.code != "debuggeeGone" {
                                me.base.say(&e.message);
                            }
                        }
                    });
                }
                "process" => {
                    let main = b["name"].as_str().unwrap_or_default().replace('\\', "/");
                    *c.name.lock() = format!("{} [{}]", main.rsplit('/').next().unwrap_or("python"), b["systemProcessId"]);
                }
                "output" => self.logged(b["output"].as_str().unwrap_or_default()),
                "breakpoint" => {
                    let (id, line) = (b["breakpoint"]["id"].as_i64(), b["breakpoint"]["line"].as_i64());
                    let mut st = c.st.lock();
                    if let Some(p) = st.points.values_mut().find(|p| Some(p.0) == id) {
                        p.1 = line.filter(|_| b["breakpoint"]["verified"] == true).map(|l| l as i32 - 1);
                        drop(st);
                        self.base.changed();
                    }
                }
                // 新的子进程：按给出的配置再连一条。
                "debugpyAttach" => {
                    let me = self.clone();
                    tokio::spawn(async move {
                        let (host, port) = (b["connect"]["host"].as_str().unwrap_or("127.0.0.1").to_string(), b["connect"]["port"].as_u64().unwrap_or(0) as u16);
                        if let Err(e) = me.clone().join_child(host, port, b).await {
                            if e.code != "debuggeeGone" {
                                me.base.say(&e.message);
                            }
                        }
                    });
                }
                "terminated" | "exited" => c.dap.closed.cancel(),
                _ => {}
            }
        }
        c.dap.closed.cancel();
        self.conns.lock().retain(|x| x.id != c.id);
        self.base.drop_threads(|t| t >> 32 == c.id);
        self.base.changed();
    }

    fn logged(&self, text: &str) {
        let Some((id, value)) = text.strip_prefix(MARK).and_then(|r| r.split_once('\u{1}')) else { return };
        let Ok(p) = self.base.project() else { return };
        if let Some(b) = points::get(&p).breakpoints.iter().find(|b| b.id == id) {
            self.base.log(b, Ok(value.split('\u{1}').next().unwrap_or_default().to_string()));
        }
    }

    // ── 停下 ──

    async fn stopped(&self, c: &Arc<Conn>, b: &Json) -> Result<()> {
        let tid = b["threadId"].as_u64().unwrap_or(1) as u32;
        let ids: Vec<i64> = b["hitBreakpointIds"].as_array().into_iter().flatten().filter_map(|i| i.as_i64()).collect();
        let (mine, temp) = {
            let mut st = c.st.lock();
            st.stopped = Some(tid);
            st.frames.clear();
            let temp = st.temp.take();
            (st.points.iter().find(|p| ids.contains(&p.1.0)).map(|p| p.0.clone()), temp)
        };
        if temp.is_some() {
            self.sync_conn(c).await?;
        }
        let reason = match b["reason"].as_str().unwrap_or_default() {
            "exception" => {
                let x = c.dap.call("exceptionInfo", json!({"threadId": tid})).await?;
                let class = x["exceptionId"].as_str().unwrap_or("Exception").to_string();
                let caught = x["breakMode"] == "always";
                let short = class.rsplit('.').next().unwrap_or(&class);
                let wants = |e: &ExceptionPoint| e.enabled && if caught { e.caught } else { e.uncaught } && (e.class.is_empty() || e.class == class || e.class == short);
                if !points::get(&*self.base.project()?).exceptions.iter().any(wants) {
                    c.st.lock().stopped = None;
                    return c.dap.call("continue", json!({"threadId": tid})).await.map(drop);
                }
                Reason::Exception { message: x["description"].as_str().unwrap_or_default().into(), caught, class }
            }
            "step" => Reason::Step,
            "pause" => Reason::Pause,
            _ => match mine {
                Some(id) => {
                    let point = points::get(&*self.base.project()?).breakpoints.into_iter().find(|b| b.id == id);
                    let mut error = None;
                    if let Some(e) = point.as_ref().and_then(|b| b.condition.as_deref()).filter(|e| !e.trim().is_empty()) {
                        // 条件已由程序判断过；停下来可能是因为它出错了，要说明。
                        error = c.evaluate(c.frame(tid, 0).await?, e, "watch").await.err().map(|e| e.message);
                    }
                    Reason::Breakpoint { id, error }
                }
                None => Reason::Goto,
            },
        };
        self.base.halt(c.thread(tid), true, reason);
        Ok(())
    }

    // ── 断点 ──

    async fn sync_conn(&self, c: &Conn) -> Result<()> {
        let _g = c.syncing.lock().await;
        self.set_points(c, None).await?;
        let all = points::get(&*self.base.project()?);
        // 带点的完整类名也可能是 Python 的（`requests.exceptions.Timeout`），Java 的只会一直对不上。
        let on = |f: &dyn Fn(&ExceptionPoint) -> bool| !all.muted && all.exceptions.iter().any(|e| e.enabled && f(e));
        let mut filters = vec![];
        filters.extend(on(&|e| e.caught).then_some("raised"));
        filters.extend(on(&|e| e.uncaught).then_some("uncaught"));
        c.dap.call("setExceptionBreakpoints", json!({"filters": filters})).await?;
        Ok(())
    }

    /// 每个文件的断点一次设全。`extra`：额外的一处，返回它的编号。
    async fn set_points(&self, c: &Conn, extra: Option<(&Path, u32)>) -> Result<Option<i64>> {
        let mut files: BTreeMap<PathBuf, Vec<Breakpoint>> = BTreeMap::new();
        for b in self.base.breakpoints()? {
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
        for (path, list) in &files {
            let mut want: Vec<Json> = list.iter().map(request).collect();
            let here = extra.filter(|e| e.0 == path);
            want.extend(here.map(|e| json!({"line": e.1 + 1})));
            let r = c.dap.call("setBreakpoints", json!({"source": {"path": path}, "breakpoints": want})).await?;
            let got = r["breakpoints"].as_array().cloned().unwrap_or_default();
            for (b, g) in list.iter().zip(&got) {
                let line = (g["verified"] == true).then(|| g["line"].as_i64()).flatten().map(|l| l as i32 - 1);
                if let Some(id) = g["id"].as_i64() {
                    found.insert(b.id.clone(), (id, line));
                }
            }
            if here.is_some() {
                temp = got.last().filter(|g| g["verified"] == true).and_then(|g| g["id"].as_i64());
            }
        }
        *c.files.lock() = files.into_iter().filter(|f| !f.1.is_empty()).map(|f| f.0).collect();
        c.st.lock().points = found;
        Ok(temp)
    }

    // ── 查看 ──

    fn conn(&self, thread: u64) -> Result<(Arc<Conn>, u32)> {
        let c = self.conns.lock().iter().find(|c| c.id == thread >> 32).cloned();
        c.map(|c| (c, thread as u32)).ok_or_else(|| RpcError::new("resumed", "The program is running"))
    }
    async fn at(&self, at: At) -> Result<(Arc<Conn>, i64)> {
        self.base.current(Some(at.stop))?;
        let (c, tid) = self.conn(at.thread)?;
        let f = c.frame(tid, at.frame).await?;
        Ok((c, f))
    }
    async fn list(&self, c: &Conn, reference: &Json, kind: &'static str) -> Result<Vec<Var>> {
        let r = c.dap.call("variables", json!({"variablesReference": reference})).await?;
        Ok(r["variables"].as_array().into_iter().flatten().filter_map(|v| var(v, kind)).collect())
    }

    async fn read_variables(&self, at: At) -> Result<Vec<Var>> {
        let (c, f) = self.at(at).await?;
        let scopes = c.dap.call("scopes", json!({"frameId": f})).await?;
        let mut out = vec![];
        for s in scopes["scopes"].as_array().into_iter().flatten() {
            if s["name"] == "Locals" {
                out = self.list(&c, &s["variablesReference"], "local").await?;
            } else if s["name"] == "Globals" {
                out.push(Var { name: "module".into(), kind: "scope", reference: s["variablesReference"].as_u64().map(|r| r.to_string()), ..Default::default() });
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
            let path = f["source"]["path"].as_str().map(PathBuf::from);
            let source = path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
            let file = path.as_ref().filter(|p| !library(p) && p.is_file()).and_then(|p| owner.file_id(p));
            let line = f["line"].as_i64().map(|l| l as i32 - 1);
            let from = match (&file, &path, line) {
                (Some(_), Some(p), Some(l)) => {
                    let lines = texts.entry(p.clone()).or_insert_with(|| std::fs::read(p).map(|b| util::decode_text(&b).text.lines().map(String::from).collect()).unwrap_or_default());
                    enclosing(lines, l as usize).map(|n| n as i32)
                }
                _ => None,
            };
            let stem = source.as_deref().map(|s| s.trim_end_matches(".py").to_string()).unwrap_or_default();
            v.push(FrameInfo { index: i, class: stem, method: f["name"].as_str().unwrap_or_default().into(), line, source, from, file });
        }
        Ok(json!({"frames": v, "total": r["totalFrames"].as_u64().unwrap_or(list.len() as u64)}))
    }

    // ── 控制 ──

    async fn go(&self, command: &str) -> Result<()> {
        let s = self.base.current(None)?;
        let (c, tid) = self.conn(s.thread)?;
        self.go_on(&c, tid, command).await
    }
    async fn go_on(&self, c: &Conn, tid: u32, command: &str) -> Result<()> {
        self.base.take_stop();
        {
            let mut st = c.st.lock();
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

/// 所在的函数从哪一行开始：往上找缩进更浅的 `def`。
fn enclosing(lines: &[String], line: usize) -> Option<usize> {
    let indent = |l: &str| l.len() - l.trim_start().len();
    let mut depth = indent(lines.get(line)?);
    for i in (0..=line).rev() {
        let l = &lines[i];
        let t = l.trim_start();
        if t.is_empty() || t.starts_with('#') || (indent(l) >= depth && i != line) {
            continue;
        }
        if t.starts_with("def ") || t.starts_with("async def ") {
            return Some(i);
        }
        depth = indent(l);
    }
    // 模块顶层。
    Some(0)
}

/// 只由名字、属性与下标组成，取值不会改变程序。
fn harmless(e: &str) -> bool {
    !e.is_empty() && e.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '[' | ']' | '\'' | '"'))
}
/// 赋值不是表达式，要换一种方式执行。
fn assigns(e: &str) -> bool {
    let Some(i) = e.find('=') else { return false };
    let (a, b) = (&e[..i], &e[i + 1..]);
    !b.starts_with('=') && !a.ends_with(['!', '<', '>', '=', ':']) && !a.contains(['(', '\'', '"'])
}

impl Debugger for Session {
    fn base(&self) -> &Base {
        &self.base
    }
    fn capabilities(&self) -> Option<Json> {
        self.base.live().then(|| json!({"popFrames": false, "hotSwap": false, "version": ""}))
    }
    fn bound_line(&self, id: &str) -> Option<i32> {
        self.conns.lock().iter().find_map(|c| c.st.lock().points.get(id).and_then(|p| p.1))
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
            for c in all.iter().filter(|c| c.st.lock().stopped.is_none()) {
                c.dap.call("pause", json!({"threadId": 1})).await?;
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
            for c in all {
                let _ = tokio::time::timeout(Duration::from_secs(2), c.dap.call("disconnect", json!({"restart": false, "terminateDebuggee": false}))).await;
            }
            self.finish(None);
            Ok(())
        })
    }
    fn gone(&self) {
        let me = self.me.lock().upgrade();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            if let Some(s) = me {
                s.finish(None);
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
                for t in r["threads"].as_array().into_iter().flatten() {
                    let id = c.thread(t["id"].as_u64().unwrap_or(0) as u32);
                    let name = t["name"].as_str().unwrap_or_default();
                    let name = if all.len() > 1 { format!("{name} · {}", c.name.lock()) } else { name.to_string() };
                    v.push(json!({"id": id.to_string(), "name": name, "state": "running", "suspended": c.st.lock().stopped.is_some(), "current": Some(id) == current}));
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
            let r: u64 = reference.parse().map_err(|_| RpcError::invalid("Bad reference"))?;
            let v = self.list(&c, &json!(r), "field").await?;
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
            let r = c.evaluate(f, e, if assigns(e) { "repl" } else { "watch" }).await?;
            self.base.current(Some(at.stop))?;
            let v = json!({"name": e, "value": r["result"], "type": r["type"], "variablesReference": r["variablesReference"], "evaluateName": e});
            Ok(var(&v, "local").map(|v| Var { name: e.into(), kind: "local", set: None, ..v }).unwrap_or_default())
        })
    }
    fn set_value<'a>(&'a self, at: At, target: &'a str, expression: &'a str) -> Fut<'a, Var> {
        Box::pin(async move {
            let (c, f) = self.at(at).await?;
            let r = c.dap.call("setExpression", json!({"expression": target, "value": expression, "frameId": f})).await.map_err(|e| last_line(e, "threw"))?;
            Ok(Var { value: r["value"].as_str().unwrap_or_default().into(), type_: r["type"].as_str().unwrap_or_default().into(), kind: "local", ..Default::default() })
        })
    }
    fn text<'a>(&'a self, at: At, reference: &'a str) -> Fut<'a, String> {
        Box::pin(async move {
            let (c, f) = self.at(at).await?;
            Ok(c.evaluate(f, reference, "clipboard").await?["result"].as_str().unwrap_or_default().to_string())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_enclosing_function() {
        let t: Vec<String> = "import a\n\nclass A:\n    def f(self):\n        if x:\n\n            y()\n# note\n        return 1\nz = 2\n".lines().map(String::from).collect();
        assert_eq!([6, 8, 3, 9].map(|l| enclosing(&t, l)), [Some(3), Some(3), Some(3), Some(0)]);
    }

    #[test]
    fn tells_assignments_from_comparisons() {
        for e in ["x = 1", "a.b += 2", "d[0]=3"] {
            assert!(assigns(e), "{e}");
        }
        for e in ["x == 1", "x != 1", "a <= b", "f(a=1)", "'a=b'", "x"] {
            assert!(!assigns(e), "{e}");
        }
        assert!(harmless("a.b[0]") && harmless("d['k']") && !harmless("f()") && !harmless("a + b"));
    }
}
