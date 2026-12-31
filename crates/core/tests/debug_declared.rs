//! 由扩展清单说明的调试器：照常启动，再把适配器附加上去。
mod common;
use common::debugging::*;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const MAIN: &str = r#"import 'dart:async';

import 'package:flutter/widgets.dart';

class Item {
  Item(this.name, this.price);
  final String name;
  double price;
  double get twice => price * 2;
  @override
  String toString() => 'Item($name)';
}

class Cart {
  final items = <Item>[for (var i = 0; i < 250; i++) Item('n$i', i * 1.5)];
  final byName = {'a': Item('a', 1), 'b': Item('b', 2)};
  double total() {
    var sum = 0.0; // @into
    for (final i in items) {
      sum += i.price;
    }
    return sum;
  }
}

var ticks = 0;
var fail = 0;
final cart = Cart();

Future<int> later(int n) async {
  await Future<void>.delayed(const Duration(milliseconds: 5));
  final doubled = n * 2; // @doubled
  return doubled;
}

Future<void> tick() async {
  ticks++;
  var long = 'x' * 900;
  final sum = cart.total(); // @sum
  print('tick $ticks $sum ${long.length}'); // @print
  final d = await later(ticks);
  if (fail == 1) {
    fail = 0;
    try {
      throw FormatException('caught $d'); // @caught
    } catch (_) {}
  }
  if (fail == 2) {
    fail = 0;
    throw StateError('uncaught $d'); // @uncaught
  }
}

void main() {
  Timer.periodic(const Duration(milliseconds: 300), (_) => tick());
  runApp(const Directionality(textDirection: TextDirection.ltr, child: Text('ticks')));
}
"#;
const TEST: &str = r#"import 'package:flutter_test/flutter_test.dart';

void main() {
  test('adds', () {
    final sum = 1 + 1; // @adds
    expect(sum, 2);
  });
  test('other', () => fail('must not run'));
}
"#;

const FILE: &str = "app/lib/main.dart";

/// 假的 SDK：运行时说出地址，附加时照真的那样应答（实测记录在开发文档 35）。应用和适配器各是一个 Node 脚本。
fn fake(d: &D) -> PathBuf {
    let home = d.env.root_dir().join("sdk");
    let dart = home.join("bin/cache/dart-sdk/bin");
    std::fs::create_dir_all(&dart).unwrap();
    std::fs::create_dir_all(home.join("packages/flutter_tools")).unwrap();
    std::fs::write(home.join("version"), "3.50.4").unwrap();
    std::fs::write(home.join("bin/app.js"), APP).unwrap();
    std::fs::write(home.join("bin/flutter.bat"), "@node \"%~dp0app.js\" %*\r\n").unwrap();
    std::fs::write(home.join("bin/flutter"), "#!/bin/sh\nexec node \"$(dirname \"$0\")/app.js\" \"$@\"\n").unwrap();
    if cfg!(windows) {
        // 清单里写的是 `dart.exe debug_adapter`：换成 Node，它会去运行工作目录里的 `debug_adapter.js`。
        let node = std::process::Command::new("node").args(["-p", "process.execPath"]).output().unwrap();
        let node = String::from_utf8(node.stdout).unwrap();
        let to = dart.join("dart.exe");
        std::fs::hard_link(node.trim(), &to).or_else(|_| std::fs::copy(node.trim(), &to).map(drop)).unwrap();
        std::fs::write(d.dir.join("app/debug_adapter.js"), ADAPTER).unwrap();
    } else {
        std::fs::write(dart.join("adapter.js"), ADAPTER).unwrap();
        std::fs::write(dart.join("dart"), "#!/bin/sh\nexec node \"$(dirname \"$0\")/adapter.js\" \"$@\"\n").unwrap();
    }
    #[cfg(unix)]
    for f in [home.join("bin/flutter"), dart.join("dart")] {
        std::fs::set_permissions(f, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    }
    home
}
const APP: &str = r#"
const http = require('http'), a = process.argv.slice(2);
console.log('ARGS ' + JSON.stringify(a));
const s = http.createServer((q, r) => { console.log('GOT ' + q.url); r.end(); }).listen(0, '127.0.0.1', () => {
  console.log('Flutter run key commands.');
  if (!a.includes('--start-paused')) return;
  process.stdout.write('A Dart VM Service on Fake is available at: http://127.0.0.1');
  setTimeout(() => console.log(`:${s.address().port}/x=/`), 60);
});
process.stdin.on('data', (d) => { console.log('KEY ' + JSON.stringify(String(d))); if (String(d).trim() === 'q') process.exit(0); });
"#;
const ADAPTER: &str = include_str!("data/debug-adapter.js");

#[tokio::test(flavor = "multi_thread")]
async fn an_adapter_is_attached_to_an_ordinary_run() {
    let lines: String = (1..=99).map(|n| format!("// {n} @l{n}.\n")).collect();
    let d = D::new(&[("app/pubspec.yaml", "name: demo\ndependencies:\n  flutter:\n    sdk: flutter\n"), (FILE, &lines)]).await;
    let sdk = d.env.ok("sdk.add", json!({"path": fake(&d)})).await;
    d.env.ok("sdk.setDefault", json!({"kind": "flutter", "id": sdk["id"]})).await;
    let point = async |n: u32, extra: Value| d.point(FILE, &format!("l{n}."), extra).await;
    let config = |mode: &str| json!({"name": "app", "type": "flutter", "cwd": "app", "device": "fake", "mode": mode});
    let run = async || d.env.ok("run.list", json!({"project": d.id})).await["sessions"].as_array().unwrap().last().unwrap().clone();

    let (p10, p20) = (point(10, json!({})).await, point(20, json!({"hits": 2})).await);
    d.env.ok("debug.setException", json!({"project": d.id, "item": {"id": "all", "class": "", "caught": false, "uncaught": true, "enabled": true}})).await;
    d.start(config("debug")).await;
    // 入口那一停不给用户看，直接到第一个断点；没说命中了哪个，按位置认出来。
    let a = d.stopped(0).await;
    assert_eq!((&a.reason, a.place().await), (&json!({"kind": "breakpoint", "id": p10}), (FILE.into(), 9)));
    let s = d.session().await;
    assert_eq!((&s["language"], &s["address"], &s["phase"]), (&json!("dart"), &json!("Dart"), &json!("suspended")));
    let b = d.env.ok("debug.points", json!({"project": d.id})).await["breakpoints"].take();
    assert!(b.as_array().unwrap().iter().all(|b| b["bound"] == true && b["actual"] == b["line"]), "{b}");
    d.wait("what the adapter did", async || {
        let o = d.output().await;
        ["\"--start-paused\"]", "GOT /x=/attach?true", "GOT /x=/filters?Unhandled", "GOT /x=/answer?false"].iter().all(|t| o.contains(t)).then_some(())
    }).await;

    let v = a.vars().await;
    assert_eq!((&v[0]["long"], &v[1]["kind"], &v[1]["name"]), (&json!("long"), &json!("scope"), &json!("Globals")));
    assert_eq!(d.env.ok("debug.text", a.with(json!({"ref": "long"}))).await, "clipboard long");
    assert_eq!(a.eval("bad").await, "eval: Undefined name 'bad'.");
    let set = d.env.ok("debug.setValue", a.with(json!({"target": "n", "expression": " 5 "}))).await;
    assert_eq!(set["value"], "repl n = 5");

    // 一行停了三次，用户只按一下。
    let a = a.step("over").await;
    assert_eq!((&a.reason["kind"], a.place().await.1), (&json!("step"), 10));
    // 没有代码的行如实说，不会一直等。
    let e = d.env.rpc("debug.runTo", json!({"session": a.s, "file": d.file(FILE), "line": 59})).await.unwrap_err();
    assert_eq!(e.code, "noCode");
    d.env.ok("debug.runTo", json!({"session": a.s, "file": d.file(FILE), "line": 14})).await;
    let a = d.stopped(a.seq).await;
    assert_eq!((&a.reason["kind"], a.place().await.1), (&json!("goto"), 14));
    // 途中的第 20 行要第二次才停，这次越过去，光标处的照样停。
    d.env.ok("debug.runTo", json!({"session": a.s, "file": d.file(FILE), "line": 29})).await;
    let a = d.stopped(a.seq).await;
    assert_eq!((&a.reason["kind"], a.place().await.1), (&json!("goto"), 29));
    a.resume().await;
    let a = d.stopped(a.seq).await;
    assert_eq!(a.reason, json!({"kind": "exception", "class": "StateError", "message": "Bad state: x (1)", "caught": false}));

    // 停着时重新启动应用：那一次作废，新的线程上断点照样管用。
    // 回答和重新启动谁先到不一定，后者先到时回答就作废了。
    let r = a.eval("restart").await;
    assert!(r == "ok" || r.starts_with("resumed"), "{r}");
    let a = d.stopped(a.seq).await;
    assert_eq!(a.reason["id"], p10.as_str());
    a.resume().await;
    let a = d.stopped(a.seq).await;
    assert_eq!(a.reason["id"], p20.as_str());
    d.env.ok("debug.removeBreakpoints", json!({"project": d.id, "ids": [p10, p20, "all"]})).await;
    a.resume().await;
    d.wait("running", async || (d.session().await["phase"] == "running").then_some(())).await;
    d.env.ok("debug.pause", json!({"session": a.s})).await;
    let a = d.stopped(a.seq).await;
    assert_eq!((&a.reason["kind"], a.frames().await.len()), (&json!("pause"), 0));

    // 断开：应用接着跑，停止时仍按它自己的办法退出。
    d.env.ok("debug.detach", json!({"session": a.s})).await;
    d.wait("goodbye", async || d.output().await.contains("GOT /x=/bye").then_some(())).await;
    assert_eq!((&d.session().await["phase"], &run().await["phase"]), (&json!("ended"), &json!("ready")));
    d.env.ok("run.stop", json!({"session": run().await["id"]})).await;
    let end = d.wait("exit", async || Some(run().await).filter(|s| s["phase"] == "exited")).await;
    assert_eq!(end["exitCode"], 0);
    assert!(d.output().await.contains(r#"KEY "q\n""#), "{}", d.output().await);

    // 不能调试的模式：照常运行，不多带参数。
    d.start(config("release")).await;
    d.wait("ready", async || (run().await["phase"] == "ready").then_some(())).await;
    assert!(!d.output().await.contains("--start-paused") && run().await["debug"] == false);
    d.env.ok("run.stop", json!({"session": run().await["id"], "force": true})).await;
}

/// 真的走一遍。第一次要编译整个应用。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Flutter (FLUTTER_ROOT) and a device (PEEKIDE_DEVICE)"]
async fn a_real_app_is_debugged() {
    let root = PathBuf::from(std::env::var_os("FLUTTER_ROOT").expect("FLUTTER_ROOT"));
    let device = std::env::var("PEEKIDE_DEVICE").expect("PEEKIDE_DEVICE");
    let d = D::new(&[("README.md", "")]).await;
    let exe = root.join(if cfg!(windows) { "bin/flutter.bat" } else { "bin/flutter" });
    let made = std::process::Command::new(exe).args(["create", "--project-name", "demo", "app"]).current_dir(&d.dir).status().unwrap();
    assert!(made.success());
    std::fs::write(d.dir.join("app/lib/main.dart"), MAIN).unwrap();
    std::fs::write(d.dir.join("app/test/widget_test.dart"), TEST).unwrap();
    // 手机、模拟器的编号是一长串，按平台找。
    let blank = json!({"name": "app", "type": "flutter", "cwd": "app"});
    let list = d.env.ok("run.choices", json!({"project": d.id, "config": blank, "field": "device"})).await;
    let found = list.as_array().unwrap().iter().find(|x| x["value"] == device.as_str() || x["note"].as_str().is_some_and(|n| n.starts_with(&device))).unwrap_or_else(|| panic!("no {device}: {list}"));
    let config = json!({"name": "app", "type": "flutter", "cwd": "app", "device": found["value"]});

    let first = d.point(FILE, "sum", json!({})).await;
    let began = Instant::now();
    d.start(config).await;
    let session = async || d.env.ok("run.list", json!({"project": d.id})).await["sessions"].as_array().unwrap().last().unwrap().clone();
    while d.session().await["phase"] != "suspended" {
        assert!(session().await["phase"] != "exited" && began.elapsed().as_secs() < 1200, "{} {}", d.session().await, d.output().await);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    println!("stopped after {:?}", began.elapsed());
    whole(&d, &first).await;

    // 停在断点上直接停止：应用正常退出，不留下。
    let a = d.stopped(0).await;
    assert_eq!(a.reason["kind"], "breakpoint");
    let t = Instant::now();
    d.env.ok("run.stop", json!({"session": session().await["id"]})).await;
    let end = d.wait("exit", async || Some(session().await).filter(|s| s["phase"] == "exited")).await;
    println!("left after {:?}", t.elapsed());
    assert_eq!((&end["exitCode"], &end["error"]), (&json!(0), &Value::Null), "{}", d.output().await);
    d.ended().await;
    d.remove(&first).await;

    // 单个测试也能调。
    let b = d.point("app/test/widget_test.dart", "adds", json!({})).await;
    d.start(json!({"name": "t", "type": "flutterTest", "cwd": "app", "path": "app/test/widget_test.dart", "test": "adds$"})).await;
    let a = d.wait("test", async || Some(d.session().await).filter(|s| s["phase"] == "suspended")).await;
    assert_eq!(a["stop"]["reason"]["id"], b.as_str(), "{a}");
    let a = d.stopped(0).await;
    let a = a.step("over").await;
    assert_eq!(a.eval("sum + 1").await, "3");
    a.resume().await;
    let end = d.wait("exit", async || Some(session().await).filter(|s| s["phase"] == "exited")).await;
    assert_eq!(end["exitCode"], 0, "{}", d.output().await);
}

/// 停在 `first` 上时开始，结束时又停在它上面。
async fn whole(d: &D, first: &str) {
    let kinds = |v: &[Value]| v.iter().map(|x| [x["name"].clone(), x["kind"].clone()]).collect::<Vec<_>>();
    let a = d.stopped(0).await;
    assert_eq!((&a.reason["kind"], &a.reason["id"]), (&json!("breakpoint"), &json!(first)));
    assert_eq!(a.place().await, (FILE.into(), d.line(FILE, "sum")));
    let points = d.env.ok("debug.points", json!({"project": d.id})).await;
    assert_eq!((&points["breakpoints"][0]["bound"], &points["breakpoints"][0]["actual"]), (&json!(true), &json!(d.line(FILE, "sum"))));

    // 变量：局部的直接列，全局的收着；长的能取全文，列表一页一页来，对象带着自己的说明。
    let v = a.vars().await;
    println!("{:?}", kinds(&v));
    let long = var(&v, "long");
    assert!(long["value"].as_str().unwrap().chars().count() < 600, "{long}");
    let full = d.env.ok("debug.text", a.with(json!({"ref": long["long"]}))).await;
    assert_eq!(full.as_str().unwrap().matches('x').count(), 900);
    assert_eq!(var(&v, "Globals")["kind"], "scope");
    let globals = a.children(var(&v, "Globals")).await;
    assert_eq!(var(&globals, "ticks")["value"], "1");
    let items = d.env.ok("debug.evaluate", a.with(json!({"expression": "cart.items"}))).await;
    let page = a.children(&items).await;
    assert_eq!((page.len(), &page[3]["name"], &page[3]["kind"], &page[100]["kind"]), (101, &json!("3"), &json!("element"), &json!("more")), "{items}");
    assert!(page[3]["value"].as_str().unwrap().contains("Item(n3)"), "{}", page[3]);
    let next = a.children(&page[100]).await;
    assert_eq!((&next[0]["name"], next.len()), (&json!("100"), 101));

    // 求值、改值，写错了说得清楚。
    assert_eq!(a.eval("cart.items[3].twice + 1").await, "10.0");
    assert_eq!(a.eval("nope").await, "eval: Undefined name 'nope'.");
    let e = a.eval("() { throw 'oops'; }()").await;
    assert_eq!(e, "eval: oops");
    let hover = d.env.rpc("debug.evaluate", a.with(json!({"expression": "cart.total()", "pure": true}))).await.unwrap_err();
    assert_eq!(hover.code, "notPure");
    d.env.ok("debug.setValue", a.with(json!({"target": var(&globals, "ticks")["set"], "expression": "40 + 1"}))).await;
    assert_eq!(a.eval("ticks").await, "41");
    let e = d.env.rpc("debug.setValue", a.with(json!({"target": var(&globals, "ticks")["set"], "expression": "'x'"}))).await.unwrap_err();
    println!("wrong type: {}", e.message);
    assert!(!e.message.contains('\n'), "{}", e.message);

    // 单步。
    let b = a.step("into").await;
    assert_eq!(b.frames().await[0]["method"], "Cart.total", "{:?}", b.frames().await[0]);
    let b = b.step("out").await;
    assert_eq!(b.place().await.0, FILE);
    d.remove(first).await;
    // 运行到光标处。
    d.env.ok("debug.runTo", json!({"session": b.s, "file": d.file(FILE), "line": d.line(FILE, "print")})).await;
    let b = d.stopped(b.seq).await;
    assert_eq!((b.place().await.1, &b.reason["kind"]), (d.line(FILE, "print"), &json!("goto")));

    // 条件、次数、日志。
    let c = d.point(FILE, "doubled", json!({"condition": "n == ticks", "hits": 3})).await;
    let log = d.point(FILE, "print", json!({"log": "'at $ticks'"})).await;
    let from = d.output().await.len();
    b.resume().await;
    let b = d.stopped(b.seq).await;
    assert_eq!(b.reason["id"], c.as_str());
    // 异步的函数，调用处夹着一行说明。
    let f = b.frames().await;
    println!("{:?}", f.iter().take(4).map(|f| f["method"].clone()).collect::<Vec<_>>());
    let said = d.output().await[from..].to_string();
    let logs = said.lines().filter(|l| l.starts_with("main.dart:")).count();
    assert!(logs == 2 && said.contains("  at ") && !said.contains('\u{1}'), "{logs}: {said}");
    d.remove(&c).await;
    d.remove(&log).await;

    // 异常：默认只停在没人接的上面；勾了捕获的才停在有人接的上面。
    let ex = |caught: bool| json!({"project": d.id, "item": {"id": "all", "class": "", "caught": caught, "uncaught": true, "enabled": true}});
    d.env.ok("debug.setException", ex(true)).await;
    assert_eq!(b.eval("fail = 1").await, "1");
    b.resume().await;
    let b = d.stopped(b.seq).await;
    assert_eq!((&b.reason["class"], b.place().await.1), (&json!("FormatException"), d.line(FILE, "caught")), "{}", b.reason);
    assert!(b.reason["message"].as_str().unwrap().contains("caught "));
    d.env.ok("debug.setException", ex(false)).await;
    assert_eq!(b.eval("fail = 2").await, "2");
    b.resume().await;
    let b = d.stopped(b.seq).await;
    assert_eq!((&b.reason["class"], b.place().await.1), (&json!("StateError"), d.line(FILE, "uncaught")), "{}", b.reason);
    d.env.ok("debug.removeBreakpoints", json!({"project": d.id, "ids": ["all"]})).await;

    // 停着时热重载：仍停在原处，改过的代码接着就用上。
    let run = d.env.ok("run.list", json!({"project": d.id})).await["sessions"].as_array().unwrap().last().unwrap()["id"].clone();
    let main = d.dir.join("app/lib/main.dart");
    let text = std::fs::read_to_string(&main).unwrap();
    std::fs::write(&main, text.replace("'tick $ticks", "'TOCK $ticks")).unwrap();
    d.env.ok("run.control", json!({"session": run, "id": "reload"})).await;
    d.wait("reloaded", async || d.output().await.contains("Reloaded ").then_some(())).await;
    assert_eq!(d.session().await["stop"]["seq"], b.seq);
    b.resume().await;
    d.wait("new code", async || d.output().await.contains("TOCK ").then_some(())).await;

    // 暂停。闲着的时候没有栈，也不算错。
    d.env.ok("debug.pause", json!({"session": b.s})).await;
    let b = d.stopped(b.seq).await;
    assert_eq!(b.reason["kind"], "pause");
    println!("paused with {} frames", b.frames().await.len());

    // 停着时热重启：从头来过，断点还在。
    d.point(FILE, "sum", json!({"id": first})).await;
    d.env.ok("run.control", json!({"session": run, "id": "restart"})).await;
    let b = d.stopped(b.seq).await;
    assert_eq!((&b.reason["id"], b.eval("ticks").await), (&json!(first), "1".into()));
    let threads = d.env.ok("debug.threads", json!({"session": b.s})).await;
    assert_eq!(threads.as_array().unwrap().iter().filter(|t| t["current"] == true && t["suspended"] == true).count(), 1, "{threads}");
    b.resume().await;
}
