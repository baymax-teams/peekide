//! 本地历史：未提交的内容每变一次就留一份，误回滚、误删之后可以找回来。
//!
//! 内容按 SHA-1 去重、压缩存放在 `<项目数据>/local-history/objects`，时间线追加写入 `log.jsonl`。
//! 来源有两处：应用自己写文件之前与之后；以及每次读取 Git 状态时，凡是有改动的文件（因此别的程序改的也记得住）。
use crate::engine::{Engine, Project};
use crate::error::{Result, RpcError, RpcResult};
use crate::types::FileId;
use crate::util::{self, join_repo_path};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

/// 单个文件超过这个大小就不记。
const MAX_FILE: u64 = 2 << 20;
/// 一次读取状态最多处理这么多文件：生成的大批文件不值得记。
const MAX_BATCH: usize = 3000;
const KEEP_MS: i64 = 10 * 24 * 3600 * 1000;
/// 压缩后的总大小上限，超过时从最旧的开始丢。
const MAX_TOTAL: u64 = 400 << 20;
const LIST_LIMIT: usize = 2000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// 在应用里保存。
    Edit,
    /// 其他途径的变化：Git 操作、别的程序。
    Change,
    Replace,
    Rename,
    /// 删除前的最后内容。
    Delete,
    /// 从本地历史恢复。
    Restore,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Entry {
    t: i64,
    k: Kind,
    r: PathBuf,
    p: String,
    h: String,
    n: u64,
    /// 改名前的路径。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    f: Option<String>,
}

#[derive(Clone, PartialEq)]
struct Seen {
    modified: Option<SystemTime>,
    len: u64,
    hash: String,
}

#[derive(Default)]
struct State {
    loaded: bool,
    entries: Vec<Entry>,
    seen: HashMap<(PathBuf, String), Seen>,
    /// 上次读取状态时各仓库里有改动的文件；从中消失的说明被提交或回滚了。
    dirty: HashMap<PathBuf, HashSet<String>>,
    /// 正在移动的路径：磁盘上已经没有了，但不是被删除。
    moving: Vec<(PathBuf, String)>,
}
#[derive(Default)]
struct Store(Mutex<State>);

fn dir(p: &Project) -> PathBuf {
    p.data_dir.join("local-history")
}
fn object(p: &Project, hash: &str) -> PathBuf {
    dir(p).join("objects").join(&hash[..2]).join(&hash[2..])
}

/// 密钥一类的文件不留副本。
fn secret(path: &str) -> bool {
    let n = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    n == ".env" || n.starts_with(".env.") && !n.ends_with(".example") && !n.ends_with(".sample") || [".pem", ".key", ".p12", ".pfx", ".jks", ".keystore", ".kdbx"].iter().any(|e| n.ends_with(e)) || n.starts_with("id_rsa") || n.starts_with("id_ed25519")
}

fn put(p: &Project, bytes: &[u8]) -> Result<String> {
    let hash = util::sha1_hex(bytes);
    let f = object(p, &hash);
    if !f.is_file() {
        let mut z = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::fast());
        z.write_all(bytes)?;
        util::write_atomic(&f, &z.finish()?)?;
    }
    Ok(hash)
}

pub fn content(p: &Project, hash: &str) -> Result<Option<Vec<u8>>> {
    if hash.len() != 40 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(RpcError::invalid("Not a content hash"));
    }
    let Ok(b) = std::fs::read(object(p, hash)) else { return Ok(None) };
    let mut out = vec![];
    flate2::read::ZlibDecoder::new(&b[..]).read_to_end(&mut out)?;
    Ok(Some(out))
}

impl State {
    fn load(&mut self, p: &Project) {
        if std::mem::replace(&mut self.loaded, true) {
            return;
        }
        let file = dir(p).join("log.jsonl");
        // 写到一半断电留下的残行跳过即可。
        let mut all: Vec<Entry> = std::fs::read_to_string(&file).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        let before = all.len();
        let cutoff = util::now_ms() - KEEP_MS;
        all.retain(|e| e.t >= cutoff);
        let size = |h: &str| std::fs::metadata(object(p, h)).map(|m| m.len()).unwrap_or(0);
        let mut total = 0;
        let mut used: HashSet<&str> = HashSet::new();
        let mut from = all.len();
        for e in all.iter().rev() {
            if used.insert(&e.h) {
                total += size(&e.h);
            }
            if total > MAX_TOTAL {
                break;
            }
            from -= 1;
        }
        all.drain(..from);
        if all.len() != before {
            let text: String = all.iter().filter_map(|e| serde_json::to_string(e).ok()).map(|l| l + "\n").collect();
            if util::write_atomic(&file, text.as_bytes()).is_ok() {
                sweep(p, &all);
            }
        }
        for e in &all {
            self.seen.insert((e.r.clone(), e.p.clone()), Seen { modified: None, len: e.n, hash: e.h.clone() });
        }
        self.entries = all;
    }

    fn add(&mut self, p: &Project, e: Entry) -> Result<()> {
        let d = dir(p);
        std::fs::create_dir_all(&d)?;
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(d.join("log.jsonl"))?;
        f.write_all((serde_json::to_string(&e)? + "\n").as_bytes())?;
        self.entries.push(e);
        Ok(())
    }

    /// 记下磁盘上现在的内容；与上次相同则什么都不做。
    fn record(&mut self, p: &Project, root: &Path, path: &str, kind: Kind) -> Result<()> {
        let abs = join_repo_path(root, path)?;
        let key = (root.to_path_buf(), path.to_string());
        let meta = std::fs::symlink_metadata(&abs).ok().filter(|m| m.is_file());
        let Some(m) = meta else {
            if self.moving.iter().any(|(r, f)| r == root && under(path, f)) {
                return Ok(());
            }
            // 已经不在了：把最后一次见到的内容记成删除。
            if let Some(s) = self.seen.remove(&key) {
                self.add(p, Entry { t: util::now_ms(), k: Kind::Delete, r: key.0, p: key.1, h: s.hash, n: s.len, f: None })?;
            }
            return Ok(());
        };
        // 刚写过的文件不能凭修改时间判断：同一个时钟刻度里再写一次，时间和长度都可能不变。
        let modified = m.modified().ok().filter(|t| t.elapsed().is_ok_and(|d| d > std::time::Duration::from_secs(2)));
        if m.len() > MAX_FILE || secret(path) || self.seen.get(&key).is_some_and(|s| s.modified == modified && s.modified.is_some() && s.len == m.len()) {
            return Ok(());
        }
        let bytes = std::fs::read(&abs)?;
        if util::is_binary(&bytes) {
            return Ok(());
        }
        let hash = put(p, &bytes)?;
        let same = self.seen.get(&key).is_some_and(|s| s.hash == hash);
        self.seen.insert(key.clone(), Seen { modified, len: m.len(), hash: hash.clone() });
        if !same {
            self.add(p, Entry { t: util::now_ms(), k: kind, r: key.0, p: key.1, h: hash, n: bytes.len() as u64, f: None })?;
        }
        Ok(())
    }
}

/// 删除不再被引用的内容。
fn sweep(p: &Project, entries: &[Entry]) {
    let used: HashSet<&str> = entries.iter().map(|e| e.h.as_str()).collect();
    for d in std::fs::read_dir(dir(p).join("objects")).into_iter().flatten().flatten() {
        let head = d.file_name().to_string_lossy().into_owned();
        for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten() {
            if !used.contains(format!("{head}{}", f.file_name().to_string_lossy()).as_str()) {
                let _ = std::fs::remove_file(f.path());
            }
        }
    }
}

/// 某个根属于哪些打开着的项目：仓库，或不是仓库的项目目录。
fn owners(eng: &Engine, root: &Path) -> Vec<Arc<Project>> {
    eng.projects.read().values().filter(|p| p.path == root || p.roots.read().iter().any(|r| r == root)).cloned().collect()
}

/// 记下若干文件现在的内容。应用自己改动文件前后各调一次；失败不影响正在做的事。
pub fn note<'a>(eng: &Engine, root: &Path, paths: impl IntoIterator<Item = &'a str>, kind: Kind) {
    let paths: Vec<&str> = paths.into_iter().take(MAX_BATCH).collect();
    for p in owners(eng, root) {
        let store = p.state.get::<Store>();
        let mut st = store.0.lock();
        st.load(&p);
        for f in &paths {
            let _ = st.record(&p, root, f, kind);
        }
    }
}

/// 删除之前：目录里的文件逐个记下。
pub fn note_tree(eng: &Engine, root: &Path, path: &str) {
    let Ok(abs) = join_repo_path(root, path) else { return };
    if abs.is_file() {
        return note(eng, root, [path], Kind::Change);
    }
    let files: Vec<String> = crate::modules::files::index::walk(&abs, false).build().flatten().filter(|e| e.file_type().is_some_and(|t| t.is_file())).take(MAX_BATCH).filter_map(|e| Some(e.path().strip_prefix(root).ok()?.to_string_lossy().replace('\\', "/"))).collect();
    note(eng, root, files.iter().map(String::as_str), Kind::Change);
}
/// 删除之后。
pub fn note_gone(eng: &Engine, root: &Path, path: &str) {
    for p in owners(eng, root) {
        let store = p.state.get::<Store>();
        let mut st = store.0.lock();
        st.load(&p);
        let gone: Vec<String> = st.seen.keys().filter(|(r, f)| r == root && under(f, path)).map(|k| k.1.clone()).collect();
        for f in gone {
            let _ = st.record(&p, root, &f, Kind::Delete);
        }
    }
}
fn under(file: &str, dir: &str) -> bool {
    dir.is_empty() || file == dir || file.strip_prefix(dir).is_some_and(|r| r.starts_with('/'))
}

/// 改名或移动的整个过程。移动期间随时可能读到一次 Git 状态，不能把旧路径当成被删除。
pub struct Moving {
    owners: Vec<Arc<Project>>,
    key: (PathBuf, String),
}

/// 动磁盘之前调用；成功后调用 [`Moving::done`]，没成功直接丢弃。
pub fn moving(eng: &Engine, root: &Path, from: &str) -> Moving {
    let m = Moving { owners: owners(eng, root), key: (root.to_path_buf(), from.to_string()) };
    for p in &m.owners {
        p.state.get::<Store>().0.lock().moving.push(m.key.clone());
    }
    m
}

impl Moving {
    /// 新路径接着旧路径的历史。
    pub fn done(self, to: &str) {
        let (root, from) = &self.key;
        for p in &self.owners {
            let store = p.state.get::<Store>();
            let mut st = store.0.lock();
            st.load(p);
            let moved: Vec<((PathBuf, String), Seen)> = st.seen.iter().filter(|((r, f), _)| r == root && under(f, from)).map(|(k, s)| (k.clone(), s.clone())).collect();
            for (k, s) in moved {
                st.seen.remove(&k);
                let new = format!("{to}{}", &k.1[from.len()..]);
                let e = Entry { t: util::now_ms(), k: Kind::Rename, r: k.0.clone(), p: new.clone(), h: s.hash.clone(), n: s.len, f: Some(k.1) };
                st.seen.insert((k.0, new), s);
                let _ = st.add(p, e);
            }
        }
    }
}
impl Drop for Moving {
    fn drop(&mut self) {
        for p in &self.owners {
            let store = p.state.get::<Store>();
            let mut st = store.0.lock();
            if let Some(i) = st.moving.iter().position(|k| *k == self.key) {
                st.moving.swap_remove(i);
            }
        }
    }
}

/// 每次读到 Git 状态之后调用。`changed` 是该仓库现在所有有改动、未跟踪的文件。
pub fn observe(p: &Project, root: &Path, changed: Vec<String>) {
    if changed.len() > MAX_BATCH {
        return;
    }
    let store = p.state.get::<Store>();
    let mut st = store.0.lock();
    st.load(p);
    let now: HashSet<String> = changed.into_iter().filter(|f| !f.ends_with('/')).collect();
    // 不再有改动的：被提交、回滚或删除，记下变成了什么。
    let left: Vec<String> = st.dirty.get(root).into_iter().flatten().filter(|f| !now.contains(*f)).cloned().collect();
    for f in left.iter().chain(&now) {
        let _ = st.record(p, root, f, Kind::Change);
    }
    st.dirty.insert(root.to_path_buf(), now);
}

#[derive(Deserialize)]
struct ListArgs {
    project: String,
    file: FileId,
    #[serde(default)]
    directory: bool,
}
#[derive(Serialize)]
struct Item {
    time: i64,
    kind: Kind,
    file: FileId,
    hash: String,
    size: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    from: Option<String>,
}

pub async fn dispatch(eng: &Arc<Engine>, cmd: &str, a: Value) -> RpcResult {
    match cmd {
        "local.list" => {
            let a: ListArgs = crate::rpc::args(a)?;
            let p = eng.project(&a.project)?;
            crate::rpc::ok(tokio::task::spawn_blocking(move || list(&p, &a)).await.map_err(|e| RpcError::internal(e.to_string()))?)
        }
        _ => crate::rpc::unknown(cmd),
    }
}

/// 新的在前。文件改过名时接着列旧名字下的记录。
fn list(p: &Project, a: &ListArgs) -> Vec<Item> {
    let store = p.state.get::<Store>();
    let mut st = store.0.lock();
    st.load(p);
    let mut at = a.file.path.clone();
    let mut out = vec![];
    for e in st.entries.iter().rev().filter(|e| e.r == a.file.root) {
        if if a.directory { !under(&e.p, &a.file.path) } else { e.p != at } {
            continue;
        }
        if let (false, Some(f)) = (a.directory, &e.f) {
            at = f.clone();
        }
        out.push(Item { time: e.t, kind: e.k, file: FileId { root: e.r.clone(), path: e.p.clone() }, hash: e.h.clone(), size: e.n, from: e.f.clone() });
        if out.len() == LIST_LIMIT {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_not_kept() {
        for s in [".env", "a/.env.local", "x/server.key", "id_rsa", "k.PEM"] {
            assert!(secret(s), "{s}");
        }
        for s in [".env.example", "env.ts", "keyboard.ts", "a/.envrc"] {
            assert!(!secret(s), "{s}");
        }
        assert!(under("a/b", "a") && under("a", "a") && !under("ab", "a") && under("x", ""));
    }
}
