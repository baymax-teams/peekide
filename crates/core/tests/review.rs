//! 按轮次看改动，以及写给 AI 的意见。
mod common;
use common::*;
use serde_json::{json, Value};

fn files(v: &Value) -> Vec<String> {
    let mut l: Vec<String> = v[0]["changes"].as_array().unwrap().iter().map(|c| format!("{} {}", c["status"].as_str().unwrap(), c["path"].as_str().unwrap())).collect();
    l.sort();
    l
}

#[tokio::test(flavor = "multi_thread")]
async fn a_round_shows_everything_since_it_started() {
    let env = TestEnv::new().await;
    let r = env.repo("shop 店");
    r.commit("a.txt", "1\n2\n3\n", "a");
    r.commit("moved.txt", &"same line\n".repeat(20), "m");
    r.commit("gone.txt", "x\n", "g");
    r.commit(".gitignore", "*.log\n", "i");
    // 轮次开始前就有的改动：一处已暂存，一处没有，一个新文件。
    r.write("a.txt", "1\nmine\n3\n");
    r.git(&["add", "a.txt"]);
    r.write("mine.txt", "before\n");
    let status = r.git(&["status", "--porcelain"]);
    let id = env.ok("project.open", json!({"path": r.path})).await["id"].clone();
    let round = env.ok("review.start", json!({"project": id, "title": " 加折扣 "})).await["id"].clone();
    // 不碰暂存区、引用与工作区。
    assert_eq!((r.git(&["status", "--porcelain"]), r.git(&["for-each-ref", "--format=%(refname)"])), (status, "refs/heads/main".into()));
    let changes = || env.ok("review.changes", json!({"project": id, "id": round}));
    assert_eq!(files(&changes().await), Vec::<String>::new());

    r.write("a.txt", "1\nmine\n3\n4\n");
    r.write("新 文件.txt", "hi\n");
    r.write("noise.log", "x");
    std::fs::rename(r.path.join("moved.txt"), r.path.join("renamed.txt")).unwrap();
    std::fs::remove_file(r.path.join("gone.txt")).unwrap();
    let want = ["added 新 文件.txt", "deleted gone.txt", "modified a.txt", "renamed renamed.txt"];
    let v = changes().await;
    assert_eq!(files(&v), want);
    // 中途提交过也一样。
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qm", "agent commit"]);
    let v = changes().await;
    assert_eq!(files(&v), want);
    let a = v[0]["changes"].as_array().unwrap().iter().find(|c| c["path"] == "a.txt").unwrap();
    assert_eq!((&a["additions"], &a["deletions"]), (&json!(1), &json!(0)));
    let old = env.ok("content.load", json!({"ref": {"kind": "revision", "root": r.path, "rev": v[0]["tree"], "path": "a.txt"}})).await;
    assert_eq!(old["text"], "1\nmine\n3\n");

    let g = env.ok("review.get", json!({"project": id})).await;
    assert_eq!((g["rounds"].as_array().unwrap().len(), &g["rounds"][0]["title"]), (1, &json!("加折扣")));
    env.ok("review.removeRound", json!({"project": id, "id": round})).await;
    assert_eq!(env.rpc("review.changes", json!({"project": id, "id": round})).await.unwrap_err().code, "notFound");
}

#[tokio::test(flavor = "multi_thread")]
async fn comments_follow_their_line_until_handled() {
    let env = TestEnv::new().await;
    let r = env.repo("r");
    r.commit("a.txt", "one\n  two\nthree\n", "a");
    let id = env.ok("project.open", json!({"path": r.path})).await["id"].clone();
    let add = |line: u32, code: &'static str, text: &'static str| env.ok("review.comment", json!({"project": id, "file": {"root": r.path, "path": "a.txt"}, "line": line, "code": code, "text": text}));
    let two = add(1, "  two", "改个名字").await;
    add(2, "three", "drop this").await;
    // 前面插了行、缩进也变了，仍指着原来那一行。
    r.write("a.txt", "zero\nzero\none\ntwo\nthree\n");
    let text = env.ok("review.prompt", json!({"project": id})).await;
    assert_eq!(text, json!(format!("[{}] a.txt:4\n    two\n改个名字\n\n[{}] a.txt:5\n    three\ndrop this", two.as_str().unwrap(), env.ok("review.get", json!({"project": id})).await["comments"][1]["id"].as_str().unwrap())));

    let p = env.eng.project(id.as_str().unwrap()).unwrap();
    slimstudio_core::modules::review::resolve(&env.eng, &p, two.as_str().unwrap(), Some(" 改成 second ".into())).unwrap();
    let c = env.ok("review.get", json!({"project": id})).await["comments"].clone();
    assert_eq!((&c[0]["resolved"], &c[0]["reply"], &c[1]["resolved"]), (&json!(true), &json!("改成 second"), &json!(false)));
    assert!(!env.ok("review.prompt", json!({"project": id})).await.as_str().unwrap().contains("改个名字"));
    // 不带编号时清掉已处理的。
    env.ok("review.removeComment", json!({"project": id})).await;
    assert_eq!(env.ok("review.get", json!({"project": id})).await["comments"].as_array().unwrap().len(), 1);
}
