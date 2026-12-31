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
