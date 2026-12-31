//! 调试适配器协议（DAP）的客户端：带长度的 JSON 请求、应答与事件。
use crate::error::{Result, RpcError};
use crate::framed;
use parking_lot::Mutex;
use serde_json::{json, Value as Json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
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

/// 出错时的说明。写成 `{名字}` 的要换成 `variables` 里的内容。
fn said(answer: &Json) -> Option<String> {
    let e = &answer["body"]["error"];
    let Some(format) = e["format"].as_str() else { return answer["message"].as_str().map(String::from) };
    let mut rest = format;
    let mut out = String::new();
    while let Some((before, name, after)) = rest.split_once('{').and_then(|(b, r)| r.split_once('}').map(|(n, a)| (b, n, a))) {
        out.push_str(before);
        match e["variables"][name].as_str() {
            Some(v) => out.push_str(v),
            None => out.push_str(&format!("{{{name}}}")),
        }
        rest = after;
    }
    Some(out + rest)
}

impl Dap {
    pub fn tcp(s: TcpStream) -> (Arc<Self>, Events) {
        let _ = s.set_nodelay(true);
        let (r, w) = s.into_split();
        Self::new(r, w)
    }
    pub fn new(r: impl AsyncRead + Send + Unpin + 'static, mut w: impl AsyncWrite + Send + Unpin + 'static) -> (Arc<Self>, Events) {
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
        let (closed, waiting, answers) = (me.closed.clone(), me.waiting.clone(), me.tx.downgrade());
        tokio::spawn(async move {
            let mut r = BufReader::new(r);
            loop {
                let m = tokio::select! {
                    m = framed::read(&mut r) => m,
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
                    // 请我们开终端之类的，都不会做；要说一声，不然它一直等。
                    Some("request") => {
                        if let Some(tx) = answers.upgrade() {
                            let _ = tx.send(framed::encode(&json!({"seq": 0, "type": "response", "request_seq": m["seq"], "command": m["command"], "success": false, "message": "Not supported"})));
                        }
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
        if self.closed.is_cancelled() || self.tx.send(framed::encode(&json!({"seq": id, "type": "request", "command": command, "arguments": args}))).is_err() {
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
        Err(RpcError::new("dap", said(&v).unwrap_or("The debugger reported an error".into())))
    }
    pub async fn call(&self, command: &str, args: Json) -> Result<Json> {
        Self::finish(self.send(command, args)?).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_are_put_together() {
        let said = |e: Json| said(&json!({"message": "short", "body": {"error": e}}));
        assert_eq!(said(json!({"format": "{what}: no {name} in {x}", "variables": {"what": "a {name}", "name": "b"}})).unwrap(), "a {name}: no b in {x}");
        assert_eq!(said(json!({"format": "map[string]int{…"})).unwrap(), "map[string]int{…");
        assert_eq!(said(Json::Null).unwrap(), "short");
    }
}
