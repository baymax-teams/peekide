//! 只够 MCP 用的 HTTP 服务：监听本机，一次连接一个请求。
//!
//! 能启停程序、读日志，所以默认关闭；开启后每个请求都要带口令，并拒绝来自网页的请求。
use parking_lot::Mutex;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

const MAX_HEAD: usize = 32 << 10;
const MAX_BODY: usize = 4 << 20;
const READ_TIMEOUT: Duration = Duration::from_secs(30);

pub struct Request {
    pub method: String,
    pub path: String,
    pub body: Vec<u8>,
}
pub struct Response {
    pub status: &'static str,
    pub body: String,
}
impl Response {
    pub fn json(body: String) -> Self {
        Self { status: "200 OK", body }
    }
    pub fn empty(status: &'static str) -> Self {
        Self { status, body: String::new() }
    }
}

/// 逐个字节都比较，不因为开头几个字符对不对而快慢不同。
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |x, (p, q)| x | (p ^ q)) == 0
}

/// 请求头里的各项检查；不通过时给出状态。
fn admit(head: &str, token: &str, port: u16) -> Result<(Request, usize), &'static str> {
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or_default().split(' ');
    let (method, path) = (first.next().unwrap_or_default().to_string(), first.next().unwrap_or_default().split('?').next().unwrap_or_default().to_string());
    let get = |k: &str| head.split("\r\n").skip(1).filter_map(|l| l.split_once(':')).find(|(n, _)| n.trim().eq_ignore_ascii_case(k)).map(|(_, v)| v.trim().to_string());
    // 网页可以借域名重绑定访问本机端口，Host 会露馅；浏览器发起的请求还会带 Origin。
    let hosts = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    if !get("host").is_some_and(|h| hosts.contains(&h.to_lowercase())) {
        return Err("403 Forbidden");
    }
    if get("origin").is_some_and(|o| !hosts.iter().any(|h| o.eq_ignore_ascii_case(&format!("http://{h}")))) {
        return Err("403 Forbidden");
    }
    let given = get("authorization").and_then(|a| a.strip_prefix("Bearer ").map(|t| t.trim().to_string())).unwrap_or_default();
    if token.is_empty() || !same(&given, token) {
        return Err("401 Unauthorized");
    }
    if get("transfer-encoding").is_some() {
        return Err("411 Length Required");
    }
    let len = get("content-length").map_or(Ok(0), |l| l.parse::<usize>()).map_err(|_| "400 Bad Request")?;
    if len > MAX_BODY {
        return Err("413 Content Too Large");
    }
    Ok((Request { method, path, body: vec![] }, len))
}

async fn serve_one<F: Future<Output = Response>>(s: &mut TcpStream, token: &str, port: u16, handle: impl FnOnce(Request) -> F) -> std::io::Result<()> {
    let mut buf = Vec::with_capacity(4096);
    let at = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        if buf.len() > MAX_HEAD || s.read_buf(&mut buf).await? == 0 {
            return Ok(());
        }
    };
    let head = String::from_utf8_lossy(&buf[..at]).into_owned();
    let r = match admit(&head, token, port) {
        Ok((mut q, len)) => {
            let mut body = buf.split_off(at + 4);
            while body.len() < len {
                if s.read_buf(&mut body).await? == 0 {
                    return Ok(());
                }
            }
            body.truncate(len);
            q.body = body;
            handle(q).await
        }
        Err(status) => Response::empty(status),
    };
    let kind = if r.body.is_empty() { "" } else { "Content-Type: application/json\r\n" };
    s.write_all(format!("HTTP/1.1 {}\r\n{kind}Content-Length: {}\r\nConnection: close\r\n\r\n", r.status, r.body.len()).as_bytes()).await?;
    s.write_all(r.body.as_bytes()).await?;
    s.shutdown().await
}

/// 一直运行到 `stop`。
pub async fn run<F>(l: TcpListener, token: Arc<Mutex<String>>, stop: CancellationToken, handle: impl Fn(Request) -> F + Send + Sync + 'static)
where
    F: Future<Output = Response> + Send + 'static,
{
    let port = l.local_addr().map(|a| a.port()).unwrap_or(0);
    let handle = Arc::new(handle);
    loop {
        let mut s = tokio::select! {
            c = l.accept() => match c {
                Ok((s, _)) => s,
                Err(_) => { tokio::time::sleep(Duration::from_millis(100)).await; continue }
            },
            _ = stop.cancelled() => return,
        };
        let (token, stop, handle) = (token.lock().clone(), stop.clone(), handle.clone());
        tokio::spawn(async move {
            // 读请求限时；执行命令可能要等程序就绪，不在此列。
            tokio::select! {
                _ = async {
                    let mut probe = [0u8; 1];
                    if tokio::time::timeout(READ_TIMEOUT, s.peek(&mut probe)).await.is_ok() {
                        let _ = serve_one(&mut s, &token, port, |q| handle(q)).await;
                    }
                } => {}
                _ = stop.cancelled() => {}
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_clients_with_the_token() {
        let h = |extra: &str| format!("POST /mcp?x=1 HTTP/1.1\r\nHost: 127.0.0.1:7\r\nContent-Length: 5\r\n{extra}");
        let ok = |s: &str| admit(s, "abc", 7).map(|(r, n)| (r.method, r.path, n));
        assert_eq!(ok(&h("Authorization: Bearer abc")), Ok(("POST".into(), "/mcp".into(), 5)));
        assert_eq!(ok(&h("authorization: Bearer abc\r\nOrigin: http://localhost:7")).map(|x| x.2), Ok(5));
        assert_eq!(ok(&h("Authorization: Bearer abd")), Err("401 Unauthorized"));
        assert_eq!(ok(&h("")), Err("401 Unauthorized"));
        assert_eq!(ok(&h("Authorization: Bearer abc\r\nOrigin: https://evil.example")), Err("403 Forbidden"));
        assert_eq!(ok(&h("Authorization: Bearer abc").replace("127.0.0.1:7", "evil.example:7")), Err("403 Forbidden"));
        assert_eq!(admit(&h("Authorization: Bearer "), "", 7).err(), Some("401 Unauthorized"));
        assert_eq!(ok(&h("Authorization: Bearer abc").replace("Length: 5", "Length: 99999999")), Err("413 Content Too Large"));
    }
}
