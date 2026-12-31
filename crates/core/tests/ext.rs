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

/// 从 0.7.3 升上来：SDK 早就扫过一遍，新种类要自己补找；别的版本写下的种类原样留着。
#[tokio::test(flavor = "multi_thread")]
async fn a_new_kind_is_looked_for_after_an_upgrade() {
    let env = TestEnv::new().await;
    let data = env.eng.data_dir.clone();
    std::fs::write(data.join("sdks.json"), r#"{"scanned": 5, "known": [{"id": "x", "kind": "go", "version": "1.2", "home": "/go", "source": "manual"}]}"#).unwrap();
    std::fs::write(data.join("sdks-ext.json"), r#"{"known": [{"id": "z", "kind": "zig", "version": "0.1", "home": "/zig", "source": "manual"}], "seen": ["zig"]}"#).unwrap();
    let list = env.ok("sdk.list", json!({})).await["sdks"].take();
    assert_eq!(list.as_array().unwrap().iter().filter(|s| s["kind"] != "flutter").map(|s| s["id"].as_str().unwrap()).collect::<Vec<_>>(), ["x"]);
    let ext: Value = serde_json::from_slice(&std::fs::read(data.join("sdks-ext.json")).unwrap()).unwrap();
    assert!(ext["seen"].as_array().unwrap().contains(&json!("flutter")) && ext["known"].as_array().unwrap().iter().any(|s| s["kind"] == "zig"), "{ext}");
    let own: Value = serde_json::from_slice(&std::fs::read(data.join("sdks.json")).unwrap()).unwrap();
    assert_eq!((&own["scanned"], own["known"].as_array().unwrap().len()), (&json!(5), 1));
}
