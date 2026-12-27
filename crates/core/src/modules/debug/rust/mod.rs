//! Rust：经由 CodeLLDB 用 DAP 协议调试，会话见 [`super::dap`]。
//!
//! 程序由 CodeLLDB 启动。它的求值只会取变量、字段、下标与运算，不能调用函数。
pub mod setup;

use super::dap::{self, assignment, filled, log_message, outer, short, Conn, Dialect, Opening, Scope, Session};
use super::points::Breakpoint;
use super::session::{Fut, Lang, Origin, Reason, Var};
use crate::engine::Engine;
use crate::error::{Result, RpcError};
use parking_lot::Mutex;
use serde_json::{json, Value as Json};
use std::ffi::OsString;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering::Relaxed};
use std::sync::Arc;
use std::time::Duration;

/// 要启动的程序。
pub struct Program {
    pub exe: std::path::PathBuf,
    pub args: Vec<OsString>,
    pub cwd: std::path::PathBuf,
    pub env: Vec<(OsString, OsString)>,
}

/// `pipes`：转接输入输出用的目录，见 `relay`；Windows 上程序直接用适配器的控制台。
pub fn opening(eng: &Engine, p: &Program, pipes: Option<&Path>) -> Result<Opening> {
    let text = |s: &OsString| s.to_string_lossy().into_owned();
    let env: serde_json::Map<String, Json> = p.env.iter().filter(|(k, _)| !k.is_empty() && !text(k).starts_with('=')).map(|(k, v)| (text(k), json!(text(v)))).collect();
    let script = setup::script(eng)?.to_string_lossy().replace('\\', "/").replace('\'', "\\'");
    let mut args = json!({
        "program": p.exe, "args": p.args.iter().map(text).collect::<Vec<_>>(), "cwd": p.cwd, "env": env,
        "sourceLanguages": ["rust"], "expressions": "simple", "terminal": "console",
        // 入口处程序的代码已经加载，先整理一遍断点再往下走，见 `single`。
        "stopOnEntry": true,
        // 环境变量已经给全了，不再叠加适配器自己的。
        "initCommands": ["settings set target.inherit-env false", "settings set target.max-string-summary-length 65536", format!("command script import '{script}'")],
        "preRunCommands": ["script import slimstudio_lldb; slimstudio_lldb.ready()"],
        "_adapterSettings": {"evaluationTimeout": 5.0},
    });
    if let Some(d) = pipes {
        args["terminal"] = json!("/dev/null");
        args["stdio"] = json!(["in", "out", "err"].map(|n| d.join(n)));
        // 这些信号是给程序的，不是停下来看的理由。
        args["preRunCommands"].as_array_mut().unwrap().push(json!("process handle SIGINT SIGTERM SIGHUP SIGPIPE SIGUSR1 SIGUSR2 SIGWINCH -s false -n false -p true"));
    }
    Ok(Opening { command: "launch", args })
}

pub fn start(eng: &Arc<Engine>, project: &str, origin: Origin, title: String, port: u16, open: Opening) -> Arc<Session> {
    dap::start(eng, project, Some(origin), title, "127.0.0.1".into(), port, Arc::new(Rust::new()), open)
}

struct Rust {
    /// panic 处断点的编号。
    panics: AtomicI64,
    /// 断点条件求值失败的原因，紧接着就会停下。
    failed: Mutex<Option<String>>,
    /// 已经过了入口。
    entered: AtomicBool,
}

/// 按最外层的逗号分开。
fn arguments(s: &str) -> Vec<&str> {
    let (mut depth, mut from, mut out) = (0, 0, vec![]);
    for (i, c) in s.char_indices() {
        match c {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                out.push(s[from..i].trim());
                from = i + 1;
            }
            _ => {}
        }
    }
    let last = s[from..].trim();
    if !last.is_empty() {
        out.push(last);
    }
    out
}

/// 换回 Rust 的写法，只留最后一段名字：`alloc::vec::Vec<demo::Item, alloc::alloc::Global>` → `Vec<Item>`。
/// Windows 的调试信息里，引用、枚举、元组都借用了 C++ 模板的写法。
fn plain_type(t: &str) -> String {
    let t = t.trim();
    if t.contains("->") || t.is_empty() {
        return t.into();
    }
    if let Some(r) = t.strip_suffix('*').or_else(|| t.strip_suffix('&')) {
        return format!("&{}", plain_type(r));
    }
    for p in ["&mut ", "&", "*const ", "*mut ", "dyn "] {
        if let Some(r) = t.strip_prefix(p) {
            return format!("{p}{}", plain_type(r));
        }
    }
    let join = |s: &str| arguments(s).into_iter().map(plain_type).collect::<Vec<_>>().join(", ");
    if let Some(r) = t.strip_prefix('(').and_then(|r| r.strip_suffix(')')) {
        return format!("({})", join(r));
    }
    if t.ends_with(']') {
        let Some(i) = t.rfind('[') else { return t.into() };
        // C 的写法是 `T[3]`。
        return if i == 0 { t[1..t.len() - 1].split_once(';').map_or_else(|| format!("[{}]", plain_type(&t[1..t.len() - 1])), |(a, n)| format!("[{}; {}]", plain_type(a), n.trim())) } else { format!("[{}; {}]", plain_type(&t[..i]), &t[i + 1..t.len() - 1]) };
    }
    if let (Some(i), Some(inner)) = (t.find('<'), t.strip_suffix('>')) {
        let list: Vec<String> = arguments(&inner[i + 1..]).into_iter().filter(|a| !matches!(*a, "alloc::alloc::Global" | "std::hash::random::RandomState")).map(plain_type).collect();
        let one = list.first().cloned().unwrap_or_default();
        return match t[..i].rsplit("::").next().unwrap_or_default() {
            "enum2$" => one,
            "ref$" | "ptr_const$" | "ptr_mut$" => format!("&{one}"),
            "ref_mut$" => format!("&mut {one}"),
            "slice2$" => format!("&[{one}]"),
            "array$" => format!("[{}]", list.join("; ")),
            "tuple$" => format!("({})", list.join(", ")),
            "dyn$" => format!("dyn {}", list.join(" + ")),
            name if list.is_empty() => name.into(),
            name => format!("{name}<{}>", list.join(", ")),
        };
    }
    match t {
        "signed char" | "char" => "i8",
        "unsigned char" => "u8",
        "short" => "i16",
        "unsigned short" => "u16",
        "int" => "i32",
        "unsigned int" | "unsigned" => "u32",
        "long" | "long long" => "i64",
        "unsigned long" | "unsigned long long" => "u64",
        "__int128" => "i128",
        "unsigned __int128" => "u128",
        "float" => "f32",
        "double" => "f64",
        "char32_t" => "char",
        "str$" => "str",
        _ => t.rsplit("::").next().unwrap_or(t),
    }
    .into()
}

fn var(v: &Json, kind: &'static str) -> Option<Var> {
    let get = |k: &str| v[k].as_str().unwrap_or_default();
    let (name, value) = (get("name"), get("value"));
    // 不带显示脚本的原样内容。
    if name == "[raw]" {
        return None;
    }
    if name == "[timed out]" {
        return Some(Var { name: "…".into(), kind: "note", ..Default::default() });
    }
    // 还没执行到声明处的变量。
    let missing = value.contains("variable not available") || value == "<not available>";
    if missing && kind == "local" {
        return None;
    }
    let path = v["evaluateName"].as_str().filter(|p| !p.is_empty() && !p.starts_with('/'));
    let index = name.strip_prefix('[').and_then(|n| n.strip_suffix(']')).filter(|n| n.bytes().all(|b| b.is_ascii_digit()));
    let reference = v["variablesReference"].as_u64().filter(|r| *r > 0 && !missing);
    let fixed = v["presentationHint"]["attributes"].as_array().is_some_and(|a| a.iter().any(|a| a == "readOnly"));
    let type_ = plain_type(get("type"));
    // 数组里都是结构体时只给出一对括号，换成与 `Vec` 一样的写法。
    let size = type_.strip_suffix(']').and_then(|t| t.rsplit_once("; ")).filter(|_| value == "{...}").map(|t| format!("size={}", t.1));
    let (text, cut) = short(if missing { "<not available>" } else { size.as_deref().unwrap_or(value) });
    Some(Var {
        name: index.unwrap_or(name.strip_prefix("__").filter(|n| n.bytes().all(|b| b.is_ascii_digit())).unwrap_or(name)).into(),
        type_,
        value: text,
        kind: if index.is_some() { "element" } else { kind },
        reference: reference.map(|r| r.to_string()),
        set: path.filter(|_| !fixed && reference.is_none()).map(|_| format!("\u{2}\u{1}{name}")),
        long: path.filter(|_| cut).map(String::from),
        path: path.map(String::from),
        ..Default::default()
    })
}

/// 最近一次 panic 打印的说明。它经由控制台的管道到达，可能比停下稍晚一点。
async fn panic_message(s: &Session) -> String {
    for _ in 0..20 {
        let text = s.base.recent(16 * 1024);
        if let Some(at) = text.rfind("panicked at ") {
            // 1.73 起：第一行是位置，说明从下一行开始。
            let mut lines = text[at..].lines();
            let first = lines.next().unwrap_or_default();
            let rest: Vec<&str> = lines.take_while(|l| !l.starts_with("note: ") && !l.starts_with("stack backtrace:")).collect();
            if first.ends_with(':') && !rest.is_empty() {
                return rest.join("\n").trim().to_string();
            }
            if let Some((m, _)) = first["panicked at ".len()..].rsplit_once("', ") {
                return m.trim_start_matches('\'').to_string();
            }
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    String::new()
}

fn cause(e: RpcError) -> RpcError {
    if e.code != "dap" {
        return e;
    }
    let text = if e.message.starts_with("Syntax error") { "Only variables, fields, indexes and operators can be evaluated in Rust programs" } else { e.message.lines().next().unwrap_or_default() };
    RpcError::new("eval", text)
}
/// 用户写的表达式。CodeLLDB 用开头的斜杠选择别的求值方式，其中有的会让它崩溃。
fn safe(e: &str) -> String {
    if e.starts_with(['/', '?', '`']) { format!("({e})") } else { e.into() }
}

/// 每个函数里，同一行的断点只留一处。
async fn single(c: &Conn) -> Result<()> {
    c.dap.call("evaluate", json!({"expression": "script slimstudio_lldb.single()", "context": "repl"})).await.map(drop)
}

impl Rust {
    fn new() -> Self {
        Self { panics: AtomicI64::new(-1), failed: Default::default(), entered: Default::default() }
    }
    async fn compute(&self, c: &Conn, frame: i64, e: &str) -> Result<Json> {
        // 方法不能调用，长度最常用，单独支持。
        let len = e.strip_suffix(".len()").filter(|x| !x.is_empty() && x.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '[' | ']')));
        let e = len.map_or_else(|| safe(e), |x| format!("/py len(${x})"));
        c.evaluate(frame, &e, "watch").await.map_err(cause)
    }
    /// 一处的位置：(所在的一组, 名字)。
    async fn locate(&self, c: &Conn, frame: i64, path: &str) -> Result<(u64, String)> {
        let path = path.trim();
        let (group, name) = match path.rfind(['.', '[']) {
            Some(i) if i > 0 => {
                let owner = self.compute(c, frame, &path[..i]).await?;
                (owner["variablesReference"].as_u64(), path[i..].trim_start_matches('.').to_string())
            }
            _ => {
                let s = c.dap.call("scopes", json!({"frameId": frame})).await?;
                (s["scopes"][0]["variablesReference"].as_u64(), path.to_string())
            }
        };
        Ok((group.filter(|g| *g > 0).ok_or_else(|| RpcError::new("eval", "This cannot be changed"))?, name))
    }
    async fn set(&self, c: &Conn, frame: i64, (group, name): (u64, String), expression: &str) -> Result<Json> {
        // 只接受写好的数值，先把表达式算出来。
        let value = match self.compute(c, frame, expression).await {
            Ok(v) if v["variablesReference"].as_u64().unwrap_or(0) == 0 => v["result"].as_str().unwrap_or(expression).to_string(),
            _ => expression.to_string(),
        };
        let r = c.dap.call("setVariable", json!({"variablesReference": group, "name": name, "value": value})).await;
        r.map_err(|e| if e.code == "dap" { RpcError::new("eval", "Only numbers, booleans and characters can be changed in Rust programs") } else { e })
    }
}

impl Dialect for Rust {
    fn lang(&self) -> Lang {
        Lang::Rust
    }
    fn adapter(&self) -> &'static str {
        "lldb"
    }
    fn wrong(&self) -> RpcError {
        RpcError::new("startFailed", "The debugger did not start")
    }
    fn hosts(&self) -> bool {
        true
    }

    fn request(&self, b: &Breakpoint) -> Json {
        let mut v = json!({"line": b.line + 1});
        if let Some(c) = filled(&b.condition) {
            v["condition"] = json!(safe(c));
        }
        if let Some(h) = b.hits {
            v["hitCondition"] = json!(format!(">= {h}"));
        }
        if let Some(l) = filled(&b.log) {
            v["logMessage"] = json!(log_message(b, &format!("{{{}}}", safe(l))));
        }
        v
    }
    fn exceptions<'a>(&'a self, c: &'a Conn, _: bool, uncaught: bool) -> Fut<'a, ()> {
        Box::pin(async move {
            // 到这里时说明已经打印出来，还没有开始展开调用栈。
            let want = if uncaught { json!([{"name": "/re __rust_start_panic$"}]) } else { json!([]) };
            let r = c.dap.call("setFunctionBreakpoints", json!({"breakpoints": want})).await?;
            self.panics.store(r["breakpoints"][0]["id"].as_i64().unwrap_or(-1), Relaxed);
            c.dap.call("setExceptionBreakpoints", json!({"filters": []})).await?;
            // 断点每次重设之后都会走到这里。
            if self.entered.load(Relaxed) { single(c).await } else { Ok(()) }
        })
    }
    /// CodeLLDB 可能报出条件不成立的那个线程。
    fn hit_by<'a>(&'a self, c: &'a Conn, tid: u64, b: &'a Breakpoint) -> Fut<'a, u64> {
        Box::pin(async move {
            let Some(e) = filled(&b.condition) else { return Ok(tid) };
            let holds = async |t: u64| {
                let r = c.dap.call("stackTrace", json!({"threadId": t, "startFrame": 0, "levels": 1})).await.ok()?;
                let f = &r["stackFrames"][0];
                if f["line"].as_i64() != Some(b.line as i64 + 1) {
                    return Some(false);
                }
                // 算不出来的也算：条件写错时要停下来说明。
                let v = c.evaluate(f["id"].as_i64()?, &safe(e), "watch").await;
                Some(v.map_or(true, |v| !matches!(v["result"].as_str(), Some("false" | "0"))))
            };
            if holds(tid).await == Some(true) {
                return Ok(tid);
            }
            let r = c.dap.call("threads", json!({})).await?;
            for t in r["threads"].as_array().into_iter().flatten().filter_map(|t| t["id"].as_u64()).filter(|t| *t != tid).take(200) {
                if holds(t).await == Some(true) {
                    return Ok(t);
                }
            }
            Ok(tid)
        })
    }
    fn reason<'a>(&'a self, s: &'a Session, c: &'a Conn, _: u64, b: &'a Json, mine: Option<Breakpoint>) -> Fut<'a, Option<Reason>> {
        Box::pin(async move {
            if !self.entered.swap(true, Relaxed) {
                single(c).await?;
                return Ok(None);
            }
            let failed = self.failed.lock().take();
            let hit = b["hitBreakpointIds"].as_array().into_iter().flatten().any(|i| i.as_i64() == Some(self.panics.load(Relaxed)));
            Ok(Some(match b["reason"].as_str().unwrap_or_default() {
                _ if hit => {
                    if !s.wants(&["panic"], false)? {
                        return Ok(None);
                    }
                    Reason::Exception { class: "panic".into(), message: panic_message(s).await, caught: false }
                }
                "exception" => {
                    // `signal SIGSEGV: address not mapped to object`，Windows 上是 `Exception 0xc0000005 encountered at address …`
                    let text = b["description"].as_str().unwrap_or_default().trim_start_matches("signal ").to_string();
                    let (class, message) = text.split_once(": ").map_or((text.as_str(), ""), |(c, m)| (c, m));
                    Reason::Exception { class: class.into(), message: message.into(), caught: false }
                }
                "step" => Reason::Step,
                _ => match mine {
                    Some(b) => Reason::Breakpoint { id: b.id, error: failed },
                    None => Reason::Goto,
                },
            }))
        })
    }
    fn output(&self, _: &Conn, b: &Json) {
        if let Some(m) = b["output"].as_str().and_then(|t| t.strip_prefix("Could not evaluate breakpoint condition:\n")) {
            *self.failed.lock() = Some(cause(RpcError::new("dap", m.trim())).message);
        }
    }

    fn var(&self, v: &Json, kind: &'static str) -> Option<Var> {
        var(v, kind)
    }
    fn scope(&self, name: &str) -> Scope {
        if name == "Local" { Scope::List } else { Scope::Skip }
    }
    fn unpaged(&self) -> bool {
        true
    }
    /// 标准库与依赖不在项目里；项目里还有 vendor，以及构建时生成的代码。
    fn library(&self, p: &Path) -> bool {
        p.components().any(|c| matches!(c.as_os_str().to_str(), Some("vendor" | "target")))
    }
    /// `demo::Item::name::<i32>` → (`demo::Item`, `name::<i32>`)
    fn place(&self, name: &str, _: Option<&str>) -> (String, String) {
        let (mut depth, mut cut, mut last) = (0, None, 0);
        let b = name.as_bytes();
        for i in 0..b.len() {
            match b[i] {
                b'<' | b'(' | b'[' | b'{' => depth += 1,
                b'>' if i > 0 && b[i - 1] == b'-' => {}
                b'>' | b')' | b']' | b'}' => depth -= 1,
                // 后面跟着 `<` 的是泛型参数，不是另一段名字。
                b':' if depth == 0 && b.get(i + 1) == Some(&b':') && b.get(i + 2) != Some(&b'<') => {
                    cut = Some(i);
                    last = i + 2;
                }
                _ => {}
            }
        }
        (cut.map(|i| name[..i].to_string()).unwrap_or_default(), name[last..].into())
    }
    fn enclosing(&self, lines: &[String], line: usize) -> Option<usize> {
        outer(lines, line, "//", |t| t.starts_with("fn ") || t.contains(" fn "))
    }

    fn evaluate<'a>(&'a self, c: &'a Conn, frame: i64, e: &'a str) -> Fut<'a, Json> {
        Box::pin(async move {
            let Some((path, value)) = assignment(e) else { return self.compute(c, frame, e).await };
            // `x += 1` 的左边带着运算符。
            let (path, value) = match path.strip_suffix(['+', '-', '*', '/', '%', '&', '|', '^']) {
                Some(p) => (p.trim(), format!("{path} ({value})")),
                None => (path, value.to_string()),
            };
            let at = self.locate(c, frame, path).await?;
            self.set(c, frame, at, &value).await?;
            self.compute(c, frame, path).await
        })
    }
    fn assign<'a>(&'a self, c: &'a Conn, frame: i64, target: &'a str, expression: &'a str) -> Fut<'a, Json> {
        Box::pin(async move {
            let at = target.split_once('\u{1}').and_then(|(g, n)| Some((g.parse().ok()?, n.to_string()))).ok_or_else(|| RpcError::invalid("Bad target"))?;
            self.set(c, frame, at, expression).await
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_read_like_rust() {
        for (a, b) in [
            ("alloc::vec::Vec<demo::Item,alloc::alloc::Global>", "Vec<Item>"),
            ("alloc::vec::Vec<ref$<str$>,alloc::alloc::Global>", "Vec<&str>"),
            ("enum2$<core::option::Option<i32> >", "Option<i32>"),
            ("enum2$<demo::Shape>[3]", "[Shape; 3]"),
            ("std::collections::hash::map::HashMap<alloc::string::String,i32,std::hash::random::RandomState>", "HashMap<String, i32>"),
            ("&[demo::Item]", "&[Item]"),
            ("(alloc::string::String, int)", "(String, i32)"),
            ("demo::Item *", "&Item"),
            ("unsigned long long", "u64"),
            ("tuple$<i32,ref$<demo::A> >", "(i32, &A)"),
            ("array$<u8,4>", "[u8; 4]"),
            ("fn(i32) -> a::B", "fn(i32) -> a::B"),
        ] {
            assert_eq!(plain_type(a), b, "{a}");
        }
    }

    #[test]
    fn values() {
        let v = |j: Json| var(&j, "local");
        let a = v(json!({"name": "items", "type": "demo::Item[2]", "value": "{...}", "evaluateName": "items", "variablesReference": 4, "presentationHint": {"attributes": ["readOnly"]}})).unwrap();
        assert_eq!((a.value.as_str(), a.type_.as_str(), a.reference.as_deref(), a.set), ("size=2", "[Item; 2]", Some("4"), None));
        let n = v(json!({"name": "n", "type": "unsigned int", "value": "3", "evaluateName": "n", "variablesReference": 0})).unwrap();
        assert_eq!((n.type_.as_str(), n.set.as_deref()), ("u32", Some("\u{2}\u{1}n")));
        assert!(v(json!({"name": "later", "type": "int", "value": "<variable not available>", "variablesReference": 0})).is_none());
        assert!(v(json!({"name": "[raw]", "value": "x", "variablesReference": 5})).is_none());
    }

    #[test]
    fn frame_names() {
        let r = Rust::new();
        let place = |n: &str| r.place(n, None);
        assert_eq!(place("demo::main"), ("demo".into(), "main".into()));
        assert_eq!(place("demo::map::<i32>"), ("demo".into(), "map::<i32>".into()));
        assert_eq!(place("<demo::Item as core::fmt::Debug>::fmt"), ("<demo::Item as core::fmt::Debug>".into(), "fmt".into()));
        assert_eq!(place("demo::main::{closure#0}"), ("demo::main".into(), "{closure#0}".into()));
        assert_eq!(place("main"), (String::new(), "main".into()));
    }
}
