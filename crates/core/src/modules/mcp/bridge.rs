//! `slimstudio mcp`：用标准输入输出说 MCP，转给正在运行的应用。
//!
//! 各家工具的配置里只写 `slimstudio mcp`，端口与口令由这里从 `mcp.json` 读，换了也不用改配置。
//! 多数工具只在对话开始时连一次，所以应用没开、AI 接入没打开时也要正常应答，等真正调用时再说明原因。
use super::{hello, tools, Config};
use serde_json::{json, Value};
use std::io::{BufRead, Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// 在创建窗口之前调用。`data_dir` 为空时用应用平时的数据目录，与 Tauri 的 app_data_dir 一致。
pub fn main(data_dir: Option<PathBuf>, identifier: &str) {
    let dir = data_dir.or_else(|| Some(dirs::data_dir()?.join(identifier))).unwrap_or_default();
    run(&dir, std::io::stdin().lock(), std::io::stdout());
}

/// 一直运行到输入结束。
pub fn run(data_dir: &Path, input: impl BufRead, output: impl Write + Send + 'static) {
    let out = Arc::new(Mutex::new(output));
    let mut running = vec![];
    for line in input.lines().map_while(Result::ok) {
        if line.trim().is_empty() {
            continue;
        }
        let (out, dir) = (out.clone(), data_dir.to_path_buf());
        // 有的调用要等程序就绪，不能挡住后面的。
        running.push(std::thread::spawn(move || {
            if let Some(answer) = handle(&dir, &line) {
                let mut o = out.lock().unwrap();
                let _ = writeln!(o, "{answer}").and_then(|_| o.flush());
            }
        }));
        running.retain(|t| !t.is_finished());
    }
    for t in running {
        let _ = t.join();
    }
}

fn handle(data_dir: &Path, line: &str) -> Option<String> {
    // 每次都重新读：用户可能刚刚打开开关，或者换了口令。
    let config: Config = crate::util::read_json(&data_dir.join("mcp.json")).ok().flatten().unwrap_or_default();
    if config.enabled {
        match forward(&config, line) {
            Ok(answer) => return answer,
            Err(_) => return offline(line, "SlimStudio is not running. Ask the user to open it, then try again."),
        }
    }
    offline(line, "AI access is turned off in SlimStudio. Ask the user to turn it on under Settings → AI Access, then try again.")
}

/// 转给应用；通知没有回答。
fn forward(c: &Config, body: &str) -> std::io::Result<Option<String>> {
    let mut s = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, c.port).into(), Duration::from_secs(3))?;
    write!(s, "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", c.port, c.token, body.len())?;
    let mut all = Vec::new();
    s.read_to_end(&mut all)?;
    let text = String::from_utf8_lossy(&all);
    let (head, body) = text.split_once("\r\n\r\n").ok_or(std::io::ErrorKind::InvalidData)?;
    match head.split(' ').nth(1) {
        Some("200") => Ok(Some(body.to_string())),
        Some("202") => Ok(None),
        // 端口被别的程序占着，或口令对不上：都当作连不上。
        _ => Err(std::io::ErrorKind::ConnectionRefused.into()),
    }
}

fn offline(line: &str, why: &str) -> Option<String> {
    let m: Value = serde_json::from_str(line).ok()?;
    let id = m.get("id").filter(|i| !i.is_null())?;
    let result = match m["method"].as_str().unwrap_or_default() {
        "initialize" => hello(&m["params"]),
        "ping" => json!({}),
        "tools/list" => json!({"tools": tools()}),
        "tools/call" => json!({"content": [{"type": "text", "text": why}], "isError": true}),
        _ => return Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "Method not found"}}).to_string()),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(dir: &Path, m: Value) -> Option<Value> {
        handle(dir, &m.to_string()).map(|t| serde_json::from_str(&t).unwrap())
    }

    #[test]
    fn answers_without_the_application() {
        let d = tempfile::tempdir().unwrap();
        let hi = ask(d.path(), json!({"id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26"}})).unwrap();
        assert_eq!((hi["result"]["protocolVersion"].as_str(), hi["result"]["serverInfo"]["name"].as_str()), (Some("2025-03-26"), Some("slimstudio")));
        assert!(ask(d.path(), json!({"id": 2, "method": "tools/list"})).unwrap()["result"]["tools"].as_array().unwrap().iter().any(|t| t["name"] == "open"));
        let call = json!({"id": 3, "method": "tools/call", "params": {"name": "list_projects"}});
        let text = |v: &Value| v["result"]["content"][0]["text"].as_str().unwrap().to_string();
        let off = ask(d.path(), call.clone()).unwrap();
        assert!(off["result"]["isError"] == true && text(&off).contains("Settings → AI Access"));
        // 开关开着，但应用没有运行。
        std::fs::write(d.path().join("mcp.json"), r#"{"enabled": true, "port": 1, "token": "x"}"#).unwrap();
        assert!(text(&ask(d.path(), call).unwrap()).contains("not running"));
        // 通知没有回答；读不懂的不理会。
        assert_eq!(ask(d.path(), json!({"method": "notifications/initialized"})), None);
        assert_eq!(handle(d.path(), "not json"), None);
    }
}
