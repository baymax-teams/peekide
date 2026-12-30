//! 断点调试。需要本机的 JDK：`cargo test --test debug -- --ignored`。
mod common;
use common::*;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

const MAIN: &str = r#"package demo;

import java.util.*;

public class Main {
    static int counter = 0;
    enum Color { RED, GREEN }
    static class Order {
        String id; int qty; double price; Color color = Color.GREEN; Integer boxed = 7; int[] nums = {1, 2, 3};
        List<String> items = new ArrayList<>(Arrays.asList("甲", "b"));
        Map<String, Integer> stock = new LinkedHashMap<>();
        Order(String id, int qty) { this.id = id; this.qty = qty; this.price = 1.5 * qty; stock.put("x", 1); }
        int total(int times) {
            int r = qty * times; // @total
            return r;
        }
        String label(String p, Object... a) { return p + id + a.length; }
        void bad() { throw new IllegalArgumentException("no"); }
        void slow() throws Exception { Thread.sleep(60000); }
        @Override public String toString() { return "Order#" + id; }
    }
    interface Op { int run(int a); }

    public static void main(String[] args) throws Exception {
        final Order order = new Order("A1", 3); // @first
        int sum = 0;
        for (int i = 0; i < 5; i++) {
            sum += order.total(i); // @loop
        }
        System.out.println("sum " + sum); // @sum
        Op op = new Op() {
            public int run(int a) {
                return a + order.qty; // @inner
            }
        };
        System.out.println(op.run(10));
        Thread t = new Thread(() -> {
            counter++; // @lambda
        }, "worker");
        t.start();
        t.join();
        try {
            Helper.fail("boom");
        } catch (IllegalStateException e) {
            System.out.println("caught " + e.getMessage());
        }

        // @blank
        System.out.println("done " + counter); // @done
    }
}

class Helper {
    static void fail(String m) {
        throw new IllegalStateException(m); // @throw
    }
}
"#;

fn line(tag: &str) -> u32 {
    MAIN.lines().position(|l| l.contains(&format!("// @{tag}"))).unwrap() as u32
}

struct D {
    env: TestEnv,
    dir: PathBuf,
    id: Value,
    jdk: String,
    version: String,
}
impl D {
    async fn new(want: impl Fn(&str) -> bool) -> Option<Self> {
        let env = TestEnv::new().await;
        let dir = native(env.root_dir(), "调试 项目");
        std::fs::create_dir_all(dir.join("src/demo")).unwrap();
        let id = env.ok("project.open", json!({"path": dir})).await["id"].clone();
        // 文件列表已经缓存之后才建的源文件，也要认得出来。
        env.ok("search.files", json!({"project": id, "query": "x"})).await;
        std::fs::write(dir.join("src/demo/Main.java"), MAIN).unwrap();
        let sdks = env.ok("sdk.list", json!({})).await;
        let (jdk, version) = sdks["sdks"].as_array().unwrap().iter().filter(|s| s["kind"] == "java").map(|s| (s["home"].as_str().unwrap().to_string(), s["version"].as_str().unwrap().to_string())).find(|s| want(&s.1))?;
        let d = Self { env, dir, id, jdk, version };
        d.compile(&["-g"]);
        Some(d)
    }
    fn tool(&self, name: &str) -> PathBuf {
        PathBuf::from(&self.jdk).join("bin").join(if cfg!(windows) { format!("{name}.exe") } else { name.into() })
    }
    fn compile(&self, flags: &[&str]) {
        self.compile_all(flags, &["src/demo/Main.java"]);
    }
    fn compile_all(&self, flags: &[&str], files: &[&str]) {
        let run = |c: &mut Command| {
            let o = c.current_dir(&self.dir).output().unwrap();
            assert!(o.status.success(), "{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        };
        std::fs::create_dir_all(self.dir.join("target/classes")).unwrap();
        run(Command::new(self.tool("javac")).args(flags).args(["-encoding", "UTF-8", "-d", "target/classes"]).args(files));
        run(Command::new(self.tool("jar")).args(["cfe", "app.jar", "demo.Main", "-C", "target/classes", "."]));
    }
    fn file(&self) -> Value {
        json!({"root": self.dir, "path": "src/demo/Main.java"})
    }
    async fn point(&self, tag: &str, extra: Value) -> Value {
        let mut b = json!({"file": self.file(), "line": line(tag)});
        b.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        self.env.ok("debug.setBreakpoint", json!({"project": self.id, "breakpoint": b})).await["id"].clone()
    }
    async fn clear(&self) {
        let p = self.points().await;
        let ids: Vec<&Value> = p["breakpoints"].as_array().unwrap().iter().map(|b| &b["id"]).collect();
        self.env.ok("debug.removeBreakpoints", json!({"project": self.id, "ids": ids})).await;
    }
    async fn points(&self) -> Value {
        self.env.ok("debug.points", json!({"project": self.id})).await
    }
    /// 以调试方式启动；返回运行会话编号。
    async fn start(&self) -> Value {
        self.env.ok("run.start", json!({"project": self.id, "config": {"name": "app", "type": "jar", "jar": "app.jar", "sdk": self.jdk}, "options": {"debug": true}})).await["sessions"][0].clone()
    }
    async fn session(&self) -> Option<Value> {
        self.env.ok("debug.sessions", json!({"project": self.id})).await.as_array().unwrap().last().cloned()
    }
    async fn until(&self, what: &str, f: impl Fn(&Value) -> bool) -> Value {
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            let s = self.session().await;
            if let Some(s) = s.filter(|s| f(s)) {
                return s;
            }
            assert!(Instant::now() < end, "[{}] waiting for {what}: {:?}\n{}", self.version, self.session().await, self.output().await);
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    }
    /// 等到停在标记处；`after` 是上一次停下的序号。
    async fn stopped(&self, tag: &str, after: u64) -> At<'_> {
        let s = self.until(&format!("stop at {tag}"), |s| s["stop"]["seq"].as_u64().is_some_and(|q| q > after)).await;
        let at = At { d: self, s: s["id"].clone(), seq: s["stop"]["seq"].as_u64().unwrap(), thread: s["stop"]["thread"].clone(), reason: s["stop"]["reason"].clone(), frame: 0 };
        let f = at.frames().await;
        assert_eq!(f[0]["line"], json!(line(tag)), "[{}] {f}", self.version);
        assert_eq!(f[0]["file"], self.file());
        at
    }
    async fn ended(&self) {
        self.until("end", |s| s["phase"] == "ended").await;
    }
    async fn output(&self) -> String {
        let r = self.env.ok("run.list", json!({"project": self.id})).await;
        let Some(s) = r["sessions"].as_array().unwrap().last().cloned() else { return String::new() };
        let p = self.env.ok("run.read", json!({"session": s["id"], "from": 0})).await;
        p["chunks"].as_array().unwrap().iter().map(|c| c["text"].as_str().unwrap()).collect::<String>().replace('\r', "")
    }
}
struct At<'a> {
    d: &'a D,
    s: Value,
    seq: u64,
    thread: Value,
    reason: Value,
    frame: usize,
}
impl At<'_> {
    fn args(&self, more: Value) -> Value {
        let mut v = json!({"session": self.s, "stop": self.seq, "thread": self.thread, "frame": self.frame});
        v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        v
    }
    async fn frames(&self) -> Value {
        self.d.env.ok("debug.frames", self.args(json!({}))).await["frames"].clone()
    }
    async fn vars(&self) -> Vec<Value> {
        self.d.env.ok("debug.variables", self.args(json!({}))).await.as_array().unwrap().clone()
    }
    async fn var(&self, name: &str) -> Value {
        let v = self.vars().await;
        v.iter().find(|x| x["name"] == name).unwrap_or_else(|| panic!("no {name} in {v:?}")).clone()
    }
    async fn children(&self, v: &Value) -> Vec<Value> {
        self.d.env.ok("debug.children", self.args(json!({"ref": v["ref"]}))).await.as_array().unwrap().clone()
    }
    async fn eval(&self, e: &str) -> String {
        match self.d.env.rpc("debug.evaluate", self.args(json!({"expression": e}))).await {
            Ok(v) => v["value"].as_str().unwrap().to_string(),
            Err(e) => format!("! {}", e.message),
        }
    }
    async fn step(&self, kind: &str) {
        self.d.env.ok("debug.step", json!({"session": self.s, "kind": kind})).await;
    }
    async fn resume(&self) {
        self.d.env.ok("debug.resume", json!({"session": self.s})).await;
    }
}

fn majors(v: &str) -> u32 {
    let v = v.strip_prefix("1.").unwrap_or(v);
    v.split(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap()
}

async fn everything(d: &D) {
    let v = d.version.clone();
    // main 第一行的断点也停得住：程序等调试器准备好才开始。
    d.point("first", json!({})).await;
    d.point("total", json!({"condition": "times == 2"})).await;
    d.point("loop", json!({"log": "\"i=\" + i + \" \" + order"})).await;
    let run = d.start().await;
    let a = d.stopped("first", 0).await;
    assert_eq!(a.reason["kind"], "breakpoint");
    assert!(a.vars().await.iter().any(|x| x["name"] == "args"));
    a.step("over").await;
    let a = d.until("step", |s| s["stop"]["seq"].as_u64().is_some_and(|q| q > a.seq)).await;
    assert_eq!(a["stop"]["reason"]["kind"], "step");
    d.env.ok("debug.resume", json!({"session": a["id"]})).await;

    // 条件断点：前两次不停。
    let a = d.stopped("total", 2).await;
    let f = a.frames().await;
    assert_eq!((&f[0]["method"], &f[0]["class"], &f[1]["method"], &f[1]["line"]), (&json!("total"), &json!("Main.Order"), &json!("main"), &json!(line("loop"))));
    assert!(d.output().await.contains(&format!("Main.java:{}  i=2 Order#A1", line("loop") + 1)), "[{v}] {}", d.output().await);
    assert_eq!(a.var("times").await["value"], "2");
    let this = a.var("this").await;
    let k = a.children(&this).await;
    let get = |n: &str| k.iter().find(|x| x["name"] == n).unwrap_or_else(|| panic!("no {n} in {k:?}")).clone();
    let text = |n: &str| get(n)["value"].as_str().unwrap().to_string();
    assert_eq!([text("id"), text("qty"), text("price"), text("color"), text("boxed"), text("nums"), text("items"), text("stock")], ["\"A1\"", "3", "4.5", "GREEN", "7", "int[3] {1, 2, 3}", "size = 2", "size = 1"]);
    let items = a.children(&get("items")).await;
    assert_eq!((&items[0]["value"], &items[1]["name"], &items[2]["kind"]), (&json!("\"甲\""), &json!("1"), &json!("note")));
    let stock = a.children(&get("stock")).await;
    assert_eq!((&stock[0]["name"], &stock[0]["value"]), (&json!("\"x\""), &json!("1")));

    for (e, want) in [
        ("qty * times + 1", "7"), ("this.price / 2", "2.25"), ("id + \"-\" + color + boxed", "\"A1-GREEN7\""), ("items.get(1).toUpperCase()", "\"B\""), ("nums[2] + nums.length", "6"), ("nums[3]", "! Index 3 out of bounds for length 3"),
        ("boxed > 5 && !items.isEmpty()", "true"), ("color == Color.GREEN ? 1L << 40 : 0", "1099511627776"), ("counter", "0"), ("Main.counter + Math.max(2, 9)", "9"), ("label(\"p\", 1, \"x\", null)", "\"pA13\""), ("String.format(\"%d/%s\", qty, id)", "\"3/A1\""),
        ("new StringBuilder(id).reverse().toString()", "\"1A\""), ("(Object) id instanceof String", "true"), ("((String) (Object) id).length()", "2"), ("(int) 3.99 + (char) 66", "69"), ("stock.get(\"x\") + 1", "2"), ("new java.math.BigDecimal(\"1.10\")", "1.10"),
        ("bad()", "! java.lang.IllegalArgumentException: no"), ("nope", "! Cannot find “nope”"), ("id.nope()", "! java.lang.String has no method nope for these arguments"), ("total(\"x\")", "! No method total matches these arguments"), ("1 +", "! A value is expected before the end"),
    ] {
        assert_eq!(a.eval(e).await, want, "[{v}] {e}");
    }
    // 求值时碰到断点不会嵌套停下（total 里就有一个）。
    assert_eq!(a.eval("total(2) + total(2)").await, "12");
    assert_eq!(d.env.ok("debug.text", a.args(json!({"ref": this["ref"]}))).await, json!("Order#A1"));

    // 改局部变量、字段、集合元素。
    let set = |target: &Value, e: &str| d.env.rpc("debug.setValue", a.args(json!({"target": target, "expression": e})));
    assert_eq!(set(&a.var("times").await["set"], "20 + 1").await.unwrap()["value"], "21");
    assert_eq!(set(&get("id")["set"], "\"Z\" + times").await.unwrap()["value"], "\"Z21\"");
    assert_eq!(set(&get("qty")["set"], "\"x\"").await.unwrap_err().message, "Incompatible types: int is required");
    assert_eq!(set(&get("boxed")["set"], "null").await.unwrap()["value"], "null");
    assert_eq!(a.eval("id + times + boxed").await, "\"Z2121null\"");
    assert_eq!(a.eval("nums[0] = 40").await, "40");
    assert_eq!(a.eval("nums[0]").await, "40");
    // 上一帧里求值。
    let up = At { d, s: a.s.clone(), seq: a.seq, thread: a.thread.clone(), reason: Value::Null, frame: 1 };
    assert_eq!((up.eval("i + sum").await, up.eval("order.qty").await), ("5".into(), "3".into()));

    // 单步：跳出之后回到调用处。
    a.step("over").await;
    d.until("over", |s| s["stop"]["seq"].as_u64().is_some_and(|q| q > a.seq)).await;
    let b = d.session().await.unwrap();
    d.env.ok("debug.step", json!({"session": b["id"], "kind": "out"})).await;
    let c = d.stopped("loop", b["stop"]["seq"].as_u64().unwrap()).await;
    assert_eq!(c.eval("order.total(1)").await, "3");
    // 旧的引用不再可用。
    assert_eq!(d.env.rpc("debug.variables", a.args(json!({}))).await.unwrap_err().code, "resumed");

    // 运行到光标处；断点忽略期间不停。
    d.env.ok("debug.setMuted", json!({"project": d.id, "muted": true})).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    d.env.ok("debug.runTo", json!({"session": c.s, "file": d.file(), "line": line("sum")})).await;
    let a = d.stopped("sum", c.seq).await;
    assert_eq!(a.reason["kind"], "goto");
    d.env.ok("debug.setMuted", json!({"project": d.id, "muted": false})).await;
    d.clear().await;

    // 单步进入不进 JDK。
    a.step("into").await;
    let s = d.until("into", |s| s["stop"]["seq"].as_u64().is_some_and(|q| q > a.seq)).await;
    let now = At { d, s: s["id"].clone(), seq: s["stop"]["seq"].as_u64().unwrap(), thread: s["stop"]["thread"].clone(), reason: Value::Null, frame: 0 };
    assert_eq!(now.frames().await[0]["file"], d.file());

    // 还没加载的匿名类、lambda、另一个线程；只挂当前线程。
    d.point("inner", json!({})).await;
    d.point("lambda", json!({"threadOnly": true})).await;
    let blank = d.point("blank", json!({})).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let p = d.points().await;
    let of = |id: &Value| p["breakpoints"].as_array().unwrap().iter().find(|b| b["id"] == *id).unwrap().clone();
    assert_eq!((&of(&blank)["bound"], &of(&blank)["actual"]), (&json!(true), &json!(line("done"))));
    now.resume().await;
    let a = d.stopped("inner", now.seq).await;
    assert_eq!((a.eval("a + order.qty").await, a.eval("order.id").await), ("13".into(), "\"Z21\"".into()));
    a.resume().await;
    let a = d.stopped("lambda", a.seq).await;
    let t = d.env.ok("debug.threads", json!({"session": a.s})).await;
    let me = t.as_array().unwrap().iter().find(|t| t["current"] == true).unwrap();
    assert_eq!((&me["name"], &me["suspended"]), (&json!("worker"), &json!(true)));
    assert!(t.as_array().unwrap().iter().any(|t| t["name"] == "main" && t["suspended"] == false), "[{v}] {t}");
    d.env.ok("debug.setException", json!({"project": d.id, "item": {"class": "java.lang.IllegalStateException", "caught": true, "uncaught": true}})).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    a.resume().await;
    let a = d.stopped("throw", a.seq).await;
    assert_eq!(a.reason, json!({"kind": "exception", "class": "java.lang.IllegalStateException", "message": "boom", "caught": true}));
    a.resume().await;
    let a = d.stopped("done", a.seq).await;
    a.resume().await;
    d.ended().await;
    assert!(d.output().await.contains("sum ") && d.output().await.contains("caught boom\ndone 1\n"), "[{v}] {}", d.output().await);
    // 调试先断开，进程稍后才退出。
    let end = Instant::now() + Duration::from_secs(10);
    let r = loop {
        let r = d.env.ok("run.list", json!({"project": d.id})).await["sessions"][0].clone();
        if r["phase"] == "exited" {
            break r;
        }
        assert!(Instant::now() < end);
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert_eq!((&r["id"], &r["exitCode"]), (&run, &json!(0)));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs JDKs"]
async fn whole_session_on_every_jdk() {
    let mut done = vec![];
    for want in [8, 11, 17, 21] {
        let Some(d) = D::new(|v| majors(v) == want).await else { continue };
        let t = Instant::now();
        everything(&d).await;
        done.push((d.version.clone(), t.elapsed()));
    }
    println!("{done:?}");
    assert!(!done.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a JDK"]
async fn stop_detach_and_attach() {
    let d = D::new(|v| majors(v) >= 11).await.unwrap();
    // 停在断点上时停止：先放开，程序正常收尾，不必等到超时强杀。
    d.point("loop", json!({})).await;
    let run = d.start().await;
    d.stopped("loop", 0).await;
    let t = Instant::now();
    d.env.ok("run.stop", json!({"session": run})).await;
    d.ended().await;
    let end = Instant::now() + Duration::from_secs(20);
    while d.env.ok("run.list", json!({"project": d.id})).await["sessions"][0]["phase"] != "exited" {
        assert!(Instant::now() < end);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());

    // 断开之后程序跑完。
    d.start().await;
    let a = d.stopped("loop", 0).await;
    d.env.ok("debug.detach", json!({"session": a.s})).await;
    let end = Instant::now() + Duration::from_secs(20);
    while !d.output().await.contains("done 1") {
        assert!(Instant::now() < end, "{}", d.output().await);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // 换去别的项目之后碰到断点：放过去，不能停在那里没人管。
    d.start().await;
    let a = d.stopped("loop", 0).await;
    d.env.ok("project.close", json!({"project": d.id, "keepTerminals": true})).await;
    d.env.ok("debug.resume", json!({"session": a.s})).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(d.env.ok("project.open", json!({"path": d.dir})).await["id"], d.id);
    d.until("the end", |s| s["phase"] == "ended").await;
    assert!(d.output().await.contains("done 1"), "{}", d.output().await);

    // 附加到外面启动的程序：列得出来，停得住，断开后它继续。
    std::fs::write(d.dir.join("src/demo/Main.java"), MAIN.replace("int sum = 0;", "int sum = 0; Thread.sleep(3000);")).unwrap();
    d.compile(&["-g"]);
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut outside = Outside(Command::new(d.tool("java")).arg(format!("-agentlib:jdwp=transport=dt_socket,server=y,suspend=n,address=127.0.0.1:{port}")).args(["-jar", "app.jar"]).current_dir(&d.dir).stdout(std::process::Stdio::piped()).spawn().unwrap());
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        let l = d.env.ok("debug.jvms", json!({"project": d.id})).await;
        if l.as_array().unwrap().iter().any(|p| p["pid"] == outside.0.id() && p["port"] == port) {
            break;
        }
        assert!(Instant::now() < end, "{l}");
    }
    d.env.ok("debug.attach", json!({"project": d.id, "host": "127.0.0.1", "port": port})).await;
    let a = d.stopped("loop", 0).await;
    assert_eq!(a.eval("i").await, "0");
    d.env.ok("debug.detach", json!({"session": a.s})).await;
    assert!(outside.0.wait().unwrap().success());
    // 没有人在听的端口。
    d.env.ok("debug.attach", json!({"project": d.id, "host": "127.0.0.1", "port": port, "title": "x"})).await;
    let s = d.until("refused", |s| s["phase"] == "ended").await;
    assert_eq!(s["error"]["code"], "noConnection");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a JDK"]
async fn hot_swap_drop_frame_and_missing_variables() {
    let d = D::new(|v| majors(v) >= 11).await.unwrap();
    // pom.xml 让 target/classes 被当作编译输出。
    std::fs::write(d.dir.join("pom.xml"), "<project/>").unwrap();
    d.point("total", json!({"hits": 2})).await;
    d.start().await;
    let a = d.stopped("total", 0).await;
    assert_eq!(a.eval("times").await, "1");
    let source = MAIN.replace("int r = qty * times;", "int r = qty * times + 100;");
    std::fs::write(d.dir.join("src/demo/Main.java"), &source).unwrap();
    // 程序占着 jar，只编译类文件。
    let javac = |extra: &str| assert!(Command::new(d.tool("javac")).args([extra, "-encoding", "UTF-8", "-d", "target/classes", "src/demo/Main.java"]).current_dir(&d.dir).status().unwrap().success());
    javac("-g");
    let r = d.env.ok("debug.hotSwap", json!({"session": a.s})).await;
    assert!(r["classes"].as_array().unwrap().iter().any(|c| c == "demo.Main$Order"), "{r}");
    // 正在执行的还是旧方法；丢弃这一帧，重新进入就是新的。
    d.env.ok("debug.popFrame", json!({"session": a.s, "frame": 0})).await;
    let b = d.stopped("loop", a.seq).await;
    b.resume().await;
    let b = d.stopped("total", b.seq).await;
    b.step("over").await;
    d.until("stepped", |s| s["stop"]["seq"].as_u64().is_some_and(|q| q > b.seq)).await;
    let s = d.session().await.unwrap();
    let c = At { d: &d, s: s["id"].clone(), seq: s["stop"]["seq"].as_u64().unwrap(), thread: s["stop"]["thread"].clone(), reason: Value::Null, frame: 0 };
    assert_eq!(c.eval("r").await, "103");
    // 加了方法：标准 JVM 不支持，说明原因。
    std::fs::write(d.dir.join("src/demo/Main.java"), source.replace("int total(int times) {", "int extra() { return 1; }\n        int total(int times) {")).unwrap();
    tokio::time::sleep(Duration::from_millis(2100)).await;
    javac("-g");
    let e = d.env.rpc("debug.hotSwap", json!({"session": c.s})).await.unwrap_err();
    assert_eq!(e.message, "Methods cannot be added while running");
    let run = d.env.ok("run.list", json!({"project": d.id})).await["sessions"][0]["id"].clone();
    d.env.ok("run.stop", json!({"session": run, "force": true})).await;
    d.ended().await;

    // 编译时没带 -g：没有局部变量，如实说明，this 仍能看。
    std::fs::write(d.dir.join("src/demo/Main.java"), MAIN).unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    while std::fs::remove_file(d.dir.join("app.jar")).is_err() {
        assert!(Instant::now() < end);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    d.compile(&["-g:lines,source"]);
    d.start().await;
    let a = d.stopped("total", 0).await;
    let v = a.vars().await;
    assert_eq!((&v[0]["name"], &v[1]["name"], &v[1]["kind"]), (&json!("this"), &json!("noLocals"), &json!("note")));
    let t = Instant::now();
    assert!(a.eval("slow()").await.contains("did not return in time"));
    assert!(t.elapsed() < Duration::from_secs(7));
    let run = d.env.ok("run.list", json!({"project": d.id})).await["sessions"].as_array().unwrap().last().unwrap()["id"].clone();
    d.env.ok("run.stop", json!({"session": run, "force": true})).await;
    d.ended().await;
}

/// 编辑器、变量窗口、监视会同时来读：都要读得到，不能互相弄失效。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a JDK"]
async fn several_readers_at_the_same_stop() {
    let d = D::new(|v| majors(v) >= 11).await.unwrap();
    d.point("loop", json!({})).await;
    d.start().await;
    let a = d.stopped("loop", 0).await;
    for _ in 0..5 {
        let (x, y, z, f) = tokio::join!(a.vars(), a.vars(), a.eval("order.toString()"), a.frames());
        assert_eq!((x.len(), y.len(), z.as_str(), f[0]["method"].as_str()), (5, 5, "\"Order#A1\"", Some("main")), "{x:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a JDK and Maven with JUnit 4 in the local repository or online"]
async fn single_test_through_maven() {
    let d = D::new(|v| majors(v) >= 11).await.unwrap();
    std::fs::write(d.dir.join("pom.xml"), "<project xmlns=\"http://maven.apache.org/POM/4.0.0\"><modelVersion>4.0.0</modelVersion><groupId>t</groupId><artifactId>t</artifactId><version>1</version><properties><maven.compiler.source>8</maven.compiler.source><maven.compiler.target>8</maven.compiler.target><project.build.sourceEncoding>UTF-8</project.build.sourceEncoding></properties><dependencies><dependency><groupId>junit</groupId><artifactId>junit</artifactId><version>4.12</version><scope>test</scope></dependency></dependencies></project>").unwrap();
    std::fs::create_dir_all(d.dir.join("src/test/java/demo")).unwrap();
    std::fs::write(d.dir.join("src/test/java/demo/ATest.java"), "package demo;\nimport org.junit.*;\npublic class ATest {\n    @Test public void adds() {\n        int a = 1 + 1;\n        Assert.assertEquals(2, a);\n    }\n    @Test public void other() { Assert.fail(); }\n}\n").unwrap();
    let file = json!({"root": d.dir, "path": "src/test/java/demo/ATest.java"});
    // 行号旁的按钮给出的就是这份配置。
    let g = d.env.ok("run.gutter", json!({"project": d.id, "file": file, "text": std::fs::read_to_string(d.dir.join("src/test/java/demo/ATest.java")).unwrap()})).await;
    let c = g.as_array().unwrap().iter().find(|x| x["config"]["name"] == "ATest.adds").unwrap()["config"].clone();
    d.env.ok("debug.setBreakpoint", json!({"project": d.id, "breakpoint": {"file": file, "line": 5}})).await;
    d.env.ok("run.start", json!({"project": d.id, "config": c, "options": {"debug": true}})).await;
    let end = Instant::now() + Duration::from_secs(120);
    let s = loop {
        let s = d.session().await;
        if let Some(s) = s.filter(|s| s["phase"] == "suspended") {
            break s;
        }
        assert!(Instant::now() < end, "{}", d.output().await);
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let a = At { d: &d, s: s["id"].clone(), seq: s["stop"]["seq"].as_u64().unwrap(), thread: s["stop"]["thread"].clone(), reason: Value::Null, frame: 0 };
    assert_eq!((a.eval("a").await, &a.frames().await[0]["method"]), ("2".into(), &json!("adds")));
    a.resume().await;
    d.ended().await;
    let end = Instant::now() + Duration::from_secs(20);
    while !d.output().await.contains("BUILD SUCCESS") {
        assert!(Instant::now() < end, "{}", d.output().await);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// 启动 `config`，等它停在 `file` 的第 `line` 行（从 0 起），返回停住的位置。
async fn stops_at<'a>(d: &'a D, file: &str, line: u32, config: Value) -> At<'a> {
    d.env.ok("debug.setBreakpoint", json!({"project": d.id, "breakpoint": {"file": {"root": d.dir, "path": file}, "line": line}})).await;
    d.env.ok("run.start", json!({"project": d.id, "config": config, "options": {"debug": true}})).await;
    let end = Instant::now() + Duration::from_secs(400);
    loop {
        if let Some(s) = d.session().await.filter(|s| s["phase"] == "suspended") {
            return At { d, s: s["id"].clone(), seq: s["stop"]["seq"].as_u64().unwrap(), thread: s["stop"]["thread"].clone(), reason: Value::Null, frame: 0 };
        }
        let list = d.env.ok("run.list", json!({"project": d.id})).await;
        let exited = list["sessions"].as_array().unwrap().last().is_some_and(|s| s["phase"] == "exited");
        assert!(!exited && Instant::now() < end, "{}", d.output().await);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
/// 换成 Maven、Gradle 的目录结构。
fn standard_layout(d: &D) {
    std::fs::create_dir_all(d.dir.join("src/main/java/demo")).unwrap();
    std::fs::rename(d.dir.join("src/demo/Main.java"), d.dir.join("src/main/java/demo/Main.java")).unwrap();
}
async fn prints(d: &D, want: &str) {
    let end = Instant::now() + Duration::from_secs(60);
    while !d.output().await.contains(want) {
        assert!(Instant::now() < end, "{}", d.output().await);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// `--debug-jvm` 调试的是 Gradle 另外启动的那个 JVM。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a JDK and Gradle"]
async fn application_through_gradle() {
    let d = D::new(|v| majors(v) >= 17).await.unwrap();
    standard_layout(&d);
    std::fs::write(d.dir.join("settings.gradle"), "rootProject.name = 'demo'\n").unwrap();
    std::fs::write(d.dir.join("build.gradle"), "plugins { id 'application' }\napplication { mainClass = 'demo.Main' }\ntasks.withType(JavaCompile) { options.encoding = 'UTF-8' }\n").unwrap();
    let a = stops_at(&d, "src/main/java/demo/Main.java", line("sum"), json!({"name": "run", "type": "gradle", "tasks": ["run"]})).await;
    assert_eq!((a.eval("sum").await, &a.frames().await[0]["method"]), ("30".into(), &json!("main")));
    a.resume().await;
    d.ended().await;
    prints(&d, "BUILD SUCCESSFUL").await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a JDK 17+, Maven and Spring Boot in the local repository or online"]
async fn application_through_spring_boot() {
    let d = D::new(|v| majors(v) >= 17).await.unwrap();
    // 它的插件要 Maven 3.6.3 以上，本机默认的那份可能太旧。
    let sdks = d.env.ok("sdk.list", json!({})).await["sdks"].clone();
    let new = |v: &str| v.split('.').map(|x| x.parse::<u32>().unwrap_or(0)).collect::<Vec<_>>() >= vec![3, 6, 3];
    let maven = sdks.as_array().unwrap().iter().find(|s| s["kind"] == "maven" && new(s["version"].as_str().unwrap())).expect("Maven 3.6.3+")["home"].clone();
    d.env.ok("sdk.setProject", json!({"project": d.id, "kind": "maven", "spec": maven})).await;
    standard_layout(&d);
    std::fs::write(d.dir.join("pom.xml"), "<project xmlns=\"http://maven.apache.org/POM/4.0.0\"><modelVersion>4.0.0</modelVersion><parent><groupId>org.springframework.boot</groupId><artifactId>spring-boot-starter-parent</artifactId><version>3.5.16</version><relativePath/></parent><groupId>t</groupId><artifactId>t</artifactId><version>1</version><properties><java.version>17</java.version><start-class>demo.App</start-class></properties><dependencies><dependency><groupId>org.springframework.boot</groupId><artifactId>spring-boot-starter</artifactId></dependency></dependencies><build><plugins><plugin><groupId>org.springframework.boot</groupId><artifactId>spring-boot-maven-plugin</artifactId></plugin></plugins></build></project>").unwrap();
    std::fs::write(d.dir.join("src/main/java/demo/App.java"), "package demo;\nimport org.springframework.boot.*;\nimport org.springframework.boot.autoconfigure.SpringBootApplication;\nimport org.springframework.context.annotation.Bean;\n@SpringBootApplication\npublic class App {\n    public static void main(String[] a) { SpringApplication.run(App.class, a); }\n    @Bean CommandLineRunner hello() {\n        return args -> {\n            String who = \"boot\";\n            System.out.println(\"hello \" + who);\n        };\n    }\n}\n").unwrap();
    let a = stops_at(&d, "src/main/java/demo/App.java", 10, json!({"name": "boot", "type": "maven", "goals": ["spring-boot:run"]})).await;
    assert_eq!(a.eval("who").await, "\"boot\"");
    a.resume().await;
    d.ended().await;
    prints(&d, "hello boot").await;
}

/// 程序正在跑的时候增删别的断点：没动的那个一次也不能漏。同一个包里别的类陆续加载，不必反复通知界面。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a JDK"]
async fn changing_other_breakpoints_misses_nothing() {
    const TIMES: usize = 1500;
    const CLASSES: usize = 300;
    let d = D::new(|v| majors(v) >= 11).await.unwrap();
    let main = format!("package demo;\npublic class Main {{\n    static int f(int i) {{\n        return i + 1;\n    }}\n    public static void main(String[] a) throws Exception {{\n        for (int i = 0; i < {CLASSES}; i++) Class.forName(\"demo.C\" + i);\n        int s = 0;\n        for (int i = 0; i < {TIMES}; i++) s += f(i);\n        System.out.println(\"sum \" + s);\n    }}\n}}\n");
    let others: String = (0..CLASSES).map(|i| format!("class C{i} {{ static int x = {i}; }}\n")).collect();
    std::fs::write(d.dir.join("src/demo/Main.java"), main).unwrap();
    std::fs::write(d.dir.join("src/demo/Others.java"), format!("package demo;\n{others}")).unwrap();
    d.compile_all(&["-g"], &["src/demo/Main.java", "src/demo/Others.java"]);
    let set = async |line: u32, more: Value| {
        let mut b = json!({"file": d.file(), "line": line});
        b.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        d.env.ok("debug.setBreakpoint", json!({"project": d.id, "breakpoint": b})).await["id"].clone()
    };
    set(3, json!({"log": "\"at \" + i"})).await;
    let before = d.env.events_named("debug.changed").len();
    d.start().await;
    let mut changes = 0;
    while !d.output().await.contains("sum ") {
        let id = set(9, json!({"condition": "false"})).await;
        d.env.ok("debug.removeBreakpoints", json!({"project": d.id, "ids": [id]})).await;
        changes += 1;
    }
    d.ended().await;
    let out = d.output().await;
    let missed: Vec<usize> = (0..TIMES).filter(|i| !out.contains(&format!("at {i}\n"))).collect();
    println!("改了 {changes} 次，漏了 {} 次", missed.len());
    assert!(changes > 20, "只来得及改 {changes} 次");
    assert!(missed.is_empty(), "{missed:?}");
    let events = d.env.events_named("debug.changed").len() - before;
    println!("通知了 {events} 次");
    assert!(events < 60);
}

/// 主程序一直调用另一个包里的 `Worker`，每一轮往 `ticks.txt` 里写一个字。
async fn worker() -> D {
    let d = D::new(|v| majors(v) >= 11).await.unwrap();
    std::fs::create_dir_all(d.dir.join("src/shop")).unwrap();
    std::fs::write(d.dir.join("src/demo/Main.java"), "package demo;\npublic class Main {\n    public static void main(String[] a) throws Exception {\n        for (int i = 0; i < 3000; i++) { shop.Worker.turn(i); Thread.sleep(30); }\n    }\n}\n").unwrap();
    std::fs::write(d.dir.join("src/shop/Worker.java"), "package shop;\nimport java.nio.file.*;\npublic class Worker {\n    public static void turn(int i) throws Exception {\n        Files.writeString(Path.of(\"ticks.txt\"), \"x\", StandardOpenOption.CREATE, StandardOpenOption.APPEND);\n    }\n}\n").unwrap();
    d.compile_all(&["-g"], &["src/demo/Main.java", "src/shop/Worker.java"]);
    d
}
impl D {
    async fn ticks(&self, more: u64) {
        let size = || std::fs::metadata(self.dir.join("ticks.txt")).map_or(0, |m| m.len());
        let (from, end) = (size(), Instant::now() + Duration::from_secs(30));
        while size() < from + more {
            assert!(Instant::now() < end, "程序没有在跑：{}", self.output().await);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    async fn break_in_worker(&self) {
        self.env.ok("debug.setBreakpoint", json!({"project": self.id, "breakpoint": {"file": {"root": self.dir, "path": "src/shop/Worker.java"}, "line": 4}})).await;
    }
    async fn stops_in_worker(&self) {
        self.until("stop in Worker", |s| s["phase"] == "suspended").await;
        let run = self.env.ok("run.list", json!({"project": self.id})).await["sessions"].as_array().unwrap().last().unwrap()["id"].clone();
        self.env.ok("run.stop", json!({"session": run, "force": true})).await;
    }
}

/// 不带断点启动，跑起来之后才在一个从没打过断点的包里打第一个：类早就加载了，也要认得出来。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a JDK"]
async fn the_first_breakpoint_may_come_after_the_start() {
    let d = worker().await;
    d.start().await;
    d.until("connect", |s| s["phase"] == "running").await;
    d.ticks(5).await;
    d.break_in_worker().await;
    d.stops_in_worker().await;
}

/// 刚点了调试、还没连上就去看别的项目：程序照常跑，回来之后断点管用。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a JDK"]
async fn leaving_before_the_debugger_connects() {
    let d = worker().await;
    d.break_in_worker().await;
    d.start().await;
    d.env.ok("project.close", json!({"project": d.id, "keepTerminals": true})).await;
    let end = Instant::now() + Duration::from_secs(30);
    while std::fs::metadata(d.dir.join("ticks.txt")).map_or(0, |m| m.len()) < 5 {
        assert!(Instant::now() < end, "程序没有跑起来");
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    d.env.ok("project.open", json!({"path": d.dir})).await;
    d.stops_in_worker().await;
}
