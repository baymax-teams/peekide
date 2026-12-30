//! 内置终端：打开、输入、改尺寸、退出与关闭。
mod common;
use common::*;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// 读到包含 `want` 为止，返回全部内容。
async fn until(env: &TestEnv, id: &Value, from: &mut u64, all: &mut String, want: &str) {
    let end = Instant::now() + Duration::from_secs(30);
    while !all.contains(want) {
        assert!(Instant::now() < end, "没有等到 {want:?}：{all:?}");
        let r = env.ok("terminal.read", json!({"id": id, "from": *from})).await;
        *from = r["next"].as_u64().unwrap();
        for c in r["chunks"].as_array().unwrap() {
            all.push_str(c["text"].as_str().unwrap());
        }
        assert!(r["ended"] == false || all.contains(want), "提前退出：{all:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn session_lifecycle() {
    let env = TestEnv::new().await;
    let dir = native(env.root_dir(), "终端 目录");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("标记.txt"), "").unwrap();
    let shell = if cfg!(windows) { "cmd" } else { "sh" };
    let shells = env.ok("terminal.shells", json!({})).await;
    assert!(shells.as_array().unwrap().iter().any(|s| s["id"] == shell), "{shells}");
    let p = env.ok("project.open", json!({"path": dir})).await["id"].clone();
    let open = || env.ok("terminal.open", json!({"project": p, "cwd": dir, "shell": shell, "cols": 100, "rows": 30}));
    let t = open().await;
    assert_eq!(t["shell"]["id"], shell);
    let id = &t["id"];
    let (mut from, mut all) = (0, String::new());
    let ls = if cfg!(windows) { "dir /b\r" } else { "ls\r" };
    env.ok("terminal.write", json!({"id": id, "data": ls})).await;
    until(&env, id, &mut from, &mut all, "标记.txt").await;
    env.ok("terminal.resize", json!({"id": id, "cols": 60, "rows": 20})).await;
    env.ok("terminal.write", json!({"id": id, "data": "exit 3\r"})).await;
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        let r = env.ok("terminal.read", json!({"id": id, "from": from})).await;
        from = r["next"].as_u64().unwrap();
        if r["ended"] == true {
            assert_eq!(r["exit"], json!(3));
            break;
        }
        assert!(Instant::now() < end);
    }

    // 关闭标签时里面还在运行的程序一并结束。
    let t = open().await;
    env.ok("terminal.close", json!({"id": t["id"]})).await;
    assert_eq!(env.rpc("terminal.read", json!({"id": t["id"], "from": 0})).await.unwrap_err().code, "notFound");
    // 用 `&` 放到后台的也一样，不能留着占住端口。
    #[cfg(unix)]
    {
        let t = open().await;
        let (mut from, mut all) = (0, String::new());
        env.ok("terminal.write", json!({"id": t["id"], "data": "sleep 98765 & echo job-$! end\r"})).await;
        // 回显的命令里也有 `job-`，后面跟着的不是数字。`$!` 后面要空一格：macOS 自带的老版本 bash 会把 `!-` 当成历史命令。
        let job: i32 = loop {
            until(&env, &t["id"], &mut from, &mut all, " end").await;
            if let Some(n) = all.split("job-").filter_map(|x| x.split_once(" end")?.0.parse().ok()).next() {
                break n;
            }
            all = all.rsplit_once(" end").map_or(String::new(), |x| x.1.into());
        };
        let alive = || std::process::Command::new("kill").args(["-0", &job.to_string()]).output().unwrap().status.success();
        assert!(alive());
        env.ok("terminal.close", json!({"id": t["id"]})).await;
        let end = Instant::now() + Duration::from_secs(5);
        while alive() {
            assert!(Instant::now() < end, "后台的 {job} 还在");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    // 项目开在主窗口和一个独立窗口里。主窗口换去别的项目：独立窗口随后关掉，终端要留着；主窗口真的关了，才跟着结束。
    let again = async || env.ok("project.open", json!({"path": dir})).await;
    let t = open().await;
    let write = async || env.rpc("terminal.write", json!({"id": t["id"], "data": "x"})).await;
    again().await;
    env.ok("project.close", json!({"project": p, "keepTerminals": true})).await;
    env.ok("project.close", json!({"project": p, "panel": true})).await;
    write().await.unwrap();
    again().await;
    again().await;
    env.ok("project.close", json!({"project": p})).await;
    write().await.unwrap();
    env.ok("project.close", json!({"project": p, "panel": true})).await;
    assert_eq!(write().await.unwrap_err().code, "notFound");

    env.ok("project.open", json!({"path": dir})).await;
    let t = open().await;
    env.ok("project.close", json!({"project": p})).await;
    assert_eq!(env.rpc("terminal.write", json!({"id": t["id"], "data": "x"})).await.unwrap_err().code, "notFound");
}
