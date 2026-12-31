//! 每次启动后重新找 SDK。要改这个进程的环境变量，所以单独一个文件，只放一条测试。
mod common;
use common::*;
use peekide_core::engine::{Engine, EngineOptions};
use peekide_core::rpc::rpc;
use serde_json::json;
use std::path::Path;
use std::sync::Arc;

fn sdk(home: &Path, version: &str) {
    for (f, t) in [("bin/flutter", ""), ("bin/flutter.bat", ""), ("packages/flutter_tools/x", ""), ("version", version)] {
        let f = f.split('/').fold(home.to_path_buf(), |d, s| d.join(s));
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, t).unwrap();
    }
}

async fn id(eng: &Arc<Engine>, version: &str) -> Option<String> {
    let r = rpc(eng, "sdk.list", json!({})).await.unwrap();
    let s = r["sdks"].as_array().unwrap().iter().find(|s| s["kind"] == "flutter" && s["version"] == version)?;
    Some(s["id"].as_str().unwrap().into())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_newly_installed_sdk_is_found_after_a_restart() {
    let env = TestEnv::new().await;
    let start = async || {
        let o = EngineOptions { data_dir: env.eng.data_dir.clone(), helper_exe: helper_exe(), sink: Arc::new(|_| {}) };
        Engine::new(o).await.unwrap()
    };
    let homes = ["old", "new"].map(|n| env.root_dir().join(n).join("sdk"));
    sdk(&homes[0], "3.1.0");
    sdk(&homes[1], "3.2.0");
    // SAFETY: 这个文件里只有这一条测试，改的时候没有别的线程在读环境变量。
    unsafe { std::env::set_var("FLUTTER_ROOT", &homes[0]) };
    assert!(id(&env.eng, "3.1.0").await.is_some());
    unsafe { std::env::set_var("FLUTTER_ROOT", &homes[1]) };
    assert_eq!(id(&env.eng, "3.2.0").await, None, "同一次运行里不反复去找");
    let next = start().await;
    let found = id(&next, "3.2.0").await.expect("重新启动后找到新装的");
    rpc(&next, "sdk.remove", json!({"id": found})).await.unwrap();
    assert_eq!(id(&start().await, "3.2.0").await, None, "移除过的不再冒出来");
}
