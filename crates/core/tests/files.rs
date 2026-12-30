//! 普通目录与项目文件。
mod common;
use common::*;
use serde_json::{json, Value};
use std::time::Duration;

fn names(v: &Value) -> Vec<String> {
    v.as_array().unwrap().iter().map(|e| format!("{}{}{}", e["name"].as_str().unwrap(), if e["kind"] == "directory" { "/" } else if e["kind"] == "submodule" { "@" } else { "" }, if e["ignored"] == true { "!" } else { "" })).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn plain_directory_is_a_project() {
    let env = TestEnv::new().await;
    let dir = native(env.root_dir(), "普通 目录");
    std::fs::create_dir_all(dir.join("src/空")).unwrap();
    std::fs::write(dir.join("src/a.txt"), "1\r\n").unwrap();
    std::fs::write(dir.join("README.md"), "x").unwrap();
    let p = env.ok("project.open", json!({"path": dir})).await;
    assert_eq!((&p["roots"], &p["name"]), (&json!([]), &json!("普通 目录")));
    let list = |path: &str| json!({"project": p["id"], "root": dir, "path": path});
    assert_eq!(names(&env.ok("files.list", list("")).await), ["src/", "README.md"]);
    assert_eq!(names(&env.ok("files.list", list("src")).await), ["空/", "a.txt"]);
    assert_eq!(env.rpc("files.list", list("nope")).await.unwrap_err().code, "notFound");
    assert_eq!(env.rpc("files.list", list("../x")).await.unwrap_err().code, "invalidArgs");
    let other = json!({"project": p["id"], "root": env.root_dir(), "path": ""});
    assert_eq!(env.rpc("files.list", other).await.unwrap_err().code, "invalidArgs");
    // 与 Git 有关的查询给出空结果而不是报错。
    assert_eq!(env.ok("repo.list", json!({"project": p["id"]})).await, json!([]));
    assert_eq!(env.ok("changes.get", json!({"project": p["id"]})).await["unversioned"], json!([]));

    // 编辑保存与外部变化都会通知界面。
    let file = json!({"root": dir, "path": "src/a.txt"});
    let c = env.ok("content.load", json!({"ref": {"kind": "worktree", "root": dir, "path": "src/a.txt"}})).await;
    env.ok("content.save", json!({"file": file, "text": "2\n", "encoding": c["encoding"], "bom": false, "eol": c["eol"], "expectedHash": c["hash"]})).await;
    assert_eq!(std::fs::read(dir.join("src/a.txt")).unwrap(), b"2\r\n");
    assert_eq!(env.events_named("files.changed")[0]["paths"], json!(["src/a.txt"]));
    std::fs::write(dir.join("src/外部.txt"), "x").unwrap();
    let seen = || env.events_named("files.changed").iter().any(|e| e["paths"].as_array().is_some_and(|v| v.contains(&json!("src/外部.txt"))));
    for _ in 0..100 {
        if seen() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(seen());
    assert_eq!(env.ok("app.recent", json!({})).await[0]["name"], "普通 目录");

    // 就地创建仓库：已打开的窗口收到新的根。
    env.ok("project.init", json!({"path": dir})).await;
    assert_eq!(env.events_named("project.changed").last().unwrap()["roots"], json!([dir]));
}

/// 只有一个子目录时把下面的名字一起给出；遇到文件、被忽略的、别的仓库就停。
#[tokio::test(flavor = "multi_thread")]
async fn listing_looks_down_chains_of_single_folders() {
    let env = TestEnv::new().await;
    let r = env.repo("app");
    r.commit(".gitignore", "out/\n", "i");
    for f in ["java/com/example/shop/A.java", "java/com/example/shop/dao/B.java", "one/two/a.txt", "gen/out/x.txt", "deep/a/out/b/x.txt", "out/a/b/x.txt"] {
        r.write(f, "x");
    }
    std::fs::create_dir_all(r.path.join("空/里/面")).unwrap();
    env.repo("app/libs/inner");
    let p = env.ok("project.open", json!({"path": r.path})).await;
    let list = |path: &str| json!({"project": p["id"], "root": r.path, "path": path});
    let v = env.ok("files.list", list("")).await;
    let only: Vec<(String, Value)> = v.as_array().unwrap().iter().filter(|e| e["kind"] == "directory").map(|e| (e["name"].as_str().unwrap().into(), e["only"].clone())).collect();
    let want = [("deep", json!(["a"])), ("gen", Value::Null), ("java", json!(["com", "example", "shop"])), ("libs", Value::Null), ("one", json!(["two"])), ("out", Value::Null), ("空", json!(["里", "面"]))];
    assert_eq!(only, want.map(|(n, o)| (n.to_string(), o)));
    // 并排的太多时不逐个去看。
    for i in 0..301 {
        std::fs::create_dir_all(r.path.join(format!("one/{i}/x"))).unwrap();
    }
    assert!(env.ok("files.list", list("one")).await.as_array().unwrap().iter().all(|e| e["only"].is_null()));
}

#[tokio::test(flavor = "multi_thread")]
async fn listing_marks_ignored_and_separates_repositories() {
    let env = TestEnv::new().await;
    let r = env.repo("ws/api");
    let ws = native(env.root_dir(), "ws");
    std::fs::write(ws.join("notes.txt"), "x").unwrap();
    r.commit(".gitignore", "*.log\nbuild/\n", "i");
    env.repo("ws/api/libs/inner");
    r.write("build/out.txt", "x");
    r.write("a.log", "x");
    r.write("new.txt", "x");
    let p = env.ok("project.open", json!({"path": ws})).await;
    let list = |root: &std::path::Path, path: &str| json!({"project": p["id"], "root": root, "path": path});
    // 仓库有自己的节点，项目目录里不再重复。
    assert_eq!(names(&env.ok("files.list", list(&ws, "")).await), ["notes.txt"]);
    assert_eq!(names(&env.ok("files.list", list(&r.path, "")).await), ["build/!", "libs/", ".gitignore", "a.log!", "new.txt"]);
    assert_eq!(names(&env.ok("files.list", list(&r.path, "build")).await), ["out.txt!"]);
    assert_eq!(names(&env.ok("files.list", list(&r.path, "libs")).await), ["inner@"]);

    // 日志里的文件名对应到各自的仓库；项目之外的、不存在的为空。
    r.write("src/demo/Main.java", "x");
    let abs = native(r.path.clone(), "src/demo/Main.java");
    let v = env.ok("files.locate", json!({"project": p["id"], "cwd": "api", "names": ["demo/Main.java", "./new.txt", abs, "notes.txt", "Main.java", "nope/Main.java", "../../x", "/etc/hosts"]})).await;
    let main = json!({"root": r.path, "path": "src/demo/Main.java"});
    assert_eq!(v, json!([main, {"root": r.path, "path": "new.txt"}, main, {"root": ws, "path": "notes.txt"}, main, null, null, null]));
}

/// 关闭项目后目录不能再被占用，否则用户在 Windows 上删不掉、改不了名。
#[tokio::test(flavor = "multi_thread")]
async fn closed_project_can_be_deleted() {
    let env = TestEnv::new().await;
    let dir = native(env.root_dir(), "x/我的 'repo' 1");
    std::fs::create_dir_all(&dir).unwrap();
    let p = env.ok("project.init", json!({"path": dir})).await;
    std::fs::write(dir.join("a.txt"), "1").unwrap();
    env.ok("changes.get", json!({"project": p["id"]})).await;
    env.ok("files.list", json!({"project": p["id"], "root": dir, "path": ""})).await;
    env.ok("project.close", json!({"project": p["id"]})).await;
    let mut last = None;
    for _ in 0..40 {
        match std::fs::remove_dir_all(&dir) {
            Ok(()) => return,
            Err(e) => last = Some(e),
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{last:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn create_rename_copy_and_delete() {
    let env = TestEnv::new().await;
    let r = env.repo("ws/api");
    let ws = native(env.root_dir(), "ws");
    r.commit("src/a.txt", "1\n2\n3\n", "a");
    std::fs::write(r.path.join("src/a.txt"), "1\n2\n3\n4\n").unwrap();
    let p = env.ok("project.open", json!({"path": ws})).await;
    let at = |path: &str| json!({"root": r.path, "path": path});
    let args = |x: Value| {
        let mut v = json!({"project": p["id"]});
        v.as_object_mut().unwrap().extend(x.as_object().unwrap().clone());
        v
    };
    let status = || r.git(&["status", "--porcelain", "-uall"]);

    env.ok("files.create", args(json!({"file": at("src/新/b c.txt"), "text": "hi"}))).await;
    assert_eq!(std::fs::read_to_string(r.path.join("src/新/b c.txt")).unwrap(), "hi");
    assert_eq!(env.rpc("files.create", args(json!({"file": at("src/a.txt")}))).await.unwrap_err().code, "alreadyExists");
    env.ok("files.create", args(json!({"file": at("empty"), "directory": true}))).await;
    assert!(r.path.join("empty").is_dir());

    // 已跟踪的由 git 移动：显示为改名，未提交的修改仍是未暂存状态。
    let mv = |from: &str, to: &str| args(json!({"items": [{"from": at(from), "to": at(to)}]}));
    env.ok("files.move", mv("src/a.txt", "lib/x/A.txt")).await;
    assert_eq!(status().lines().next(), Some("RM src/a.txt -> lib/x/A.txt"));
    env.ok("files.move", mv("lib/x/A.txt", "lib/x/a.txt")).await;
    assert_eq!(names(&env.ok("files.list", args(json!({"root": r.path, "path": "lib/x"}))).await), ["a.txt"]);
    // 未跟踪的直接改名；目录整个移动。
    env.ok("files.move", mv("src/新", "docs")).await;
    assert!(r.path.join("docs/b c.txt").is_file());
    env.ok("files.move", mv("lib", "docs/lib")).await;
    assert_eq!(std::fs::read_to_string(r.path.join("docs/lib/x/a.txt")).unwrap(), "1\n2\n3\n4\n");

    env.ok("files.copy", mv("docs", "docs2")).await;
    assert!(r.path.join("docs2/lib/x/a.txt").is_file() && r.path.join("docs/b c.txt").is_file());
    assert_eq!(env.rpc("files.copy", mv("docs", "docs2")).await.unwrap_err().code, "alreadyExists");
    assert_eq!(env.rpc("files.copy", mv("docs", "docs/in")).await.unwrap_err().code, "invalidArgs");
    assert_eq!(env.rpc("files.move", mv("docs", "docs/in")).await.unwrap_err().code, "invalidArgs");
    // 前一项可行、后一项重名：都不动。
    let two = args(json!({"items": [{"from": at("docs2"), "to": at("d3")}, {"from": at("empty"), "to": at("docs")}]}));
    assert_eq!(env.rpc("files.move", two).await.unwrap_err().code, "alreadyExists");
    assert!(r.path.join("docs2").is_dir());

    // 跨出仓库：移到项目目录下。
    env.ok("files.move", args(json!({"items": [{"from": at("docs2"), "to": {"root": ws, "path": "out"}}]}))).await;
    assert!(ws.join("out/b c.txt").is_file());

    for bad in ["", ".git/config", "a/.GIT/x", "../x"] {
        assert_eq!(env.rpc("files.trash", args(json!({"files": [at(bad)]}))).await.unwrap_err().code, "invalidArgs", "{bad}");
        assert_eq!(env.rpc("files.move", mv("docs", bad)).await.unwrap_err().code, "invalidArgs", "{bad}");
    }
    let bin = env.root_dir().join("bin");
    *env.eng.state.get::<peekide_core::modules::changes::trash::TrashOverride>().0.write() = Some(bin.clone());
    env.ok("files.trash", args(json!({"files": [at("docs"), at("gone")]}))).await;
    assert!(!r.path.join("docs").exists() && std::fs::read_dir(bin).unwrap().count() == 1);
}

/// LFS 指针只有一百多字节，展开后可能有几 GB：按指针里写的大小判断，不去下载和读入。
#[tokio::test(flavor = "multi_thread")]
async fn large_lfs_files_are_not_loaded() {
    let env = TestEnv::new().await;
    let r = env.repo("r");
    let pointer = |size: u64| format!("version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize {size}\n", "a".repeat(64));
    r.commit("big.bin", &pointer(5_000_000_000), "big");
    r.commit("small.bin", &pointer(12), "small");
    let load = |p: &'static str| env.ok("content.load", json!({"ref": {"kind": "revision", "root": r.path, "rev": "HEAD", "path": p}}));
    let v = load("big.bin").await;
    assert_eq!((&v["tooLarge"], &v["size"]), (&json!(true), &json!(5_000_000_000u64)), "{v}");
    // 没装 git-lfs 时如实显示指针。
    assert!(load("small.bin").await["text"].as_str().unwrap().contains("size 12"));
}
