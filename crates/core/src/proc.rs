//! 长驻进程：运行配置与内置终端共用。
//!
//! 输出进入有上限的缓冲，由前端按位置拉取（见 [`Output::read`]），刷得再快也不会积压事件。
//! 每个进程连同全部后代都归属应用：停止时整棵结束，应用崩溃时在 Windows 上由系统一并收掉。
use crate::error::{Result, RpcError};
use crate::platform::{self, ProcessTree};
use parking_lot::Mutex;
use serde::Serialize;
use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;

/// 每个控制台保留的输出上限（字节）。
const LIMIT: usize = 10 * 1024 * 1024;
/// 相邻的同类输出合并到这个大小为止。
const CHUNK: usize = 16 * 1024;
/// 一次最多取走的量，避免单个响应过大。
const PAGE: usize = 512 * 1024;
/// 有新内容后稍等再返回，把刷屏的输出合并成每秒几十次。
const COALESCE: Duration = Duration::from_millis(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Stream {
    Out,
    Err,
    /// 应用自己写入的说明，例如“正在编译”。
    Info,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Chunk {
    pub stream: Stream,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    /// 这一页的起点。大于请求的位置说明中间的内容已被丢弃。
    pub from: u64,
    /// 下次从这里继续读。
    pub next: u64,
    /// 目前的末尾。比 `next` 大说明还有积压，应当先读完再显示。
    pub end: u64,
    pub chunks: Vec<Chunk>,
    pub truncated: bool,
}

struct Ring {
    limit: usize,
    size: usize,
    end: u64,
    chunks: VecDeque<(u64, Chunk)>,
}

impl Ring {
    fn push(&mut self, stream: Stream, text: &str) {
        if text.is_empty() {
            return;
        }
        match self.chunks.back_mut() {
            Some((_, c)) if c.stream == stream && c.text.len() + text.len() <= CHUNK => c.text.push_str(text),
            _ => self.chunks.push_back((self.end, Chunk { stream, text: text.into() })),
        }
        self.end += text.len() as u64;
        self.size += text.len();
        while self.size > self.limit && self.chunks.len() > 1 {
            self.size -= self.chunks.pop_front().map_or(0, |c| c.1.text.len());
        }
    }

    fn read(&self, from: u64) -> Page {
        let start = self.chunks.front().map_or(self.end, |c| c.0);
        // 清空之后，旧的位置会超出末尾之前的范围；超出末尾则从末尾开始。
        let from = from.min(self.end);
        let truncated = from < start;
        let from = from.max(start);
        let (mut next, mut room, mut chunks) = (from, PAGE, vec![]);
        let first = self.chunks.partition_point(|(at, c)| at + c.text.len() as u64 <= from);
        for (at, c) in self.chunks.iter().skip(first) {
            let mut a = (next - at) as usize;
            while !c.text.is_char_boundary(a) {
                a += 1;
            }
            let mut b = c.text.len().min(a + room);
            while !c.text.is_char_boundary(b) {
                b -= 1;
            }
            if a < b {
                chunks.push(Chunk { stream: c.stream, text: c.text[a..b].into() });
            }
            next = at + b as u64;
            room -= b - a;
            if b < c.text.len() || room == 0 {
                break;
            }
        }
        Page { from, next, end: self.end, chunks, truncated }
    }
}

/// 一个控制台的内容。启动前任务和主进程可以先后写入同一个。
pub struct Output {
    ring: Mutex<Ring>,
    version: watch::Sender<u64>,
    /// 调试器让运行时多打印的几行，与程序无关，不显示。
    noise: Mutex<&'static [&'static str]>,
}

impl Default for Output {
    fn default() -> Self {
        Self { ring: Mutex::new(Ring { limit: LIMIT, size: 0, end: 0, chunks: VecDeque::new() }), version: watch::channel(0).0, noise: Default::default() }
    }
}

impl Output {
    pub fn push(&self, stream: Stream, text: &str) {
        let noise = *self.noise.lock();
        if stream != Stream::Info && noise.iter().any(|n| text.contains(n)) {
            // 运行时一次写出一整行，不会被切成两半。
            let kept: String = text.split_inclusive('\n').filter(|l| !noise.iter().any(|n| l.starts_with(n))).collect();
            self.ring.lock().push(stream, &kept);
        } else {
            self.ring.lock().push(stream, text);
        }
        self.touch();
    }
    /// 以这些文字开头的行不显示。
    pub fn hide(&self, lines: &'static [&'static str]) {
        *self.noise.lock() = lines;
    }
    /// 状态变化时也唤醒等待者。
    pub fn touch(&self) {
        self.version.send_modify(|v| *v += 1);
    }
    pub fn clear(&self) {
        let mut r = self.ring.lock();
        r.chunks.clear();
        r.size = 0;
        drop(r);
        self.touch();
    }
    pub fn read(&self, from: u64) -> Page {
        self.ring.lock().read(from)
    }
    /// 等到 `from` 之后有内容、`changed` 成立或超时。
    pub async fn wait(&self, from: u64, timeout: Duration, changed: impl Fn() -> bool) -> Page {
        self.wait_with(from, timeout, COALESCE, changed).await
    }
    /// `coalesce`：有内容之后再等一小会儿，把紧接着的输出一起带走。
    pub async fn wait_with(&self, from: u64, timeout: Duration, coalesce: Duration, changed: impl Fn() -> bool) -> Page {
        let mut rx = self.version.subscribe();
        let end = Instant::now() + timeout;
        loop {
            rx.borrow_and_update();
            let has = self.ring.lock().end != from;
            if has || changed() {
                if has {
                    tokio::time::sleep(coalesce).await;
                }
                return self.read(from);
            }
            if tokio::time::timeout_at(end, rx.changed()).await.is_err() {
                return self.read(from);
            }
        }
    }
    /// 当前末尾的位置。
    pub fn end(&self) -> u64 {
        self.ring.lock().end
    }
    /// 某个位置之后还保留着的全部内容。
    pub fn text_since(&self, from: u64) -> String {
        self.ring.lock().chunks.iter().filter_map(|(at, c)| c.text.get(from.saturating_sub(*at).min(c.text.len() as u64) as usize..)).collect()
    }
    pub fn text(&self) -> String {
        self.text_since(0)
    }
    /// 只要其中一路。
    pub fn only(&self, stream: Stream) -> String {
        self.ring.lock().chunks.iter().filter(|(_, c)| c.stream == stream).map(|(_, c)| c.text.as_str()).collect()
    }
}

pub struct Spec {
    pub program: OsString,
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
    /// 完整的环境变量，见 [`environment`]。
    pub env: Vec<(OsString, OsString)>,
    /// 输出的编码；为空时逐行判断：是 UTF-8 就按 UTF-8，否则按系统的旧式编码（中文 Windows 上为 GBK）。
    pub encoding: Option<&'static encoding_rs::Encoding>,
    /// 列、行。给出时在伪终端里运行，程序会认为自己连着真正的终端。
    pub pty: Option<(u16, u16)>,
    /// 程序由另一个进程（调试器）启动，不在同一个进程组里，强制结束时要逐个找出来。
    pub deep: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Exit {
    /// 被信号结束时为空。
    pub code: Option<i32>,
}

enum Order {
    /// 请它自己退出，超过期限再强制结束。
    Stop(Duration),
    Kill,
}

const CURSOR_QUERY: &str = "\x1b[6n";

type Master = Box<dyn portable_pty::MasterPty + Send>;

pub struct Proc {
    pub pid: u32,
    exit: watch::Receiver<Option<Exit>>,
    orders: mpsc::UnboundedSender<Order>,
    input: mpsc::UnboundedSender<Option<Vec<u8>>>,
    pty: Arc<Mutex<Option<Master>>>,
}

impl Proc {
    pub fn exit(&self) -> Option<Exit> {
        *self.exit.borrow()
    }
    pub async fn wait(&self) -> Exit {
        let mut rx = self.exit.clone();
        let r = rx.wait_for(|e| e.is_some()).await.ok().and_then(|e| *e);
        r.unwrap_or(Exit { code: None })
    }
    pub fn stop(&self, grace: Duration) {
        let _ = self.orders.send(Order::Stop(grace));
    }
    pub fn kill(&self) {
        let _ = self.orders.send(Order::Kill);
    }
    pub fn write(&self, data: &[u8]) {
        let _ = self.input.send(Some(data.to_vec()));
    }
    pub fn close_input(&self) {
        let _ = self.input.send(None);
    }
    pub fn resize(&self, cols: u16, rows: u16) {
        if let Some(p) = &*self.pty.lock() {
            let _ = p.resize(portable_pty::PtySize { cols: cols.max(2), rows: rows.max(1), pixel_width: 0, pixel_height: 0 });
        }
    }
}

/// 子进程的完整环境：系统环境（可选）叠加 `extra`，名称在 Windows 上不分大小写。
pub fn environment(inherit: bool, extra: impl IntoIterator<Item = (String, String)>) -> Vec<(OsString, OsString)> {
    let mut out: Vec<(OsString, OsString)> = vec![];
    if inherit {
        out.extend(std::env::vars_os());
        for (k, v) in platform::shell_env().into_iter().flatten() {
            set_env(&mut out, k, v.clone());
        }
        if let Some(p) = platform::augmented_path() {
            set_env(&mut out, OsStr::new("PATH"), p);
        }
        // 从访达或桌面启动时没有语言环境，程序会按 ASCII 输出，中文文件名都成了问号。系统终端也会补上它。
        #[cfg(unix)]
        if !["LC_ALL", "LC_CTYPE", "LANG"].iter().any(|k| get_env(&out, k).is_some_and(|v| !v.is_empty())) {
            set_env(&mut out, OsStr::new("LANG"), platform::utf8_locale().into());
        }
    } else {
        // 缺了这几个，Windows 上许多程序根本起不来。
        for k in ["SystemRoot", "SystemDrive", "ComSpec", "PATHEXT", "TEMP", "TMP", "USERPROFILE", "HOME", "APPDATA", "LOCALAPPDATA", "PATH"] {
            if let Some(v) = std::env::var_os(k) {
                out.push((k.into(), v));
            }
        }
    }
    for (k, v) in extra {
        set_env(&mut out, OsStr::new(&k), v.into());
    }
    out
}

fn same_name(a: &OsStr, b: &OsStr) -> bool {
    if cfg!(windows) { a.eq_ignore_ascii_case(b) } else { a == b }
}
pub fn set_env(env: &mut Vec<(OsString, OsString)>, name: &OsStr, value: OsString) {
    match env.iter_mut().find(|(k, _)| same_name(k, name)) {
        Some(e) => e.1 = value,
        None => env.push((name.into(), value)),
    }
}
pub fn get_env<'a>(env: &'a [(OsString, OsString)], name: &str) -> Option<&'a OsStr> {
    env.iter().find(|(k, _)| same_name(k, OsStr::new(name))).map(|(_, v)| v.as_os_str())
}
/// 把目录放到 PATH 最前面。
pub fn prepend_path(env: &mut Vec<(OsString, OsString)>, dirs: &[PathBuf]) {
    let old = get_env(env, "PATH").map(OsStr::to_os_string).unwrap_or_default();
    let all = dirs.iter().cloned().chain(std::env::split_paths(&old));
    if let Ok(v) = std::env::join_paths(all) {
        set_env(env, OsStr::new("PATH"), v);
    }
}

/// 按子进程自己的 PATH 查找程序。Windows 上依次尝试 PATHEXT 里的扩展名，`mvn`、`npm` 才能找到对应的 `.cmd`。
pub fn find_program(name: &OsStr, cwd: &Path, env: &[(OsString, OsString)]) -> Option<PathBuf> {
    let p = Path::new(name);
    let candidates = |base: PathBuf| -> Option<PathBuf> {
        if !cfg!(windows) {
            return base.is_file().then_some(base);
        }
        let ext = get_env(env, "PATHEXT").map(|e| e.to_string_lossy().into_owned()).unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".into());
        let exts: Vec<String> = ext.split(';').filter(|e| !e.is_empty()).map(|e| e.to_lowercase()).collect();
        let known = base.extension().is_some_and(|e| exts.contains(&format!(".{}", e.to_string_lossy().to_lowercase())));
        if known && base.is_file() {
            return Some(base);
        }
        exts.iter().map(|e| {
            let mut s = base.clone().into_os_string();
            s.push(e);
            PathBuf::from(s)
        }).find(|p| p.is_file())
    };
    if p.is_absolute() || p.components().count() > 1 {
        return candidates(if p.is_absolute() { p.to_path_buf() } else { cwd.join(p) });
    }
    std::env::split_paths(get_env(env, "PATH")?).filter(|d| d.is_absolute()).find_map(|d| candidates(d.join(p)))
}

/// 运行一个很快就结束的查询命令，返回它的输出；失败、没有输出或太久没结束时返回 None。
pub async fn ask(program: &Path, args: &[&str], env: Option<&[(OsString, OsString)]>, dir: Option<&Path>) -> Option<String> {
    let mut c = tokio::process::Command::new(program);
    c.args(args).stdin(std::process::Stdio::null()).kill_on_drop(true);
    if let Some(e) = env {
        c.env_clear().envs(e.iter().map(|(k, v)| (k, v)));
    }
    if let Some(d) = dir {
        c.current_dir(d);
    }
    platform::hide_console(&mut c);
    let o = tokio::time::timeout(Duration::from_secs(10), c.output()).await.ok()?.ok()?;
    let text = crate::util::decode_text(&o.stdout).text.trim().to_string();
    (o.status.success() && !text.is_empty()).then_some(text)
}

fn start_error(program: &Path, e: impl std::fmt::Display) -> RpcError {
    RpcError::new("startFailed", format!("Cannot start {}: {e}", program.display())).with(serde_json::json!({"program": program}))
}

/// 启动进程，输出写进 `out`。`helper` 是应用自身的可执行文件，Windows 上靠它转发 Ctrl+C。
pub fn spawn(spec: Spec, out: Arc<Output>, helper: &Path) -> Result<Arc<Proc>> {
    if !spec.cwd.is_dir() {
        return Err(RpcError::new("noDirectory", format!("Working directory not found: {}", spec.cwd.display())).with(serde_json::json!({"path": spec.cwd})));
    }
    let Some(program) = find_program(&spec.program, &spec.cwd, &spec.env) else {
        let name = spec.program.to_string_lossy();
        return Err(RpcError::new("programNotFound", format!("Program not found: {name}")).with(serde_json::json!({"program": name})));
    };
    match spec.pty {
        Some(size) => spawn_pty(spec, &program, size, out),
        None => spawn_piped(spec, &program, out, helper),
    }
}

fn spawn_piped(spec: Spec, program: &Path, out: Arc<Output>, helper: &Path) -> Result<Arc<Proc>> {
    use std::process::Stdio;
    let mut c = tokio::process::Command::new(program);
    c.args(&spec.args).current_dir(&spec.cwd).env_clear().envs(spec.env.iter().map(|(k, v)| (k, v)));
    c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    platform::start_held(&mut c);
    let mut child = c.spawn().map_err(|e| start_error(program, e))?;
    let tree = ProcessTree::owned(&child).deep(spec.deep);
    let pid = child.id().unwrap_or_default();
    let readers = [
        tokio::spawn(pump(child.stdout.take().expect("piped"), Stream::Out, spec.encoding, out.clone())),
        tokio::spawn(pump(child.stderr.take().expect("piped"), Stream::Err, spec.encoding, out.clone())),
    ];
    let (input, mut input_rx) = mpsc::unbounded_channel::<Option<Vec<u8>>>();
    let mut stdin = child.stdin.take();
    let encoding = spec.encoding;
    tokio::spawn(async move {
        while let Some(Some(b)) = input_rx.recv().await {
            let Some(w) = &mut stdin else { break };
            // 程序按自己的编码读输入，与输出一致。
            let b = match std::str::from_utf8(&b) {
                Ok(s) if encoding.is_some_and(|e| e != encoding_rs::UTF_8) => encoding.unwrap_or(encoding_rs::UTF_8).encode(s).0.into_owned(),
                _ => b,
            };
            if w.write_all(&b).await.is_err() || w.flush().await.is_err() {
                break;
            }
        }
        drop(stdin);
    });
    let (orders, mut orders_rx) = mpsc::unbounded_channel();
    let (done, exit) = watch::channel(None);
    let (helper, close) = (helper.to_path_buf(), input.clone());
    tokio::spawn(async move {
        let mut deadline: Option<Instant> = None;
        let mut stopping = false;
        let status = loop {
            tokio::select! {
                s = child.wait() => break s,
                Some(o) = orders_rx.recv() => match o {
                    Order::Stop(grace) => {
                        stopping = true;
                        let asked = tree.interrupt(&helper).await;
                        // 批处理收到 Ctrl+C 后会问“终止批处理操作吗(Y/N)?”，关掉输入它才会继续退出。
                        let _ = close.send(None);
                        if asked { deadline = Some(Instant::now() + grace) } else { tree.kill().await }
                    }
                    Order::Kill => { stopping = true; tree.kill().await }
                },
                _ = tokio::time::sleep_until(deadline.unwrap_or_else(Instant::now)), if deadline.is_some() => {
                    deadline = None;
                    tree.kill().await;
                }
            }
        };
        if stopping {
            // npm、mvn 之类的外壳可能比真正的程序先退出。
            let left = deadline.unwrap_or_else(|| Instant::now() + Duration::from_secs(2));
            if tokio::time::timeout_at(left, tree.gone()).await.is_err() {
                tree.kill_rest();
            }
        }
        // 留在后台的子进程可能一直占着管道，不能无限等下去。
        let _ = tokio::time::timeout(Duration::from_secs(1), async {
            for r in readers {
                let _ = r.await;
            }
        })
        .await;
        done.send_replace(Some(Exit { code: status.ok().and_then(|s| s.code()) }));
        out.touch();
        // 主程序已正常结束而后代还在时，作业对象要留到它们也结束。
        tokio::select! { _ = tree.gone() => {}, _ = async { while let Some(o) = orders_rx.recv().await { let _ = o; tree.kill_rest() } } => {} }
    });
    Ok(Arc::new(Proc { pid, exit, orders, input, pty: Default::default() }))
}

/// 逐行判断编码。没写完的行也立即输出，只留下可能被截断的最后一个字符。
#[derive(Default)]
struct Guess {
    held: Vec<u8>,
    /// 当前行前面的部分已认定不是 UTF-8，剩下的要用同一种编码。
    legacy: bool,
}

impl Guess {
    fn feed(&mut self, data: &[u8], end: bool) -> String {
        self.held.extend_from_slice(data);
        let all = std::mem::take(&mut self.held);
        let mut out = String::with_capacity(all.len());
        for line in all.split_inclusive(|b| *b == b'\n') {
            let whole = end || line.ends_with(b"\n");
            let cut = match std::str::from_utf8(line) {
                Ok(s) if !self.legacy => {
                    out.push_str(s);
                    line.len()
                }
                Err(e) if !self.legacy && !whole && e.error_len().is_none() => {
                    out.push_str(&String::from_utf8_lossy(&line[..e.valid_up_to()]));
                    e.valid_up_to()
                }
                _ => {
                    let old = platform::ansi_encoding();
                    // 双字节编码的首字节落在末尾时留到下次。
                    let split = !whole && line.last().is_some_and(|b| *b >= 0x81) && old.decode_without_bom_handling(line).1;
                    let cut = line.len() - usize::from(split);
                    out.push_str(&old.decode_without_bom_handling(&line[..cut]).0);
                    self.legacy = true;
                    cut
                }
            };
            if whole {
                self.legacy = false;
            }
            // 只有最后一行可能没处理完。
            self.held = line[cut..].to_vec();
        }
        out
    }
}

async fn pump(mut r: impl AsyncRead + Unpin, stream: Stream, encoding: Option<&'static encoding_rs::Encoding>, out: Arc<Output>) {
    let mut buf = vec![0u8; 64 * 1024];
    let Some(encoding) = encoding else {
        let mut g = Guess::default();
        loop {
            let n = r.read(&mut buf).await.unwrap_or(0);
            out.push(stream, &g.feed(&buf[..n], n == 0));
            if n == 0 {
                return;
            }
        }
    };
    let mut d = encoding.new_decoder_without_bom_handling();
    let mut text = String::new();
    loop {
        let n = r.read(&mut buf).await.unwrap_or(0);
        text.clear();
        text.reserve(d.max_utf8_buffer_length(n).unwrap_or(n * 3 + 16));
        let _ = d.decode_to_string(&buf[..n], &mut text, n == 0);
        out.push(stream, &text);
        if n == 0 {
            return;
        }
    }
}

fn spawn_pty(spec: Spec, program: &Path, (cols, rows): (u16, u16), out: Arc<Output>) -> Result<Arc<Proc>> {
    let fail = |e: anyhow::Error| start_error(program, e);
    let pair = portable_pty::native_pty_system().openpty(portable_pty::PtySize { cols: cols.max(2), rows: rows.max(1), pixel_width: 0, pixel_height: 0 }).map_err(fail)?;
    let mut c = portable_pty::CommandBuilder::new(program);
    c.args(&spec.args);
    c.cwd(&spec.cwd);
    c.env_clear();
    for (k, v) in &spec.env {
        c.env(k, v);
    }
    c.env("TERM", "xterm-256color");
    c.env("COLORTERM", "truecolor");
    let mut child = pair.slave.spawn_command(c).map_err(fail)?;
    drop(pair.slave);
    let pid = child.process_id().unwrap_or_default();
    let tree = ProcessTree::attached(pid).deep(spec.deep);
    let mut reader = pair.master.try_clone_reader().map_err(fail)?;
    let mut writer = pair.master.take_writer().map_err(fail)?;
    let (input, mut input_rx) = mpsc::unbounded_channel::<Option<Vec<u8>>>();
    let (sink, reply) = (out.clone(), input.clone());
    let reading = std::thread::spawn(move || {
        let mut d = encoding_rs::UTF_8.new_decoder_without_bom_handling();
        let (mut buf, mut text) = (vec![0u8; 64 * 1024], String::new());
        // Windows 的伪终端启动时先问光标位置，得到回答之前不会运行程序；界面可能还没连上，由这里代答。
        let mut asks = cfg!(windows);
        while let Ok(n @ 1..) = reader.read(&mut buf) {
            text.clear();
            text.reserve(n * 3 + 16);
            let _ = d.decode_to_string(&buf[..n], &mut text, false);
            if asks && text.contains(CURSOR_QUERY) {
                asks = false;
                let _ = reply.send(Some(b"\x1b[1;1R".to_vec()));
                text = text.replacen(CURSOR_QUERY, "", 1);
            }
            sink.push(Stream::Out, &text);
        }
    });
    std::thread::spawn(move || {
        while let Some(Some(b)) = input_rx.blocking_recv() {
            if writer.write_all(&b).and_then(|_| writer.flush()).is_err() {
                break;
            }
        }
    });
    let (exited, mut exited_rx) = oneshot::channel();
    std::thread::spawn(move || {
        let _ = exited.send(child.wait().ok().map(|s| s.exit_code() as i32));
    });
    let master: Arc<Mutex<Option<Master>>> = Arc::new(Mutex::new(Some(pair.master)));
    let (orders, mut orders_rx) = mpsc::unbounded_channel();
    let (done, exit) = watch::channel(None);
    let (keep, keys) = (master.clone(), input.clone());
    tokio::spawn(async move {
        let mut deadline: Option<Instant> = None;
        let code = loop {
            tokio::select! {
                c = &mut exited_rx => break c.ok().flatten(),
                Some(o) = orders_rx.recv() => match o {
                    // 伪终端里 Ctrl+C 就是一个字符。
                    Order::Stop(grace) => { let _ = keys.send(Some(vec![3])); deadline = Some(Instant::now() + grace) }
                    Order::Kill => tree.kill().await,
                },
                _ = tokio::time::sleep_until(deadline.unwrap_or_else(Instant::now)), if deadline.is_some() => {
                    deadline = None;
                    tree.kill().await;
                }
            }
        };
        // Windows 的伪终端要等关闭之后才会读到结尾；先留一点时间让最后的输出到达。
        tokio::time::sleep(Duration::from_millis(80)).await;
        tokio::task::spawn_blocking(move || drop(keep.lock().take())).await.ok();
        let _ = tokio::time::timeout(Duration::from_secs(1), tokio::task::spawn_blocking(move || reading.join())).await;
        tree.kill_rest();
        done.send_replace(Some(Exit { code }));
        out.touch();
    });
    Ok(Arc::new(Proc { pid, exit, orders, input, pty: master }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring(limit: usize) -> Ring {
        Ring { limit, size: 0, end: 0, chunks: VecDeque::new() }
    }
    fn texts(p: &Page) -> Vec<(Stream, &str)> {
        p.chunks.iter().map(|c| (c.stream, c.text.as_str())).collect()
    }

    #[test]
    fn pages_continue_where_the_last_one_ended() {
        let mut r = ring(1 << 20);
        r.push(Stream::Out, "一\n");
        r.push(Stream::Out, "二\n");
        r.push(Stream::Err, "错误\n");
        let p = r.read(0);
        assert_eq!(texts(&p), [(Stream::Out, "一\n二\n"), (Stream::Err, "错误\n")]);
        assert_eq!((p.next, p.truncated), (r.end, false));
        r.push(Stream::Err, "更多");
        assert_eq!(texts(&r.read(p.next)), [(Stream::Err, "更多")]);
        assert_eq!(r.read(r.end).chunks, []);
        // 位置落在字符中间时不能崩溃。
        assert_eq!(texts(&r.read(1))[0].1, "\n二\n");
        assert_eq!(r.read(u64::MAX).next, r.end);
    }

    #[test]
    fn old_output_is_dropped() {
        let mut r = ring(CHUNK * 2);
        let line = "x".repeat(CHUNK);
        for _ in 0..5 {
            r.push(Stream::Out, &line);
        }
        let p = r.read(0);
        assert_eq!((p.truncated, p.from, p.next), (true, CHUNK as u64 * 3, CHUNK as u64 * 5));
        assert!(r.size <= r.limit);
    }

    #[test]
    fn large_pages_are_split() {
        let mut r = ring(1 << 30);
        for _ in 0..((PAGE / CHUNK) * 2 + 3) {
            r.push(Stream::Out, &"字".repeat(CHUNK / 3));
        }
        let (mut at, mut total) = (0, 0);
        while at < r.end {
            let p = r.read(at);
            let n: usize = p.chunks.iter().map(|c| c.text.len()).sum();
            assert!(n <= PAGE && n > 0);
            total += n;
            at = p.next;
        }
        assert_eq!(total as u64, r.end);
    }

    #[test]
    fn encoding_is_guessed_per_line() {
        let gbk = |s: &str| encoding_rs::GBK.encode(s).0.into_owned();
        let mut g = Guess::default();
        assert_eq!(g.feed("好\n半".as_bytes(), false), "好\n半");
        let b = "字".as_bytes();
        assert_eq!((g.feed(&b[..2], false), g.feed(&b[2..], false)), (String::new(), "字".into()));
        if platform::ansi_encoding() == encoding_rs::GBK {
            assert_eq!(g.feed(&[&gbk("编译 失败\n")[..], "继续\n".as_bytes()].concat(), false), "编译 失败\n继续\n");
            let half = gbk("提示");
            assert_eq!(g.feed(&half[..3], false) + &g.feed(&half[3..], true), "提示");
        }
        assert_eq!(g.feed(&[0xff], true).chars().count(), 1);
        assert_eq!(g.feed(&[], true), "");
    }

    #[test]
    fn environment_names() {
        let mut e = vec![(OsString::from("Path"), OsString::from("a"))];
        set_env(&mut e, OsStr::new("PATH"), "b".into());
        assert_eq!(e.len(), if cfg!(windows) { 1 } else { 2 });
        assert_eq!(get_env(&e, "PATH"), Some(OsStr::new("b")));
    }
}
