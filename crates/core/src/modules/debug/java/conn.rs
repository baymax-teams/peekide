//! 与 JVM 调试代理的连接：握手、收发、把应答交还给对应的调用者。
use super::wire::{Reader, Sizes, Writer};
use crate::error::{Result, RpcError};
use parking_lot::Mutex;
use serde_json::json;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

const HELLO: &[u8; 14] = b"JDWP-Handshake";
const HEADER: usize = 11;
/// 比这还大的包一定是读错了位置。
const MAX_PACKET: usize = 256 << 20;

type Reply = std::result::Result<Vec<u8>, u16>;

pub struct Conn {
    out: mpsc::UnboundedSender<Vec<u8>>,
    waiting: Mutex<HashMap<u32, oneshot::Sender<Reply>>>,
    next: AtomicU32,
    sizes: Mutex<Sizes>,
    /// 连接断开后触发。
    pub closed: CancellationToken,
}

fn gone() -> RpcError {
    RpcError::new("debuggeeGone", "The debugged program is no longer connected")
}

/// 协议里的错误码。只给常见的写说明。
fn error(code: u16) -> RpcError {
    let m = match code {
        10 => "Invalid thread",
        13 => "The thread is not suspended",
        20 => "The object has been garbage collected",
        21 => "The class has been unloaded",
        30 | 31 | 33 => "The stack frame is no longer valid",
        32 => "This frame cannot be dropped (native method)",
        60 => "Invalid class format",
        61 => "Circular class definition",
        62 => "The class file is not valid",
        63 => "Methods cannot be added while running",
        64 => "Fields cannot be changed while running",
        65 => "The class file version is not supported by this Java runtime",
        66 => "The superclass or interfaces cannot be changed while running",
        67 => "Methods cannot be deleted while running",
        68 => "The class name does not match",
        69 => "Class modifiers cannot be changed while running",
        70 => "Method modifiers cannot be changed while running",
        99 => "Not supported by this Java runtime",
        101 => "The information is not present in the class file",
        112 => "The program is exiting",
        502 => "The thread is already invoking a method",
        504 => "Index out of bounds",
        506 => "Type mismatch",
        _ => return RpcError::new("jdwp", format!("JDWP error {code}")).with(json!({"jdwp": code})),
    };
    RpcError::new("jdwp", m).with(json!({"jdwp": code}))
}
/// 该错误对应的协议错误码。
pub fn code_of(e: &RpcError) -> Option<u16> {
    e.details.as_ref()?.get("jdwp")?.as_u64().map(|c| c as u16)
}

impl Conn {
    /// 连接并握手。返回的通道里是 JVM 主动发来的事件包。
    pub async fn open(host: &str, port: u16) -> Result<(Arc<Self>, mpsc::UnboundedReceiver<Vec<u8>>)> {
        let mut s = TcpStream::connect((host, port)).await?;
        let _ = s.set_nodelay(true);
        let mut hello = [0; HELLO.len()];
        let greet = async {
            s.write_all(HELLO).await?;
            s.read_exact(&mut hello).await
        };
        // 已有别的调试器连着时，代理接受了连接也不会应答。
        match tokio::time::timeout(Duration::from_secs(5), greet).await {
            Ok(Ok(_)) if hello == *HELLO => {}
            _ => return Err(RpcError::new("noHandshake", "The port does not answer as a Java debug port, or another debugger is attached")),
        }
        let (mut rd, mut wr) = s.into_split();
        let (out, mut out_rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let (events, events_rx) = mpsc::unbounded_channel();
        let c = Arc::new(Self { out, waiting: Default::default(), next: AtomicU32::new(1), sizes: Default::default(), closed: CancellationToken::new() });
        let end = c.closed.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    b = out_rx.recv() => match b {
                        Some(b) if wr.write_all(&b).await.is_ok() => {}
                        _ => break,
                    },
                    _ = end.cancelled() => break,
                }
            }
            end.cancel();
        });
        let me = c.clone();
        tokio::spawn(async move {
            let read = async {
                loop {
                    let mut head = [0u8; HEADER];
                    if rd.read_exact(&mut head).await.is_err() {
                        break;
                    }
                    let len = u32::from_be_bytes(head[..4].try_into().unwrap()) as usize;
                    if !(HEADER..=MAX_PACKET).contains(&len) {
                        break;
                    }
                    let mut body = vec![0; len - HEADER];
                    if rd.read_exact(&mut body).await.is_err() {
                        break;
                    }
                    let id = u32::from_be_bytes(head[4..8].try_into().unwrap());
                    if head[8] & 0x80 != 0 {
                        let code = u16::from_be_bytes([head[9], head[10]]);
                        if let Some(tx) = me.waiting.lock().remove(&id) {
                            let _ = tx.send(if code == 0 { Ok(body) } else { Err(code) });
                        }
                    } else if events.send(body).is_err() {
                        break;
                    }
                }
            };
            tokio::select! {
                _ = read => {}
                _ = me.closed.cancelled() => {}
            }
            me.closed.cancel();
            // 还在等应答的全部以“已断开”结束。
            me.waiting.lock().clear();
        });
        let r = c.call(1, 7, |w| w).await?;
        let mut r = Reader::new(&r, Sizes::default());
        let mut n = || r.count();
        let sizes = Sizes { field: n()?, method: n()?, object: n()?, reference: n()?, frame: n()? };
        *c.sizes.lock() = sizes;
        Ok((c, events_rx))
    }

    pub fn sizes(&self) -> Sizes {
        *self.sizes.lock()
    }

    /// 发出一条命令并等待应答。
    pub async fn call(&self, set: u8, cmd: u8, body: impl FnOnce(Writer) -> Writer) -> Result<Vec<u8>> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let body = body(Writer::new(self.sizes())).buf;
        let mut p = Vec::with_capacity(HEADER + body.len());
        p.extend(((HEADER + body.len()) as u32).to_be_bytes());
        p.extend(id.to_be_bytes());
        p.extend([0, set, cmd]);
        p.extend(body);
        let (tx, rx) = oneshot::channel();
        self.waiting.lock().insert(id, tx);
        // 断开与登记可能同时发生：登记之后再确认一次，免得永远等下去。
        if self.closed.is_cancelled() || self.out.send(p).is_err() {
            self.waiting.lock().remove(&id);
            return Err(gone());
        }
        rx.await.map_err(|_| gone())?.map_err(error)
    }
}
