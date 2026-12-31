//! 各种语言的调试共用的部分：一次调试的状态、停下与恢复的次序、输出，以及界面要用到的操作。
//! 具体怎么和程序对话由 [`Debugger`] 的实现决定。
use super::points::{self, Breakpoint};
use crate::engine::{Engine, Project};
use crate::error::{Result, RpcError};
use crate::proc::{Output, Stream};
use crate::types::FileId;
use crate::util;
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{json, Value as Json};
use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Weak};
use tokio_util::sync::CancellationToken;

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
pub struct Stop {
    pub seq: u64,
    pub thread: u64,
    pub whole: bool,
    pub reason: Reason,
}

struct State {
    phase: Phase,
    /// 连上过。
    attached: bool,
    error: Option<RpcError>,
    seq: u64,
    stop: Option<Stop>,
    queue: VecDeque<Stop>,
    log: VecDeque<String>,
}

/// 用什么语言的规则调试。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Lang {
    Java,
    Node,
    Python,
    Go,
    Rust,
    /// 由扩展清单说明的，这是它的编号。
    #[serde(untagged)]
    Declared(&'static str),
}
/// 界面只会给出自带的几种：由清单说明的只能从运行配置开始调试。
impl<'de> serde::Deserialize<'de> for Lang {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        let own = [Self::Java, Self::Node, Self::Python, Self::Go, Self::Rust];
        own.into_iter().find(|l| json!(l) == s.as_str()).ok_or_else(|| serde::de::Error::custom(format!("unknown language “{s}”")))
    }
}
impl Lang {
    /// 断点所在的文件归哪种语言管。
    pub fn of(path: &str) -> Option<Self> {
        let ext = path.rsplit('/').next()?.rsplit_once('.')?.1.to_ascii_lowercase();
        Some(match ext.as_str() {
            "java" | "kt" | "groovy" | "scala" => Self::Java,
            "js" | "mjs" | "cjs" | "jsx" | "ts" | "mts" | "cts" | "tsx" | "vue" | "svelte" => Self::Node,
            "py" | "pyw" => Self::Python,
            "go" => Self::Go,
            "rs" => Self::Rust,
            _ => Self::Declared(&crate::modules::ext::debugger_for(path)?.id),
        })
    }
}

/// 一次调试里与语言无关的部分。
pub struct Base {
    pub id: String,
    pub project: String,
    /// 对应的运行会话；附加的没有。
    pub run: Option<String>,
    pub title: String,
    pub address: String,
    pub lang: Lang,
    eng: Weak<Engine>,
    out: Option<Arc<Output>>,
    st: Mutex<State>,
    pub end: CancellationToken,
}

/// 从哪个运行会话开始调试。
pub struct Origin {
    pub run: String,
    pub out: Arc<Output>,
}

impl Base {
    pub fn new(eng: &Arc<Engine>, project: &str, origin: Option<Origin>, title: String, address: String, lang: Lang) -> Self {
        let (run, out) = origin.map(|o| (o.run, o.out)).unzip();
        Self {
            id: util::random_id(), project: project.into(), run, title, address, lang, eng: Arc::downgrade(eng), out,
            st: Mutex::new(State { phase: Phase::Connecting, attached: false, error: None, seq: 0, stop: None, queue: Default::default(), log: Default::default() }),
            end: CancellationToken::new(),
        }
    }
    pub fn phase(&self) -> Phase {
        self.st.lock().phase
    }
    pub fn live(&self) -> bool {
        matches!(self.phase(), Phase::Running | Phase::Suspended)
    }
    pub fn changed(&self) {
        if let Some(e) = self.eng.upgrade() {
            emit(&e, &self.project);
        }
    }
    pub fn engine(&self) -> Result<Arc<Engine>> {
        self.eng.upgrade().ok_or_else(RpcError::canceled)
    }
    pub fn project(&self) -> Result<Arc<Project>> {
        self.engine()?.project(&self.project)
    }
    /// 处理程序的事件时出了错。项目已经不在窗口里（换去了别的项目，程序接着跑）时没有断点可查，不算错：
    /// 出错的一方要放程序继续，等项目回来断点又会生效。
    pub fn complain(&self, e: &RpcError) {
        if e.code != "debuggeeGone" && self.project().is_ok() {
            self.say(&e.message);
        }
    }
    /// 断点设置。项目这会儿不在窗口里就当作全部忽略：程序照常连接、照常跑，等项目回来再补上（见 `project_opened`）。
    pub fn points(&self) -> Result<points::Points> {
        self.engine()?;
        Ok(self.project().map_or_else(|_| points::Points { muted: true, ..Default::default() }, |p| points::get(&p)))
    }
    /// 归这种语言管的断点；全部忽略时为空。
    pub fn breakpoints(&self) -> Result<Vec<Breakpoint>> {
        let all = self.points()?;
        Ok(if all.muted { vec![] } else { all.breakpoints.into_iter().filter(|b| b.enabled && Lang::of(&b.file.path) == Some(self.lang)).collect() })
    }

    /// 已经连上，程序在运行。
    pub fn connected(&self) {
        let mut st = self.st.lock();
        st.attached = true;
        if st.phase == Phase::Connecting {
            st.phase = Phase::Running;
        }
    }
    /// 返回 false 表示早已结束。
    pub fn finish(&self, error: Option<RpcError>) -> bool {
        {
            let mut st = self.st.lock();
            if st.phase == Phase::Ended {
                return false;
            }
            st.phase = Phase::Ended;
            // 程序自己退出引起的断开不是错误。
            st.error = error.filter(|e| e.code != "debuggeeGone" && e.code != "canceled");
            st.stop = None;
            st.queue.clear();
        }
        self.end.cancel();
        true
    }

    pub fn halt(&self, thread: u64, whole: bool, reason: Reason) {
        let mut st = self.st.lock();
        if st.phase == Phase::Ended {
            return;
        }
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
    /// 正停着的这一次；`seq` 对不上说明程序在这期间恢复过。
    pub fn current(&self, seq: Option<u64>) -> Result<Stop> {
        let st = self.st.lock();
        st.stop.clone().filter(|s| seq.is_none_or(|q| q == s.seq)).ok_or_else(|| RpcError::new("resumed", "The program is running"))
    }
    /// 准备恢复运行。
    pub fn take_stop(&self) -> Option<Stop> {
        let mut st = self.st.lock();
        let s = st.stop.take()?;
        st.phase = Phase::Running;
        Some(s)
    }
    /// 恢复之后，轮到排在后面的那个线程。
    pub fn next_stop(&self) {
        let mut st = self.st.lock();
        if st.stop.is_some() || st.phase == Phase::Ended {
            return;
        }
        if let Some(next) = st.queue.pop_front() {
            st.stop = Some(next);
            st.phase = Phase::Suspended;
        }
    }
    /// 停着的线程换了位置（丢弃帧），旧的请求全部作废。
    pub fn moved(&self, reason: Reason) {
        let mut st = self.st.lock();
        st.seq += 1;
        let seq = st.seq;
        if let Some(x) = &mut st.stop {
            x.seq = seq;
            x.reason = reason;
        }
    }
    /// 某些线程不会再回来（进程退出）：正停着的、排着队的都不算了。
    pub fn drop_threads(&self, gone: impl Fn(u64) -> bool) {
        {
            let mut st = self.st.lock();
            st.queue.retain(|s| !gone(s.thread));
            if st.stop.as_ref().is_some_and(|s| gone(s.thread)) {
                st.stop = None;
                st.phase = Phase::Running;
            }
        }
        self.next_stop();
    }

    /// 写进程序的控制台；附加的程序没有控制台，留在会话里显示。
    pub fn say(&self, text: &str) {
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
    /// 程序最近的输出，最多这么多字节。
    pub fn recent(&self, most: u64) -> String {
        self.out.as_ref().map(|o| o.text_since(o.end().saturating_sub(most))).unwrap_or_default()
    }
    /// 日志断点的一行输出。
    pub fn log(&self, b: &Breakpoint, value: std::result::Result<String, String>) {
        self.say(&format!("{}:{}  {}", b.file.path.rsplit('/').next().unwrap_or(""), b.line + 1, value.unwrap_or_else(|e| format!("({e})"))));
    }
}

/// 停下时的某个线程、某一帧。
#[derive(Debug, Clone, Copy)]
pub struct At {
    pub stop: u64,
    pub thread: u64,
    pub frame: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Into,
    Over,
    Out,
}

/// 变量窗口里的一项。
#[derive(Debug, Clone, Serialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Var {
    pub name: String,
    #[serde(rename = "type")]
    pub type_: String,
    pub value: String,
    /// this、arg、local、field、static、element、entry、more、note
    pub kind: &'static str,
    /// 展开时传回来。只在这一次停下期间有效。
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// 可以改的写明改哪里。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub set: Option<String>,
    /// 程序自己的类有 `toString()`，要用户点了才调用。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lazy: Option<String>,
    /// value 只是开头一段的字符串。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub long: Option<String>,
    /// 可以用 `debug.table` 看成表格。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub table: bool,
    /// 取到它的表达式，供加入监视；为空时由界面按 Java 的写法拼。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Serialize, Default)]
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

pub type Fut<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + Send + 'a>>;

pub fn unsupported<'a, T>() -> Fut<'a, T> {
    Box::pin(async { Err(RpcError::new("unsupported", "Not supported for this language")) })
}

/// 界面要用到的全部操作。
pub trait Debugger: Send + Sync {
    fn base(&self) -> &Base;
    /// 连上之前不知道。
    fn capabilities(&self) -> Option<Json>;
    /// 某个断点在这次调试里的实际行号；None 表示代码还没加载或这里放不了。
    fn bound_line(&self, id: &str) -> Option<i32>;
    /// 断点改动之后，让正在运行的程序跟上。
    fn sync(&self) -> Fut<'_, ()>;
    fn resume(&self) -> Fut<'_, ()>;
    fn pause(&self) -> Fut<'_, ()>;
    fn step(&self, kind: Step) -> Fut<'_, ()>;
    fn run_to<'a>(&'a self, f: &'a FileId, line: u32) -> Fut<'a, ()>;
    /// 回到某一帧的调用处。
    fn pop(&self, _frame: usize) -> Fut<'_, ()> {
        unsupported()
    }
    /// 断开：程序继续运行。
    fn detach(&self) -> Fut<'_, ()>;
    /// 程序已经退出。
    fn gone(&self);
    /// 调试器是程序的父进程时，退出码由它转告。
    fn exit_code(&self) -> Option<i32> {
        None
    }

    fn threads(&self) -> Fut<'_, Json>;
    fn frames(&self, stop: u64, thread: u64, start: usize, count: usize) -> Fut<'_, Json>;
    fn variables(&self, at: At) -> Fut<'_, Vec<Var>>;
    fn children<'a>(&'a self, at: At, reference: &'a str) -> Fut<'a, Vec<Var>>;
    /// `pure`：只取不会改变程序的部分，供鼠标悬停使用。
    fn evaluate<'a>(&'a self, at: At, expression: &'a str, pure: bool) -> Fut<'a, Var>;
    fn set_value<'a>(&'a self, at: At, target: &'a str, expression: &'a str) -> Fut<'a, Var>;
    /// 对象的文字说明，或长字符串的完整内容。
    fn text<'a>(&'a self, at: At, reference: &'a str) -> Fut<'a, String>;
    /// 表格类的值从 `from` 起的 `count` 行，JSON 文字，交给 [`table`] 解读；另给出这个值的编号。
    fn table<'a>(&'a self, _at: At, _of: Rows<'a>, _from: usize, _count: usize) -> Fut<'a, (String, String)> {
        unsupported()
    }
    /// 不再翻页了，放掉留着的值。
    fn drop_table<'a>(&'a self, _at: At, _kept: &'a str) -> Fut<'a, ()> {
        unsupported()
    }
    /// 重新编译并替换；返回换了哪些类。
    fn hot_swap(&self, _build: bool) -> Fut<'_, Json> {
        unsupported()
    }
}

/// 表格的行从哪里来。表达式只求值一次，算出的值由调试器留着，翻页凭编号再取：重算一遍的话，结果可能不同，副作用也会重复。
#[derive(Clone, Copy)]
pub enum Rows<'a> {
    Of(&'a str),
    Kept(&'a str),
}

/// 一次最多给多少行、多少列。
const TABLE_ROWS: usize = 500;
pub const TABLE_COLUMNS: usize = 200;

pub async fn table(s: &dyn Debugger, at: At, of: Rows<'_>, from: usize, count: usize) -> Result<Json> {
    let (text, kept) = s.table(at, of, from, count.min(TABLE_ROWS)).await?;
    let mut v: Json = serde_json::from_str(&text).map_err(|e| RpcError::new("notTable", e.to_string()))?;
    match v["error"].as_str() {
        Some(_) => {
            let _ = s.drop_table(at, &kept).await;
            Err(RpcError::new("notTable", v["type"].as_str().unwrap_or_default()))
        }
        None => {
            v["ref"] = json!(kept);
            Ok(v)
        }
    }
}

pub fn info(s: &dyn Debugger) -> Json {
    let (b, caps) = (s.base(), s.capabilities());
    let st = b.st.lock();
    json!({
        "id": b.id, "run": b.run, "title": b.title, "address": b.address, "language": b.lang, "phase": st.phase, "attached": st.attached, "error": st.error, "capabilities": caps,
        "stop": st.stop.as_ref().map(|s| json!({"seq": s.seq, "thread": s.thread.to_string(), "whole": s.whole, "reason": s.reason})),
        "log": if b.out.is_none() { st.log.iter().cloned().collect::<Vec<_>>() } else { vec![] },
    })
}

#[derive(Default)]
pub struct Sessions(pub Mutex<Vec<Arc<dyn Debugger>>>);

pub fn of_project(eng: &Engine, project: &str) -> Vec<Arc<dyn Debugger>> {
    eng.state.get::<Sessions>().0.lock().iter().filter(|s| s.base().project == project).cloned().collect()
}
pub fn get(eng: &Engine, id: &str) -> Result<Arc<dyn Debugger>> {
    eng.state.get::<Sessions>().0.lock().iter().find(|s| s.base().id == id).cloned().ok_or_else(|| RpcError::not_found("The debug session has ended"))
}
/// 停在断点上的会话各属于哪个项目。
pub fn stopped(eng: &Engine) -> Vec<String> {
    eng.state.get::<Sessions>().0.lock().iter().filter(|s| s.base().phase() == Phase::Suspended).map(|s| s.base().project.clone()).collect()
}
pub fn emit(eng: &Engine, project: &str) {
    eng.emit("debug.changed", json!({"project": project}));
}
/// 加入列表。上一次已经结束的同名会话不再留着。
pub fn register(eng: &Engine, s: Arc<dyn Debugger>) {
    let (project, title) = (s.base().project.clone(), s.base().title.clone());
    {
        let all = eng.state.get::<Sessions>();
        let mut all = all.0.lock();
        all.retain(|x| x.base().phase() != Phase::Ended || x.base().project != project || x.base().title != title);
        all.push(s);
    }
    emit(eng, &project);
}
