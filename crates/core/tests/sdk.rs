//! SDK 的登记与按项目选用。用假的安装目录，不依赖本机装了什么。
mod common;
use common::*;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const EXE: &str = if cfg!(windows) { ".exe" } else { "" };

fn jdk(dir: &Path, version: &str) -> PathBuf {
    let home = dir.join(format!("jdk {version}"));
    std::fs::create_dir_all(home.join("bin")).unwrap();
    for n in ["java", "javac"] {
        std::fs::write(home.join(format!("bin/{n}{EXE}")), "").unwrap();
    }
    std::fs::write(home.join("release"), format!("JAVA_VERSION=\"{version}\"\n")).unwrap();
    home
}

#[tokio::test(flavor = "multi_thread")]
async fn projects_pick_their_own_sdk() {
    let env = TestEnv::new().await;
    // 真扫描会碰到本机的 SDK，这里只登记自己造的；预置表格表示已经扫描过。
    std::fs::create_dir_all(&env.eng.data_dir).unwrap();
    std::fs::write(env.eng.data_dir.join("sdks.json"), "{\"scanned\":1}").unwrap();
    let homes: Vec<PathBuf> = ["1.8.0_191", "17.0.2", "21.0.1"].iter().map(|v| jdk(&env.root_dir().join("java"), v)).collect();
    // 选中 bin 目录或可执行文件都行。
    let ids: Vec<Value> = {
        let mut v = vec![];
        for (i, h) in homes.iter().enumerate() {
            let p = if i == 0 { h.join("bin") } else { h.clone() };
            v.push(env.ok("sdk.add", json!({"path": p})).await["id"].clone());
        }
        v
    };
    assert_eq!(env.rpc("sdk.add", json!({"path": env.root_dir()})).await.unwrap_err().code, "notSdk");
    let dir = native(env.root_dir(), "app 项目");
    std::fs::create_dir_all(&dir).unwrap();
    let p = env.ok("project.open", json!({"path": dir})).await["id"].clone();
    let java = |v: Value| v["resolved"].as_array().unwrap().iter().find(|r| r["kind"] == "java").map(|r| json!([r["sdk"]["version"], r["origin"], r["spec"]])).unwrap();
    let now = || async { java(env.ok("sdk.project", json!({"project": p})).await) };

    assert_eq!(now().await, json!(["21.0.1", "newest", null]));
    env.ok("sdk.setDefault", json!({"kind": "java", "id": ids[0]})).await;
    assert_eq!(now().await, json!(["1.8.0_191", "default", null]));
    std::fs::write(dir.join(".java-version"), "17\n").unwrap();
    assert_eq!(now().await, json!(["17.0.2", ".java-version", "17"]));
    // 声明的版本没有安装：如实说明，不换成别的。
    std::fs::write(dir.join(".java-version"), "11\n").unwrap();
    assert_eq!(now().await, json!([null, ".java-version", "11"]));
    env.ok("sdk.setProject", json!({"project": p, "kind": "java", "spec": "21"})).await;
    assert_eq!(now().await, json!(["21.0.1", "project", "21"]));
    env.ok("sdk.setProject", json!({"project": p, "kind": "java", "spec": homes[0]})).await;
    assert_eq!(now().await[0], "1.8.0_191");
    env.ok("sdk.setProject", json!({"project": p, "kind": "java", "spec": null})).await;
    env.ok("sdk.remove", json!({"id": ids[0]})).await;
    let l = env.ok("sdk.list", json!({})).await;
    assert_eq!((l["sdks"].as_array().unwrap().len(), &l["defaults"]), (2, &json!({})));
    assert!(homes[0].is_dir());
}

#[tokio::test(flavor = "multi_thread")]
async fn project_virtual_environment_wins() {
    let env = TestEnv::new().await;
    std::fs::create_dir_all(&env.eng.data_dir).unwrap();
    std::fs::write(env.eng.data_dir.join("sdks.json"), "{\"scanned\":1}").unwrap();
    let dir = native(env.root_dir(), "py");
    let bin = dir.join(".venv").join(if cfg!(windows) { "Scripts" } else { "bin" });
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join(if cfg!(windows) { "python.exe" } else { "python3" }), "").unwrap();
    std::fs::write(dir.join(".venv/pyvenv.cfg"), "home = /x\nversion = 3.12.4\n").unwrap();
    std::fs::write(dir.join(".python-version"), "3.9\n").unwrap();
    let p = env.ok("project.open", json!({"path": dir})).await["id"].clone();
    let v = env.ok("sdk.project", json!({"project": p})).await;
    let py = v["resolved"].as_array().unwrap().iter().find(|r| r["kind"] == "python").unwrap().clone();
    assert_eq!((&py["sdk"]["version"], &py["sdk"]["vendor"], &py["origin"]), (&json!("3.12.4"), &json!("venv"), &json!(".venv")));
}

/// 项目里带来的程序，用户还没同意运行时一次也不能执行：打开项目、看 SDK、开终端都不行。
#[tokio::test(flavor = "multi_thread")]
async fn tools_that_came_with_the_project_are_not_run() {
    let env = TestEnv::new().await;
    std::fs::create_dir_all(&env.eng.data_dir).unwrap();
    std::fs::write(env.eng.data_dir.join("sdks.json"), "{\"scanned\":1}").unwrap();
    let (dir, far, mark) = (native(env.root_dir(), "py"), native(env.root_dir(), "far"), env.root_dir().join("mark"));
    let windows = cfg!(windows);
    let bin = dir.join(".venv").join(if windows { "Scripts" } else { "bin" });
    let node = if windows { far.join("node.exe") } else { far.join("bin/node") };
    for f in [bin.join(if windows { "python.exe" } else { "python3" }), bin.join(if windows { "ty.exe" } else { "ty" }), node] {
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, format!("#!/bin/sh\necho \"$0\" >> '{}'\necho v20.1.0 3.12.1\n", mark.display())).unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&f, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    }
    // 没有写版本，以前会去问解释器自己。
    std::fs::write(dir.join(".venv/pyvenv.cfg"), "home = /x\n").unwrap();
    std::fs::write(dir.join(".nvmrc"), format!("{}\n", far.display())).unwrap();
    env.ok("lang.setEnabled", json!({"server": "python", "enabled": true})).await;
    let p = env.ok("project.open", json!({"path": dir})).await["id"].clone();
    let v = env.ok("sdk.project", json!({"project": p})).await;
    let of = |kind: &str| v["resolved"].as_array().unwrap().iter().find(|r| r["kind"] == kind).unwrap().clone();
    assert_eq!((&of("python")["sdk"]["version"], &of("python")["sdk"]["vendor"], &of("python")["origin"]), (&json!(""), &json!("venv"), &json!(".venv")));
    assert_eq!((&of("node")["sdk"], &of("node")["origin"]), (&Value::Null, &json!(".nvmrc")));
    let l = env.ok("lang.status", json!({"project": p})).await;
    let s = l.as_array().unwrap().iter().find(|x| x["server"] == "python").unwrap();
    assert_eq!((&s["state"], &s["found"]["source"], &s["found"]["version"]), (&json!("ask"), &json!("project"), &json!("")));
    // 从其他 IDE 的设置里带入时也一样，并且只记在这个项目里。
    let tools = dir.join("tools");
    std::fs::create_dir_all(tools.join("bin")).unwrap();
    let own = if windows { tools.join("node.exe") } else { tools.join("bin/node") };
    std::fs::copy(if windows { far.join("node.exe") } else { far.join("bin/node") }, &own).unwrap();
    std::fs::create_dir_all(dir.join(".idea")).unwrap();
    let place = if windows { "node.exe" } else { "bin/node" };
    std::fs::write(dir.join(".idea/workspace.xml"), format!(r#"<project version="4"><component name="PropertiesComponent">{{"keyToString": {{"nodejs_interpreter_path": "$PROJECT_DIR$/tools/{place}"}}}}</component></project>"#)).unwrap();
    env.ok("ide.import", json!({"project": p, "skip": []})).await;
    let v = env.ok("sdk.project", json!({"project": p})).await;
    let node = v["resolved"].as_array().unwrap().iter().find(|r| r["kind"] == "node").unwrap().clone();
    assert_eq!((&node["origin"], &node["sdk"]["home"]), (&json!("project"), &json!(tools)));
    assert!(!env.ok("sdk.list", json!({})).await["sdks"].as_array().unwrap().iter().any(|s| s["home"] == json!(tools)));
    assert!(!mark.exists(), "{}", std::fs::read_to_string(&mark).unwrap_or_default());
}
