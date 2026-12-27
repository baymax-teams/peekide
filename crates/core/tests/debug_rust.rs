//! Rust 断点调试，用本机的 cargo 编译并跑真实程序。第一次运行要下载 CodeLLDB，之后用缓存。
mod common;
use common::debugging::*;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const MAIN: &str = r#"use demo::{total, Item};
use std::collections::HashMap;
use std::io::BufRead;

#[derive(Debug)]
#[allow(dead_code)]
enum Shape {
    Circle(f64),
    Rect { w: u32, h: u32 },
    Empty,
}

fn work(n: i32) -> i32 {
    let sq = n * n;
    sq + 1 // @work
}

fn main() {
    let items = vec![Item::new("苹果", 1.5), Item::new("pear", 2.0)];
    let ages = HashMap::from([("tom".to_string(), 3)]); // @ages
    let shapes = [Shape::Circle(1.5), Shape::Rect { w: 2, h: 3 }, Shape::Empty];
    let some: Option<i32> = Some(5);
    let mut big = vec![0u8; 250];
    big[120] = 7;
    let text = "字".repeat(900);
    let mut count = 1;
    let ok = false;
    let sum = total(&items);
    count += 1;
    println!("total {sum} {count} {ok} {ages:?} {shapes:?} {some:?} {} {}", big.len(), text.len()); // @print
    let all: Vec<_> = (0..3).map(|i| std::thread::spawn(move || work(i))).collect();
    let done: i32 = all.into_iter().map(|t| t.join().unwrap()).sum();
    match std::env::args().skip(1).collect::<Vec<_>>().join(" ").as_str() {
        "read me" => println!("read {}", std::io::stdin().lock().lines().next().unwrap().unwrap()),
        "panic" => println!("{}", items[count + 5].name), // @panic
        "wait" => {
            println!("at work");
            for i in 0..600 {
                pause(i); // @wait
            }
        }
        "trap" => {
            trap();
            println!("at work");
            while !ASKED.load(std::sync::atomic::Ordering::Relaxed) {
                pause(0);
            }
            println!("bye");
        }
        _ => {}
    }
    eprintln!("to stderr {:?} {done}", std::env::var("NO_COLOR")); // @end
    std::process::exit(3);
}

static ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(unix)]
fn trap() {
    extern "C" fn on(_: i32) {
        ASKED.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    extern "C" {
        fn signal(signal: i32, handler: extern "C" fn(i32)) -> usize;
    }
    unsafe { signal(2, on) };
}
#[cfg(windows)]
fn trap() {
    unsafe extern "system" fn on(_: u32) -> i32 {
        ASKED.store(true, std::sync::atomic::Ordering::Relaxed);
        1
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn SetConsoleCtrlHandler(handler: unsafe extern "system" fn(u32) -> i32, add: i32) -> i32;
    }
    unsafe { SetConsoleCtrlHandler(on, 1) };
}

fn pause(_: i32) {
    std::thread::sleep(std::time::Duration::from_millis(100));
}
"#;
const LIB: &str = r#"pub struct Item {
    pub name: String,
    pub price: f64,
    pub tags: Vec<&'static str>,
}

impl Item {
    pub fn new(name: &str, price: f64) -> Self {
        Item { name: name.into(), price, tags: vec!["x", "y"] }
    }
}

pub fn total(items: &[Item]) -> f64 {
    let mut sum = 0.0;
    for (n, it) in items.iter().enumerate() {
        let part = it.price * (n as f64 + 1.0); // @part
        sum += part; // @sum
    }
    sum
}

#[cfg(test)]
mod tests {
    #[test]
    fn adds_up() {
        let got = super::total(&[super::Item::new("a", 1.0), super::Item::new("b", 2.0)]);
        assert_eq!(got, 5.0); // @got
    }
    #[test]
    fn other() {
        panic!("must not run");
    }
}
"#;
const FILES: [(&str, &str); 4] = [
    ("app/Cargo.toml", "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\ndefault-run = \"demo\"\n[workspace]\n"),
    ("app/src/main.rs", MAIN),
    ("app/src/lib.rs", LIB),
    ("app/src/bin/hello.rs", "fn main() {\n    println!(\"hello\");\n}\n"),
];

fn link(from: &Path, to: &Path) {
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(from, to).unwrap();
    #[cfg(windows)]
    assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(to).arg(from).output().unwrap().status.success());
}

/// 准备好 CodeLLDB：没有缓存时走一遍真正的“先询问、再下载”。这个平台没有它时返回 None。
async fn project() -> Option<D> {
    let cache: PathBuf = Path::new(env!("CARGO_TARGET_TMPDIR")).join("codelldb").components().collect();
    static ONCE: tokio::sync::Mutex<bool> = tokio::sync::Mutex::const_new(false);
    let mut warm = ONCE.lock().await;
    std::fs::create_dir_all(&cache).unwrap();
    let d = D::new(&FILES).await;
    link(&cache, &d.env.eng.data_dir.join("tools").join("codelldb"));
    if *warm {
        return Some(d);
    }
    let args = |install: bool| json!({"project": d.id, "config": {"name": "hello", "type": "cargo", "bin": "hello", "cwd": "app"}, "options": {"debug": true, "installDebugger": install}});
    if let Err(e) = d.env.rpc("run.start", args(false)).await {
        if cfg!(all(windows, target_arch = "aarch64")) {
            assert_eq!(e.code, "noDebugger");
            return None;
        }
        assert_eq!((e.code.as_str(), &e.details.unwrap()["kind"]), ("debuggerMissing", &json!("codelldb")));
        d.env.ok("run.start", args(true)).await;
    }
    let end = Instant::now() + Duration::from_secs(600);
    while !d.output().await.contains("\nhello") {
        let l = d.env.ok("run.list", json!({"project": d.id})).await;
        assert!(l["sessions"][0]["error"].is_null() && Instant::now() < end, "{} {}", d.session().await, d.output().await);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    d.ended().await;
    *warm = true;
    Some(d)
}
async fn run(d: &D, args: &[&str], terminal: bool) {
    d.start(json!({"name": "app", "type": "cargo", "cwd": "app", "args": args, "terminal": terminal})).await;
}
async fn last(d: &D) -> Value {
    d.env.ok("run.list", json!({"project": d.id})).await["sessions"].as_array().unwrap().last().unwrap().clone()
}
async fn exit(d: &D) -> Value {
    d.wait("exit", async || Some(last(d).await).filter(|s| s["phase"] == "exited")).await["exitCode"].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn breakpoints_steps_and_values() {
    let Some(d) = project().await else { return };
    let ages = d.point("app/src/main.rs", "ages", json!({})).await;
    let cond = d.point("app/src/lib.rs", "part", json!({"condition": "n == 1"})).await;
    d.point("app/src/main.rs", "end", json!({"log": "sum"})).await;
    run(&d, &["read", "me"], false).await;

    let a = d.stopped(0).await;
    assert_eq!((a.reason.clone(), a.place().await), (json!({"kind": "breakpoint", "id": ages}), ("app/src/main.rs".into(), d.line("app/src/main.rs", "ages"))));
    a.resume().await;
    let a = d.stopped(a.seq).await;
    assert_eq!(a.reason, json!({"kind": "breakpoint", "id": cond}));
    let f = a.frames().await;
    assert_eq!((&f[0]["class"], &f[0]["method"], &f[0]["line"], &f[0]["from"]), (&json!("demo"), &json!("total"), &json!(d.line("app/src/lib.rs", "part")), &json!(d.line("app/src/lib.rs", "part") - 3)));
    assert_eq!((&f[1]["class"], &f[1]["method"], &f[1]["file"]["path"], &f[2]["file"]), (&json!("demo"), &json!("main"), &json!("app/src/main.rs"), &Value::Null));
    let v = a.vars().await;
    assert_eq!((&var(&v, "n")["value"], &var(&v, "sum")["value"], &var(&v, "sum")["type"]), (&json!("1"), &json!("1.5"), &json!("f64")));
    assert_eq!((&var(&v, "items")["type"], &var(&v, "it")["type"], &var(&v, "it")["path"], &var(&v, "it")["set"]), (&json!("&[Item]"), &json!("&Item"), &json!("it"), &Value::Null));
    let items = a.children(var(&v, "items")).await;
    assert_eq!((items.len(), &items[0]["name"], &items[0]["kind"], &items[0]["path"]), (2, &json!("0"), &json!("element"), &json!("items[0]")), "{items:#?}");
    let apple = a.children(&items[0]).await;
    assert_eq!((&var(&apple, "name")["value"], &var(&apple, "name")["type"], &var(&apple, "tags")["type"], &var(&apple, "name")["path"]), (&json!("\"苹果\""), &json!("String"), &json!("Vec<&str>"), &json!("items[0].name")));

    assert_eq!((a.eval("it.price * 2 + 1").await, a.eval("items.len()").await, a.eval("items[1].name").await), ("5".into(), "2".into(), "\"pear\"".into()));
    assert_eq!(a.eval("nope").await, "eval: cannot find value `nope` in this scope");
    assert!(a.eval("items.iter()").await.starts_with("eval: Only variables"), "{}", a.eval("items.iter()").await);
    // 这种写法会绕到让 CodeLLDB 崩溃的求值器。
    assert!(a.eval("/nat nope").await.starts_with("eval: "));
    assert_eq!(d.env.rpc("debug.evaluate", a.with(json!({"expression": "items.len()", "pure": true}))).await.unwrap_err().code, "notPure");
    d.env.ok("debug.setValue", a.with(json!({"target": var(&v, "sum")["set"], "expression": "it.price * 50"}))).await;
    assert_eq!(a.eval("sum").await, "100");
    a.eval("sum += 100").await;
    assert_eq!((a.eval("sum").await, a.eval("items[1].price = 4").await, a.eval("it.price").await), ("200".into(), "4".into(), "4".into()));
    assert!(a.eval("it.name = 3").await.starts_with("eval: "));

    let a = a.step("over").await;
    assert_eq!((a.reason.clone(), a.place().await.1, a.eval("part").await), (json!({"kind": "step"}), d.line("app/src/lib.rs", "sum"), "8".into()));
    let caller = At { frame: 1, thread: a.thread.clone(), reason: Value::Null, s: a.s.clone(), ..a };
    assert_eq!(caller.eval("some").await, "Some(5)");
    let a = a.step("out").await;
    assert_eq!(a.place().await.0, "app/src/main.rs");
    a.go("debug.runTo", json!({"file": d.file("app/src/main.rs"), "line": d.line("app/src/main.rs", "print")})).await;
    let a = d.stopped(a.seq).await;
    assert_eq!((a.reason.clone(), a.place().await.1), (json!({"kind": "goto"}), d.line("app/src/main.rs", "print")));
    let v = a.vars().await;
    let shapes = a.children(var(&v, "shapes")).await;
    assert_eq!(shapes.iter().map(|s| s["value"].as_str().unwrap()).collect::<Vec<_>>(), ["Circle(1.5)", "Rect{w:2, h:3}", "Empty"]);
    assert_eq!((&var(&v, "shapes")["type"], &var(&v, "some")["type"], &var(&v, "ages")["type"]), (&json!("[Shape; 3]"), &json!("Option<i32>"), &json!("HashMap<String, i32>")));
    assert_eq!(a.children(var(&v, "ages")).await[0]["value"], "(\"tom\", 3)");
    // 还没执行到的变量不列出来。
    assert!(!v.iter().any(|v| v["name"] == "done"), "{v:#?}");
    let page = a.children(var(&v, "big")).await;
    let more = page.last().unwrap();
    assert_eq!((page.len(), &page[99]["path"], &more["name"]), (101, &json!("big[99]"), &json!("150 more")));
    let next = a.children(more).await;
    assert_eq!((next.len(), &next[20]["name"], &next[20]["value"], &next[20]["type"]), (101, &json!("120"), &json!("7"), &json!("u8")));
    assert_eq!(a.children(next.last().unwrap()).await.len(), 50);
    let text = var(&v, "text");
    assert_eq!(d.env.ok("debug.text", a.with(json!({"ref": text["long"]}))).await.as_str().unwrap().chars().filter(|c| *c == '字').count(), 900);
    d.env.ok("debug.setValue", a.with(json!({"target": var(&v, "ok")["set"], "expression": "true"}))).await;
    a.resume().await;
    d.env.ok("run.write", json!({"session": last(&d).await["id"], "data": "你好\n"})).await;
    d.ended().await;
    assert_eq!(exit(&d).await, 3);
    let out = d.output().await;
    let line = d.line("app/src/main.rs", "end") + 1;
    assert!(out.contains(&format!("main.rs:{line}  208")) && out.contains("total 208 2 true") && out.contains("read 你好") && out.contains("to stderr Ok(\"1\") 8"), "{out}");
    assert!(!out.contains("(Python)") && !out.contains("ERROR"), "{out}");
}

#[tokio::test(flavor = "multi_thread")]
async fn conditions_threads_and_panics() {
    let Some(d) = project().await else { return };
    let bad = d.point("app/src/lib.rs", "part", json!({"condition": "missing > 1"})).await;
    let hits = d.point("app/src/lib.rs", "sum", json!({"hits": 2})).await;
    let work = d.point("app/src/main.rs", "work", json!({"condition": "n == 2"})).await;
    d.env.ok("debug.setException", json!({"project": d.id, "item": {"class": "", "caught": false, "uncaught": true, "enabled": true}})).await;
    run(&d, &["panic"], false).await;
    let a = d.stopped(0).await;
    assert_eq!(a.reason, json!({"kind": "breakpoint", "id": bad, "error": "cannot find value `missing` in this scope"}));
    d.remove(&bad).await;
    a.resume().await;
    let a = d.stopped(a.seq).await;
    assert_eq!((&a.reason["id"], a.eval("n").await), (&json!(hits), "1".into()));
    a.resume().await;
    let a = d.stopped(a.seq).await;
    assert_eq!((&a.reason["id"], a.eval("sq").await), (&json!(work), "4".into()));
    let threads = d.env.ok("debug.threads", json!({"session": a.s})).await;
    assert!(threads.as_array().unwrap().len() >= 2 && threads.as_array().unwrap().iter().filter(|t| t["current"] == true).count() == 1, "{threads}");
    a.resume().await;
    let a = d.stopped(a.seq).await;
    assert_eq!(a.reason, json!({"kind": "exception", "class": "panic", "message": "index out of bounds: the len is 2 but the index is 7", "caught": false}));
    let f = a.frames().await;
    assert_eq!(f.iter().find(|f| !f["file"].is_null()).unwrap()["line"], d.line("app/src/main.rs", "panic"));
    a.resume().await;
    d.ended().await;
    assert_eq!(exit(&d).await, 101);
}

/// 许多线程同时到达一个条件断点：停下来看到的必须是条件成立的那个线程。
/// LLDB 22 在 Windows 上处理不好同时到达，约两三成会漏停，所以那里不测。
#[tokio::test(flavor = "multi_thread")]
#[cfg_attr(windows, ignore = "LLDB on Windows loses breakpoints when several threads arrive together")]
async fn the_right_thread_is_shown() {
    let Some(d) = project().await else { return };
    let text = "fn step(n: usize, all: &std::sync::Barrier) -> usize {\n    let sq = n * n;\n    all.wait();\n    sq + 1 // @step\n}\n\nfn main() {\n    let all = std::sync::Barrier::new(12);\n    std::thread::scope(|s| {\n        for n in 0..12 {\n            let all = &all;\n            s.spawn(move || step(n, all));\n        }\n    });\n}\n";
    std::fs::write(d.dir.join("app").join("src").join("bin").join("many.rs"), text).unwrap();
    d.point("app/src/bin/many.rs", "step", json!({"condition": "n == 7"})).await;
    for _ in 0..3 {
        d.start(json!({"name": "many", "type": "cargo", "cwd": "app", "bin": "many"})).await;
        let a = d.stopped(0).await;
        assert_eq!((a.eval("n").await, a.eval("sq").await), ("7".into(), "49".into()));
        a.resume().await;
        d.ended().await;
        assert_eq!(exit(&d).await, 0);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn detach_pause_and_stop() {
    let Some(d) = project().await else { return };
    let first = d.point("app/src/main.rs", "ages", json!({})).await;
    let second = d.point("app/src/main.rs", "print", json!({})).await;
    run(&d, &[], true).await;
    let a = d.stopped(0).await;
    d.env.ok("debug.detach", json!({"session": a.s})).await;
    assert_eq!(exit(&d).await, 3);
    assert!(d.output().await.contains("to stderr"), "{}", d.output().await);

    d.remove(&first).await;
    d.remove(&second).await;
    run(&d, &["wait"], false).await;
    d.wait("at work", async || d.output().await.contains("at work").then_some(())).await;
    d.env.ok("debug.pause", json!({"session": d.session().await["id"]})).await;
    let a = d.stopped(0).await;
    assert_eq!(a.reason, json!({"kind": "pause"}));
    let f = a.frames().await;
    assert!(f.iter().any(|f| f["file"]["path"] == "app/src/main.rs"), "{f:#?}");
    // 运行时加的断点马上生效。
    let wait = d.point("app/src/main.rs", "wait", json!({})).await;
    a.resume().await;
    let a = d.stopped(a.seq).await;
    assert_eq!(a.reason, json!({"kind": "breakpoint", "id": wait}));
    let t = Instant::now();
    d.env.ok("run.stop", json!({"session": last(&d).await["id"]})).await;
    d.ended().await;
    exit(&d).await;
    // 程序没有自己处理中断信号，收到就结束，不用等到强制。
    assert!(t.elapsed() < Duration::from_secs(8), "{:?} {}", t.elapsed(), d.output().await);
}

/// 程序自己处理中断信号时，要给它机会收尾；在普通控制台和终端里都一样。
#[tokio::test(flavor = "multi_thread")]
async fn asks_the_program_to_exit() {
    let Some(d) = project().await else { return };
    for terminal in [false, true] {
        run(&d, &["trap"], terminal).await;
        d.wait("at work", async || d.output().await.contains("at work").then_some(())).await;
        d.env.ok("run.stop", json!({"session": last(&d).await["id"]})).await;
        exit(&d).await;
        assert!(d.output().await.contains("bye"), "terminal {terminal}: {}", d.output().await);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn single_test() {
    let Some(d) = project().await else { return };
    let g = d.env.ok("run.gutter", json!({"project": d.id, "file": d.file("app/src/lib.rs"), "text": LIB})).await;
    let c = g.as_array().unwrap().iter().find(|x| x["config"]["name"] == "adds_up").unwrap()["config"].clone();
    let got = d.point("app/src/lib.rs", "got", json!({})).await;
    d.start(c).await;
    let a = d.stopped(0).await;
    assert_eq!((a.reason.clone(), a.eval("got").await), (json!({"kind": "breakpoint", "id": got}), "5".into()));
    a.resume().await;
    d.ended().await;
    assert_eq!(exit(&d).await, 0);
    assert!(d.output().await.contains("1 passed; 0 failed"), "{}", d.output().await);
}
