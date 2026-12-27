//! 带 `Content-Length` 头的 JSON 消息：调试适配器与语言服务器都用这种格式。
use serde_json::Value as Json;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader};

/// 读一条消息；对方关闭或格式不对时返回 None。
pub async fn read<R: AsyncRead + Unpin>(r: &mut BufReader<R>) -> Option<Json> {
    let mut size = None;
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).await.ok()? == 0 {
            return None;
        }
        let line = line.trim();
        if line.is_empty() {
            // 有的程序会先打印一些别的内容。
            if size.is_some() {
                break;
            }
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                size = v.trim().parse::<usize>().ok();
            }
        }
    }
    let mut b = vec![0; size.filter(|n| *n < 256 << 20)?];
    r.read_exact(&mut b).await.ok()?;
    serde_json::from_slice(&b).ok()
}

pub fn encode(v: &Json) -> Vec<u8> {
    let body = v.to_string();
    format!("Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
}
