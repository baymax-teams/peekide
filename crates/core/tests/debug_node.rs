//! Node.js 断点调试，用本机的 Node 跑真实程序。
mod common;
use common::*;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const MAIN: &str = r#"const { price } = require('./lib/价 格.js');
class Order {
  constructor(id, qty) { this.id = id; this.qty = qty; this.tags = ['甲', 'b']; this.stock = new Map([['x', 1], ['y', { n: 2 }]]); }
  get total() { return this.qty * 2; }
  sum(times) {
    const r = this.qty * times; // @sum
    return r;
  }
}
const order = new Order('A1', 3); // @first
let sum = 0;
for (let i = 0; i < 5; i++) {
  sum += order.sum(i); // @loop
}
console.log('sum ' + sum, price(2)); // @print
const big = Array.from({ length: 250 }, (_, i) => i);
try {
  throw new RangeError('no way');
} catch (e) {
  console.log('caught', e.message); // @caught
}
setTimeout(() => {
  console.log('later', big.length); // @later
}, 10);
"#;
const LIB: &str = "exports.price = (n) => {\n  const each = 7;\n  return n * each; // @price\n};\n";

struct D {
    env: TestEnv,
    id: String,
    dir: PathBuf,
}
struct At<'a> {
    d: &'a D,
    s: String,
    seq: u64,
    thread: Value,
    reason: Value,
    frame: usize,
}

impl D {
    async fn new(files: &[(&str, &str)]) -> Self {
        let env = TestEnv::new().await;
        let dir = env.root_dir().join("项目 a");
        for (f, text) in files {
            let p = native(dir.clone(), f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        let p = env.eng.register_project(&dir, vec![]);
        Self { env, id: p.id.clone(), dir }
    }
    fn file(&self, path: &str) -> Value {
        json!({"root": self.dir, "path": path})
    }
    fn line(&self, path: &str, mark: &str) -> u64 {
        let text = std::fs::read_to_string(native(self.dir.clone(), path)).unwrap();
        text.lines().position(|l| l.contains(&format!("@{mark}"))).unwrap_or_else(|| panic!("no @{mark}")) as u64
    }
    async fn point(&self, path: &str, mark: &str, extra: Value) -> String {
        let mut b = json!({"file": self.file(path), "line": self.line(path, mark)});
        b.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        self.env.ok("debug.setBreakpoint", json!({"project": self.id, "breakpoint": b})).await["id"].as_str().unwrap().into()
    }
    async fn remove(&self, id: &str) {
        self.env.ok("debug.removeBreakpoints", json!({"project": self.id, "ids": [id]})).await;
    }
    async fn start(&self, mut config: Value) {
        config["env"] = json!({"NO_COLOR": "1"});
        self.env.ok("run.start", json!({"project": self.id, "config": config, "options": {"debug": true}})).await;
    }
    async fn node(&self, program: &str) {
        self.start(json!({"name": "app", "type": "node", "program": program})).await;
    }
    async fn session(&self) -> Value {
        let s = self.env.ok("debug.sessions", json!({"project": self.id})).await;
        s.as_array().unwrap().last().cloned().unwrap_or_default()
    }
    async fn output(&self) -> String {
        let l = self.env.ok("run.list", json!({"project": self.id})).await;
        let Some(s) = l["sessions"].as_array().unwrap().last().cloned() else { return String::new() };
        let o = self.env.ok("run.read", json!({"session": s["id"], "from": 0})).await;
        format!("{}{}", o["chunks"].as_array().unwrap().iter().map(|c| c["text"].as_str().unwrap()).collect::<String>(), if s["error"].is_null() { String::new() } else { s["error"].to_string() })
    }
    async fn wait<T>(&self, what: &str, f: impl AsyncFn() -> Option<T>) -> T {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(v) = f().await {
                return v;
            }
            assert!(Instant::now() < end, "{what}: {} {}", self.session().await, self.output().await);
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    }
    /// 等到第 `after` 次之后的停下。
    async fn stopped(&self, after: u64) -> At<'_> {
        let s = self.wait("stop", async || Some(self.session().await).filter(|s| s["stop"]["seq"].as_u64().is_some_and(|q| q > after))).await;
        At { d: self, s: s["id"].as_str().unwrap().into(), seq: s["stop"]["seq"].as_u64().unwrap(), thread: s["stop"]["thread"].clone(), reason: s["stop"]["reason"].clone(), frame: 0 }
    }
    async fn ended(&self) {
        self.wait("end", async || (self.session().await["phase"] == "ended").then_some(())).await;
    }
}
impl At<'_> {
    fn args(&self) -> Value {
        json!({"session": self.s, "stop": self.seq, "thread": self.thread, "frame": self.frame})
    }
    fn with(&self, more: Value) -> Value {
        let mut a = self.args();
        a.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        a
    }
    async fn vars(&self) -> Vec<Value> {
        self.d.env.ok("debug.variables", self.args()).await.as_array().unwrap().clone()
    }
    async fn children(&self, v: &Value) -> Vec<Value> {
        self.d.env.ok("debug.children", self.with(json!({"ref": v["ref"]}))).await.as_array().unwrap().clone()
    }
    async fn eval(&self, e: &str) -> String {
        match self.d.env.rpc("debug.evaluate", self.with(json!({"expression": e}))).await {
            Ok(v) => v["value"].as_str().unwrap().into(),
            Err(e) => format!("{}: {}", e.code, e.message),
        }
    }
    async fn frames(&self) -> Vec<Value> {
        self.d.env.ok("debug.frames", self.args()).await["frames"].as_array().unwrap().clone()
    }
    /// 顶层帧的 (文件, 行)。
    async fn place(&self) -> (String, u64) {
        let f = &self.frames().await[0];
        (f["file"]["path"].as_str().unwrap_or_default().into(), f["line"].as_u64().unwrap())
    }
    async fn go(&self, cmd: &str, more: Value) {
        let mut a = json!({"session": self.s});
        a.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        self.d.env.ok(cmd, a).await;
    }
    async fn resume(&self) {
        self.go("debug.resume", json!({})).await;
    }
    async fn step(&self, kind: &str) -> At<'_> {
        self.go("debug.step", json!({"kind": kind})).await;
        self.d.stopped(self.seq).await
    }
}
fn var<'a>(v: &'a [Value], name: &str) -> &'a Value {
    v.iter().find(|v| v["name"] == name).unwrap_or_else(|| panic!("no {name} in {v:#?}"))
}

#[tokio::test(flavor = "multi_thread")]
async fn breakpoints_steps_and_values() {
    let d = D::new(&[("main.js", MAIN), ("lib/价 格.js", LIB)]).await;
    let first = d.point("main.js", "first", json!({})).await;
    let cond = d.point("main.js", "loop", json!({"condition": "i === 3"})).await;
    d.point("main.js", "print", json!({"log": "`sum is ${sum}`"})).await;
    d.node("main.js").await;

    // 第一行就停得住。
    let a = d.stopped(0).await;
    assert_eq!(a.reason, json!({"kind": "breakpoint", "id": first}));
    assert_eq!(a.place().await, ("main.js".into(), d.line("main.js", "first")));
    a.resume().await;

    let a = d.stopped(a.seq).await;
    assert_eq!(a.reason["id"], json!(cond));
    let v = a.vars().await;
    assert_eq!((&var(&v, "i")["value"], &var(&v, "sum")["value"], &var(&v, "i")["kind"]), (&json!("3"), &json!("9"), &json!("local")));
    let order = var(&v, "order");
    assert_eq!((&order["type"], &order["path"]), (&json!("Order"), &json!("order")));
    assert_eq!(order["value"], "Order {id: \"A1\", qty: 3, tags: Array(2), stock: Map(2)}");
    let f = a.children(order).await;
    assert_eq!((&var(&f, "id")["value"], &var(&f, "id")["path"]), (&json!("\"A1\""), &json!("order.id")));
    let tags = a.children(var(&f, "tags")).await;
    assert_eq!((&tags[0]["value"], &tags[0]["path"], &tags[0]["kind"]), (&json!("\"甲\""), &json!("order.tags[0]"), &json!("element")));
    let stock = a.children(var(&f, "stock")).await;
    let e = a.children(var(&stock, "entries")).await;
    assert_eq!((&e[0]["name"], &e[0]["value"], &e[1]["value"]), (&json!("\"x\""), &json!("1"), &json!("{…}")));

    // 求值、改值。
    assert_eq!(a.eval("order.sum(10) + 1").await, "31");
    assert_eq!(a.eval("order.total").await, "6");
    assert_eq!(a.eval("{ a: [i, sum] }").await, "{a: Array(2)}");
    assert_eq!(a.eval("nope").await, "eval: ReferenceError: nope is not defined");
    assert!(a.eval("a b").await.starts_with("eval: SyntaxError"));
    assert_eq!(a.eval("null.x").await, "threw: TypeError: Cannot read properties of null (reading 'x')");
    let pure = |e: &str| a.with(json!({"expression": e, "pure": true}));
    assert_eq!(d.env.ok("debug.evaluate", pure("order.qty")).await["value"], "3");
    assert_eq!(d.env.rpc("debug.evaluate", pure("order.qty = 5")).await.unwrap_err().code, "notPure");
    d.env.ok("debug.setValue", a.with(json!({"target": var(&v, "sum")["set"], "expression": "100"}))).await;
    d.env.ok("debug.setValue", a.with(json!({"target": var(&f, "qty")["set"], "expression": "4"}))).await;
    assert_eq!((a.eval("sum").await, a.eval("order.qty").await), ("100".into(), "4".into()));

    // 单步。
    let a = a.step("into").await;
    let f = a.frames().await;
    assert_eq!((&f[0]["method"], &f[0]["line"], &f[1]["file"]["path"]), (&json!("sum"), &json!(d.line("main.js", "sum")), &json!("main.js")));
    assert_eq!(var(&a.vars().await, "times")["value"], "3");
    assert_eq!(a.reason, json!({"kind": "step"}));
    let a = a.step("over").await;
    assert_eq!(var(&a.vars().await, "r")["value"], "12");
    let caller = At { frame: 1, thread: a.thread.clone(), reason: Value::Null, s: a.s.clone(), ..a };
    assert_eq!(caller.eval("i").await, "3");
    let a = a.step("out").await;
    // 返回后停在调用处之后的下一句，即循环的 i++。
    assert_eq!(a.place().await.1, d.line("main.js", "loop") - 1);

    // 运行中改断点；运行到光标处。
    d.remove(&cond).await;
    d.point("lib/价 格.js", "price", json!({})).await;
    a.resume().await;
    let a = d.stopped(a.seq).await;
    assert_eq!((a.place().await.0, a.eval("n * each").await), ("lib/价 格.js".into(), "14".into()));
    a.go("debug.runTo", json!({"file": d.file("main.js"), "line": d.line("main.js", "later")})).await;
    let a = d.stopped(a.seq).await;
    assert_eq!((a.reason.clone(), a.place().await.1), (json!({"kind": "goto"}), d.line("main.js", "later")));
    // 大数组分页。
    let v = a.vars().await;
    let scopes: Vec<_> = v.iter().filter(|v| v["kind"] == "scope").collect();
    let outer = a.children(scopes[0]).await;
    let big = var(&outer, "big");
    let page = a.children(big).await;
    assert_eq!((page.len(), &page[99]["value"], &page[99]["path"], &page[100]["name"]), (101, &json!("99"), &json!("big[99]"), &json!("150 more")));
    let page = a.children(&page[100]).await;
    assert_eq!((&page[0]["name"], &page[0]["value"]), (&json!("100"), &json!("100")));
    a.resume().await;
    d.ended().await;
    let out = d.output().await;
    assert!(out.contains("sum is 12") && out.contains("later 250") && !out.contains("ebugger"), "{out}");
}

#[tokio::test(flavor = "multi_thread")]
async fn exceptions_conditions_and_detach() {
    let d = D::new(&[("main.js", MAIN), ("lib/价 格.js", LIB)]).await;
    d.env.ok("debug.setException", json!({"project": d.id, "item": {"class": "RangeError", "caught": true, "uncaught": true, "enabled": true}})).await;
    let bad = d.point("main.js", "loop", json!({"condition": "missing.x"})).await;
    let hits = d.point("main.js", "sum", json!({"hits": 4})).await;
    d.node("main.js").await;
    let a = d.stopped(0).await;
    // 条件出错要停下来说明。
    assert_eq!(a.reason, json!({"kind": "breakpoint", "id": bad, "error": "ReferenceError: missing is not defined"}));
    d.remove(&bad).await;
    a.resume().await;
    let a = d.stopped(a.seq).await;
    assert_eq!((&a.reason["id"], a.eval("times").await), (&json!(hits), "3".into()));
    d.remove(&hits).await;
    a.resume().await;
    let a = d.stopped(a.seq).await;
    assert_eq!(a.reason, json!({"kind": "exception", "class": "RangeError", "message": "no way", "caught": true}));
    // 断开后程序照常跑完。
    d.env.ok("debug.detach", json!({"session": a.s})).await;
    d.wait("output", async || d.output().await.contains("later 250").then_some(())).await;
}

/// 编译到别处的 TypeScript、内嵌 source map 且与源文件同名的脚本，都能在源文件里打断点。
#[tokio::test(flavor = "multi_thread")]
async fn typescript_through_source_maps() {
    let ts = "interface Item {\n  n: number;\n}\n\nexport function twice(i: Item): number {\n  const r: number = i.n * 2; // @twice\n  return r;\n}\n";
    // tsc 的输出。
    let js = "\"use strict\";\nObject.defineProperty(exports, \"__esModule\", { value: true });\nexports.twice = twice;\nfunction twice(i) {\n    const r = i.n * 2; // @twice\n    return r;\n}\n//# sourceMappingURL=util.js.map\n";
    let map = r#"{"version":3,"file":"util.js","sources":["../src/util.ts"],"names":[],"mappings":";;;AAIA,eAAsB,CAAO;IAC3B,MAAM,CAAC,GAAW,CAAC,CAAC,CAAC,GAAG,CAAC,CAAC,CAAC,SAAS;IACpC,OAAO,CAAC,CAAC;AACX,CAAC"}"#;
    let main = "const { twice } = require('./util.js');\nconst v = twice({ n: 21 }); // @call\nconsole.log('v', v);\n";
    let d = D::new(&[("src/util.ts", ts), ("dist/util.js", js), ("dist/util.js.map", map), ("dist/main.js", main)]).await;
    let p = d.point("src/util.ts", "twice", json!({})).await;
    let call = d.point("dist/main.js", "call", json!({})).await;
    d.node("dist/main.js").await;
    let a = d.stopped(0).await;
    assert_eq!(a.reason["id"], json!(call));
    // 正单步经过的调用里也有断点：先停在断点上。
    let a = a.step("over").await;
    assert_eq!((&a.reason["id"], a.place().await), (&json!(p), ("src/util.ts".into(), d.line("src/util.ts", "twice"))));
    let points = d.env.ok("debug.points", json!({"project": d.id})).await;
    assert_eq!((&points["breakpoints"][0]["bound"], &points["breakpoints"][0]["actual"]), (&json!(true), &json!(5)));
    assert_eq!(a.eval("i.n").await, "21");
    let a = a.step("over").await;
    assert_eq!(a.place().await, ("src/util.ts".into(), 6));
    a.resume().await;
    d.ended().await;
}

/// ES 模块：由 V8 在执行之前通知。
#[tokio::test(flavor = "multi_thread")]
async fn modules_through_source_maps() {
    let map = r#"{"version":3,"sources":["a.ts"],"names":[],"mappings":"AACA;;;AAGA"}"#;
    let lib = format!("export const a = 1;\n// 这几行\n// 是转换时加的\nexport const b = a + 1;\n//# sourceMappingURL=data:application/json;base64,{}\n", base64(map.as_bytes()));
    let src = "// 源文件\nexport const a: number = 1;\n\n\nexport const b: number = a + 1; // @b\n";
    let d = D::new(&[("main.mjs", "import { b } from './out/a.mjs';\nconsole.log('b', b);\n"), ("out/a.mjs", &lib), ("out/a.ts", src)]).await;
    let p = d.point("out/a.ts", "b", json!({})).await;
    d.node("main.mjs").await;
    let a = d.stopped(0).await;
    assert_eq!((&a.reason["id"], a.place().await), (&json!(p), ("out/a.ts".into(), 4)));
    a.resume().await;
    d.ended().await;
}

fn base64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    b.chunks(3)
        .flat_map(|c| {
            let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
            (0..4).map(move |i| if i <= c.len() { T[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' })
        })
        .collect()
}

/// 单步跳过 `require`：被加载的脚本带着 source map 时，不能停到它里面去。
#[tokio::test(flavor = "multi_thread")]
async fn stepping_over_a_module_with_a_map() {
    let map = r#"{"version":3,"sources":["a.ts"],"names":[],"mappings":"AAAA;AACA"}"#;
    let url = format!("data:application/json;charset=utf-8,{}", map.replace('"', "%22"));
    let lib = format!("exports.a = 1;\nexports.b = 2;\n//# sourceMappingURL={url}\n");
    let d = D::new(&[("main.js", "let x = 1; // @start\nconst a = require('./a.js');\nx = a.b; // @after\nconsole.log(x);\n"), ("a.js", &lib), ("a.ts", "exports.a = 1;\nexports.b = 2;\n")]).await;
    d.point("main.js", "start", json!({})).await;
    d.node("main.js").await;
    let a = d.stopped(0).await;
    let a = a.step("over").await;
    assert_eq!(a.place().await, ("main.js".into(), 1));
    let a = a.step("over").await;
    assert_eq!(a.place().await, ("main.js".into(), 2));
    a.resume().await;
    d.ended().await;
}

/// npm 脚本：停在脚本启动的程序里，而不是 npm 里；它的子进程也能调试。
#[tokio::test(flavor = "multi_thread")]
async fn npm_scripts_and_child_processes() {
    let main = "import { spawnSync } from 'node:child_process';\nconst here = 'parent'; // @parent\nconst r = spawnSync(process.execPath, ['child.mjs'], { encoding: 'utf8' });\nconsole.log(here, r.stdout.trim(), JSON.stringify(r.stderr));\n";
    let child = "const n = 40 + 2;\nconsole.log('child', n); // @child\n";
    let d = D::new(&[("package.json", r#"{"name": "t", "scripts": {"go": "node main.mjs"}}"#), ("main.mjs", main), ("child.mjs", child)]).await;
    d.point("main.mjs", "parent", json!({})).await;
    d.point("child.mjs", "child", json!({})).await;
    d.start(json!({"name": "go", "type": "npm", "script": "go"})).await;
    let a = d.stopped(0).await;
    assert_eq!(a.place().await.0, "main.mjs");
    let threads = d.env.ok("debug.threads", json!({"session": a.s})).await;
    assert!(threads[0]["name"].as_str().unwrap().starts_with("main.mjs ["), "{threads}");
    a.resume().await;
    let a = d.stopped(a.seq).await;
    assert_eq!((a.place().await.0, a.eval("n").await), ("child.mjs".into(), "42".into()));
    a.resume().await;
    d.ended().await;
    let out = d.output().await;
    assert!(out.contains("parent child") && out.contains("42"), "{out}");
}

/// 停在断点上时点停止；附加到已经开着调试口的程序，断开后它继续运行。
#[tokio::test(flavor = "multi_thread")]
async fn stop_and_attach() {
    let d = D::new(&[("main.js", MAIN), ("lib/价 格.js", LIB), ("loop.js", "let n = 0;\nsetInterval(() => {\n  n++; // @tick\n}, 20);\n")]).await;
    d.point("main.js", "first", json!({})).await;
    d.node("main.js").await;
    d.stopped(0).await;
    let run = d.env.ok("run.list", json!({"project": d.id})).await["sessions"][0]["id"].clone();
    let t = Instant::now();
    d.env.ok("run.stop", json!({"session": run})).await;
    d.wait("exit", async || (d.env.ok("run.list", json!({"project": d.id})).await["sessions"][0]["phase"] == "exited").then_some(())).await;
    assert!(t.elapsed() < Duration::from_secs(8));

    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut child = std::process::Command::new("node").arg(format!("--inspect=127.0.0.1:{port}")).arg("loop.js").current_dir(&d.dir).stderr(std::process::Stdio::null()).spawn().unwrap();
    d.wait("port", async || std::net::TcpStream::connect(("127.0.0.1", port)).ok()).await;
    let p = d.point("loop.js", "tick", json!({})).await;
    let s = d.env.ok("debug.attach", json!({"project": d.id, "host": "127.0.0.1", "port": port, "language": "node"})).await;
    let a = d.stopped(0).await;
    assert_eq!((json!(a.s), &a.reason["id"]), (s["id"].clone(), &json!(p)));
    d.env.ok("debug.detach", json!({"session": a.s})).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(child.try_wait().unwrap().is_none());
    child.kill().unwrap();
    // 不是 Node 的端口要说清楚。
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    drop(l);
    d.env.ok("debug.attach", json!({"project": d.id, "host": "127.0.0.1", "port": port, "language": "node", "title": "x"})).await;
    d.ended().await;
    assert_eq!(d.session().await["error"]["code"], "noConnection");
}
