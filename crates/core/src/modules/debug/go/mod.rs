//! Go：经由 Delve（Go 官方推荐的调试器）用 DAP 协议调试，会话见 [`super::dap`]。
//!
//! 程序先由我们编译好，再由 `dlv exec` 启动，所以 Delve 是程序的父进程：断开连接程序就会结束，
//! “断开”时只去掉断点，连接留到程序自己退出。线程就是协程。
pub mod setup;

use super::dap::{self, assignment, filled, locate, log_message, outer, plain_assignment, short, target, Conn, Dialect, Opening, Scope, Session};
use super::points::Breakpoint;
use super::session::{Fut, Lang, Origin, Reason, Var};
use crate::engine::Engine;
use crate::error::{Result, RpcError};
use crate::modules::project::roots::same_path;
use crate::util;
use serde_json::{json, Value as Json};
use std::path::Path;
use std::sync::Arc;

/// Delve 自己打印的行。
pub const NOISE: [&str; 1] = ["API server listening at: "];

pub fn start(eng: &Arc<Engine>, project: &str, origin: Option<Origin>, title: String, host: String, port: u16) -> Arc<Session> {
    let open = Opening { command: "attach", args: json!({"mode": "remote", "stackTraceDepth": 200, "hideSystemGoroutines": true}) };
    dap::start(eng, project, origin, title, host, port, Arc::new(Go), open)
}

struct Go;

/// 去掉类型里包的完整路径：`[]demo/calc.Item` → `[]calc.Item`。
fn plain_type(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    let mut word = 0;
    for c in t.chars() {
        if c == '/' {
            out.truncate(word);
            continue;
        }
        out.push(c);
        if !(c.is_alphanumeric() || matches!(c, '_' | '.' | '-' | '~')) {
            word = out.len();
        }
    }
    out
}

fn var(v: &Json, kind: &'static str) -> Option<Var> {
    let get = |k: &str| v[k].as_str().unwrap_or_default();
    let (name, type_, path) = (get("name"), get("type"), v["evaluateName"].as_str().filter(|p| !p.is_empty()));
    // 值后面已经写着长度；`~r0` 是没有名字的返回值，返回之前没有内容。
    if name == "len()" || name == "cap()" || name.starts_with("~r") {
        return None;
    }
    let value = get("value");
    let value = value.strip_prefix("(loaded ").and_then(|r| r.split_once(") ")).map_or(value, |r| r.1);
    // 值以类型开头，类型另有一栏。
    let value = value.strip_prefix(type_).map(str::trim_start).filter(|r| !r.is_empty()).unwrap_or(value);
    let (text, cut) = short(value);
    let reference = v["variablesReference"].as_u64().filter(|r| *r > 0);
    let index = name.strip_prefix('[').and_then(|n| n.strip_suffix(']')).filter(|n| n.bytes().all(|b| b.is_ascii_digit()));
    // 映射的一项，类型写成“键: 值”。
    let entry = type_.split_once(": ").filter(|_| index.is_none()).map(|t| t.1);
    let long = path.filter(|_| cut || (type_ == "string" && value.contains("...+")));
    Some(Var {
        name: index.unwrap_or(name).into(),
        type_: plain_type(entry.unwrap_or(type_)),
        value: text,
        kind: match (index, entry) {
            (Some(_), _) => "element",
            (_, Some(_)) => "entry",
            _ => kind,
        },
        // 数组只先给出一部分，要带着总数分页取。
        reference: reference.map(|r| match v["indexedVariables"].as_u64() {
            Some(n) if n > 0 && entry.is_none() && !type_.starts_with("map[") => format!("{r}/{n}"),
            _ => r.to_string(),
        }),
        set: path.filter(|_| reference.is_none()).map(|_| format!("\u{2}\u{1}{name}")),
        long: long.map(String::from),
        path: path.map(String::from),
        ..Default::default()
    })
}

/// 报错只留原因。
fn cause(e: RpcError) -> RpcError {
    if e.code != "dap" {
        return e;
    }
    let text = ["Unable to evaluate expression: ", "Unable to set variable: ", "Unable to lookup variable: "].iter().find_map(|p| e.message.strip_prefix(p)).unwrap_or(&e.message);
    // Windows ARM 上如此。
    RpcError::new("eval", if text == "backend does not support function calls" { "Delve cannot call functions on this platform" } else { text })
}

impl Dialect for Go {
    fn lang(&self) -> Lang {
        Lang::Go
    }
    fn adapter(&self) -> &'static str {
        "go"
    }
    fn wrong(&self) -> RpcError {
        RpcError::new("notDelve", "The port does not answer as a Delve port")
    }
    fn hosts(&self) -> bool {
        true
    }

    fn request(&self, b: &Breakpoint) -> Json {
        let mut v = json!({"line": b.line + 1});
        if let Some(c) = filled(&b.condition) {
            v["condition"] = json!(c);
        }
        if let Some(h) = b.hits {
            v["hitCondition"] = json!(format!(">= {h}"));
        }
        if let Some(l) = filled(&b.log) {
            v["logMessage"] = json!(log_message(b, &format!("{{{l}}}")));
        }
        v
    }
    /// 普通的 `error` 只是返回值，能停下的只有 panic 与运行时的致命错误，都当作未捕获。
    fn exceptions<'a>(&'a self, c: &'a Conn, _: bool, uncaught: bool) -> Fut<'a, ()> {
        let filters: &[&str] = if uncaught { &["unrecovered-panic", "runtime-fatal-throw"] } else { &[] };
        Box::pin(async move { c.dap.call("setExceptionBreakpoints", json!({"filters": filters})).await.map(drop) })
    }
    fn reason<'a>(&'a self, s: &'a Session, c: &'a Conn, tid: u64, b: &'a Json, mine: Option<Breakpoint>) -> Fut<'a, Option<Reason>> {
        Box::pin(async move {
            let get = |k: &str| b[k].as_str().unwrap_or_default().to_string();
            Ok(Some(match get("reason").as_str() {
                "exception" => {
                    let (class, message) = (get("description"), get("text"));
                    if let Some(error) = message.strip_prefix("error evaluating expression: ") {
                        // 条件写错了：没有说是哪个断点，按停下的位置找。
                        let f = c.dap.call("stackTrace", json!({"threadId": tid, "startFrame": 0, "levels": 1})).await?;
                        let (path, line) = (f["stackFrames"][0]["source"]["path"].as_str().unwrap_or_default().to_string(), f["stackFrames"][0]["line"].as_i64());
                        let here = |b: &Breakpoint| Some(b.line as i64 + 1) == line && util::join_repo_path(&b.file.root, &b.file.path).is_ok_and(|p| same_path(&p, Path::new(&path)));
                        if let Some(b) = s.base.breakpoints()?.into_iter().find(here) {
                            return Ok(Some(Reason::Breakpoint { id: b.id, error: Some(error.into()) }));
                        }
                    }
                    if matches!(class.as_str(), "panic" | "fatal error") && !s.wants(&[&class], false)? {
                        return Ok(None);
                    }
                    Reason::Exception { message: message.trim_matches('"').into(), caught: false, class }
                }
                "step" => Reason::Step,
                "pause" => Reason::Pause,
                _ => match mine {
                    Some(b) => Reason::Breakpoint { id: b.id, error: None },
                    // 程序里写着 `runtime.Breakpoint()`。
                    None if b["hitBreakpointIds"].as_array().is_none_or(Vec::is_empty) => Reason::Pause,
                    None => Reason::Goto,
                },
            }))
        })
    }

    fn var(&self, v: &Json, kind: &'static str) -> Option<Var> {
        var(v, kind)
    }
    fn scope(&self, name: &str) -> Scope {
        if name.starts_with("Locals") { Scope::List } else { Scope::Skip }
    }
    /// 标准库与下载的模块不在项目里；项目里只有 vendor 目录是别人的代码。
    fn library(&self, p: &Path) -> bool {
        p.components().any(|c| c.as_os_str() == "vendor")
    }
    /// `demo/calc.(*Item).String` → (`demo/calc`, `(*Item).String`)
    fn place(&self, name: &str, _: Option<&str>) -> (String, String) {
        let head = &name[..name.find(['[', '(']).unwrap_or(name.len())];
        let from = head.rfind('/').map_or(0, |i| i + 1);
        match name[from..].find('.') {
            Some(i) => (name[..from + i].into(), name[from + i + 1..].into()),
            None => (String::new(), name.into()),
        }
    }
    fn enclosing(&self, lines: &[String], line: usize) -> Option<usize> {
        outer(lines, line, "//", |t| t.starts_with("func ") || t.contains("func("))
    }

    fn evaluate<'a>(&'a self, c: &'a Conn, frame: i64, e: &'a str) -> Fut<'a, Json> {
        Box::pin(async move {
            if let Some((path, value)) = assignment(e) {
                let (path, value) = plain_assignment(path, value);
                let (group, name) = locate(self, c, frame, path).await?;
                c.dap.call("setVariable", json!({"variablesReference": group, "name": name, "value": value})).await.map_err(cause)?;
                return c.evaluate(frame, path, "watch").await.map_err(cause);
            }
            match c.evaluate(frame, e, "watch").await {
                Err(x) if x.message.contains("without using 'call'") => called(c, c.evaluate(frame, &format!("call {e}"), "repl").await.map_err(cause)?).await,
                r => r.map_err(cause),
            }
        })
    }
    fn assign<'a>(&'a self, c: &'a Conn, _: i64, at: &'a str, expression: &'a str) -> Fut<'a, Json> {
        Box::pin(async move {
            let (group, name) = target(at)?;
            c.dap.call("setVariable", json!({"variablesReference": group, "name": name, "value": expression})).await.map_err(cause)
        })
    }
}

/// 函数的返回值装在一层外壳里；只有一个时直接取出来。
async fn called(c: &Conn, mut r: Json) -> Result<Json> {
    if let Some(id) = r["variablesReference"].as_u64().filter(|i| *i > 0) {
        let mut list = c.dap.call("variables", json!({"variablesReference": id})).await?["variables"].take();
        if list.as_array().is_some_and(|l| l.len() == 1) {
            let mut one = list[0].take();
            one["result"] = one["value"].take();
            return Ok(one);
        }
    }
    r["type"] = json!("");
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_types() {
        let place = |n: &str| Go.place(n, None);
        assert_eq!(place("main.main"), ("main".into(), "main".into()));
        assert_eq!(place("demo/calc.(*Item).String"), ("demo/calc".into(), "(*Item).String".into()));
        assert_eq!(place("demo/calc.Map[demo/x.Y]"), ("demo/calc".into(), "Map[demo/x.Y]".into()));
        assert_eq!(place("main.main.func1"), ("main".into(), "main.func1".into()));
        assert_eq!(plain_type("map[string]*github.com/a/b-c.Item"), "map[string]*b-c.Item");
        assert_eq!(plain_type("func(demo/x.A, int) (demo/y.B, error)"), "func(x.A, int) (y.B, error)");
        assert_eq!(plain_type("struct { a int }"), "struct { a int }");
    }

    #[test]
    fn values() {
        let v = |j: Json| var(&j, "local").unwrap();
        let a = v(json!({"name": "big", "type": "[]int", "value": "(loaded 64/250) []int len: 250, cap: 250, [0,...+186 more]", "evaluateName": "big", "variablesReference": 9, "indexedVariables": 250}));
        assert_eq!((a.value.as_str(), a.reference.as_deref(), a.set), ("len: 250, cap: 250, [0,...+186 more]", Some("9/250"), None));
        let e = v(json!({"name": "\"tom\"", "type": "string: demo/calc.Item", "value": "3", "evaluateName": "ages[\"tom\"]", "variablesReference": 0}));
        assert_eq!((e.kind, e.type_.as_str(), e.path.as_deref()), ("entry", "calc.Item", Some("ages[\"tom\"]")));
        let n = v(json!({"name": "next", "type": "*demo/calc.Item", "value": "*demo/calc.Item nil", "evaluateName": "it.next", "variablesReference": 0}));
        assert_eq!((n.value.as_str(), n.set.as_deref()), ("nil", Some("\u{2}\u{1}next")));
        assert!(var(&json!({"name": "len()", "value": "2"}), "field").is_none() && var(&json!({"name": "~r0", "value": "0"}), "local").is_none());
    }

    #[test]
    fn finds_the_enclosing_function() {
        let t: Vec<String> = "package main\n\nfunc main() {\n\tx := 1\n\tgo func() {\n\t\ty := x\n\t\tprint(y)\n\t}()\n\n\tprint(x)\n}\n".lines().map(String::from).collect();
        assert_eq!([3, 6, 9, 2].map(|l| Go.enclosing(&t, l)), [Some(2), Some(4), Some(2), Some(2)]);
    }
}
