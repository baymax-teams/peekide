//! 与一个语言服务器的对话：启动、同步文档、请求与应答、进度、退出。
use super::servers::{Launch, Server};
use crate::engine::Engine;
use crate::error::{Result, RpcError};
use crate::framed;
use crate::platform::ProcessTree;
use parking_lot::Mutex;
use serde_json::{json, Value as Json};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

/// 初始化最多等多久：Java 要先启动虚拟机、读工作区。
const START: Duration = Duration::from_secs(120);

struct Doc {
    version: i64,
    text: String,
}

#[derive(Default)]
struct State {
    docs: HashMap<PathBuf, Doc>,
    /// 正在做的事：编号 → 说明。
    progress: Vec<(String, String)>,
    /// 服务器自己说的状态（JDT LS）。
    message: Option<String>,
    /// 上一次补全给出的各项，选中后要用原样的内容再问一次。
    items: Vec<Json>,
    /// 出错时给用户看的最后几行。
    stderr: VecDeque<String>,
    exit: Option<String>,
}

pub struct Client {
    pub server: Server,
    pub project: String,
    pub root: PathBuf,
    pub pid: Option<u32>,
    config: Json,
    logs: Option<PathBuf>,
    eng: Weak<Engine>,
    tx: mpsc::UnboundedSender<Vec<u8>>,
    next: AtomicU64,
    waiting: Mutex<HashMap<u64, oneshot::Sender<Json>>>,
    st: Mutex<State>,
    used: Mutex<Instant>,
    pub closed: CancellationToken,
}

/// Eclipse 把启动失败的原因写进配置目录或工作区的日志，标准错误里什么都没有。
fn logged(dir: &Path) -> Vec<String> {
    let files = ["config", "workspace/.metadata"].iter().flat_map(|d| std::fs::read_dir(dir.join(d)).into_iter().flatten().flatten()).filter(|e| e.file_name().to_string_lossy().ends_with(".log"));
    let Some(newest) = files.max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok()) else { return vec![] };
    let text = String::from_utf8_lossy(&std::fs::read(newest.path()).unwrap_or_default()).into_owned();
    let last: Vec<&str> = text.lines().filter_map(|l| l.strip_prefix("!MESSAGE ").or_else(|| l.strip_prefix("Caused by: "))).collect();
    last[last.len().saturating_sub(4)..].iter().map(|l| l.chars().take(500).collect()).collect()
}

fn gone() -> RpcError {
    RpcError::new("serverStopped", "The language server has stopped")
}

/// 本机路径 → `file:` 地址。
pub fn to_uri(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let mut out = String::from(if s.starts_with("//") { "file:" } else if s.starts_with('/') { "file://" } else { "file:///" });
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~:".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn language_id(p: &Path) -> &'static str {
    match p.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase().as_str() {
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "typescriptreact",
        "jsx" => "javascriptreact",
        "js" | "mjs" | "cjs" => "javascript",
        "py" | "pyi" => "python",
        "go" => "go",
        "rs" => "rust",
        "java" => "java",
        _ => crate::modules::ext::server_for(p).map_or("plaintext", |s| &s.language),
    }
}

fn capabilities() -> Json {
    let kinds: Vec<u32> = (1..=25).collect();
    json!({
        "general": {"positionEncodings": ["utf-16"]},
        "window": {"workDoneProgress": true},
        "workspace": {"configuration": true, "workspaceFolders": true, "didChangeWatchedFiles": {"dynamicRegistration": true}},
        "textDocument": {
            "synchronization": {"didSave": true},
            "definition": {"linkSupport": false},
            "references": {},
            "hover": {"contentFormat": ["markdown", "plaintext"]},
            "completion": {
                "contextSupport": true,
                "completionItem": {"snippetSupport": false, "labelDetailsSupport": true, "deprecatedSupport": true, "documentationFormat": ["markdown", "plaintext"], "resolveSupport": {"properties": ["documentation", "detail", "additionalTextEdits"]}},
                "completionItemKind": {"valueSet": kinds},
            },
        },
    })
}

impl Client {
    pub async fn start(eng: &Arc<Engine>, project: &str, root: &Path, server: Server, l: Launch, off: &CancellationToken) -> Result<Arc<Self>> {
        let mut c = tokio::process::Command::new(&l.program);
        c.args(&l.args).current_dir(root).env_clear().envs(l.env.iter().map(|(k, v)| (k, v)));
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        crate::platform::start_held(&mut c);
        let mut child = c.spawn().map_err(|e| RpcError::new("startFailed", format!("Cannot start {}: {e}", l.program.display())))?;
        // 应用无论怎样退出，服务器都跟着结束。
        let tree = ProcessTree::owned(&child);
        let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let me = Arc::new(Self {
            server, project: project.into(), root: root.into(), pid: child.id(), config: l.config, logs: l.logs, eng: Arc::downgrade(eng), tx, next: AtomicU64::new(1),
            waiting: Default::default(), st: Default::default(), used: Mutex::new(Instant::now()), closed: CancellationToken::new(),
        });
        let (mut stdin, stdout, stderr) = (child.stdin.take().unwrap(), child.stdout.take().unwrap(), child.stderr.take().unwrap());
        tokio::spawn(async move {
            while let Some(b) = rx.recv().await {
                if stdin.write_all(&b).await.is_err() || stdin.flush().await.is_err() {
                    break;
                }
            }
        });
        let c = me.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                let mut st = c.st.lock();
                st.stderr.push_back(l.chars().take(500).collect());
                if st.stderr.len() > 12 {
                    st.stderr.pop_front();
                }
            }
        });
        let c = me.clone();
        tokio::spawn(async move {
            let mut r = BufReader::new(stdout);
            while let Some(m) = framed::read(&mut r).await {
                c.receive(m);
            }
            c.closed.cancel();
        });
        let c = me.clone();
        tokio::spawn(async move {
            let exit = tokio::select! {
                s = child.wait() => s.ok(),
                // 请它自己收尾，超时再强制结束。
                _ = c.closed.cancelled() => tokio::time::timeout(Duration::from_secs(3), child.wait()).await.ok().and_then(|s| s.ok()),
            };
            c.st.lock().exit = exit.map(|s| s.to_string());
            if exit.is_none() {
                tree.kill().await;
            } else {
                tree.kill_rest();
            }
            c.closed.cancel();
            // 丢掉应答通道，等着的请求随即报告已停止。
            c.waiting.lock().clear();
            c.changed();
        });
        let uri = to_uri(root);
        let init = json!({
            "processId": std::process::id(), "clientInfo": {"name": "PeekIDE", "version": env!("CARGO_PKG_VERSION")}, "locale": "en",
            "rootPath": root, "rootUri": uri, "workspaceFolders": [{"uri": uri, "name": root.file_name().map(|n| n.to_string_lossy().into_owned())}],
            "capabilities": capabilities(), "initializationOptions": l.options,
        });
        let answer = tokio::select! {
            r = tokio::time::timeout(START, me.request("initialize", init)) => r,
            // 不再需要了，不等它准备好。
            _ = off.cancelled() => {
                me.closed.cancel();
                return Err(RpcError::canceled());
            }
        };
        match answer {
            Ok(Ok(_)) => {}
            r => {
                // 它自己退出的话，等退出状态和最后几行输出到齐。
                let ended = tokio::time::timeout(Duration::from_secs(1), async {
                    while me.st.lock().exit.is_none() {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                });
                let why = match (ended.await.is_ok(), r) {
                    (true, _) => me.st.lock().exit.clone().unwrap_or_default(),
                    (_, Ok(Err(e))) => e.message,
                    _ => "timed out".into(),
                };
                me.closed.cancel();
                return Err(RpcError::new("startFailed", format!("Cannot start {}: {}", server.program(), format!("{why}\n{}", me.errors()).trim_end())));
            }
        }
        me.notify("initialized", json!({}));
        if !me.config.is_null() {
            me.notify("workspace/didChangeConfiguration", json!({"settings": me.config}));
        }
        Ok(me)
    }

    /// 它留下的最后几行话；Java 虚拟机的例行警告不算。
    pub fn errors(&self) -> String {
        let mut all: Vec<String> = self.st.lock().stderr.iter().map(|l| l.trim().to_string()).filter(|l| !l.is_empty() && !l.starts_with("WARNING: ")).collect();
        all.extend(self.logs.iter().flat_map(|d| logged(d)));
        all.join("\n")
    }
    fn changed(&self) {
        if let Some(e) = self.eng.upgrade() {
            e.emit("lang.changed", json!({"project": self.project}));
        }
    }
    pub fn touch(&self) {
        *self.used.lock() = Instant::now();
    }
    pub fn idle(&self) -> Duration {
        self.used.lock().elapsed()
    }
    /// 正在建索引之类。
    pub fn progress(&self) -> Option<String> {
        let st = self.st.lock();
        st.progress.last().map(|p| p.1.clone()).or_else(|| st.message.clone())
    }

    fn receive(&self, mut m: Json) {
        let method = m["method"].as_str().map(String::from);
        match (method, m.get("id").cloned()) {
            (None, Some(id)) => {
                if let Some(w) = id.as_u64().and_then(|i| self.waiting.lock().remove(&i)) {
                    let _ = w.send(m);
                }
            }
            (Some(name), Some(id)) => {
                let result = match name.as_str() {
                    "workspace/configuration" => {
                        let items = m["params"]["items"].as_array().cloned().unwrap_or_default();
                        Json::Array(items.iter().map(|i| i["section"].as_str().map_or(self.config.clone(), |s| s.split('.').fold(self.config.clone(), |v, k| v.get(k).cloned().unwrap_or(Json::Null)))).collect())
                    }
                    "workspace/workspaceFolders" => json!([{"uri": to_uri(&self.root), "name": "project"}]),
                    // 只读地使用服务器：它想改文件时一律拒绝。
                    "workspace/applyEdit" => json!({"applied": false}),
                    _ => Json::Null,
                };
                let _ = self.tx.send(framed::encode(&json!({"jsonrpc": "2.0", "id": id, "result": result})));
            }
            (Some(name), None) => self.told(&name, m["params"].take()),
            _ => {}
        }
    }

    fn told(&self, name: &str, p: Json) {
        match name {
            "$/progress" => {
                let (token, v) = (p["token"].to_string(), &p["value"]);
                let text = |k: &str| v[k].as_str().unwrap_or_default().trim().to_string();
                let percent = v["percentage"].as_u64().map(|n| format!("{n}%"));
                let mut st = self.st.lock();
                match v["kind"].as_str() {
                    Some("end") => st.progress.retain(|x| x.0 != token),
                    Some("begin") => st.progress.push((token, [Some(text("title")), percent].into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" "))),
                    _ => {
                        if let Some(x) = st.progress.iter_mut().find(|x| x.0 == token) {
                            // 标题保留，后面换成最新的。
                            let title = x.1.split(" · ").next().unwrap_or_default().trim_end_matches(|c: char| c.is_ascii_digit() || c == '%' || c == ' ').to_string();
                            let message = text("message");
                            x.1 = if message.len() < 60 && !title.is_empty() && message.starts_with(&title) {
                                // 说明里已经带着标题与百分比。
                                message
                            } else {
                                [Some(title), Some(message).filter(|m| m.len() < 60), percent].into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
                            };
                        }
                    }
                }
                drop(st);
                self.changed();
            }
            // JDT LS：Starting、Started、ServiceReady、Error
            "language/status" => {
                let (kind, text) = (p["type"].as_str().unwrap_or_default(), p["message"].as_str().unwrap_or_default());
                self.st.lock().message = (kind == "Starting").then(|| text.to_string());
                self.changed();
            }
            _ => {}
        }
    }

    pub fn notify(&self, method: &str, params: Json) {
        let _ = self.tx.send(framed::encode(&json!({"jsonrpc": "2.0", "method": method, "params": params})));
    }
    pub async fn request(&self, method: &str, params: Json) -> Result<Json> {
        // 内容刚改过时服务器会让人重问。
        for attempt in 0..3 {
            let id = self.next.fetch_add(1, Relaxed);
            let (w, r) = oneshot::channel();
            self.waiting.lock().insert(id, w);
            if self.closed.is_cancelled() || self.tx.send(framed::encode(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))).is_err() {
                self.waiting.lock().remove(&id);
                return Err(gone());
            }
            /// 不等了就告诉服务器别再算。
            struct Abandon<'a>(&'a Client, u64, bool);
            impl Drop for Abandon<'_> {
                fn drop(&mut self) {
                    if self.2 && self.0.waiting.lock().remove(&self.1).is_some() {
                        self.0.notify("$/cancelRequest", json!({"id": self.1}));
                    }
                }
            }
            let mut guard = Abandon(self, id, true);
            let mut v = r.await.map_err(|_| gone())?;
            guard.2 = false;
            match v.get("error").filter(|e| !e.is_null()) {
                Some(e) if e["code"] == -32801 && attempt < 2 => tokio::time::sleep(Duration::from_millis(100)).await,
                Some(e) => return Err(RpcError::new("languageServer", e["message"].as_str().unwrap_or("The language server reported an error"))),
                None => return Ok(v["result"].take()),
            }
        }
        Err(gone())
    }

    // ── 文档 ──

    /// 让服务器看到编辑器里现在的内容。
    pub fn sync(&self, path: &Path, text: &str) {
        let mut st = self.st.lock();
        let uri = to_uri(path);
        match st.docs.get_mut(path) {
            Some(d) if d.text == text => {}
            Some(d) => {
                d.version += 1;
                d.text = text.into();
                self.notify("textDocument/didChange", json!({"textDocument": {"uri": uri, "version": d.version}, "contentChanges": [{"text": text}]}));
            }
            None => {
                self.notify("textDocument/didOpen", json!({"textDocument": {"uri": uri, "languageId": language_id(path), "version": 1, "text": text}}));
                st.docs.insert(path.into(), Doc { version: 1, text: text.into() });
            }
        }
    }
    /// 它还不知道这个文件时才说；这期间问过话的，它手里的已经更新。
    pub fn open(&self, path: &Path, text: &str) {
        if !self.st.lock().docs.contains_key(path) {
            self.sync(path, text);
        }
    }
    pub fn close(&self, path: &Path) {
        if self.st.lock().docs.remove(path).is_some() {
            self.notify("textDocument/didClose", json!({"textDocument": {"uri": to_uri(path)}}));
        }
    }
    /// 磁盘上的文件变了：打开着的换成新内容，其余的告诉服务器重读。
    pub fn files_changed(&self, paths: &[PathBuf]) {
        let mut events = vec![];
        for p in paths {
            let uri = to_uri(p);
            let meta = std::fs::metadata(p).ok();
            let fresh = meta.as_ref().and_then(|m| m.created().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|e| e < Duration::from_secs(10));
            events.push(json!({"uri": uri, "type": if meta.is_none() { 3 } else if fresh { 1 } else { 2 }}));
            if self.st.lock().docs.contains_key(p) {
                match std::fs::read(p) {
                    Ok(b) => self.sync(p, &crate::util::to_lf(&crate::util::decode_text(&b).text)),
                    Err(_) => self.close(p),
                }
            }
        }
        if !events.is_empty() {
            self.notify("workspace/didChangeWatchedFiles", json!({"changes": events}));
        }
    }

    pub fn keep_items(&self, items: Vec<Json>) {
        self.st.lock().items = items;
    }
    pub fn item(&self, i: usize) -> Option<Json> {
        self.st.lock().items.get(i).cloned()
    }

    pub async fn stop(&self) {
        if !self.closed.is_cancelled() {
            let _ = tokio::time::timeout(Duration::from_secs(2), self.request("shutdown", Json::Null)).await;
            self.notify("exit", Json::Null);
            // 让这条消息先写出去。
            tokio::time::sleep(Duration::from_millis(50)).await;
            self.closed.cancel();
        }
    }
}
