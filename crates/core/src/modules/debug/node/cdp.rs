//! 与一个 Node 进程的调试连接：WebSocket 上的 JSON 请求、应答与事件。
use crate::error::{Result, RpcError};
use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use serde_json::{json, Value as Json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::{protocol::WebSocketConfig, Message};
use tokio_util::sync::CancellationToken;

type Waiting = Mutex<HashMap<u64, oneshot::Sender<Json>>>;

pub struct Cdp {
    tx: mpsc::UnboundedSender<Message>,
    next: AtomicU64,
    waiting: Arc<Waiting>,
    pub closed: CancellationToken,
}

/// (名称, 参数)
pub type Events = mpsc::UnboundedReceiver<(String, Json)>;

fn gone() -> RpcError {
    RpcError::new("debuggeeGone", "The debugged program is no longer connected")
}

impl Cdp {
    pub async fn open(url: &str) -> Result<(Arc<Self>, Events)> {
        let fail = |e: String| RpcError::new("noConnection", format!("Cannot connect to {url}: {e}"));
        // 大段文字、成千上万个元素的数组会一次发过来。
        let config = WebSocketConfig::default().max_message_size(Some(256 << 20)).max_frame_size(Some(256 << 20));
        let connect = tokio_tungstenite::connect_async_with_config(url, Some(config), true);
        let (ws, _) = tokio::time::timeout(Duration::from_secs(5), connect).await.map_err(|_| fail("timed out".into()))?.map_err(|e| fail(e.to_string()))?;
        let (mut sink, mut stream) = ws.split();
        let (tx, mut rx) = mpsc::unbounded_channel::<Message>();
        let (events, out) = mpsc::unbounded_channel();
        let me = Arc::new(Self { tx, next: AtomicU64::new(1), waiting: Default::default(), closed: CancellationToken::new() });
        let closed = me.closed.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    m = rx.recv() => {
                        let Some(m) = m else { break };
                        if sink.send(m).await.is_err() {
                            break;
                        }
                    }
                    _ = closed.cancelled() => break,
                }
            }
            let _ = sink.close().await;
        });
        let (closed, waiting) = (me.closed.clone(), me.waiting.clone());
        tokio::spawn(async move {
            loop {
                let m = tokio::select! {
                    m = stream.next() => m,
                    _ = closed.cancelled() => break,
                };
                let text = match m {
                    Some(Ok(Message::Text(t))) => t,
                    Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                    Some(Ok(_)) => continue,
                };
                let Ok(mut v) = serde_json::from_str::<Json>(&text) else { continue };
                if let Some(id) = v["id"].as_u64() {
                    if let Some(w) = waiting.lock().remove(&id) {
                        let _ = w.send(v);
                    }
                } else if let Some(m) = v["method"].as_str().map(String::from) {
                    let _ = events.send((m, v["params"].take()));
                }
            }
            closed.cancel();
            // 丢掉应答通道，等着的请求随即报告已断开。
            waiting.lock().clear();
        });
        Ok((me, out))
    }

    pub async fn call(&self, method: &str, params: Json) -> Result<Json> {
        let id = self.next.fetch_add(1, Relaxed);
        let (w, r) = oneshot::channel();
        self.waiting.lock().insert(id, w);
        if self.closed.is_cancelled() || self.tx.send(Message::text(json!({"id": id, "method": method, "params": params}).to_string())).is_err() {
            self.waiting.lock().remove(&id);
            return Err(gone());
        }
        let mut v = r.await.map_err(|_| gone())?;
        match v.get("error") {
            Some(e) => Err(RpcError::new("cdp", e["message"].as_str().unwrap_or("The debugger reported an error"))),
            None => Ok(v["result"].take()),
        }
    }
}

/// 附加时只知道主机与端口：向它要 WebSocket 地址。返回 (地址, 标题)。
pub async fn discover(host: &str, port: u16) -> Result<(String, String)> {
    let ask = async {
        let mut s = TcpStream::connect((host, port)).await?;
        // Node 会核对 Host，只接受 IP 地址与 localhost。
        s.write_all(format!("GET /json/list HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n").as_bytes()).await?;
        // 答完并不断开，要按长度读。
        let mut b = vec![];
        while s.read_buf(&mut b).await? > 0 && b.len() < 1 << 20 {
            let text = String::from_utf8_lossy(&b);
            let Some((head, body)) = text.split_once("\r\n\r\n") else { continue };
            let size = head.lines().filter_map(|l| l.split_once(':')).find(|h| h.0.eq_ignore_ascii_case("content-length")).and_then(|h| h.1.trim().parse::<usize>().ok());
            if size.is_some_and(|n| body.len() >= n) {
                break;
            }
        }
        Ok::<_, std::io::Error>(b)
    };
    let fail = |e: String| RpcError::new("noConnection", format!("Cannot connect to {host}:{port}: {e}"));
    let b = tokio::time::timeout(Duration::from_secs(5), ask).await.map_err(|_| fail("timed out".into()))?.map_err(|e| fail(e.to_string()))?;
    let text = String::from_utf8_lossy(&b);
    let list: Option<Json> = text.split_once("\r\n\r\n").and_then(|x| serde_json::from_str(x.1.trim()).ok());
    let first = list.as_ref().and_then(|l| l.get(0)).ok_or_else(|| RpcError::new("notNode", "The port does not answer as a Node.js debug port"))?;
    let path = first["webSocketDebuggerUrl"].as_str().and_then(|u| u.split_once("://")).and_then(|x| x.1.split_once('/')).map(|x| x.1).unwrap_or_default();
    Ok((format!("ws://{host}:{port}/{path}"), first["title"].as_str().unwrap_or_default().to_string()))
}
