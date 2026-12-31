//! 由清单说明的语言和框架：认项目、找 SDK、运行、测试。
mod common;
use common::*;
use serde_json::{json, Value};
use std::path::PathBuf;

struct X {
    env: TestEnv,
    dir: PathBuf,
    id: Value,
}
impl X {
    async fn new() -> Self {
        let env = TestEnv::new().await;
        let dir = env.root_dir().join("应用 apps");
        std::fs::create_dir_all(&dir).unwrap();
        let id = env.ok("project.open", json!({"path": dir})).await["id"].clone();
        Self { env, dir, id }
    }
    fn write(&self, p: &str, t: &str) {
        let f = p.split('/').fold(self.dir.clone(), |d, s| d.join(s));
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, t).unwrap();
    }
}
impl X {
    /// 等到运行结束，返回会话的情况。
    async fn exited(&self, session: &Value) -> Value {
        for _ in 0..600 {
            let all = self.env.ok("run.list", json!({"project": self.id})).await["sessions"].take();
            if let Some(s) = all.as_array().unwrap().iter().find(|s| s["id"] == *session && s["phase"] == "exited") {
                return s.clone();
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("still running");
    }
}
fn app(name: &str) -> String {
    format!("name: {name}\ndependencies:\n  flutter:\n    sdk: flutter\n")
}

/// 逐个目录认出来，名字和位置都对；像但不是的不算。
#[tokio::test(flavor = "multi_thread")]
async fn projects_are_found() {
    let x = X::new().await;
    x.write("apps/shop/pubspec.yaml", &app("shop"));
    x.write("apps/客服/pubspec.yaml", &app("\"desk\"").replace('\n', "\r\n"));
    x.write("tool/pubspec.yaml", "name: tool\ndependencies:\n  # sdk: flutter\n  path: ^1.9.0\n");
    x.write("node_modules/x/pubspec.yaml", &app("hidden"));
    let v = x.env.ok("ext.list", json!({"project": x.id})).await;
    let found: Vec<[&str; 3]> = v["projects"].as_array().unwrap().iter().map(|p| ["kind", "dir", "name"].map(|k| p[k].as_str().unwrap())).collect();
    assert_eq!(found, [["flutter", "apps/shop", "shop"], ["flutter", "apps/客服", "desk"]]);
    // 命令怎么拼、往程序里写什么，不交给界面。
    let run = &v["extensions"][0]["runs"][0];
    assert!(run["fields"].is_array() && run["args"].is_null() && run["program"].is_null() && run["controls"][0]["id"] == "reload" && run["controls"][0]["send"].is_null(), "{run}");
}

/// 没有对应扩展的配置：看得见、不丢内容、占着名字；运行时说清楚。
#[tokio::test(flavor = "multi_thread")]
async fn configurations_of_unknown_types_are_kept() {
    let x = X::new().await;
    let c = json!({"name": "桌面", "type": "someone.zig/run", "target": "src/main.zig", "deep": {"a": [1]}});
    let mut saved = x.env.ok("run.save", json!({"project": x.id, "config": c, "shared": false})).await;
    let s = x.env.ok("run.start", json!({"project": x.id, "id": saved["id"]})).await["sessions"][0].clone();
    assert_eq!(x.exited(&s).await["error"]["code"], "unknownRunType");
    let e = x.env.rpc("run.save", json!({"project": x.id, "config": {"name": "桌面", "type": "shell", "command": "x"}, "shared": false})).await.unwrap_err();
    assert_eq!(e.code, "nameExists");
    let list = x.env.ok("run.list", json!({"project": x.id})).await;
    saved = list["configs"][0].clone();
    assert_eq!((&saved["target"], &saved["deep"], &saved["type"]), (&c["target"], &c["deep"], &c["type"]));
}

/// 一份假的 SDK：只有清单里要查的那几个文件。
fn sdk(dir: &std::path::Path, version: &str) {
    for (f, t) in [("bin/flutter", ""), ("bin/flutter.bat", ""), ("packages/flutter_tools/x", ""), ("bin/cache/flutter.version.json", &format!("{{\"frameworkVersion\": \"{version}\", \"channel\": \"stable\"}}"))] {
        let f = f.split('/').fold(dir.to_path_buf(), |d, s| d.join(s));
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, t).unwrap();
    }
}
fn link(to: &std::path::Path, at: &std::path::Path) {
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(to, at).unwrap();
    // 目录联接不需要管理员权限，版本管理工具在 Windows 上也用它。
    #[cfg(windows)]
    {
        // mklink 把 `/` 当成选项。
        let [at, to] = [at, to].map(|p| p.components().collect::<PathBuf>());
        assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(at).arg(to).output().unwrap().status.success());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn sdks_follow_the_project_and_unknown_ones_are_asked_about() {
    let x = X::new().await;
    let store = x.env.root_dir().join("store");
    for v in ["3.50.4", "3.24.1", "3.9.0"] {
        sdk(&store.join(v).join("sdk"), v);
    }
    x.write("a/pubspec.yaml", &app("a"));
    x.write("b/pubspec.yaml", &app("b"));
    let of = |v: Value| v["resolved"].as_array().unwrap().iter().find(|r| r["kind"] == "flutter").cloned();
    // 没有这种工程的项目不列。
    let other = x.env.root_dir().join("other");
    std::fs::create_dir_all(&other).unwrap();
    let o = x.env.ok("project.open", json!({"path": other})).await["id"].clone();
    assert!(of(x.env.ok("sdk.project", json!({"project": o})).await).is_none());

    let mut ids = vec![];
    for v in ["3.50.4", "3.24.1"] {
        let s = x.env.ok("sdk.add", json!({"path": store.join(v).join("sdk/bin")})).await;
        assert_eq!([&s["kind"], &s["version"], &s["vendor"]], ["flutter", v, "stable"]);
        ids.push(s["id"].clone());
    }
    x.env.ok("sdk.setDefault", json!({"kind": "flutter", "id": ids[0]})).await;
    x.env.ok("sdk.setProject", json!({"project": x.id, "kind": "flutter", "spec": "3.24"})).await;
    let r = of(x.env.ok("sdk.project", json!({"project": x.id})).await).unwrap();
    assert_eq!((&r["origin"], &r["sdk"]["version"]), (&json!("project"), &json!("3.24.1")));

    // 旧版本读的那两个文件里没有新种类，退回去照样能用。
    let read = |p: PathBuf| std::fs::read_to_string(p).unwrap();
    let data = x.env.eng.data_dir.clone();
    assert!(!read(data.join("sdks.json")).contains("flutter") && read(data.join("sdks-ext.json")).contains("3.24.1"));
    let choices = std::fs::read_dir(data.join("projects")).unwrap().flatten().map(|e| e.path()).find(|p| p.join("sdk-ext.json").is_file()).unwrap();
    assert!(!read(choices.join("sdk.json")).contains("flutter"));

    // 原地升级后不用重新扫描就是新版本。
    sdk(&store.join("3.24.1/sdk"), "3.24.9");
    let r = of(x.env.ok("sdk.project", json!({"project": x.id})).await).unwrap();
    assert_eq!((&r["spec"], &r["sdk"]["version"]), (&json!("3.24"), &json!("3.24.9")));
    x.env.ok("sdk.setProject", json!({"project": x.id, "kind": "flutter", "spec": null})).await;

    use peekide_core::modules::sdk::{self, Kind};
    let p = x.env.eng.project(x.id.as_str().unwrap()).unwrap();
    let kind = Kind::named("flutter");
    let resolve = async |dir: &str, own: Option<&str>| sdk::resolve(&x.env.eng, &p, &x.dir.join(dir), kind, own).await.unwrap();
    // 版本要求写在文件里：装了的用它，没装的如实说没有。
    x.write("a/.fvmrc", r#"{"flutter": "3.50.4"}"#);
    let r = resolve("a", None).await;
    assert_eq!((r.origin.as_str(), r.sdk.unwrap().version.as_str()), (".fvmrc", "3.50.4"));
    x.write("a/.fvmrc", r#"{"flutter": "3.1.0"}"#);
    assert_eq!(resolve("a", None).await.require().unwrap_err().code, "sdkMissing");
    // 指向登记过的那份就直接用，按真实位置认。
    link(&store.join("3.24.1/sdk"), &x.dir.join("a/.fvm/flutter_sdk"));
    let r = resolve("a", None).await;
    let s = r.sdk.unwrap();
    assert_eq!((r.origin.as_str(), s.version.as_str()), (".fvm/flutter_sdk", "3.24.9"));
    sdk::allowed(&x.env.eng, &s).unwrap();
    // 没登记过的：看得到版本，运行要先问；同意以后不会变成别的项目的“最新版本”。
    link(&store.join("3.9.0/sdk"), &x.dir.join("b/.fvm/flutter_sdk"));
    sdk(&x.dir.join("tools/own"), "9.9.9");
    for s in [resolve("b", None).await.sdk.unwrap(), resolve("b", x.dir.join("tools/own").to_str()).await.sdk.unwrap()] {
        let e = sdk::allowed(&x.env.eng, &s).unwrap_err();
        assert_eq!((e.code.as_str(), e.details.as_ref().unwrap()["path"].as_str().unwrap()), ("untrustedSdk", s.home.to_str().unwrap()));
        x.env.ok("sdk.approve", json!({"path": s.home})).await;
        sdk::allowed(&x.env.eng, &s).unwrap();
    }
    let all = x.env.ok("sdk.list", json!({})).await["sdks"].take();
    assert!(all.as_array().unwrap().iter().all(|s| s["version"] != "9.9.9" && s["version"] != "3.9.0"), "{all}");
}

/// 别的版本写下的种类原样留着；每次启动后重新找，已经不在的不再列出。
#[tokio::test(flavor = "multi_thread")]
async fn kinds_from_other_versions_are_kept() {
    let env = TestEnv::new().await;
    let data = env.eng.data_dir.clone();
    std::fs::write(data.join("sdks.json"), r#"{"scanned": 5, "known": [{"id": "x", "kind": "go", "version": "1.2", "home": "/gone", "source": "manual"}]}"#).unwrap();
    std::fs::write(data.join("sdks-ext.json"), r#"{"known": [{"id": "z", "kind": "zig", "version": "0.1", "home": "/zig", "source": "manual"}], "seen": ["zig"]}"#).unwrap();
    let list = env.ok("sdk.list", json!({})).await["sdks"].take();
    assert!(list.as_array().unwrap().iter().all(|s| s["id"] != "x" && s["id"] != "z"), "{list}");
    let ext: Value = serde_json::from_slice(&std::fs::read(data.join("sdks-ext.json")).unwrap()).unwrap();
    assert!(ext["known"].as_array().unwrap().iter().any(|s| s["kind"] == "zig"), "{ext}");
}

/// 假的 SDK 里放一个能跑的程序：把收到的参数和输入原样打出来，像真的那样等按键。
fn runnable(x: &X, name: &str) -> PathBuf {
    let home = x.env.root_dir().join("sdks").join(name);
    sdk(&home, "3.50.4");
    let script = r#"
const fs = require('fs'), path = require('path');
const a = process.argv.slice(2);
console.log('ARGS ' + JSON.stringify(a) + ' CWD ' + path.basename(process.cwd()));
if (a[0] === 'devices') {
  console.error('Mirror in use');
  console.log(fs.readdirSync('.').length ? '[]' : JSON.stringify([{ id: 'windows', name: 'Windows', targetPlatform: 'windows-x64' }, { id: 'web', name: 'Web 服务' }], null, 2));
} else if (a[0] === 'test') {
  const sample = fs.readFileSync(process.env.SAMPLE, 'utf8'), root = process.cwd().replace(/\\/g, '/');
  fs.writeFileSync(a[2].slice(5), sample.replaceAll('@ROOT@', root).replaceAll('@URL@', encodeURI(root)));
  process.exit(1);
} else if (a[0] === 'run') {
  setTimeout(() => process.stdout.write('Flutter run key'), 100);
  setTimeout(() => process.stdout.write(' commands.\n'), 200);
  process.stdin.on('data', (d) => {
    const s = d.toString();
    console.log('KEY ' + JSON.stringify(s));
    if (s.trim() === 'q') setTimeout(() => process.exit(0), Number(process.env.SLOW || 0));
  });
}
"#
    .replace("console.log('ARGS ' + JSON", "if (a[0] !== 'devices') console.log('ARGS ' + JSON");
    std::fs::write(home.join("bin/fake.js"), script).unwrap();
    std::fs::write(home.join("bin/flutter.bat"), "@node \"%~dp0fake.js\" %*\r\n").unwrap();
    std::fs::write(home.join("bin/flutter"), "#!/bin/sh\nexec node \"$(dirname \"$0\")/fake.js\" \"$@\"\n").unwrap();
    #[cfg(unix)]
    std::fs::set_permissions(home.join("bin/flutter"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    home
}
impl X {
    async fn text(&self, session: &Value) -> String {
        let p = self.env.ok("run.read", json!({"session": session, "from": 0})).await;
        p["chunks"].as_array().unwrap().iter().filter(|c| c["stream"] != "info").map(|c| c["text"].as_str().unwrap()).collect::<String>().replace("\r\n", "\n")
    }
    async fn phase(&self, session: &Value, phase: &str) -> Value {
        for _ in 0..400 {
            let all = self.env.ok("run.list", json!({"project": self.id})).await["sessions"].take();
            let s = all.as_array().unwrap().iter().find(|s| s["id"] == *session).unwrap().clone();
            if s["phase"] == phase {
                return s;
            }
            assert!(s["phase"] != "exited", "{s}\n{}", self.text(session).await);
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("never {phase}");
    }
    async fn start(&self, config: &Value) -> peekide_core::error::Result<Value> {
        Ok(self.env.rpc("run.start", json!({"project": self.id, "config": config})).await?["sessions"][0].clone())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn runs_follow_the_manifest() {
    let x = X::new().await;
    x.write("apps/shop/pubspec.yaml", &app("shop"));
    x.write("apps/shop/lib/main.dart", "import 'x';\n\nvoid main() {}\n");
    x.write("apps/shop/lib/dev/main_dev.dart", "Future<void> main() async {}\n");
    x.write("apps/desk/pubspec.yaml", &app("desk"));
    x.write("apps/desk/lib/main.dart", "void main() {}");
    x.write("tool/a.dart", "void main() {}");
    // 建议：每个工程一份，入口不写，因为就是缺省的那个。
    let list = x.env.ok("run.discover", json!({"project": x.id})).await;
    let shop = json!({"name": "shop", "type": "flutter", "cwd": "apps/shop", "source": "apps/shop/lib/main.dart"});
    assert_eq!(list, json!([{"name": "desk", "type": "flutter", "cwd": "apps/desk", "source": "apps/desk/lib/main.dart"}, shop]));
    // 行号旁的按钮：主入口与建议是同一份配置；不在工程里的文件没有。
    let gutter = async |f: &str| x.env.ok("run.gutter", json!({"project": x.id, "file": {"root": x.dir, "path": f}})).await;
    assert_eq!(gutter("apps/shop/lib/main.dart").await, json!([{"line": 2, "config": {"name": "shop", "type": "flutter", "cwd": "apps/shop"}}]));
    let dev = json!({"name": "main_dev.dart", "type": "flutter", "cwd": "apps/shop", "target": "apps/shop/lib/dev/main_dev.dart"});
    assert_eq!(gutter("apps/shop/lib/dev/main_dev.dart").await, json!([{"line": 0, "config": dev}]));
    assert_eq!(gutter("tool/a.dart").await, json!([]));
    assert_eq!(x.env.ok("run.forFile", json!({"project": x.id, "file": {"root": x.dir, "path": "apps/shop/lib/dev/main_dev.dart"}})).await, dev);

    // 陌生位置的 SDK：列设备也要先问，这时什么都没有运行。
    let home = runnable(&x, "own sdk");
    let mut c = dev.clone();
    c["sdk"] = json!(home);
    for cmd in ["run.choices", "run.start"] {
        let e = x.env.rpc(cmd, json!({"project": x.id, "config": c, "field": "device"})).await.unwrap_err();
        assert_eq!(e.code, "untrustedSdk", "{e:?}");
    }
    x.env.ok("sdk.approve", json!({"path": home})).await;
    // 没选设备就不启动；选过之后，这个工程的别的配置也用它。
    let e = x.start(&c).await.unwrap_err();
    assert_eq!((e.code.as_str(), &e.details.as_ref().unwrap()["field"]), ("choiceNeeded", &json!("device")));
    let v = x.env.ok("run.choices", json!({"project": x.id, "config": c, "field": "device"})).await;
    assert_eq!(v, json!([{"value": "windows", "text": "Windows", "note": "windows-x64"}, {"value": "web", "text": "Web 服务"}]));
    x.env.ok("run.choose", json!({"project": x.id, "config": c, "field": "device", "value": "web", "text": "Web 服务"})).await;

    c["toolArgs"] = json!(["--dart-define=A=x y"]);
    c["flavor"] = json!("dev");
    let s = x.start(&c).await.unwrap();
    let info = x.phase(&s, "ready").await;
    assert_eq!((&info["choices"][0]["text"], &info["controls"]), (&json!("Web 服务"), &json!(["reload", "restart"])));
    let text = x.text(&s).await;
    assert!(text.contains(r#"ARGS ["run","-d","web","--flavor","dev","--dart-define=A=x y","--target","lib/dev/main_dev.dart"] CWD shop"#), "{text}");
    for (id, key) in [("reload", r#"KEY "r\n""#), ("restart", r#"KEY "R\n""#)] {
        x.env.ok("run.control", json!({"session": s, "id": id})).await;
        for n in 0.. {
            if x.text(&s).await.contains(key) {
                break;
            }
            assert!(n < 100, "{}", x.text(&s).await);
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        }
    }
    assert!(x.env.rpc("run.control", json!({"session": s, "id": "other"})).await.is_err());
    // 停止时先请它自己退出，退出代码是它自己的。
    let t = std::time::Instant::now();
    x.env.ok("run.stop", json!({"session": s})).await;
    let end = x.exited(&s).await;
    assert!(end["exitCode"] == 0 && end["error"].is_null() && t.elapsed().as_secs() < 3 && x.text(&s).await.contains(r#"KEY "q\n""#), "{end}");
    let e = x.env.rpc("run.control", json!({"session": s, "id": "reload"})).await.unwrap_err();
    assert_eq!(e.code, "notRunning");

    // 发布模式不能热重载；配置里写死的设备优先于选过的。
    let s = x.start(&json!({"name": "r", "type": "flutter", "cwd": "apps/shop", "mode": "release", "device": "windows", "sdk": home})).await.unwrap();
    let info = x.phase(&s, "ready").await;
    assert_eq!((&info["controls"], &info["choices"]), (&json!([]), &json!([])));
    assert!(x.text(&s).await.contains(r#"["run","-d","windows","--release"]"#));
    x.env.ok("run.stop", json!({"session": s, "force": true})).await;
    x.exited(&s).await;
    // Windows 上用浏览器时，给它一个写好了 Local State 的新目录：全新的目录会让浏览器用空密码试登录一次 Windows。
    let s = x.start(&json!({"name": "c", "type": "flutter", "cwd": "apps/shop", "device": "chrome", "sdk": home})).await.unwrap();
    x.phase(&s, "ready").await;
    let own = x.env.eng.data_dir.join("tmp/run").join(s.as_str().unwrap()).join("browser");
    assert!(std::fs::read_to_string(own.join("Local State")).unwrap().contains("os_password_last_changed"));
    assert_eq!(x.text(&s).await.contains("--web-browser-flag=--user-data-dir="), cfg!(windows));
    x.env.ok("run.stop", json!({"session": s})).await;
    x.exited(&s).await;
    // 另一个工程没有选过。
    let e = x.start(&json!({"name": "d", "type": "flutter", "cwd": "apps/desk", "sdk": home})).await.unwrap_err();
    assert_eq!(e.code, "choiceNeeded");
}

/// 手机上的应用停得慢，在 iOS 模拟器上量到过 22 秒：它正在自己收尾时不能再发信号去催，催了就变成异常退出。
#[tokio::test(flavor = "multi_thread")]
async fn a_slow_goodbye_is_not_interrupted() {
    let x = X::new().await;
    x.write("pubspec.yaml", &app("shop"));
    let home = runnable(&x, "sdk");
    x.env.ok("sdk.add", json!({"path": home})).await;
    let s = x.start(&json!({"name": "s", "type": "flutter", "device": "phone", "env": {"SLOW": "11000"}})).await.unwrap();
    x.phase(&s, "ready").await;
    let t = std::time::Instant::now();
    x.env.ok("run.stop", json!({"session": s})).await;
    let end = x.exited(&s).await;
    assert!(end["exitCode"] == 0 && t.elapsed().as_millis() > 10_500, "{:?} {end}", t.elapsed());
}

#[tokio::test(flavor = "multi_thread")]
async fn single_tests_are_offered() {
    let x = X::new().await;
    x.write("pubspec.yaml", &app("shop"));
    x.write("test/cart_test.dart", "import 'x';\nvoid main() {\n  group('购物车 (a+b)', () {\n    testWidgets(\"adds 'one' item\", (t) async {});\n    // test('no', () {});\n    test('$dynamic', () {});\n  });\n}\n");
    let v = x.env.ok("run.gutter", json!({"project": x.id, "file": {"root": x.dir, "path": "test/cart_test.dart"}})).await;
    let c = |line: usize, name: &str, test: Value| {
        let mut c = json!({"name": name, "type": "flutterTest", "path": "test/cart_test.dart"});
        if test != Value::Null {
            c["test"] = test;
        }
        json!({"line": line, "config": c})
    };
    assert_eq!(v, json!([c(1, "cart_test.dart", Value::Null), c(2, "购物车 (a+b)", json!("购物车 .a.b.")), c(3, "adds 'one' item", json!("adds .one. item$"))]));
}

/// 结果样例是真的跑出来的：过的、失败的、抛异常的、跳过的、打印的、编译不过的、界面测试各有一个。
#[tokio::test(flavor = "multi_thread")]
async fn test_results_say_where_each_test_is() {
    let x = X::new().await;
    x.write("apps/shop/pubspec.yaml", &app("shop"));
    let home = runnable(&x, "sdk");
    x.env.ok("sdk.add", json!({"path": home})).await;
    let sample = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/dart-tests.json");
    let c = json!({"name": "all", "type": "flutterTest", "cwd": "apps/shop", "test": "adds .one. item$", "env": {"SAMPLE": sample}});
    let s = x.start(&c).await.unwrap();
    let end = x.exited(&s).await;
    assert_eq!((&end["exitCode"], &end["error"]), (&json!(1), &Value::Null), "{}", x.text(&s).await);
    assert!(x.text(&s).await.contains(r#","--name","adds .one. item$"]"#), "{}", x.text(&s).await);
    let v = x.env.ok("run.tests", json!({"session": s})).await;
    let brief: Vec<String> = v.as_array().unwrap().iter().flat_map(|s| s["cases"].as_array().unwrap().iter().map(|c| format!("{} | {} | {} | {}:{}", s["name"].as_str().unwrap(), c["name"].as_str().unwrap(), c["status"].as_str().unwrap(), c["at"]["file"]["path"].as_str().unwrap_or("-"), c["at"]["line"])).collect::<Vec<_>>()).collect();
    assert_eq!(brief, [
        "apps/shop/test/broken_test.dart | loading apps/shop/test/broken_test.dart | error | -:null",
        "apps/shop/test/cart_test.dart | cart adds one item | passed | apps/shop/test/cart_test.dart:6",
        "apps/shop/test/cart_test.dart | cart adds \"two\" 100% items | passed | apps/shop/test/cart_test.dart:7",
        "apps/shop/test/cart_test.dart | cart is wrong | failed | apps/shop/test/cart_test.dart:8",
        "apps/shop/test/cart_test.dart | cart later | skipped | apps/shop/test/cart_test.dart:11",
        "apps/shop/test/extra_test.dart | throws | error | apps/shop/test/extra_test.dart:3",
        "apps/shop/test/extra_test.dart | prints | passed | apps/shop/test/extra_test.dart:4",
        "apps/shop/test/widget_test.dart | Counter increments smoke test | passed | apps/shop/test/widget_test.dart:13",
    ]);
    let case = |i: usize, j: usize| &v[i]["cases"][j];
    assert_eq!((&case(1, 2)["message"], &case(1, 3)["message"], &case(2, 1)["detail"]), (&json!("Expected: <3>\n  Actual: <2>"), &json!("Skip: not yet"), &json!("hello 你好")));
    assert!(case(1, 2)["detail"].as_str().unwrap().contains("cart_test.dart 10:7") && case(0, 0)["message"].as_str().unwrap().contains("Method not found: 'nothing'"));
    // 会话去掉之后，它的目录也不留。
    let dir = x.env.eng.data_dir.join("tmp/run").join(s.as_str().unwrap());
    assert!(dir.is_dir());
    x.env.ok("run.remove", json!({"session": s})).await;
    assert!(!dir.exists());
}

/// 真的 Flutter：建一个应用，找到 SDK，列设备、运行、热重载、热重启、停止、跑测试。
/// PEEKIDE_DEVICE 是设备编号，或者它的平台开头几个字，例如 `ios`。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Flutter (FLUTTER_ROOT) and a device (PEEKIDE_DEVICE)"]
async fn a_real_app_is_run_reloaded_and_tested() {
    let root = PathBuf::from(std::env::var_os("FLUTTER_ROOT").expect("FLUTTER_ROOT"));
    let device = std::env::var("PEEKIDE_DEVICE").expect("PEEKIDE_DEVICE");
    let x = X::new().await;
    let exe = root.join(if cfg!(windows) { "bin/flutter.bat" } else { "bin/flutter" });
    let made = std::process::Command::new(exe).args(["create", "--project-name", "demo", "apps/demo"]).current_dir(&x.dir).status().unwrap();
    assert!(made.success());
    let found = x.env.ok("ext.list", json!({"project": x.id})).await["projects"].take();
    assert_eq!(found[0]["dir"], "apps/demo", "{found}");
    let r = x.env.ok("sdk.project", json!({"project": x.id})).await["resolved"].take();
    println!("sdk: {}", r.as_array().unwrap().iter().find(|r| r["kind"] == "flutter").unwrap());

    let mut c = x.env.ok("run.discover", json!({"project": x.id})).await[0].take();
    // 想知道它自己退出要多久时，把宽限时间放长。
    if let Ok(s) = std::env::var("PEEKIDE_STOP") {
        c["stopTimeout"] = json!(s.parse::<u32>().unwrap());
    }
    let list = x.env.ok("run.choices", json!({"project": x.id, "config": c, "field": "device"})).await;
    println!("devices: {list}");
    let d = list.as_array().unwrap().iter().find(|d| d["value"] == device.as_str() || d["note"].as_str().is_some_and(|n| n.starts_with(&device))).unwrap_or_else(|| panic!("no {device}"));
    x.env.ok("run.choose", json!({"project": x.id, "config": c, "field": "device", "value": d["value"], "text": d["text"]})).await;

    let started = std::time::Instant::now();
    let s = x.start(&c).await.unwrap();
    // 第一次要编译整个应用，手机的模拟器更慢。
    let until = async |what: &str, from: usize| {
        let began = std::time::Instant::now();
        loop {
            let (text, all) = (x.text(&s).await, x.env.ok("run.list", json!({"project": x.id})).await["sessions"].take());
            let me = all.as_array().unwrap().iter().find(|i| i["id"] == s).unwrap().clone();
            if me["phase"] == what || text.get(from..).is_some_and(|t| t.contains(what)) {
                return began.elapsed();
            }
            assert!(me["phase"] != "exited" && began.elapsed().as_secs() < 1200, "waiting for {what}: {me}\n{text}");
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    };
    until("ready", usize::MAX).await;
    println!("ready after {:?}", started.elapsed());
    let main = x.dir.join("apps/demo/lib/main.dart");
    let text = std::fs::read_to_string(&main).unwrap();
    std::fs::write(&main, text.replace("Flutter Demo Home Page", "Changed")).unwrap();
    for (id, said) in [("reload", "Reloaded "), ("restart", "Restarted application")] {
        let from = x.text(&s).await.len();
        x.env.ok("run.control", json!({"session": s, "id": id})).await;
        println!("{id}: {:?}", until(said, from).await);
    }
    let t = std::time::Instant::now();
    x.env.ok("run.stop", json!({"session": s})).await;
    until("exited", usize::MAX).await;
    let end = x.exited(&s).await;
    println!("stopped after {:?}: {}", t.elapsed(), end["exitCode"]);
    assert_eq!((&end["exitCode"], &end["error"]), (&json!(0), &Value::Null), "{}", x.text(&s).await);

    std::fs::write(&main, text).unwrap();
    let s = x.start(&json!({"name": "t", "type": "flutterTest", "cwd": "apps/demo"})).await.unwrap();
    for _ in 0..3000 {
        let all = x.env.ok("run.list", json!({"project": x.id})).await["sessions"].take();
        if all.as_array().unwrap().iter().any(|i| i["id"] == s && i["phase"] == "exited") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let v = x.env.ok("run.tests", json!({"session": s})).await;
    println!("tests: {v}");
    assert_eq!((&v[0]["cases"][0]["status"], &v[0]["cases"][0]["at"]["file"]["path"]), (&json!("passed"), &json!("apps/demo/test/widget_test.dart")), "{}", x.text(&s).await);
}

/// 关掉的语言：不找 SDK，不给建议、按钮和语言服务器；存下的配置还在，运行时说明是关着的。
#[tokio::test(flavor = "multi_thread")]
async fn languages_can_be_turned_off() {
    let x = X::new().await;
    x.write("svc/go.mod", "module svc\n\ngo 1.21\n");
    x.write("svc/main.go", "package main\n\nfunc main() {}\n");
    x.write("shop/pubspec.yaml", &app("shop"));
    x.write("shop/lib/main.dart", "void main() {}\n");
    sdk(&x.dir.join("shop/.fvm/flutter_sdk"), "3.50.4");
    x.env.ok("run.save", json!({"project": x.id, "config": {"name": "svc", "type": "go", "package": ".", "cwd": "svc"}, "shared": false})).await;
    let seen = async || {
        let types = |v: Value| v.as_array().unwrap().iter().map(|c| c["type"].as_str().unwrap_or(c["config"]["type"].as_str().unwrap_or_default()).to_string()).collect::<Vec<_>>();
        let gutter = async |path: &str| types(x.env.ok("run.gutter", json!({"project": x.id, "file": {"root": x.dir, "path": path}})).await);
        let kinds: Vec<String> = x.env.ok("sdk.project", json!({"project": x.id})).await["resolved"].as_array().unwrap().iter().map(|r| r["kind"].as_str().unwrap().into()).collect();
        let servers: Vec<String> = x.env.ok("lang.status", json!({"project": x.id})).await.as_array().unwrap().iter().map(|s| s["server"].as_str().unwrap().into()).collect();
        let mut found = types(x.env.ok("run.discover", json!({"project": x.id})).await);
        found.sort();
        let has = |l: &[String], n: &str| l.iter().any(|x| x == n);
        (found, gutter("svc/main.go").await, gutter("shop/lib/main.dart").await, [has(&kinds, "go"), has(&kinds, "flutter"), has(&servers, "go"), has(&servers, "dart"), has(&kinds, "java")])
    };
    let s = |l: &[&str]| l.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    assert_eq!(seen().await, (s(&["flutter", "go"]), s(&["go"]), s(&["flutter"]), [true; 5]));
    for l in ["go", "peekide.flutter"] {
        x.env.ok("lang.turn", json!({"language": l, "on": false})).await;
    }
    assert_eq!(seen().await, (vec![], vec![], vec![], [false, false, false, false, true]));
    assert!(x.env.ok("sdk.list", json!({})).await["sdks"].as_array().unwrap().iter().all(|s| s["kind"] != "go" && s["kind"] != "flutter"));
    let list = x.env.ok("run.list", json!({"project": x.id})).await;
    assert_eq!(list["configs"][0]["name"], "svc");
    let e = x.env.rpc("run.start", json!({"project": x.id, "id": list["configs"][0]["id"]})).await.unwrap_err();
    assert_eq!((e.code.as_str(), &e.details.unwrap()["language"]), ("languageOff", &json!("go")));
    assert_eq!(x.env.rpc("lang.turn", json!({"language": "cobol", "on": false})).await.unwrap_err().code, "invalidArgs");
    // 再打开，马上又都有了。
    x.env.ok("lang.turn", json!({"language": "go", "on": true})).await;
    assert_eq!(seen().await.0, s(&["go"]));
    assert_eq!(x.env.ok("app.settings", json!({})).await["languages"]["off"], json!(["peekide.flutter"]));
}
