//! 给 AI 客户端用的 MCP 服务：真的走 HTTP。
mod common;
use common::*;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn post(url: &str, token: &str, body: &str) -> (u16, String) {
    let at = url.strip_prefix("http://").unwrap().split('/').next().unwrap();
    let mut s = tokio::net::TcpStream::connect(at).await.unwrap();
    s.write_all(format!("POST /mcp HTTP/1.1\r\nHost: {at}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
    let mut t = String::new();
    s.read_to_string(&mut t).await.unwrap();
    let (head, body) = t.split_once("\r\n\r\n").unwrap();
    (head.split(' ').nth(1).unwrap().parse().unwrap(), body.into())
}

#[tokio::test(flavor = "multi_thread")]
async fn an_ai_client_can_run_and_inspect_a_project() {
    let env = TestEnv::new().await;
    let r = env.repo("shop");
    r.commit("a.txt", "one\n", "a");
    std::fs::write(r.path.join("a.txt"), "two\n").unwrap();
    std::fs::write(r.path.join("新.txt"), "needle here\n").unwrap();
    let id = env.ok("project.open", json!({"path": r.path})).await["id"].clone();
    let (ok, wait) = if cfg!(windows) { ("echo hello-from-app", "echo up& ping -n 60 127.0.0.1 >nul") } else { ("echo hello-from-app", "echo up; sleep 60") };
    // 超过一页（512 KB）的输出。
    std::fs::write(r.path.join("big.log"), (0..20_000).map(|i| format!("line {i} {}\n", "x".repeat(40))).collect::<String>()).unwrap();
    std::fs::write(r.path.join(".git/info/exclude"), "big.log\n").unwrap();
    let flood = if cfg!(windows) { "type big.log" } else { "cat big.log" };
    for (n, c) in [("hello", ok), ("serve", wait), ("flood", flood)] {
        env.ok("run.save", json!({"project": id, "shared": false, "config": {"name": n, "type": "shell", "command": c}})).await;
    }

    // 默认关着。
    let off = env.ok("mcp.status", json!({})).await;
    assert_eq!((&off["enabled"], &off["url"], &off["token"]), (&json!(false), &Value::Null, &json!("")));
    env.ok("mcp.enable", json!({"enabled": true})).await;
    let s = env.ok("mcp.status", json!({})).await;
    let (url, token) = (s["url"].as_str().unwrap().to_string(), s["token"].as_str().unwrap().to_string());
    assert_eq!(post(&url, "wrong", "{}").await.0, 401);

    let (_, b) = post(&url, &token, r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{}}}"#).await;
    let v: Value = serde_json::from_str(&b).unwrap();
    assert_eq!((&v["result"]["protocolVersion"], &v["result"]["serverInfo"]["name"]), (&json!("2025-03-26"), &json!("peekide")));
    assert_eq!(post(&url, &token, r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).await, (202, String::new()));
    let (_, b) = post(&url, &token, r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#).await;
    assert!(b.contains("\"read_output\"") && b.contains("inputSchema"));

    let call = |name: &'static str, args: Value| {
        let (url, token) = (url.clone(), token.clone());
        async move {
            let (code, b) = post(&url, &token, &json!({"jsonrpc": "2.0", "id": "x", "method": "tools/call", "params": {"name": name, "arguments": args}}).to_string()).await;
            assert_eq!(code, 200);
            let v: Value = serde_json::from_str(&b).unwrap();
            (v["result"]["content"][0]["text"].as_str().unwrap().to_string(), v["result"]["isError"] == true)
        }
    };
    assert!(call("list_projects", json!({})).await.0.contains("shop"));
    let t = call("start", json!({"name": "hello"})).await.0;
    assert!(t.starts_with("exited with code 0") && t.contains("hello-from-app"), "{t}");
    let t = call("start", json!({"name": "SERVE", "project": "shop"})).await.0;
    assert!(t.starts_with("running") && t.contains("up"), "{t}");
    let t = call("list_run_configurations", json!({})).await.0;
    assert!(t.contains("hello\tshell\texited with code 0") && t.contains("serve\tshell\trunning"), "{t}");
    assert_eq!(call("stop", json!({"name": "serve"})).await.0, "Stopped.");
    assert!(call("read_output", json!({"name": "hello", "contains": "FROM-APP", "lines": 1})).await.0.ends_with("hello-from-app"));
    let t = call("start", json!({"name": "flood"})).await.0;
    assert!(t.trim_end().ends_with(&format!("line 19999 {}", "x".repeat(40))), "{}", &t[t.len().saturating_sub(200)..]);
    assert!(call("read_output", json!({"name": "flood", "lines": 2})).await.0.contains("line 19998"));
    let (t, bad) = call("start", json!({"name": "nope"})).await;
    assert!(bad && t.contains("Available: ") && t.contains("hello"), "{t}");
    let t = call("list_changes", json!({})).await.0;
    assert!(t.contains(" M a.txt") && t.contains("??"), "{t}");
    let t = call("diff", json!({"path": "a.txt"})).await.0;
    assert!(t.contains("-one") && t.contains("+two"), "{t}");
    assert!(call("diff", json!({"path": "../x"})).await.1);
    assert_eq!(call("search", json!({"text": "NEEDLE"})).await.0, "新.txt:1: needle here");

    // 换口令后旧的失效；关掉就连不上。
    env.ok("mcp.resetToken", json!({})).await;
    let s = env.ok("mcp.status", json!({})).await;
    assert_eq!(s["url"].as_str().unwrap(), url);
    assert_eq!(post(&url, &token, "{}").await.0, 401);
    env.ok("mcp.enable", json!({"enabled": false})).await;
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(tokio::net::TcpStream::connect(url.strip_prefix("http://").unwrap().split('/').next().unwrap()).await.is_err());
}

/// `peekide mcp`：标准输入输出接到正在运行的服务；关掉之后同一条连接上说明原因。
#[tokio::test(flavor = "multi_thread")]
async fn tools_can_connect_through_the_command() {
    use peekide_core::modules::mcp::bridge;
    #[derive(Clone, Default)]
    struct Out(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
    impl std::io::Write for Out {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let env = TestEnv::new().await;
    let r = env.repo("shop");
    r.commit("src/a 一.txt", "one\n", "a");
    env.ok("project.open", json!({"path": r.path})).await;
    env.ok("mcp.enable", json!({"enabled": true})).await;
    let say = |list: Vec<Value>| {
        let (dir, out) = (env.eng.data_dir.clone(), Out::default());
        async move {
            let input: String = list.iter().map(|v| format!("{v}\n")).collect();
            let o = out.clone();
            tokio::task::spawn_blocking(move || bridge::run(&dir, input.as_bytes(), o)).await.unwrap();
            let text = String::from_utf8(out.0.lock().unwrap().clone()).unwrap();
            let mut l: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
            l.sort_by_key(|v| v["id"].as_i64());
            l
        }
    };
    let call = |id: i32, name: &str, a: Value| json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": a}});
    let text = |v: &Value| v["result"]["content"][0]["text"].as_str().unwrap().to_string();
    let l = say(vec![
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        call(2, "list_projects", json!({})),
        call(3, "open", json!({"path": "src/a 一.txt", "line": 1})),
        call(4, "open", json!({"path": "../x"})),
        call(5, "open", json!({"path": "nope.txt"})),
    ])
    .await;
    assert_eq!(l.len(), 5, "通知没有回答");
    assert!(text(&l[1]).contains("shop"));
    assert_eq!(text(&l[2]), "Shown in PeekIDE.");
    assert!(l[3]["result"]["isError"] == true && l[4]["result"]["isError"] == true);
    let shown = env.events_named("outside.open");
    assert_eq!(shown.len(), 1);
    assert!(shown[0]["file"].as_str().unwrap().ends_with("a 一.txt") && shown[0]["line"] == 1 && shown[0]["review"].is_null());
    // 没打开的项目给绝对路径；不说看哪个文件就是看这一轮的改动。
    let other = env.repo("other");
    say(vec![call(1, "open", json!({"project": other.path}))]).await;
    let last = env.events_named("outside.open").pop().unwrap();
    assert!(last["directory"].as_str().unwrap().ends_with("other") && last["review"] == "round");
    env.ok("mcp.enable", json!({"enabled": false})).await;
    let l = say(vec![call(1, "list_projects", json!({}))]).await;
    assert!(text(&l[0]).contains("AI Access"));
}
