//! Node.js 断点调试，用本机的 Node 跑真实程序。
mod common;
use common::{debugging::*, native, Outside, TestEnv};
use serde_json::{json, Value};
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

async fn run(d: &D, program: &str) {
    d.start(json!({"name": "app", "type": "node", "program": program})).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn breakpoints_steps_and_values() {
    let d = D::new(&[("main.js", MAIN), ("lib/价 格.js", LIB)]).await;
    let first = d.point("main.js", "first", json!({})).await;
    let cond = d.point("main.js", "loop", json!({"condition": "i === 3"})).await;
    d.point("main.js", "print", json!({"log": "`sum is ${sum}`"})).await;
    run(&d, "main.js").await;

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
    // 变量列表也是新的值。
    let v = a.vars().await;
    assert_eq!((&var(&v, "sum")["value"], &var(&v, "i")["value"], &var(&v, "sum")["set"]), (&json!("100"), &json!("3"), &json!("var\tsum")));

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

/// 切换分支后各个文件会同时上报断点的新位置，一处也不能丢。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn breakpoints_changed_at_the_same_time_are_all_kept() {
    let env = TestEnv::new().await;
    let dir = native(env.root_dir(), "p");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.js"), "1\n".repeat(200)).unwrap();
    let id = env.ok("project.open", json!({"path": dir})).await["id"].clone();
    let mut set = tokio::task::JoinSet::new();
    for line in 0..40 {
        let (eng, id, dir) = (env.eng.clone(), id.clone(), dir.clone());
        set.spawn(async move { peekide_core::rpc::rpc(&eng, "debug.setBreakpoint", json!({"project": id, "breakpoint": {"file": {"root": dir, "path": "a.js"}, "line": line}})).await.map(drop).map_err(|e| e.message) });
    }
    while let Some(r) = set.join_next().await {
        r.unwrap().unwrap();
    }
    assert_eq!(env.ok("debug.points", json!({"project": id})).await["breakpoints"].as_array().unwrap().len(), 40);
}

#[tokio::test(flavor = "multi_thread")]
async fn exceptions_conditions_and_detach() {
    let d = D::new(&[("main.js", MAIN), ("lib/价 格.js", LIB)]).await;
    d.env.ok("debug.setException", json!({"project": d.id, "item": {"class": "RangeError", "caught": true, "uncaught": true, "enabled": true}})).await;
    let bad = d.point("main.js", "loop", json!({"condition": "missing.x"})).await;
    let hits = d.point("main.js", "sum", json!({"hits": 4})).await;
    run(&d, "main.js").await;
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
    run(&d, "dist/main.js").await;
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
    run(&d, "main.mjs").await;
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
    run(&d, "main.js").await;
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
    run(&d, "main.js").await;
    d.stopped(0).await;
    let run = d.env.ok("run.list", json!({"project": d.id})).await["sessions"][0]["id"].clone();
    let t = Instant::now();
    d.env.ok("run.stop", json!({"session": run})).await;
    d.wait("exit", async || (d.env.ok("run.list", json!({"project": d.id})).await["sessions"][0]["phase"] == "exited").then_some(())).await;
    assert!(t.elapsed() < Duration::from_secs(8));

    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut child = Outside(std::process::Command::new("node").arg(format!("--inspect=127.0.0.1:{port}")).arg("loop.js").current_dir(&d.dir).stderr(std::process::Stdio::null()).spawn().unwrap());
    d.wait("port", async || std::net::TcpStream::connect(("127.0.0.1", port)).ok()).await;
    let p = d.point("loop.js", "tick", json!({})).await;
    let s = d.env.ok("debug.attach", json!({"project": d.id, "host": "127.0.0.1", "port": port, "language": "node"})).await;
    let a = d.stopped(0).await;
    assert_eq!((json!(a.s), &a.reason["id"]), (s["id"].clone(), &json!(p)));
    d.env.ok("debug.detach", json!({"session": a.s})).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(child.0.try_wait().unwrap().is_none());
    drop(child);
    // 不是 Node 的端口要说清楚。
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    drop(l);
    d.env.ok("debug.attach", json!({"project": d.id, "host": "127.0.0.1", "port": port, "language": "node", "title": "x"})).await;
    d.ended().await;
    assert_eq!(d.session().await["error"]["code"], "noConnection");
}

/// 换走期间新起的子进程也要跑起来：它启动时等着调试器放行。
#[tokio::test(flavor = "multi_thread")]
async fn runs_on_while_its_project_is_away() {
    const LOOP: &str = "const fs = require('fs');\nsetInterval(() => {\n  fs.appendFileSync('ticks.txt', 'x'); // @tick\n}, 50);\nlet n = 0;\nsetInterval(() => require('child_process').fork('child.js', [String(n++)]), 1000);\n";
    let d = D::new(&[("main.js", LOOP), ("child.js", "require('fs').writeFileSync(`child-${process.argv[2]}.txt`, '');\n")]).await;
    d.point("main.js", "tick", json!({})).await;
    run(&d, "main.js").await;
    d.stopped(0).await;
    let children = || std::fs::read_dir(&d.dir).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().starts_with("child-")).count();
    d.env.ok("project.close", json!({"project": d.id})).await;
    let (from, end) = (children(), Instant::now() + Duration::from_secs(20));
    while children() < from + 2 {
        assert!(Instant::now() < end, "子进程没有跑起来");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    d.env.eng.register_project(&d.dir, vec![]);
    d.leave_and_return().await;
}

/// 刚点了调试、还没连上就去看别的项目：程序照常跑，回来之后断点管用；离开时新起的子进程也一样。
#[tokio::test(flavor = "multi_thread")]
async fn leaving_before_the_debugger_connects() {
    const LOOP: &str = "const fs = require('fs');\nsetInterval(() => {\n  fs.appendFileSync('ticks.txt', 'x'); // @tick\n}, 50);\nsetTimeout(() => require('child_process').fork('child.js'), 800);\n";
    const CHILD: &str = "const fs = require('fs');\nsetInterval(() => {\n  fs.appendFileSync('child.txt', 'x'); // @child\n}, 50);\n";
    let d = D::new(&[("main.js", LOOP), ("child.js", CHILD)]).await;
    let main = d.point("main.js", "tick", json!({})).await;
    d.point("child.js", "child", json!({})).await;
    run(&d, "main.js").await;
    d.env.ok("project.close", json!({"project": d.id, "keepTerminals": true})).await;
    let size = |f: &str| std::fs::metadata(d.dir.join(f)).map_or(0, |m| m.len());
    let end = Instant::now() + Duration::from_secs(20);
    while size("ticks.txt") < 10 || size("child.txt") < 5 {
        // 连得比关得快时会先停一次。
        let all = d.env.eng.state.get::<peekide_core::modules::debug::session::Sessions>().0.lock().clone();
        for s in all {
            let _ = s.resume().await;
        }
        assert!(Instant::now() < end, "没有跑起来：{} {}", size("ticks.txt"), size("child.txt"));
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    assert_eq!(d.env.ok("project.open", json!({"path": d.dir})).await["id"], d.id);
    let a = d.stopped(0).await;
    // 主程序的断点去掉之后，停下来的就是离开时才启动的那个。
    d.remove(&main).await;
    a.resume().await;
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        let b = d.stopped(0).await;
        if b.frames().await[0]["file"]["path"] == "child.js" {
            break;
        }
        b.resume().await;
        assert!(Instant::now() < end, "子进程的断点没有补上");
    }
    d.env.ok("project.close", json!({"project": d.id})).await;
    let (from, end) = (size("child.txt"), Instant::now() + Duration::from_secs(10));
    while size("child.txt") < from + 5 {
        assert!(Instant::now() < end, "关掉项目后还停在断点上");
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

/// 真实的工具链：用 Vitest 跑本仓库的一条前端用例，断点打在被测的 TypeScript 里。没装依赖时跳过。
#[tokio::test(flavor = "multi_thread")]
async fn vitest_in_this_repository() {
    let repo: std::path::PathBuf = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap().components().collect();
    if !repo.join("node_modules/vitest/vitest.mjs").is_file() {
        return;
    }
    let mut d = D::new(&[]).await;
    let p = d.env.eng.register_project(&repo, vec![]);
    (d.id, d.dir) = (p.id.clone(), repo.clone());
    let text = std::fs::read_to_string(repo.join("src/state/layout.ts")).unwrap();
    let line = text.lines().position(|l| l.contains("if (tab?.mayClose")).unwrap();
    d.env.ok("debug.setBreakpoint", json!({"project": d.id, "breakpoint": {"file": d.file("src/state/layout.ts"), "line": line, "condition": "id === 'b'"}})).await;
    d.start(json!({"name": "t", "type": "node", "program": "node_modules/vitest/vitest.mjs", "args": ["run", "src/state/layout.test.ts"]})).await;
    let a = d.stopped(0).await;
    assert_eq!((a.place().await, a.eval("tab.title").await), (("src/state/layout.ts".into(), line as u64), "\"b\"".into()));
    a.resume().await;
    d.ended().await;
    assert!(d.output().await.contains("1 passed"), "{}", d.output().await);
}

#[tokio::test(flavor = "multi_thread")]
async fn values_as_tables() {
    let main = r#"class Row { constructor(n) { this.n = n; } get twice() { throw new Error('ran'); } }
const rows = Array.from({ length: 300 }, (_, i) => ({ name: 'n' + i, qty: i }));
rows[1] = { name: '二\ud800', get price() { throw new Error('ran'); }, tags: ['a', { b: 1 }] };
const map = new Map([['x', { a: 1 }], [{ k: 1 }, { a: 2 }]]);
const typed = new Float64Array([1.5, 2]);
const items = [new Row(1), new Row(2)];
const mixed = [1, , 'x', null, new Date(0), () => 1, 9n];
const empty = [];
console.log('done', rows.length); // @table
"#;
    let d = D::new(&[("main.js", main)]).await;
    d.point("main.js", "table", json!({})).await;
    run(&d, "main.js").await;
    let a = d.stopped(0).await;
    let v = a.vars().await;
    assert_eq!(["rows", "map", "typed", "items", "mixed"].map(|n| var(&v, n)["table"] == true), [true; 5]);
    assert!(var(&v, "empty")["table"].is_null());

    let t = a.table("rows", 0, 2).await;
    assert_eq!((&t["type"], &t["total"], &t["width"]), (&json!("Array"), &json!(300), &json!(4)));
    assert_eq!((&t["columns"], &t["numeric"], &t["index"]), (&json!(["name", "qty", "price", "tags"]), &json!([false, true, false, false]), &json!(["0", "1"])));
    assert_eq!(t["rows"], json!([["n0", "0", "", ""], ["二\u{fffd}", "", "(…)", "[a, {…}]"]]));
    let t = a.table("rows // 注释", 299, 100).await;
    assert_eq!((&t["index"], &t["rows"]), (&json!(["299"]), &json!([["n299", "299", "", ""]])));
    assert_eq!(a.table("rows.filter((r) => r.qty > 297)", 0, 9).await["total"], 2);
    let t = a.table("map", 0, 9).await;
    assert_eq!((&t["index"], &t["columns"], &t["rows"]), (&json!(["x", "{k: 1}"]), &json!(["a"]), &json!([["1"], ["2"]])));
    assert_eq!(a.table("typed", 1, 9).await["rows"], json!([["2"]]));
    assert_eq!(a.table("items", 0, 1).await["columns"], json!(["n"]));
    assert_eq!(a.table("new Set([5, 6, 7])", 1, 1).await["rows"], json!([["6"]]));
    let t = a.table("mixed", 0, 9).await;
    assert_eq!((&t["columns"], &t["rows"]), (&json!(["value"]), &json!([["1"], [""], ["x"], ["null"], ["1970-01-01T00:00:00.000Z"], ["ƒ "], ["9"]])));
    assert_eq!(a.table("({ a: 1, b: 2 })", 1, 9).await["index"], json!(["b"]));
    assert_eq!(a.table("'text'", 0, 9).await, "notTable: String");
    assert_eq!(a.table("nope", 0, 9).await, "eval: ReferenceError: nope is not defined");
    // 表达式只执行一次，翻页取的是同一个值；关掉就放掉。
    let t = a.table("Array(300).fill(rows.push({}))", 0, 1).await;
    assert_eq!((&t["rows"], &a.page(&t, 299, 9).await["rows"]), (&json!([["301"]]), &json!([["301"]])));
    assert_eq!(a.eval("rows.length").await, "301");
    a.drop_table(&t).await;
    assert!(a.page(&t, 0, 1).await.is_string());
    a.resume().await;
}
