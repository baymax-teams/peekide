//! 调试适配器协议（DAP）的客户端：带长度的 JSON 请求、应答与事件。
use crate::error::{Result, RpcError};
use parking_lot::Mutex;
use serde_json::{json, Value as Json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

pub struct Dap {
    tx: mpsc::UnboundedSender<Vec<u8>>,
    next: AtomicU64,
    waiting: Arc<Mutex<HashMap<u64, oneshot::Sender<Json>>>>,
    pub closed: CancellationToken,
}
/// (名称, 内容)
pub type Events = mpsc::UnboundedReceiver<(String, Json)>;

fn gone() -> RpcError {
    RpcError::new("debuggeeGone", "The debugged program is no longer connected")
}

/// 读一条消息；对方关闭或格式不对时返回 None。
async fn read<R: tokio::io::AsyncRead + Unpin>(r: &mut BufReader<R>) -> Option<Json> {
    let mut size = None;
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).await.ok()? == 0 {
            return None;
        }
        let line = line.trim();
        if line.is_empty() {
            break;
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

impl Dap {
    pub fn new(s: TcpStream) -> (Arc<Self>, Events) {
        let _ = s.set_nodelay(true);
        let (r, mut w) = s.into_split();
        let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let (events, out) = mpsc::unbounded_channel();
        let me = Arc::new(Self { tx, next: AtomicU64::new(1), waiting: Default::default(), closed: CancellationToken::new() });
        let closed = me.closed.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    m = rx.recv() => {
                        let Some(m) = m else { break };
                        if w.write_all(&m).await.is_err() {
                            break;
                        }
                    }
                    _ = closed.cancelled() => break,
                }
            }
            let _ = w.shutdown().await;
        });
        let (closed, waiting) = (me.closed.clone(), me.waiting.clone());
        tokio::spawn(async move {
            let mut r = BufReader::new(r);
            loop {
                let m = tokio::select! {
                    m = read(&mut r) => m,
                    _ = closed.cancelled() => None,
                };
                let Some(mut m) = m else { break };
                match m["type"].as_str() {
                    Some("response") => {
                        if let Some(w) = m["request_seq"].as_u64().and_then(|i| waiting.lock().remove(&i)) {
                            let _ = w.send(m);
                        }
                    }
                    Some("event") => {
                        let _ = events.send((m["event"].as_str().unwrap_or_default().into(), m["body"].take()));
                    }
                    _ => {}
                }
            }
            closed.cancel();
            // 丢掉应答通道，等着的请求随即报告已断开。
            waiting.lock().clear();
        });
        (me, out)
    }

    /// 发出请求，应答稍后再取。
    pub fn send(&self, command: &str, args: Json) -> Result<oneshot::Receiver<Json>> {
        let id = self.next.fetch_add(1, Relaxed);
        let (w, r) = oneshot::channel();
        self.waiting.lock().insert(id, w);
        let body = json!({"seq": id, "type": "request", "command": command, "arguments": args}).to_string();
        if self.closed.is_cancelled() || self.tx.send(format!("Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes()).is_err() {
            self.waiting.lock().remove(&id);
            return Err(gone());
        }
        Ok(r)
    }
    pub async fn finish(r: oneshot::Receiver<Json>) -> Result<Json> {
        let mut v = r.await.map_err(|_| gone())?;
        if v["success"] == true {
            return Ok(v["body"].take());
        }
        let text = v["body"]["error"]["format"].as_str().or(v["message"].as_str()).unwrap_or("The debugger reported an error");
        Err(RpcError::new("dap", text))
    }
    pub async fn call(&self, command: &str, args: Json) -> Result<Json> {
        Self::finish(self.send(command, args)?).await
    }
}
