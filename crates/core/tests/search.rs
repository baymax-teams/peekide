//! 全局搜索与替换、按名打开、跳到定义。
mod common;
use common::*;
use serde_json::{json, Value};
use std::path::PathBuf;

struct P {
    env: TestEnv,
    id: Value,
    dir: PathBuf,
}
impl P {
    async fn new(files: &[(&str, &[u8])]) -> Self {
        let env = TestEnv::new().await;
        let dir = native(env.root_dir(), "搜索 项目");
        for (p, t) in files {
            std::fs::create_dir_all(dir.join(p).parent().unwrap()).unwrap();
            std::fs::write(dir.join(p), t).unwrap();
        }
        let id = env.ok("project.open", json!({"path": dir})).await["id"].clone();
        Self { env, id, dir }
    }
    async fn text(&self, query: Value) -> Value {
        self.env.ok("search.text", json!({"project": self.id, "query": query})).await
    }
    fn read(&self, p: &str) -> Vec<u8> {
        std::fs::read(self.dir.join(p)).unwrap()
    }
}
fn paths(v: &Value) -> Vec<&str> {
    v.as_array().unwrap().iter().map(|f| f["file"]["path"].as_str().or(f["path"].as_str()).unwrap()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn text_search_honours_scope_ignores_and_encodings() {
    let (gbk, _, _) = encoding_rs::GBK.encode("第一行\r\n订单 total\r\n");
    let p = P::new(&[
        (".gitignore", b"logs/\n"), ("src/a.java", b"int total;\ntotal = 1;\n"), ("src/b.txt", &gbk), ("logs/x.log", b"total"), ("node_modules/m/i.js", b"total"),
        (".github/ci.yml", b"total: 1\n"), ("bin.dat", b"total\0\0"), ("test/aTest.java", b"total\n"),
    ])
    .await;
    let r = p.text(json!({"text": "TOTAL"})).await;
    assert_eq!((paths(&r["files"]), &r["total"], &r["truncated"]), (vec![".github/ci.yml", "src/a.java", "src/b.txt", "test/aTest.java"], &json!(5), &json!(false)));
    assert_eq!(r["files"][2]["matches"][0], json!({"line": 1, "column": 3, "length": 5, "text": "订单 total", "at": 3}));
    assert_eq!(paths(&p.text(json!({"text": "订单"})).await["files"]), ["src/b.txt"]);
    assert_eq!(paths(&p.text(json!({"text": "total", "mask": "*.JAVA, !*Test.java"})).await["files"]), ["src/a.java"]);
    assert_eq!(paths(&p.text(json!({"text": "total", "dir": {"root": p.dir, "path": "src"}})).await["files"]), ["src/a.java", "src/b.txt"]);
    assert_eq!(paths(&p.text(json!({"text": "total", "ignored": true, "mask": "*.log"})).await["files"]), ["logs/x.log"]);
    let few = p.env.ok("search.text", json!({"project": p.id, "query": {"text": "t"}, "limit": 1})).await;
    assert_eq!(few["truncated"], json!(true));
    let bad = p.env.rpc("search.text", json!({"project": p.id, "query": {"text": "a", "dir": {"root": p.dir, "path": "../x"}}})).await;
    assert_eq!(bad.unwrap_err().code, "invalidArgs");
}

#[tokio::test(flavor = "multi_thread")]
async fn replace_keeps_encoding_line_ends_and_the_rest() {
    let (gbk, _, _) = encoding_rs::GBK.encode("旧名 a\r\n旧名 b\r\n");
    let p = P::new(&[("g.txt", &gbk), ("m.txt", b"foo 1\r\nfoo 2\nfoo 3"), ("bom.txt", "\u{feff}foo\r\n".as_bytes())]).await;
    let q = json!({"text": "旧名"});
    let r = p.env.ok("search.text", json!({"project": p.id, "query": q, "replacement": "新 名"})).await;
    assert_eq!(r["files"][0]["matches"][1]["replacement"], "新 名");
    let file = |path: &str| json!({"root": p.dir, "path": path});
    let r = p.env.ok("search.replace", json!({"project": p.id, "query": q, "replacement": "新 名", "files": [{"file": file("g.txt"), "only": [[1, 0]]}]})).await;
    assert_eq!(r, json!({"files": 1, "replaced": 1, "skipped": []}));
    assert_eq!(p.read("g.txt"), encoding_rs::GBK.encode("旧名 a\r\n新 名 b\r\n").0.as_ref());

    let q = json!({"text": "foo (\\d)", "regex": true});
    let r = p.env.ok("search.replace", json!({"project": p.id, "query": q, "replacement": "$1bar", "files": [{"file": file("m.txt")}]})).await;
    assert_eq!((&r["replaced"], p.read("m.txt")), (&json!(3), b"1bar\r\n2bar\n3bar".to_vec()));
    p.env.ok("search.replace", json!({"project": p.id, "query": {"text": "foo"}, "replacement": "x", "files": [{"file": file("bom.txt")}]})).await;
    assert_eq!(p.read("bom.txt"), "\u{feff}x\r\n".as_bytes());

    // 搜索之后文件又变了：位置对不上的整个文件不动。
    let r = p.env.ok("search.replace", json!({"project": p.id, "query": {"text": "bar"}, "replacement": "y", "files": [{"file": file("m.txt"), "only": [[0, 1], [5, 0]]}]})).await;
    assert_eq!((&r["replaced"], r["skipped"].as_array().unwrap().len()), (&json!(0), 1));
    assert_eq!(p.read("m.txt"), b"1bar\r\n2bar\n3bar");
}

#[tokio::test(flavor = "multi_thread")]
async fn names_and_definitions() {
    let p = P::new(&[
        ("api/src/OrderService.java", b"public interface OrderService {\n  Order find(String id);\n}\n"),
        ("api/src/impl/OrderServiceImpl.java", b"public class OrderServiceImpl implements OrderService {\n  public Order find(String id) { return null; }\n}\n"),
        ("api/src/UserService.java", b"class UserService {\n  void find(String id) {}\n}\n"),
        ("web/order-service.ts", b"export function find() {}\n"),
    ])
    .await;
    let names = |cmd: &'static str, q: &'static str| p.env.ok(cmd, json!({"project": p.id, "query": q}));
    let r = names("search.files", "ordser").await;
    assert_eq!(paths(&r)[0], "web/order-service.ts");
    assert_eq!(r.as_array().unwrap().len(), 3);
    assert_eq!(paths(&names("search.files", "impl/ord").await), ["api/src/impl/OrderServiceImpl.java"]);
    let r = names("search.symbols", "OSI").await;
    assert_eq!((&r[0]["name"], &r[0]["kind"], &r[0]["line"]), (&json!("OrderServiceImpl"), &json!("class"), &json!(0)));
    assert_eq!(names("search.symbols", "User.find").await.as_array().unwrap().len(), 1);

    let def = |q: Option<&str>| p.env.ok("search.definition", json!({"project": p.id, "name": "find", "qualifier": q, "file": {"root": p.dir, "path": "api/src/Main.java"}}));
    assert_eq!(paths(&def(Some("userService")).await)[0], "api/src/UserService.java");
    let r = def(Some("orderService")).await;
    assert_eq!(paths(&r)[..2], ["api/src/OrderService.java", "api/src/impl/OrderServiceImpl.java"]);
    assert_eq!(paths(&r).last(), Some(&"web/order-service.ts"));

    // 改了内容，再找就是新的。
    tokio::time::sleep(std::time::Duration::from_millis(3100)).await;
    std::fs::write(p.dir.join("web/order-service.ts"), "export function brandNew() {}\n").unwrap();
    assert_eq!(paths(&names("search.symbols", "brandNew").await), ["web/order-service.ts"]);
}
