//! 本地历史。
mod common;
use common::*;
use serde_json::{json, Value};
use std::time::Duration;

struct L {
    env: TestEnv,
    r: TestRepo,
    id: Value,
}
impl L {
    async fn new() -> Self {
        let env = TestEnv::new().await;
        let r = env.repo("shop");
        r.commit("src/a.txt", "v1\n", "a");
        r.commit("b.txt", "b\n", "b");
        let id = env.ok("project.open", json!({"path": r.path})).await["id"].clone();
        Self { env, r, id }
    }
    async fn save(&self, path: &str, text: &str) {
        let f = json!({"kind": "worktree", "root": self.r.path, "path": path});
        let c = self.env.ok("content.load", json!({"ref": f})).await;
        self.env.ok("content.save", json!({"file": {"root": self.r.path, "path": path}, "text": text, "encoding": "UTF-8", "bom": false, "eol": "lf", "expectedHash": if c["exists"] == true { c["hash"].clone() } else { Value::Null }})).await;
    }
    async fn list(&self, path: &str, directory: bool) -> Vec<Value> {
        self.env.ok("local.list", json!({"project": self.id, "file": {"root": self.r.path, "path": path}, "directory": directory})).await.as_array().unwrap().clone()
    }
    async fn text(&self, e: &Value) -> String {
        self.env.ok("content.load", json!({"ref": {"kind": "local", "project": self.id, "hash": e["hash"], "path": "x"}})).await["text"].as_str().unwrap().to_string()
    }
    /// 各条记录的种类与内容，新的在前。
    async fn story(&self, path: &str) -> Vec<(String, String)> {
        let mut v = vec![];
        for e in self.list(path, false).await {
            v.push((e["kind"].as_str().unwrap().to_string(), self.text(&e).await));
        }
        v
    }
    /// 历史在后台记，机器忙时会晚一点。等到最新一条是它为止；一直等不到就是真的漏了。
    async fn newest(&self, path: &str, kind: &str, text: &str) {
        let want = (kind.to_string(), text.to_string());
        for _ in 0..100 {
            if self.story(path).await.first() == Some(&want) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(self.story(path).await.first(), Some(&want), "{path}");
    }
    async fn refresh(&self) {
        self.env.ok("changes.refresh", json!({"project": self.id})).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}
fn s(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter().map(|x| (x.0.into(), x.1.into())).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn edits_rollbacks_renames_and_deletions_are_kept() {
    let l = L::new().await;
    l.save("src/a.txt", "v2\n").await;
    l.save("src/a.txt", "v2\n").await;
    // 别的程序改的，在读取状态时记下。
    std::fs::write(l.r.path.join("src/a.txt"), "v3\n").unwrap();
    l.refresh().await;
    l.newest("src/a.txt", "change", "v3\n").await;
    assert_eq!(l.story("src/a.txt").await, s(&[("change", "v3\n"), ("edit", "v2\n"), ("change", "v1\n")]));

    l.env.ok("changes.rollback", json!({"project": l.id, "items": [{"root": l.r.path, "path": "src/a.txt"}], "deleteAdded": false})).await;
    l.refresh().await;
    l.newest("src/a.txt", "change", "v1\n").await;

    // 恢复到 v3。
    let v3 = l.list("src/a.txt", false).await[1].clone();
    let now = l.env.ok("content.load", json!({"ref": {"kind": "worktree", "root": l.r.path, "path": "src/a.txt"}})).await["hash"].clone();
    l.env.ok("content.copy", json!({"from": {"kind": "local", "project": l.id, "hash": v3["hash"], "path": "src/a.txt"}, "file": {"root": l.r.path, "path": "src/a.txt"}, "expectedHash": now})).await;
    assert_eq!((l.r.read("src/a.txt").as_str(), l.story("src/a.txt").await[0].0.as_str()), ("v3\n", "restore"));

    let file = |p: &str| json!({"root": l.r.path, "path": p});
    l.env.ok("files.move", json!({"project": l.id, "items": [{"from": file("src"), "to": file("lib")}]})).await;
    let v = l.list("lib/a.txt", false).await;
    assert_eq!((v.len(), &v[0]["kind"], &v[0]["from"]), (6, &json!("rename"), &json!("src/a.txt")));

    *l.env.eng.state.get::<peekide_core::modules::changes::trash::TrashOverride>().0.write() = Some(l.env.root_dir().join("bin"));
    l.save("lib/new.txt", "新\n").await;
    l.env.ok("files.trash", json!({"project": l.id, "files": [file("lib")]})).await;
    let v = l.list("lib", true).await;
    let mut gone: Vec<&str> = v.iter().filter(|e| e["kind"] == "delete").map(|e| e["file"]["path"].as_str().unwrap()).collect();
    gone.sort();
    assert_eq!(gone, ["lib/a.txt", "lib/new.txt"]);
    let last = v.iter().find(|e| e["kind"] == "delete" && e["file"]["path"] == "lib/new.txt").unwrap();
    assert_eq!(l.text(last).await, "新\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn history_survives_restart_and_skips_secrets() {
    let l = L::new().await;
    l.save("b.txt", "b2\n").await;
    l.save(".env", "TOKEN=1\n").await;
    std::fs::write(l.r.path.join("big.bin"), [0u8; 100]).unwrap();
    l.refresh().await;
    assert!(l.list(".env", false).await.is_empty() && l.list("big.bin", false).await.is_empty());
    // 关掉项目再打开：从磁盘读回来，再次读取状态不会重复记。
    l.env.ok("project.close", json!({"project": l.id})).await;
    let id = l.env.ok("project.open", json!({"path": l.r.path})).await["id"].clone();
    assert_eq!(id, l.id);
    l.refresh().await;
    assert_eq!(l.story("b.txt").await, s(&[("edit", "b2\n"), ("change", "b\n")]));
    let bad = l.env.rpc("content.load", json!({"ref": {"kind": "local", "project": l.id, "hash": "../../settings.json", "path": "x"}})).await;
    assert_eq!(bad.unwrap_err().code, "invalidArgs");
}

/// 移动途中恰好读了一次 Git 状态（文件监听随时会触发），新路径仍要接着旧路径的历史。
#[tokio::test(flavor = "multi_thread")]
async fn a_refresh_in_the_middle_of_a_move_keeps_the_history() {
    use peekide_core::modules::local;
    let l = L::new().await;
    l.save("src/a.txt", "v2\n").await;
    l.refresh().await;
    let (eng, root) = (&l.env.eng, l.r.path.as_path());
    let p = eng.project(l.id.as_str().unwrap()).unwrap();
    {
        let moving = local::moving(eng, root, "src");
        std::fs::rename(root.join("src"), root.join("lib")).unwrap();
        local::observe(&p, root, vec!["src/a.txt".into(), "lib/".into()]);
        moving.done("lib");
    }
    let kinds = |v: Vec<Value>| v.iter().map(|e| e["kind"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(kinds(l.list("lib/a.txt", false).await), ["rename", "edit", "change"]);

    // 没移成：之后真被删掉时照样记下。
    drop(local::moving(eng, root, "lib"));
    std::fs::remove_dir_all(root.join("lib")).unwrap();
    local::observe(&p, root, vec!["src/a.txt".into()]);
    local::observe(&p, root, vec!["lib/a.txt".into()]);
    assert_eq!(kinds(l.list("lib/a.txt", false).await)[0], "delete");
}

/// 应用写文件时先写一个临时的再改名。恰好这时读了一次 Git 状态，不能把它当成用户的文件记下来，随后又记一条“删除”。
#[tokio::test(flavor = "multi_thread")]
async fn half_written_files_are_not_kept() {
    let l = L::new().await;
    let tmp = l.r.path.join("src/.peekide-tmp-0123456789");
    std::fs::write(&tmp, "half").unwrap();
    l.r.write("src/a.txt", "v2\n");
    l.refresh().await;
    l.newest("src/a.txt", "change", "v2\n").await;
    std::fs::remove_file(&tmp).unwrap();
    l.r.write("src/a.txt", "v3\n");
    l.refresh().await;
    l.newest("src/a.txt", "change", "v3\n").await;
    let v = l.list("src", true).await;
    assert!(v.iter().all(|e| e["file"]["path"] == "src/a.txt"), "{v:?}");
}
