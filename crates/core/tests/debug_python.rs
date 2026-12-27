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
const FILES: [(&str, &str); 4] = [("main.py", MAIN), ("lib/__init__.py", ""), ("lib/price.py", LIB), ("child.py", CHILD)];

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
    let d = D::new(&FILES).await;
    // 逐段重组：mklink 会把 / 开头的部分当成选项。
    let cache: PathBuf = Path::new(env!("CARGO_TARGET_TMPDIR")).join("debugpy").components().collect();
    static ONCE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _g = ONCE.lock().await;
    let tools = d.env.eng.data_dir.join("tools").join("debugpy");
    if !cache.is_dir() {
        let config = json!({"name": "app", "type": "python", "program": "child.py"});
        let e = d.env.rpc("run.start", json!({"project": d.id, "config": config, "options": {"debug": true}})).await;
        match e {
            Err(e) => assert_eq!((e.code.as_str(), &e.details.unwrap()["kind"]), ("debuggerMissing", &json!("debugpy"))),
            // 这台机器的 Python 自带 debugpy。
            Ok(_) => return D::new(&FILES).await,
        }
        d.env.ok("run.start", json!({"project": d.id, "config": config, "options": {"debug": true, "installDebugger": true}})).await;
        let end = std::time::Instant::now() + Duration::from_secs(300);
        while d.session().await["phase"] != "ended" {
            assert!(std::time::Instant::now() < end, "{}", d.output().await);
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(d.output().await.contains("child 42"), "{}", d.output().await);
        copy(&tools, &cache.with_extension("tmp"));
        std::fs::rename(cache.with_extension("tmp"), &cache).unwrap();
        return Box::pin(async {
            let d = D::new(&FILES).await;
            link(&cache, &d.env.eng.data_dir.join("tools").join("debugpy"));
            d
        })
        .await;
    }
    link(&cache, &tools);
    d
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
