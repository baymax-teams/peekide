//! Python：经由 debugpy（微软官方的调试器）用 DAP 协议调试，会话见 [`super::dap`]。
//!
//! 子进程（自动重载、multiprocessing）启动时由 debugpy 通知，随即另开一条连接。
pub mod setup;

use super::dap::{self, assignment, filled, log_message, outer, short, Conn, Dialect, Opening, Scope, Session};
use super::points::Breakpoint;
use super::session::{Fut, Lang, Origin, Reason, Rows, Var, TABLE_COLUMNS};
use crate::engine::Engine;
use crate::error::{Result, RpcError};
use serde_json::{json, Value as Json};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::Arc;

pub fn start(eng: &Arc<Engine>, project: &str, origin: Option<Origin>, title: String, host: String, port: u16) -> Arc<Session> {
    let open = Opening { command: "attach", args: json!({"justMyCode": true, "subProcess": true, "connect": {"host": host, "port": port}}) };
    dap::start(eng, project, origin, title, host, port, Arc::new(Python), open)
}

/// 把用户写的表达式包起来：出错时不抛出，而是按 `failed` 处理。只用表达式语法，任何版本都能用。
fn guarded(expression: &str, result: &str, failed: &str) -> String {
    let hex: String = expression.trim().bytes().map(|b| format!("{b:02x}")).collect();
    format!("(lambda d: (exec(\"try:\\n r = {result}(eval(bytes.fromhex('{hex}').decode(), g, l))\\nexcept Exception as e:\\n r = {failed}\", d), d['r'])[1])(dict(g=globals(), l=locals()))")
}
/// 在 `table.py` 的函数中间执行一句：它们在自己的命名空间 `g` 里定义，不进用户的程序。`x` 是表达式的值，它单独占一行，结尾有注释也不碍事。
fn with_table(run: &str, x: &str) -> String {
    let hex: String = include_str!("table.py").bytes().map(|b| format!("{b:02x}")).collect();
    format!("(lambda x, g: (exec(bytes.fromhex('{hex}').decode(), g), {run})[1])((\n{x}\n), {{}})")
}
/// 留着的值的编号：第几次停下、第几个。
fn kept(id: &str) -> Result<(u64, u64)> {
    id.split_once('.').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))).ok_or_else(|| RpcError::invalid("Bad reference"))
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
    let plain = if index { name.trim_start_matches('0') } else { name };
    let (value, cut) = short(value);
    let read_only = v["presentationHint"]["attributes"].as_array().is_some_and(|a| a.iter().any(|a| a == "readOnly"));
    Some(Var {
        name: if plain.is_empty() { "0".into() } else { plain.into() },
        type_: type_.into(),
        value,
        kind: if index { "element" } else { kind },
        reference,
        set: path.clone().filter(|_| !read_only),
        long: path.clone().filter(|_| cut),
        table: path.is_some() && matches!(type_, "DataFrame" | "Series" | "ndarray" | "list" | "tuple" | "deque") && !matches!(get("value"), "[]" | "()"),
        path,
        ..Default::default()
    })
}

struct Python;

impl Dialect for Python {
    fn lang(&self) -> Lang {
        Lang::Python
    }
    fn adapter(&self) -> &'static str {
        "debugpy"
    }
    fn wrong(&self) -> RpcError {
        RpcError::new("notPython", "The port does not answer as a debugpy port")
    }

    fn request(&self, b: &Breakpoint) -> Json {
        let mut v = json!({"line": b.line + 1});
        if let Some(c) = filled(&b.condition) {
            // 条件出错时停下来说明，不悄悄跳过。
            v["condition"] = json!(guarded(c, "bool", "True"));
        }
        if let Some(h) = b.hits {
            v["hitCondition"] = json!(format!(">= {h}"));
        }
        if let Some(l) = filled(&b.log) {
            v["logMessage"] = json!(log_message(b, &format!("{{{}}}", guarded(l, "str", "'(' + str(e) + ')'"))));
        }
        v
    }
    fn exceptions<'a>(&'a self, c: &'a Conn, caught: bool, uncaught: bool) -> Fut<'a, ()> {
        Box::pin(async move {
            let mut filters = vec![];
            filters.extend(caught.then_some("raised"));
            filters.extend(uncaught.then_some("uncaught"));
            c.dap.call("setExceptionBreakpoints", json!({"filters": filters})).await.map(drop)
        })
    }
    fn reason<'a>(&'a self, s: &'a Session, c: &'a Conn, tid: u64, b: &'a Json, mine: Option<Breakpoint>) -> Fut<'a, Option<Reason>> {
        Box::pin(async move {
            Ok(Some(match b["reason"].as_str().unwrap_or_default() {
                "exception" => {
                    let x = c.dap.call("exceptionInfo", json!({"threadId": tid})).await?;
                    let class = x["exceptionId"].as_str().unwrap_or("Exception").to_string();
                    let caught = x["breakMode"] == "always";
                    if !s.wants(&[&class, class.rsplit('.').next().unwrap_or(&class)], caught)? {
                        return Ok(None);
                    }
                    Reason::Exception { message: x["description"].as_str().unwrap_or_default().into(), caught, class }
                }
                "step" => Reason::Step,
                "pause" => Reason::Pause,
                _ => match mine {
                    Some(b) => {
                        // 条件已由程序判断过；停下来可能是因为它出错了，要说明。
                        let error = match filled(&b.condition) {
                            Some(e) => c.evaluate(c.frame(tid, 0).await?, e, "watch").await.err().map(|e| last_line(e, "threw").message),
                            None => None,
                        };
                        Reason::Breakpoint { id: b.id, error }
                    }
                    None => Reason::Goto,
                },
            }))
        })
    }

    fn var(&self, v: &Json, kind: &'static str) -> Option<Var> {
        var(v, kind)
    }
    fn scope(&self, name: &str) -> Scope {
        match name {
            "Locals" => Scope::List,
            "Globals" => Scope::Group("module".into()),
            _ => Scope::Skip,
        }
    }
    fn library(&self, p: &Path) -> bool {
        p.components().any(|c| matches!(c.as_os_str().to_str(), Some("site-packages" | "dist-packages")))
    }
    fn place(&self, name: &str, file: Option<&str>) -> (String, String) {
        (file.unwrap_or_default().trim_end_matches(".py").into(), name.into())
    }
    /// 不在函数里的是模块顶层，从第一行算起。
    fn enclosing(&self, lines: &[String], line: usize) -> Option<usize> {
        lines.get(line)?;
        Some(outer(lines, line, "#", |t| t.starts_with("def ") || t.starts_with("async def ")).unwrap_or(0))
    }

    fn evaluate<'a>(&'a self, c: &'a Conn, frame: i64, e: &'a str) -> Fut<'a, Json> {
        Box::pin(async move { c.evaluate(frame, e, if assignment(e).is_some() { "repl" } else { "watch" }).await.map_err(|e| last_line(e, "threw")) })
    }
    fn table<'a>(&'a self, c: &'a Conn, frame: i64, stop: u64, of: Rows<'a>, from: usize, count: usize) -> Fut<'a, (String, String)> {
        Box::pin(async move {
            static SEQ: AtomicU64 = AtomicU64::new(1);
            let (stop, n) = match of {
                // 先算好留着：这一步出错，说明的写法与平常求值一样，也不必为此再执行一遍。
                Rows::Of(e) => {
                    let n = SEQ.fetch_add(1, Relaxed);
                    c.evaluate(frame, &with_table(&format!("g['hold'](x, {stop}, {n})"), e), "watch").await.map_err(|e| last_line(e, "threw"))?;
                    (stop, n)
                }
                Rows::Kept(id) => kept(id)?,
            };
            // 只有这种方式给出完整的文字；出错时报错也当成结果给回来。
            let r = c.evaluate(frame, &with_table(&format!("g['Raw'](g['table'](g['held']()[{stop}, {n}], {from}, {count}, {TABLE_COLUMNS}))"), "None"), "clipboard").await?;
            let text = r["result"].as_str().unwrap_or_default();
            if !text.starts_with('{') {
                return Err(RpcError::new("threw", text));
            }
            Ok((text.to_string(), format!("{stop}.{n}")))
        })
    }
    fn drop_table<'a>(&'a self, c: &'a Conn, frame: i64, id: &'a str) -> Fut<'a, ()> {
        Box::pin(async move {
            let (stop, n) = kept(id)?;
            c.evaluate(frame, &with_table(&format!("g['held']().pop(({stop}, {n}), None)"), "None"), "watch").await?;
            Ok(())
        })
    }
    fn assign<'a>(&'a self, c: &'a Conn, frame: i64, target: &'a str, expression: &'a str) -> Fut<'a, Json> {
        Box::pin(async move { c.dap.call("setExpression", json!({"expression": target, "value": expression, "frameId": frame})).await.map_err(|e| last_line(e, "threw")) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_enclosing_function() {
        let t: Vec<String> = "import a\n\nclass A:\n    def f(self):\n        if x:\n\n            y()\n# note\n        return 1\nz = 2\n".lines().map(String::from).collect();
        assert_eq!([6, 8, 3, 9].map(|l| Python.enclosing(&t, l)), [Some(3), Some(3), Some(3), Some(0)]);
    }
}
