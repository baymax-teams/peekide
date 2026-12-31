//! Go 断点调试，用本机的 Go 跑真实程序。第一次运行要联网编译 Delve，之后用缓存。没有 Go 时跳过。
mod common;
use common::{debugging::*, Outside};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const MAIN: &str = r#"package main

import (
	"bufio"
	"fmt"
	"os"
	"os/signal"
	"strings"
	"sync"
	"time"

	"demo/calc"
)

func work(n int, wg *sync.WaitGroup) {
	defer wg.Done()
	sq := n * n // @work
	_ = sq
}

func main() {
	items := []calc.Item{{Name: "苹果", Price: 1.5, Tags: []string{"x", "y"}}, {Name: "pear", Price: 2}}
	ages := map[string]int{"tom": 3} // @ages
	big := make([]int, 250)
	big[120] = 7
	text := strings.Repeat("字", 900)
	total := calc.Sum(items)
	fmt.Println("total", total, len(ages), len(big), len(text)) // @print
	var wg sync.WaitGroup
	for i := 0; i < 3; i++ {
		wg.Add(1)
		go work(i, &wg)
	}
	wg.Wait()
	mode := strings.Join(os.Args[1:], " ")
	switch mode {
	case "read me":
		s := bufio.NewScanner(os.Stdin)
		s.Scan()
		fmt.Println("read", s.Text())
	case "panic":
		fmt.Println(calc.Div(1, len(ages)-1))
	case "wait":
		c := make(chan os.Signal, 1)
		signal.Notify(c, os.Interrupt)
		fmt.Println("waiting")
		select {
		case <-c:
			fmt.Println("bye")
		case <-time.After(60 * time.Second):
		}
	}
	fmt.Fprintln(os.Stderr, "to stderr", os.Getenv("NO_COLOR")) // @end
	os.Exit(3)
}
"#;
const CALC: &str = r#"package calc

type Item struct {
	Name  string
	Price float64
	Tags  []string
	next  *Item
}

// Sum 按顺序加权。
func Sum(items []Item) float64 {
	total := 0.0
	for n, it := range items {
		part := it.Price * float64(n+1) // @part
		total += part                   // @total
	}
	return total
}

func Div(a, b int) int {
	return a / b // @div
}
"#;
const TEST: &str = r#"package calc

import "testing"

func TestSum(t *testing.T) {
	got := Sum([]Item{{Name: "a", Price: 1}, {Name: "b", Price: 2}})
	if got != 5 { // @got
		t.Fatalf("got %v", got)
	}
}

func TestOther(t *testing.T) { t.Fatal("must not run") }
"#;
const FILES: [(&str, &str); 5] = [("app/go.mod", "module demo\n\ngo 1.21\n"), ("app/main.go", MAIN), ("app/calc/calc.go", CALC), ("app/calc/calc_test.go", TEST), ("app/hello/main.go", "package main\n\nimport \"fmt\"\n\nfunc main() { fmt.Println(\"hello\") }\n")];

fn link(from: &Path, to: &Path) {
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(from, to).unwrap();
    #[cfg(windows)]
    assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(to).arg(from).output().unwrap().status.success());
}

/// 准备好 Delve：没有缓存时走一遍真正的“先询问、再安装”。没有 Go 时返回 None。
async fn project() -> Option<D> {
    if std::process::Command::new("go").arg("version").output().is_err() {
        let must = std::env::var("PEEKIDE_REQUIRE_LANG").unwrap_or_default();
        assert!(!must.split(' ').any(|l| l == "go"), "go is required");
        return None;
    }
    let cache: PathBuf = Path::new(env!("CARGO_TARGET_TMPDIR")).join("delve").components().collect();
    static ONCE: tokio::sync::Mutex<bool> = tokio::sync::Mutex::const_new(false);
    let mut warm = ONCE.lock().await;
    let d = D::new(&FILES).await;
    if *warm {
        link(&cache, &d.env.eng.data_dir.join("tools").join("delve"));
        return Some(d);
    }
    std::fs::create_dir_all(&cache).unwrap();
    link(&cache, &d.env.eng.data_dir.join("tools").join("delve"));
    let args = |install: bool| json!({"project": d.id, "config": {"name": "hello", "type": "go", "package": "./hello", "cwd": "app"}, "options": {"debug": true, "installDebugger": install}});
    if let Err(e) = d.env.rpc("run.start", args(false)).await {
        assert_eq!((e.code.as_str(), &e.details.unwrap()["kind"]), ("debuggerMissing", &json!("delve")));
        d.env.ok("run.start", args(true)).await;
    }
    // 第一次还要用调试选项重新编译标准库。
    let end = Instant::now() + Duration::from_secs(400);
    while !d.output().await.contains("\nhello") {
        let l = d.env.ok("run.list", json!({"project": d.id})).await;
        assert!(l["sessions"][0]["error"].is_null() && Instant::now() < end, "{}", d.output().await);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    d.ended().await;
    *warm = true;
    Some(d)
}
async fn run(d: &D, args: &[&str]) {
    d.start(json!({"name": "app", "type": "go", "cwd": "app", "args": args})).await;
}
async fn exit(d: &D) -> Value {
    d.wait("exit", async || Some(d.env.ok("run.list", json!({"project": d.id})).await["sessions"].as_array().unwrap().last().unwrap().clone()).filter(|s| s["phase"] == "exited")).await["exitCode"].clone()
}
async fn stop(d: &D) {
    let run = d.env.ok("run.list", json!({"project": d.id})).await["sessions"].as_array().unwrap().last().unwrap()["id"].clone();
    d.env.ok("run.stop", json!({"session": run})).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn breakpoints_steps_and_values() {
    let Some(d) = project().await else { return };
    let ages = d.point("app/main.go", "ages", json!({})).await;
    let cond = d.point("app/calc/calc.go", "part", json!({"condition": "n == 1"})).await;
    d.point("app/main.go", "print", json!({"log": "total"})).await;
    d.point("app/main.go", "end", json!({"log": "total"})).await;
    run(&d, &["read", "me"]).await;

    let a = d.stopped(0).await;
    assert_eq!((a.reason.clone(), a.place().await), (json!({"kind": "breakpoint", "id": ages}), ("app/main.go".into(), d.line("app/main.go", "ages"))));
    a.resume().await;
    let a = d.stopped(a.seq).await;
    assert_eq!(a.reason, json!({"kind": "breakpoint", "id": cond}));
    let f = a.frames().await;
    assert_eq!((&f[0]["class"], &f[0]["method"], &f[0]["line"], &f[0]["from"]), (&json!("calc"), &json!("Sum"), &json!(d.line("app/calc/calc.go", "part")), &json!(d.line("app/calc/calc.go", "part") - 3)));
    assert_eq!((&f[1]["class"], &f[1]["method"], &f[1]["file"]["path"], &f[2]["file"]), (&json!("main"), &json!("main"), &json!("app/main.go"), &Value::Null));
    let v = a.vars().await;
    assert_eq!((&var(&v, "n")["value"], &var(&v, "total")["value"], &var(&v, "total")["type"]), (&json!("1"), &json!("1.5"), &json!("float64")));
    // Go 1.27 起，停在循环体第一行时循环变量可能还是上一轮的，编译器把读取排到了复制之前；走一步就对了。
    let a = a.step("over").await;
    assert_eq!((a.reason.clone(), a.place().await.1, a.eval("part").await), (json!({"kind": "step"}), d.line("app/calc/calc.go", "total"), "4".into()));
    let v = a.vars().await;
    let it = var(&v, "it");
    assert_eq!((&it["type"], &it["path"], &it["set"]), (&json!("calc.Item"), &json!("it"), &Value::Null));
    assert!(it["value"].as_str().unwrap().starts_with("{Name: \"pear\", Price: 2"), "{it}");
    let items = a.children(var(&v, "items")).await;
    assert_eq!((items.len(), &items[0]["name"], &items[0]["kind"], &items[0]["path"]), (2, &json!("0"), &json!("element"), &json!("items[0]")));
    let apple = a.children(&items[0]).await;
    assert_eq!((&var(&apple, "Name")["value"], &var(&apple, "next")["value"], &var(&apple, "Name")["path"]), (&json!("\"苹果\""), &json!("nil"), &json!("items[0].Name")));

    assert_eq!(a.eval("it.Price * 2 + float64(len(items))").await, "6");
    assert_eq!(a.eval("nope").await, "eval: could not find symbol value for nope");
    // Delve 在 Windows ARM 上不能调用函数；改字符串也要借助它。
    let calls = !cfg!(all(windows, target_arch = "aarch64"));
    assert_eq!(a.eval("Div(7, 2)").await, if calls { "3" } else { "eval: Delve cannot call functions on this platform" });
    assert_eq!(d.env.rpc("debug.evaluate", a.with(json!({"expression": "Div(7, 2)", "pure": true}))).await.unwrap_err().code, "notPure");
    d.env.ok("debug.setValue", a.with(json!({"target": var(&v, "total")["set"], "expression": "100"}))).await;
    if calls {
        d.env.ok("debug.setValue", a.with(json!({"target": var(&apple, "Name")["set"], "expression": "\"grape\""}))).await;
        assert_eq!(a.eval("items[0].Name").await, "\"grape\"");
    }
    assert_eq!((a.eval("total").await, a.eval("total += 100").await, a.eval("items[1].Price = total / 50").await), ("100".into(), "200".into(), "4".into()));
    assert_eq!((a.eval("total").await, a.eval("items[1].Price").await), ("200".into(), "4".into()));
    assert!(a.eval("nope = 1").await.starts_with("eval: "));

    let caller = At { frame: 1, thread: a.thread.clone(), reason: Value::Null, s: a.s.clone(), ..a };
    assert_eq!(caller.eval("ages[\"tom\"]").await, "3");
    let a = a.step("out").await;
    assert_eq!(a.place().await.0, "app/main.go");
    a.go("debug.runTo", json!({"file": d.file("app/main.go"), "line": d.line("app/main.go", "print")})).await;
    let a = d.stopped(a.seq).await;
    assert_eq!((a.reason.clone(), a.place().await.1), (json!({"kind": "goto"}), d.line("app/main.go", "print")));
    let v = a.vars().await;
    let entry = &a.children(var(&v, "ages")).await[0];
    assert_eq!((&entry["name"], &entry["value"], &entry["type"], &entry["kind"]), (&json!("\"tom\""), &json!("3"), &json!("int"), &json!("entry")));
    let page = a.children(var(&v, "big")).await;
    let more = page.last().unwrap();
    assert_eq!((page.len(), &page[99]["path"], &more["name"]), (101, &json!("big[99]"), &json!("150 more")));
    let next = a.children(more).await;
    assert_eq!((next.len(), &next[20]["name"], &next[20]["value"]), (101, &json!("120"), &json!("7")));
    assert_eq!(a.children(next.last().unwrap()).await.len(), 50);
    let text = var(&v, "text");
    assert_eq!(d.env.ok("debug.text", a.with(json!({"ref": text["long"]}))).await.as_str().unwrap().chars().filter(|c| *c == '字').count(), 900);
    a.resume().await;
    // 标准输入照常可用；退出码是程序自己的。
    let run = d.env.ok("run.list", json!({"project": d.id})).await["sessions"].as_array().unwrap().last().unwrap()["id"].clone();
    d.env.ok("run.write", json!({"session": run, "data": "你好\n"})).await;
    d.ended().await;
    assert_eq!(exit(&d).await, 3);
    let out = d.output().await;
    let line = d.line("app/main.go", "end") + 1;
    assert!(out.contains(&format!("main.go:{line}  204")) && out.contains("total 204 1 250 2700") && out.contains("read 你好") && out.contains("to stderr 1"), "{out}");
    assert!(!out.contains("API server"), "{out}");
}

#[tokio::test(flavor = "multi_thread")]
async fn conditions_goroutines_and_panics() {
    let Some(d) = project().await else { return };
    let bad = d.point("app/calc/calc.go", "part", json!({"condition": "missing > 1"})).await;
    let hits = d.point("app/calc/calc.go", "total", json!({"hits": 2})).await;
    let work = d.point("app/main.go", "work", json!({"condition": "n == 2"})).await;
    d.env.ok("debug.setException", json!({"project": d.id, "item": {"class": "", "caught": false, "uncaught": true, "enabled": true}})).await;
    run(&d, &["panic"]).await;
    let a = d.stopped(0).await;
    assert_eq!(a.reason, json!({"kind": "breakpoint", "id": bad, "error": "could not find symbol value for missing"}));
    d.remove(&bad).await;
    a.resume().await;
    let a = d.stopped(a.seq).await;
    assert_eq!((&a.reason["id"], a.eval("n").await), (&json!(hits), "1".into()), "{}", a.reason);
    a.resume().await;
    let a = d.stopped(a.seq).await;
    assert_eq!((&a.reason["id"], a.eval("n").await), (&json!(work), "2".into()), "{}", a.reason);
    let threads = d.env.ok("debug.threads", json!({"session": a.s})).await;
    assert!(threads.as_array().unwrap().len() >= 2 && threads.as_array().unwrap().iter().any(|t| t["current"] == true && t["name"].as_str().unwrap().contains("main.work")), "{threads}");
    a.resume().await;
    let a = d.stopped(a.seq).await;
    assert_eq!((&a.reason["kind"], &a.reason["class"], &a.reason["caught"]), (&json!("exception"), &json!("panic"), &json!(false)), "{}", a.reason);
    assert!(a.reason["message"].as_str().unwrap().contains("integer divide by zero"), "{}", a.reason);
    let f = a.frames().await;
    assert_eq!(f.iter().find(|f| !f["file"].is_null()).unwrap()["line"], d.line("app/calc/calc.go", "div"));
    a.resume().await;
    d.ended().await;
    assert_eq!(exit(&d).await, 2);
    assert!(d.output().await.contains("panic: runtime error"), "{}", d.output().await);
}

#[tokio::test(flavor = "multi_thread")]
async fn detach_pause_and_stop() {
    let Some(d) = project().await else { return };
    let first = d.point("app/main.go", "ages", json!({})).await;
    d.point("app/main.go", "print", json!({})).await;
    run(&d, &[]).await;
    let a = d.stopped(0).await;
    d.env.ok("debug.detach", json!({"session": a.s})).await;
    assert_eq!(exit(&d).await, 3);
    assert!(d.output().await.contains("to stderr"), "{}", d.output().await);

    // 停在断点上时点停止：程序收到中断信号，自己收尾。
    d.remove(&first).await;
    let last = d.point("app/main.go", "print", json!({})).await;
    d.remove(&last).await;
    run(&d, &["wait"]).await;
    d.wait("waiting", async || d.output().await.contains("waiting").then_some(())).await;
    let s = d.session().await;
    d.env.ok("debug.pause", json!({"session": s["id"]})).await;
    let a = d.stopped(0).await;
    assert_eq!(a.reason, json!({"kind": "pause"}));
    assert!(!a.frames().await.is_empty());
    stop(&d).await;
    d.ended().await;
    exit(&d).await;
    assert!(d.output().await.contains("bye"), "{}", d.output().await);
}

#[tokio::test(flavor = "multi_thread")]
async fn single_test_and_attach() {
    let Some(d) = project().await else { return };
    let file = d.file("app/calc/calc_test.go");
    let g = d.env.ok("run.gutter", json!({"project": d.id, "file": file, "text": TEST})).await;
    let c = g.as_array().unwrap().iter().find(|x| x["config"]["name"] == "TestSum").unwrap()["config"].clone();
    let got = d.point("app/calc/calc_test.go", "got", json!({})).await;
    d.start(c).await;
    let a = d.stopped(0).await;
    assert_eq!((a.reason.clone(), a.eval("got").await), (json!({"kind": "breakpoint", "id": got}), "5".into()));
    a.resume().await;
    d.ended().await;
    assert_eq!(exit(&d).await, 0);
    let out = d.output().await;
    assert!(out.contains("--- PASS: TestSum") && !out.contains("TestOther"), "{out}");

    // 附加到自己开着的 Delve。
    let app = d.dir.join("app");
    let exe = app.join(format!("own{}", std::env::consts::EXE_SUFFIX));
    assert!(std::process::Command::new("go").args(["build", "-gcflags=all=-N -l", "-o"]).arg(&exe).arg(".").current_dir(&app).status().unwrap().success());
    let tools = d.env.eng.data_dir.join("tools").join("delve");
    let dlv = std::fs::read_dir(tools).unwrap().flatten().map(|e| e.path().join(format!("dlv{}", std::env::consts::EXE_SUFFIX))).find(|p| p.is_file()).unwrap();
    let port = { std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port() };
    let _child = Outside(std::process::Command::new(dlv).args(["exec", "--headless", "--accept-multiclient", &format!("--listen=127.0.0.1:{port}")]).arg(exe).current_dir(&app).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).stdin(std::process::Stdio::null()).spawn().unwrap());
    let ages = d.point("app/main.go", "ages", json!({})).await;
    d.wait("port", async || std::net::TcpStream::connect(("127.0.0.1", port)).is_ok().then_some(())).await;
    d.env.ok("debug.attach", json!({"project": d.id, "host": "127.0.0.1", "port": port, "language": "go"})).await;
    let a = d.wait("attached", async || Some(d.session().await).filter(|s| s["run"].is_null() && s["phase"] == "suspended")).await;
    assert_eq!(a["stop"]["reason"], json!({"kind": "breakpoint", "id": ages}));
    d.env.ok("debug.detach", json!({"session": a["id"]})).await;
    d.ended().await;
}
