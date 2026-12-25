//! `.http` 请求。对着测试里起的小服务器发，不访问外网。
mod common;
use common::*;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

/// 收到的原始请求依次记下；按路径给出响应。
fn server() -> (u16, Arc<Mutex<Vec<String>>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let log: Arc<Mutex<Vec<String>>> = Default::default();
    let seen = log.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { return };
            let mut buf = vec![];
            let mut b = [0u8; 4096];
            loop {
                let n = s.read(&mut b).unwrap_or(0);
                buf.extend(&b[..n]);
                let t = String::from_utf8_lossy(&buf).into_owned();
                let Some((head, body)) = t.split_once("\r\n\r\n") else { if n == 0 { break } else { continue } };
                let len: usize = head.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse().ok())).unwrap_or(0);
                if body.len() >= len || n == 0 {
                    break;
                }
            }
            let t = String::from_utf8_lossy(&buf).into_owned();
            let path = t.split(' ').nth(1).unwrap_or("").to_string();
            seen.lock().unwrap().push(t);
            let (gbk, _, _) = encoding_rs::GBK.encode("订单");
            let (head, body): (&str, Vec<u8>) = match path.split('?').next().unwrap() {
                "/move" => ("302 Found\r\nLocation: /json", vec![]),
                "/json" => ("200 OK\r\nContent-Type: application/json", b"{\"ok\":true}".to_vec()),
                "/gbk" => ("200 OK\r\nContent-Type: text/plain; charset=gbk", gbk.into_owned()),
                "/bin" => ("200 OK\r\nContent-Type: image/png", vec![0, 1, 2, 3]),
                _ => ("404 Not Found\r\nContent-Type: text/plain", b"nope".to_vec()),
            };
            let _ = s.write_all(format!("HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes());
            let _ = s.write_all(&body);
        }
    });
    (port, log)
}

#[tokio::test(flavor = "multi_thread")]
async fn sends_requests() {
    let env = TestEnv::new().await;
    let dir = native(env.root_dir(), "请求 项目");
    std::fs::create_dir_all(dir.join("api")).unwrap();
    let (port, log) = server();
    std::fs::write(dir.join("http-client.env.json"), format!("{{\"dev\": {{\"host\": \"http://127.0.0.1:{port}\", \"token\": \"public\"}}, \"prod\": {{}}}}")).unwrap();
    std::fs::write(dir.join("http-client.private.env.json"), "{\"dev\": {\"token\": \"s3 \\\"cret\"}}").unwrap();
    std::fs::write(dir.join("api/body.json"), "{\"n\": \"{{name}}\"}").unwrap();
    let text = "@name = 茶杯\n### list\nGET {{host}}/move?q=a b&n={{name}}\nAuthorization: Bearer {{token}}\n\n### create\nPOST {{host}}/json\n\n<@ ./body.json\n\n### gbk\nGET {{host}}/gbk\n\n### bin\nGET {{host}}/bin\n\n### missing\nGET {{host}}/{{nope}}\n\n### refused\nGET http://127.0.0.1:1/\n\n### empty\nDELETE {{host}}/x\nX-Empty:\n";
    let id = env.ok("project.open", json!({"path": dir})).await["id"].clone();
    let file = json!({"root": dir, "path": "api/a.http"});
    let l = env.ok("http.requests", json!({"project": id, "file": file, "text": text})).await;
    assert_eq!((l["environments"].clone(), l["requests"][1].clone()), (json!(["dev", "prod"]), json!({"line": 6, "name": "create", "method": "POST"})));
    let line = |n: &str| text.lines().position(|l| l == format!("### {n}")).unwrap() + 1;
    let send = |n: &str| env.rpc("http.send", json!({"project": id, "file": file, "text": text, "line": line(n), "env": "dev"}));
    let last = || log.lock().unwrap().last().unwrap().clone();

    let r: Value = send("list").await.unwrap();
    assert_eq!((&r["status"], &r["reason"], &r["text"]), (&json!(200), &json!("OK"), &json!("{\"ok\":true}")));
    assert!(r["url"].as_str().unwrap().ends_with("/json"));
    let first = log.lock().unwrap()[0].clone();
    assert!(first.starts_with("GET /move?q=a%20b&n=%E8%8C%B6%E6%9D%AF HTTP/1.1\r\n") && first.contains("Authorization: Bearer s3 \"cret\r\n"), "{first}");

    send("create").await.unwrap();
    assert!(last().ends_with("{\"n\": \"茶杯\"}") && last().contains("Content-Type: application/json"), "{}", last());
    assert_eq!(send("gbk").await.unwrap()["text"], "订单");
    let r = send("bin").await.unwrap();
    assert!(r["text"].is_null() && std::fs::read(r["file"].as_str().unwrap()).unwrap() == [0, 1, 2, 3]);
    let e = send("missing").await.unwrap_err();
    assert_eq!((e.code.as_str(), &e.details.unwrap()["names"]), ("undefinedVariable", &json!(["nope"])));
    assert_eq!(send("refused").await.unwrap_err().code, "requestFailed");
    let r = send("empty").await.unwrap();
    assert_eq!((&r["status"], &r["text"]), (&json!(404), &json!("nope")));
    assert!(last().starts_with("DELETE /x ") && last().contains("X-Empty:"), "{}", last());
    let c = env.ok("http.curl", json!({"project": id, "file": file, "text": text, "line": line("create"), "env": "dev"})).await;
    assert_eq!(c, json!(format!("curl \\\n  -X POST \\\n  'http://127.0.0.1:{port}/json' \\\n  --data-raw '{{\"n\": \"茶杯\"}}'")));
}
