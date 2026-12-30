//! Python 断点调试，用本机的 Python 跑真实程序。第一次运行要联网下载 debugpy，之后用缓存。
mod common;
use common::debugging::*;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

const MAIN: &str = r#"import subprocess, sys
from lib.price import price


class Order:
    def __init__(self, id, qty):
        self.id = id
        self.qty = qty
        self.tags = ["甲", "b"]
        self.stock = {"x": 1, "y": {"n": 2}}

    def total(self, times):
        r = self.qty * times  # @total
        return r


def main():
    order = Order("A1", 3)  # @first
    s = 0
    for i in range(5):
        s += order.total(i)  # @loop
    print("sum", s, price(2))  # @print
    big = list(range(250))
    text = "字" * 900
    try:
        raise ValueError("no way")
    except ValueError as e:
        print("caught", e)  # @caught
    if len(sys.argv) > 1:
        subprocess.run([sys.executable, "child.py"])  # @spawn
    print("done", len(big), len(text))  # @done


main()
"#;
const LIB: &str = "def price(n):\n    each = 7\n    return n * each  # @price\n";
const CHILD: &str = "n = 40 + 2\nprint(\"child\", n)  # @child\n";
const TABLE: &str = r#"from collections import deque, namedtuple
from dataclasses import dataclass

P = namedtuple("P", "x y")


@dataclass
class Row:
    name: str
    qty: int


class Shy:
    def __str__(self):
        raise ValueError("no")


def main():
    rows = [{"name": f"n{i}", "qty": i, "price": i * 1.5} for i in range(300)]
    rows[1] = {"name": "二\ud800", "qty": None, "tags": ["a", {"b": 1}]}
    nested = [[1, 2], [3, 4, 5]]
    points = (P(1, 2), P(3, 4))
    data = [Row("a", 1), Row("b", 2)]
    mixed = [1, "x", None, Shy(), "字" * 900]
    empty = []
    try:
        import numpy as np
        import pandas as pd
        df = pd.DataFrame({"name": ["a", "b", "c"], "qty": [1, 2, 3], "price": [1.5, None, 2.5]}, index=["r1", "r2", "r3"])
        big = pd.DataFrame(np.arange(3_000_000).reshape(1_000_000, 3), columns=list("abc"))
        wide = np.zeros((2, 500))
    except ImportError:
        pd = None
    print("done")  # @table


main()
"#;
const FILES: [(&str, &str); 5] = [("table.py", TABLE), ("main.py", MAIN), ("lib/__init__.py", ""), ("lib/price.py", LIB), ("child.py", CHILD)];

fn link(from: &Path, to: &Path) {
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(from, to).unwrap();
    #[cfg(windows)]
    assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(to).arg(from).output().unwrap().status.success());
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let t = to.join(e.file_name());
        if e.path().is_dir() {
            copy(&e.path(), &t);
        } else {
            std::fs::copy(e.path(), t).unwrap();
        }
    }
}

/// 准备好 debugpy：没有缓存时走一遍真正的“先询问、再下载”。
async fn project() -> D {
    // 逐段重组：mklink 会把 / 开头的部分当成选项。
    let cache: PathBuf = Path::new(env!("CARGO_TARGET_TMPDIR")).join("debugpy").components().collect();
    static ONCE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _g = ONCE.lock().await;
    let args = |install: bool, id: &str| json!({"project": id, "config": {"name": "app", "type": "python", "program": "child.py"}, "options": {"debug": true, "installDebugger": install}});
    loop {
        let d = D::new(&FILES).await;
        let tools = d.env.eng.data_dir.join("tools").join("debugpy");
        if cache.is_dir() {
            link(&cache, &tools);
        }
        match d.env.rpc("run.start", args(false, &d.id)).await {
            Ok(_) => {
                d.ended().await;
                return d;
            }
            Err(e) => assert_eq!((e.code.as_str(), &e.details.unwrap()["kind"]), ("debuggerMissing", &json!("debugpy"))),
        }
        if cache.is_dir() {
            // 流水线恢复出来的缓存可能只剩空壳，或者是给别的 Python 版本装的。
            std::fs::remove_dir_all(&cache).unwrap();
            continue;
        }
        d.env.ok("run.start", args(true, &d.id)).await;
        let end = std::time::Instant::now() + Duration::from_secs(300);
        while d.session().await["phase"] != "ended" {
            assert!(std::time::Instant::now() < end, "{}", d.output().await);
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(d.output().await.contains("child 42"), "{}", d.output().await);
        copy(&tools, &cache.with_extension("tmp"));
        std::fs::rename(cache.with_extension("tmp"), &cache).unwrap();
    }
}
async fn run(d: &D, args: &[&str]) {
    d.start(json!({"name": "app", "type": "python", "program": "main.py", "args": args})).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn breakpoints_steps_and_values() {
    let d = project().await;
    let first = d.point("main.py", "first", json!({})).await;
    let cond = d.point("main.py", "loop", json!({"condition": "i == 3"})).await;
    d.point("main.py", "print", json!({"log": "f'sum is {s}'"})).await;
    run(&d, &[]).await;

    let a = d.stopped(0).await;
    assert_eq!((a.reason.clone(), a.place().await), (json!({"kind": "breakpoint", "id": first}), ("main.py".into(), d.line("main.py", "first"))));
    a.resume().await;
    let a = d.stopped(a.seq).await;
    assert_eq!(a.reason, json!({"kind": "breakpoint", "id": cond}));
    let v = a.vars().await;
    assert_eq!((&var(&v, "i")["value"], &var(&v, "s")["value"], &var(&v, "i")["kind"]), (&json!("3"), &json!("9"), &json!("local")));
    let order = var(&v, "order");
    assert_eq!((&order["type"], &order["path"]), (&json!("Order"), &json!("order")));
    let f = a.children(order).await;
    assert_eq!(f.len(), 4, "{f:#?}");
    let tags = a.children(var(&f, "tags")).await;
    assert_eq!((&tags[0]["name"], &tags[0]["value"], &tags[0]["path"], &tags[0]["kind"]), (&json!("0"), &json!("'甲'"), &json!("order.tags[0]"), &json!("element")));
    let stock = a.children(var(&f, "stock")).await;
    assert_eq!((&stock[0]["name"], &stock[0]["path"]), (&json!("'x'"), &json!("order.stock['x']")));
    let module = a.children(var(&v, "module")).await;
    let classes = a.children(var(&module, "class")).await;
    var(&classes, "Order");

    assert_eq!(a.eval("order.total(10) + 1").await, "31");
    assert_eq!(a.eval("nope").await, "eval: NameError: name 'nope' is not defined");
    assert!(a.eval("a b").await.starts_with("eval: SyntaxError"));
    assert_eq!(a.eval("1/0").await, "threw: ZeroDivisionError: division by zero");
    assert_eq!(d.env.rpc("debug.evaluate", a.with(json!({"expression": "order.total(1)", "pure": true}))).await.unwrap_err().code, "notPure");
    assert_eq!(d.env.ok("debug.evaluate", a.with(json!({"expression": "order.qty", "pure": true}))).await["value"], "3");
    d.env.ok("debug.setValue", a.with(json!({"target": var(&v, "s")["set"], "expression": "100"}))).await;
    d.env.ok("debug.setValue", a.with(json!({"target": var(&f, "qty")["set"], "expression": "4"}))).await;
    assert_eq!((a.eval("s").await, a.eval("order.qty").await), ("100".into(), "4".into()));

    let a = a.step("into").await;
    let f = a.frames().await;
    assert_eq!((&f[0]["method"], &f[0]["line"], &f[0]["from"], &f[1]["file"]["path"]), (&json!("total"), &json!(d.line("main.py", "total")), &json!(d.line("main.py", "total") - 1), &json!("main.py")));
    let a = a.step("over").await;
    assert_eq!(var(&a.vars().await, "r")["value"], "12");
    let caller = At { frame: 1, thread: a.thread.clone(), reason: Value::Null, s: a.s.clone(), ..a };
    assert_eq!(caller.eval("i").await, "3");
    let a = a.step("out").await;
    assert_eq!(a.place().await.1, d.line("main.py", "loop"));

    d.remove(&cond).await;
    d.point("lib/price.py", "price", json!({})).await;
    a.resume().await;
    let a = d.stopped(a.seq).await;
    assert_eq!((a.place().await.0, a.eval("n * each").await), ("lib/price.py".into(), "14".into()));
    a.go("debug.runTo", json!({"file": d.file("main.py"), "line": d.line("main.py", "done")})).await;
    let a = d.stopped(a.seq).await;
    assert_eq!((a.reason.clone(), a.place().await.1), (json!({"kind": "goto"}), d.line("main.py", "done")));
    let v = a.vars().await;
    let page = a.children(var(&v, "big")).await;
    let more = page.last().unwrap();
    assert_eq!((page.len(), &page[99]["value"], &page[99]["path"], &more["name"]), (101, &json!("99"), &json!("big[99]"), &json!("150 more")), "{more}");
    assert_eq!(a.children(more).await[0]["value"], "100");
    let text = var(&v, "text");
    assert_eq!(text["value"].as_str().unwrap().chars().count(), 501);
    assert_eq!(d.env.ok("debug.text", a.with(json!({"ref": text["long"]}))).await.as_str().unwrap().chars().filter(|c| *c == '字').count(), 900);
    a.resume().await;
    d.ended().await;
    let out = d.output().await;
    assert!(out.contains("main.py:22  sum is 128") && out.contains("done 250 900") && !out.to_lowercase().contains("debugger"), "{out}");
}

#[tokio::test(flavor = "multi_thread")]
async fn exceptions_conditions_and_child_processes() {
    let d = project().await;
    d.env.ok("debug.setException", json!({"project": d.id, "item": {"class": "ValueError", "caught": true, "uncaught": true, "enabled": true}})).await;
    let bad = d.point("main.py", "loop", json!({"condition": "missing.x"})).await;
    let hits = d.point("main.py", "total", json!({"hits": 4})).await;
    d.point("child.py", "child", json!({})).await;
    run(&d, &["child"]).await;
    let a = d.stopped(0).await;
    assert_eq!(a.reason, json!({"kind": "breakpoint", "id": bad, "error": "NameError: name 'missing' is not defined"}));
    d.remove(&bad).await;
    a.resume().await;
    let a = d.stopped(a.seq).await;
    assert_eq!((&a.reason["id"], a.eval("times").await), (&json!(hits), "3".into()));
    d.remove(&hits).await;
    a.resume().await;
    let a = d.stopped(a.seq).await;
    assert_eq!(a.reason, json!({"kind": "exception", "class": "ValueError", "message": "no way", "caught": true}));
    a.resume().await;
    // 子进程里的断点。
    let a = d.stopped(a.seq).await;
    assert_eq!((a.place().await.0, a.eval("n").await), ("child.py".into(), "42".into()));
    let threads = d.env.ok("debug.threads", json!({"session": a.s})).await;
    assert!(threads.as_array().unwrap().iter().any(|t| t["current"] == true && t["name"].as_str().unwrap().contains("child.py [")), "{threads}");
    a.resume().await;
    d.ended().await;
    assert!(d.output().await.contains("done 250 900"), "{}", d.output().await);
}

#[tokio::test(flavor = "multi_thread")]
async fn detach_and_stop() {
    let d = project().await;
    d.point("main.py", "first", json!({})).await;
    run(&d, &[]).await;
    let a = d.stopped(0).await;
    d.env.ok("debug.detach", json!({"session": a.s})).await;
    d.wait("output", async || d.output().await.contains("done 250 900").then_some(())).await;
    // 停在断点上时点停止。
    run(&d, &[]).await;
    d.stopped(0).await;
    let run = d.env.ok("run.list", json!({"project": d.id})).await["sessions"].as_array().unwrap().last().unwrap()["id"].clone();
    d.env.ok("run.stop", json!({"session": run})).await;
    d.ended().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn values_as_tables() {
    let d = project().await;
    d.point("table.py", "table", json!({})).await;
    d.start(json!({"name": "app", "type": "python", "program": "table.py"})).await;
    let a = d.stopped(0).await;
    let v = a.vars().await;
    assert_eq!(["rows", "nested", "points", "data", "mixed"].map(|n| var(&v, n)["table"] == true), [true; 5]);
    assert!(var(&v, "empty")["table"].is_null() && var(&v, "pd")["table"].is_null());

    // 字典列表：各项的键合起来是列，缺的空着。
    let t = a.table("rows", 0, 2).await;
    assert!(t.is_object(), "{t}");
    assert_eq!((&t["type"], &t["total"], &t["width"]), (&json!("list"), &json!(300), &json!(4)));
    assert_eq!((&t["columns"], &t["numeric"], &t["index"]), (&json!(["name", "qty", "price", "tags"]), &json!([false, true, true, false]), &json!(["0", "1"])));
    assert_eq!(t["rows"], json!([["n0", "0", "0.0", ""], ["二?", "None", "", "['a', {'b': 1}]"]]));
    let t = a.table("rows  # 注释", 299, 100).await;
    assert_eq!((&t["index"], &t["rows"]), (&json!(["299"]), &json!([["n299", "299", "448.5", ""]])));
    assert_eq!(a.table("[r for r in rows if r['qty'] and r['qty'] > 297]", 0, 9).await["total"], 2);

    assert_eq!(a.table("nested", 0, 9).await["rows"], json!([["1", "2", ""], ["3", "4", "5"]]));
    let t = a.table("points", 0, 9).await;
    assert_eq!((&t["columns"], &t["rows"]), (&json!(["x", "y"]), &json!([["1", "2"], ["3", "4"]])));
    assert_eq!(a.table("data", 1, 9).await["rows"], json!([["b", "2"]]));
    let t = a.table("mixed", 0, 9).await;
    assert_eq!((&t["columns"], &t["rows"][2], &t["rows"][3]), (&json!(["value"]), &json!(["None"]), &json!(["<ValueError>"])));
    assert_eq!(t["rows"][4][0].as_str().unwrap().chars().count(), 301);
    let t = a.table("{'a': 1, 'b': 2}", 1, 9).await;
    assert_eq!((&t["index"], &t["rows"], &t["total"]), (&json!(["b"]), &json!([["2"]]), &json!(2)));
    assert_eq!(a.table("deque([7, 8, 9])", 1, 1).await["rows"], json!([["8"]]));
    assert_eq!(a.table("empty", 0, 9).await["total"], 0);
    assert_eq!(a.table("'text'", 0, 9).await, "notTable: str");
    assert_eq!(a.table("nope", 0, 9).await, "eval: NameError: name 'nope' is not defined");
    // 表达式只执行一次，翻页取的是同一个值；出错的也不再执行第二遍。
    let t = a.table("[len(rows.append({}) or rows)] * 300", 0, 2).await;
    assert_eq!((&t["rows"], &t["total"]), (&json!([["301"], ["301"]]), &json!(300)));
    assert_eq!(a.page(&t, 298, 9).await["rows"], json!([["301"], ["301"]]));
    assert_eq!(a.table("(rows.append({}), nope)", 0, 9).await, "eval: NameError: name 'nope' is not defined");
    assert_eq!(a.eval("len(rows)").await, "302");
    // 同时看两份，各翻各的；关掉就放掉。
    let u = a.table("[1, 2, 3]", 0, 1).await;
    assert_eq!((&a.page(&u, 1, 1).await["rows"], &a.page(&t, 0, 1).await["rows"]), (&json!([["2"]]), &json!([["301"]])));
    let held = async || a.eval("len(__import__('sys').modules['_pydevd_bundle']._peekide_held)").await;
    a.drop_table(&t).await;
    assert_eq!((a.page(&t, 0, 1).await, a.page(&u, 2, 1).await["rows"].clone()), (json!("threw"), json!([["3"]])));
    a.drop_table(&u).await;
    a.table("'text'", 0, 9).await;
    // 前面几张没有关，留到下一次停下。
    let left = held().await;
    a.drop_table(&a.table("[1]", 0, 1).await).await;
    assert_eq!(held().await, left);
    // 用户的程序里没有多出东西。
    assert_eq!((a.eval("'table' in dir()").await, a.eval("'reprlib' in globals()").await), ("False".into(), "False".into()));

    // 流水线的 Python 没有 pandas；装了的机器上一并核对。
    if a.eval("pd is None").await == "True" {
        return a.resume().await;
    }
    assert_eq!(["df", "wide"].map(|n| var(&v, n)["table"] == true), [true; 2]);
    let t = a.table("df", 0, 9).await;
    assert_eq!((&t["columns"], &t["numeric"], &t["index"]), (&json!(["name", "qty", "price"]), &json!([false, true, true]), &json!(["r1", "r2", "r3"])));
    assert_eq!((&t["type"], &t["rows"][1]), (&json!("DataFrame"), &json!(["b", "2", "nan"])));
    assert_eq!(a.table("df[df.qty > 2]", 0, 9).await["index"], json!(["r3"]));
    let t = a.table("df.qty", 1, 1).await;
    assert_eq!((&t["columns"], &t["index"], &t["rows"]), (&json!(["qty"]), &json!(["r2"]), &json!([["2"]])));
    assert_eq!(a.table("df.index", 0, 1).await["rows"], json!([["r1"]]));
    let began = std::time::Instant::now();
    let t = a.table("big", 999_998, 100).await;
    assert_eq!((&t["total"], &t["index"], &t["rows"][1]), (&json!(1_000_000), &json!(["999998", "999999"]), &json!(["2999997", "2999998", "2999999"])));
    assert!(began.elapsed() < Duration::from_secs(2), "{:?}", began.elapsed());
    let t = a.table("wide", 0, 1).await;
    assert_eq!((&t["width"], t["columns"].as_array().unwrap().len(), t["rows"][0].as_array().unwrap().len()), (&json!(500), 200, 200));
    assert_eq!(a.table("np.zeros((2, 2, 2))", 0, 1).await, "notTable: (2, 2, 2)");
    a.resume().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn runs_on_while_its_project_is_away() {
    let d = project().await;
    std::fs::write(d.dir.join("loop.py"), "import time\nfor i in range(3000):\n    with open('ticks.txt', 'a') as f:\n        f.write('x')  # @tick\n    time.sleep(0.05)\n").unwrap();
    d.point("loop.py", "tick", json!({})).await;
    d.start(json!({"name": "loop", "type": "python", "program": "loop.py"})).await;
    d.leave_and_return().await;
}

/// 刚点了调试、调试器还没连上就去看别的项目：程序照常跑，回来之后断点管用。
#[tokio::test(flavor = "multi_thread")]
async fn leaving_before_the_debugger_connects() {
    let d = project().await;
    std::fs::write(d.dir.join("loop.py"), "import time\nfor i in range(3000):\n    with open('ticks.txt', 'a') as f:\n        f.write('x')  # @tick\n    time.sleep(0.05)\n").unwrap();
    d.point("loop.py", "tick", json!({})).await;
    d.start(json!({"name": "loop", "type": "python", "program": "loop.py"})).await;
    d.env.ok("project.close", json!({"project": d.id, "keepTerminals": true})).await;
    let ticks = || std::fs::metadata(d.dir.join("ticks.txt")).map_or(0, |m| m.len());
    let end = std::time::Instant::now() + Duration::from_secs(40);
    while ticks() < 5 {
        assert!(std::time::Instant::now() < end, "程序没有跑起来");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    d.env.ok("project.open", json!({"path": d.dir})).await;
    d.stopped(0).await;
    let run = d.env.ok("run.list", json!({"project": d.id})).await["sessions"].as_array().unwrap().last().unwrap()["id"].clone();
    d.env.ok("run.stop", json!({"session": run, "force": true})).await;
}
