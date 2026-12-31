//! 由扩展清单说明的调试器：程序照常启动，从它的输出里认出地址，再把调试适配器附加上去。
//!
//! 适配器走标准输入输出的 DAP 协议，会话见 [`super::dap`]。断开时程序接着跑。
use super::dap::wire::{Dap, Events};
use super::dap::{self, filled, log_message, outer, short, Conn, Dialect, Opening, Scope, Session};
use super::points::Breakpoint;
use super::session::{Fut, Lang, Origin, Reason, Var};
use crate::engine::Engine;
use crate::error::{Result, RpcError};
use crate::modules::ext::manifest::{fill, Debugger};
use crate::modules::project::roots::same_path;
use crate::platform::{self, ProcessTree};
use crate::proc::{Output, Stream};
use crate::util;
use parking_lot::Mutex;
use regex::Regex;
use serde_json::{json, Value as Json};
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

/// 怎样启动适配器，拼主程序的命令时顺便准备好。
pub struct Adapter {
    pub how: &'static Debugger,
    pub program: PathBuf,
    pub cwd: PathBuf,
    pub env: Vec<(OsString, OsString)>,
    /// 认出地址的正则，第 1 组。
    pub address: &'static str,
}

/// `from`：程序的输出从哪里开始。
pub fn start(eng: &Arc<Engine>, project: &str, origin: Origin, title: String, a: Adapter, from: u64) -> Arc<Session> {
    let (how, out) = (a.how, origin.out.clone());
    let link = Box::pin(async move {
        let address = address(&out, from, a.address).await?;
        connect(a, &address)
    });
    dap::start_over(eng, project, Some(origin), title, how.name.clone(), Arc::new(Declared { how, hits: Default::default() }), link)
}

/// 等程序说出地址。编译可能要很久，不设期限：程序退出时这次调试随之结束。
async fn address(out: &Output, from: u64, pattern: &str) -> Result<String> {
    let find = Regex::new(pattern).map_err(|e| RpcError::internal(e.to_string()))?;
    let (mut at, mut tail) = (from, String::new());
    loop {
        let page = out.wait(at, Duration::from_secs(20), || false).await;
        at = page.next;
        tail.extend(page.chunks.iter().filter(|c| c.stream == Stream::Out).map(|c| c.text.as_str()));
        // 没写完的一行里，地址可能只有一半。
        let Some(end) = tail.rfind('\n') else { continue };
        if let Some(m) = find.captures(&tail[..end]).and_then(|c| c.get(1)) {
            return Ok(m.as_str().to_string());
        }
        tail.drain(..=end);
    }
}

fn connect(a: Adapter, address: &str) -> Result<(Arc<Dap>, Events, Opening)> {
    let mut c = tokio::process::Command::new(&a.program);
    c.args(&a.how.args).current_dir(&a.cwd).env_clear().envs(a.env.iter().map(|(k, v)| (k, v)));
    c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    platform::start_held(&mut c);
    let mut child = c.spawn().map_err(|e| RpcError::new("startFailed", format!("Cannot start {}: {e}", a.program.display())))?;
    // 应用无论怎样退出，适配器都跟着结束。
    let tree = ProcessTree::owned(&child);
    let (dap, events) = Dap::new(child.stdout.take().unwrap(), child.stdin.take().unwrap());
    let closed = dap.closed.clone();
    tokio::spawn(async move {
        let left = tokio::select! {
            _ = child.wait() => true,
            // 输入关掉以后它会自己退出。
            _ = closed.cancelled() => tokio::time::timeout(Duration::from_secs(3), child.wait()).await.is_ok(),
        };
        if left { tree.kill_rest() } else { tree.kill().await }
        closed.cancel();
    });
    let text = |s: &str| fill(s, |n| match n {
        "address" => Some(address.to_string()),
        "cwd" => Some(a.cwd.to_string_lossy().into_owned()),
        _ => None,
    });
    let args = a.how.attach.iter().map(|(k, v)| (k.clone(), v.as_str().map_or_else(|| v.clone(), |s| json!(text(s))))).collect();
    Ok((dap, events, Opening { command: "attach", args: Json::Object(args) }))
}

struct Declared {
    how: &'static Debugger,
    /// 断点编号 → 命中了几次。协议里“第几次才停”不是每个适配器都会，由我们数。
    hits: Mutex<HashMap<String, u32>>,
}

/// 报错只留原因，不要适配器自己的调用栈。
fn cause(e: RpcError) -> RpcError {
    if e.code != "dap" {
        return e;
    }
    let text = e.message.split("\n#0").next().unwrap_or_default();
    // 编译不过的，前面是位置，后面是它自己包了一层的代码。
    let reason = text.lines().find_map(|l| l.split_once(": Error: ")).map(|r| r.1);
    RpcError::new("eval", reason.or(text.strip_prefix("Unhandled exception:\n")).unwrap_or(text).trim())
}

impl Dialect for Declared {
    fn lang(&self) -> Lang {
        Lang::Declared(&self.how.id)
    }
    fn adapter(&self) -> &'static str {
        &self.how.id
    }
    fn wrong(&self) -> RpcError {
        RpcError::new("noConnection", format!("The {} debugger did not respond", self.how.name))
    }
    fn own_pace(&self) -> bool {
        true
    }
    fn by_line(&self) -> bool {
        false
    }

    fn request(&self, b: &Breakpoint) -> Json {
        let mut v = json!({"line": b.line + 1});
        if let Some(c) = filled(&b.condition) {
            v["condition"] = json!(c);
        }
        if let Some(l) = filled(&b.log) {
            v["logMessage"] = json!(log_message(b, &format!("{{{l}}}")));
        }
        v
    }
    fn exceptions<'a>(&'a self, c: &'a Conn, caught: bool, uncaught: bool) -> Fut<'a, ()> {
        let of = |on: bool, list: &'static [String]| list.iter().filter(move |_| on);
        let e = &self.how.exceptions;
        let filters: Vec<&String> = of(caught, &e.caught).chain(of(uncaught, &e.uncaught)).collect();
        Box::pin(async move { c.dap.call("setExceptionBreakpoints", json!({"filters": filters})).await.map(drop) })
    }
    fn reason<'a>(&'a self, s: &'a Session, c: &'a Conn, tid: u64, b: &'a Json, mine: Option<Breakpoint>) -> Fut<'a, Option<Reason>> {
        Box::pin(async move {
            Ok(Some(match b["reason"].as_str().unwrap_or_default() {
                // 刚附加上、刚重新启动时先停在入口，等我们设好断点放它走。
                "entry" => return Ok(None),
                "step" => Reason::Step,
                "pause" => Reason::Pause,
                "exception" => {
                    let (class, message) = exception(b["text"].as_str().or(b["description"].as_str()).unwrap_or_default());
                    let uncaught = s.wants(&[&class], false)?;
                    if !uncaught && !s.wants(&[&class], true)? {
                        return Ok(None);
                    }
                    Reason::Exception { class, message, caught: !uncaught }
                }
                _ => {
                    let point = match mine {
                        Some(b) => Some(b),
                        // 有的不说命中了哪一个，按停下的位置找。
                        None => at_top(s, c, tid).await?,
                    };
                    let Some(p) = point else { return Ok(Some(Reason::Goto)) };
                    if let Some(n) = p.hits {
                        let mut all = self.hits.lock();
                        let count = all.entry(p.id.clone()).or_default();
                        *count += 1;
                        if *count < n {
                            return Ok(None);
                        }
                    }
                    Reason::Breakpoint { id: p.id, error: None }
                }
            }))
        })
    }

    fn var(&self, v: &Json, kind: &'static str) -> Option<Var> {
        let get = |k: &str| v[k].as_str().unwrap_or_default();
        let (name, value, path) = (get("name"), get("value"), v["evaluateName"].as_str().filter(|p| !p.is_empty()));
        let (text, cut) = short(value);
        let index = name.strip_prefix('[').and_then(|n| n.strip_suffix(']')).filter(|n| n.bytes().all(|b| b.is_ascii_digit()));
        let reference = v["variablesReference"].as_u64().filter(|r| *r > 0);
        Some(Var {
            name: index.unwrap_or(name).into(),
            type_: get("type").into(),
            value: text,
            kind: if index.is_some() { "element" } else { kind },
            reference: reference.map(|r| match v["indexedVariables"].as_u64() {
                Some(n) if n > 0 => format!("{r}/{n}"),
                _ => r.to_string(),
            }),
            set: path.filter(|_| reference.is_none()).map(String::from),
            // 长的它只给开头一段。
            long: path.filter(|_| cut || value.trim_end_matches(['"', '\'']).ends_with('…')).map(String::from),
            path: path.map(String::from),
            ..Default::default()
        })
    }
    fn scope(&self, name: &str) -> Scope {
        if name.to_ascii_lowercase().starts_with("local") { Scope::List } else { Scope::Group(name.to_string()) }
    }
    /// 依赖和 SDK 都不在项目里。
    fn library(&self, _: &Path) -> bool {
        false
    }
    fn place(&self, name: &str, _: Option<&str>) -> (String, String) {
        (String::new(), name.into())
    }
    fn enclosing(&self, lines: &[String], line: usize) -> Option<usize> {
        const BLOCKS: [&str; 9] = ["if", "for", "while", "switch", "else", "do", "try", "catch", "}"];
        outer(lines, line, "//", |t| t.trim_end().ends_with('{') && t.contains('(') && !BLOCKS.iter().any(|b| t.strip_prefix(b).is_some_and(|r| !r.starts_with(|c: char| c.is_alphanumeric() || c == '_'))))
    }

    fn evaluate<'a>(&'a self, c: &'a Conn, frame: i64, e: &'a str) -> Fut<'a, Json> {
        Box::pin(async move { c.evaluate(frame, e, "watch").await.map_err(cause) })
    }
    fn assign<'a>(&'a self, c: &'a Conn, frame: i64, at: &'a str, expression: &'a str) -> Fut<'a, Json> {
        Box::pin(async move {
            let mut r = c.evaluate(frame, &format!("{at} = {expression}"), "repl").await.map_err(cause)?;
            r["value"] = r["result"].take();
            Ok(r)
        })
    }
}

/// `类名 (说明)`，后面可能跟着调用栈。
fn exception(text: &str) -> (String, String) {
    let text = text.split("\n#0").next().unwrap_or_default().trim();
    match text.split_once(" (").and_then(|(c, m)| Some((c, m.strip_suffix(')')?))) {
        Some((class, message)) if !class.contains(char::is_whitespace) => (class.into(), message.trim().into()),
        _ => (String::new(), text.into()),
    }
}

/// 这个线程停在哪个断点上。
async fn at_top(s: &Session, c: &Conn, tid: u64) -> Result<Option<Breakpoint>> {
    let f = c.dap.call("stackTrace", json!({"threadId": tid, "startFrame": 0, "levels": 1})).await?;
    let top = &f["stackFrames"][0];
    let (Some(path), Some(line)) = (top["source"]["path"].as_str(), top["line"].as_i64()) else { return Ok(None) };
    let here = |b: &Breakpoint| {
        // 那一行没有代码时，实际停在后面的一行。
        let real = c.bound(&b.id).unwrap_or(b.line as i32);
        real as i64 + 1 == line && util::join_repo_path(&b.file.root, &b.file.path).is_ok_and(|p| same_path(&p, Path::new(path)))
    };
    Ok(s.base.breakpoints()?.into_iter().find(here))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exceptions_are_split_into_class_and_message() {
        let e = |t: &str| exception(t);
        assert_eq!(e("StateError (Bad state: x (1))\n\n#0  tick (a.x:1:2)\n"), ("StateError".into(), "Bad state: x (1)".into()));
        assert_eq!(e("TestFailure (Expected: <3>\n  Actual: <2>\n)"), ("TestFailure".into(), "Expected: <3>\n  Actual: <2>".into()));
        assert_eq!(e("it went (badly) wrong"), (String::new(), "it went (badly) wrong".into()));
        assert_eq!(e(""), (String::new(), String::new()));
    }

    #[tokio::test]
    async fn the_address_is_read_from_a_whole_line() {
        let out = Arc::new(Output::default());
        out.push(Stream::Out, "service at http://old/\n");
        let from = out.end();
        let o = out.clone();
        let found = tokio::spawn(async move { address(&o, from, r"service at (http://\S+)").await.unwrap() });
        for t in ["building\nthe service", " at http://127.0.0.1:1", "2/ab=/\nmore"] {
            out.push(Stream::Out, t);
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
        assert_eq!(found.await.unwrap(), "http://127.0.0.1:12/ab=/");
    }
}
