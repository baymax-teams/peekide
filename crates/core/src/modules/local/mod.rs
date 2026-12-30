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
/// 别的程序不停改写的文件（日志、导出的表格）：一分钟里最多留这么多份，再有就只留最新的。
const BUSY: usize = 3;
const BUSY_MS: i64 = 60_000;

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
    /// 接替同一个文件的上一条，见 [`BUSY`]。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    o: bool,
    /// 应用正要改掉它（回滚、换成别的内容）：这是用户最可能想找回来的一版，不能被接替。
    #[serde(skip)]
    keep: bool,
}
impl Entry {
    fn same_file(&self, e: &Entry) -> bool {
        self.p == e.p && self.r == e.r
    }
}

#[derive(Clone, PartialEq)]
struct Seen {
    modified: Option<SystemTime>,
    len: u64,
    hash: String,
    /// 内容已经在清理时丢掉。平时看到它不重新存：没提交的文本太多时会一边存一边丢；要改掉、删掉它之前才补存。
    lost: bool,
}

#[derive(Default)]
struct State {
    loaded: bool,
    entries: Vec<Entry>,
    /// 全部内容压缩后有多大。
    total: u64,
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

/// 密钥一类的文件不留副本；应用写文件时用的临时文件（见 `content::write_worktree`）也不是用户的内容。
fn secret(path: &str) -> bool {
    let n = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    if n.starts_with(".peekide-tmp-") {
        return true;
    }
    n == ".env" || n.starts_with(".env.") && !n.ends_with(".example") && !n.ends_with(".sample") || [".pem", ".key", ".p12", ".pfx", ".jks", ".keystore", ".kdbx"].iter().any(|e| n.ends_with(e)) || n.starts_with("id_rsa") || n.starts_with("id_ed25519")
}

/// 存下内容，返回它的编号与新占的大小。
fn put(p: &Project, bytes: &[u8]) -> Result<(String, u64)> {
    let hash = util::sha1_hex(bytes);
    let f = object(p, &hash);
    if f.is_file() {
        return Ok((hash, 0));
    }
    let mut z = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::fast());
    z.write_all(bytes)?;
    let z = z.finish()?;
    util::write_atomic(&f, &z)?;
    Ok((hash, z.len() as u64))
}
fn stored(p: &Project, hash: &str) -> u64 {
    std::fs::metadata(object(p, hash)).map(|m| m.len()).unwrap_or(0)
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
        let mut lines = 0;
        // 写到一半断电留下的残行跳过即可。
        for e in std::fs::read_to_string(dir(p).join("log.jsonl")).unwrap_or_default().lines().inspect(|_| lines += 1).filter_map(|l| serde_json::from_str::<Entry>(l).ok()) {
            if e.o {
                if let Some(i) = self.entries.iter().rposition(|x| x.same_file(&e)).filter(|i| self.entries[*i].k == Kind::Change) {
                    self.entries.remove(i);
                }
            }
            self.entries.push(Entry { o: false, ..e });
        }
        self.trim(p, MAX_TOTAL, lines);
        for e in &self.entries {
            self.seen.insert((e.r.clone(), e.p.clone()), Seen { modified: None, len: e.n, hash: e.h.clone(), lost: false });
        }
    }

    /// 丢掉过期的；总大小超过 `limit` 时从最旧的开始丢。`lines` 是日志文件里现在的行数，与留下的不一样就重写。
    fn trim(&mut self, p: &Project, limit: u64, lines: usize) {
        let cutoff = util::now_ms() - KEEP_MS;
        self.entries.retain(|e| e.t >= cutoff);
        self.total = 0;
        let mut used: HashSet<&str> = HashSet::new();
        let mut from = self.entries.len();
        for e in self.entries.iter().rev() {
            let more = if used.insert(&e.h) { stored(p, &e.h) } else { 0 };
            if self.total + more > limit {
                break;
            }
            self.total += more;
            from -= 1;
        }
        self.entries.drain(..from);
        let kept: HashSet<&str> = self.entries.iter().map(|e| e.h.as_str()).collect();
        self.seen.values_mut().for_each(|s| s.lost = !kept.contains(s.hash.as_str()));
        if self.entries.len() != lines {
            let text: String = self.entries.iter().filter_map(|e| serde_json::to_string(e).ok()).map(|l| l + "\n").collect();
            if util::write_atomic(&dir(p).join("log.jsonl"), text.as_bytes()).is_ok() {
                sweep(p, &self.entries);
            }
        }
    }

    /// `may_replace`：可以接替同一个文件一分钟之内的上一条。
    fn add(&mut self, p: &Project, mut e: Entry, may_replace: bool) -> Result<()> {
        if e.k == Kind::Change && may_replace {
            let recent: Vec<usize> = self.entries.iter().enumerate().rev().take_while(|(_, x)| x.t > e.t - BUSY_MS).filter(|(_, x)| x.k == Kind::Change && x.same_file(&e)).map(|x| x.0).collect();
            // 接替的必须是这个文件的最后一条，读回来时也是这样找的。
            if recent.len() >= BUSY && !self.entries[recent[0]].keep && self.entries.iter().rposition(|x| x.same_file(&e)) == Some(recent[0]) {
                let old = self.entries.remove(recent[0]);
                if !self.entries.iter().any(|x| x.h == old.h) && old.h != e.h {
                    self.total = self.total.saturating_sub(stored(p, &old.h));
                    let _ = std::fs::remove_file(object(p, &old.h));
                }
                e.o = true;
            }
        }
        let d = dir(p);
        std::fs::create_dir_all(&d)?;
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(d.join("log.jsonl"))?;
        f.write_all((serde_json::to_string(&e)? + "\n").as_bytes())?;
        drop(f);
        self.entries.push(Entry { o: false, ..e });
        // 应用可能一连开着好几天，不能只在启动时清理。
        if self.total > MAX_TOTAL + MAX_TOTAL / 8 {
            self.trim(p, MAX_TOTAL, usize::MAX);
        }
        Ok(())
    }

    /// 应用要动这个文件，或者刚动过。
    fn note(&mut self, p: &Project, root: &Path, path: &str, kind: Kind) {
        let key = (root.to_path_buf(), path.to_string());
        if self.seen.get(&key).is_some_and(|s| s.lost) {
            self.seen.remove(&key);
        }
        let _ = self.record(p, root, path, kind, true);
        if kind == Kind::Change {
            if let Some(e) = self.entries.iter_mut().rev().find(|e| e.p == path && e.r == root) {
                e.keep = true;
            }
        }
    }

    /// 记下磁盘上现在的内容；与上次相同则什么都不做。
    fn record(&mut self, p: &Project, root: &Path, path: &str, kind: Kind, may_replace: bool) -> Result<()> {
        let abs = join_repo_path(root, path)?;
        let key = (root.to_path_buf(), path.to_string());
        let meta = std::fs::symlink_metadata(&abs).ok().filter(|m| m.is_file());
        let Some(m) = meta else {
            if self.moving.iter().any(|(r, f)| r == root && under(path, f)) {
                return Ok(());
            }
            // 已经不在了：把最后一次见到的内容记成删除。
            if let Some(s) = self.seen.remove(&key).filter(|s| !s.lost) {
                self.add(p, Entry { t: util::now_ms(), k: Kind::Delete, r: key.0, p: key.1, h: s.hash, n: s.len, f: None, o: false, keep: false }, false)?;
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
        if self.seen.get(&key).is_some_and(|s| s.lost && s.hash == util::sha1_hex(&bytes)) {
            return Ok(());
        }
        let (hash, more) = put(p, &bytes)?;
        self.total += more;
        let same = self.seen.get(&key).is_some_and(|s| s.hash == hash);
        self.seen.insert(key.clone(), Seen { modified, len: m.len(), hash: hash.clone(), lost: false });
        if !same {
            self.add(p, Entry { t: util::now_ms(), k: kind, r: key.0, p: key.1, h: hash, n: bytes.len() as u64, f: None, o: false, keep: false }, may_replace)?;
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

/// 记下若干文件现在的内容。应用自己改动文件前后各调一次，改之前用 [`Kind::Change`]；失败不影响正在做的事。
pub fn note<'a>(eng: &Engine, root: &Path, paths: impl IntoIterator<Item = &'a str>, kind: Kind) {
    let paths: Vec<&str> = paths.into_iter().take(MAX_BATCH).collect();
    for p in owners(eng, root) {
        let store = p.state.get::<Store>();
        let mut st = store.0.lock();
        st.load(&p);
        for f in &paths {
            st.note(&p, root, f, kind);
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
            let _ = st.record(&p, root, &f, Kind::Delete, false);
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
                let e = Entry { t: util::now_ms(), k: Kind::Rename, r: k.0.clone(), p: new.clone(), h: s.hash.clone(), n: s.len, f: Some(k.1), o: false, keep: false };
                st.seen.insert((k.0, new), s);
                let _ = st.add(p, e, false);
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
    // 在终端里回滚、贮藏的也在前一种里：回滚之前的那一版要留着。
    for (f, may_replace) in left.iter().map(|f| (f, false)).chain(now.iter().map(|f| (f, true))) {
        let _ = st.record(p, root, f, Kind::Change, may_replace);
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

#[cfg(test)]
mod limits {
    use super::*;

    fn project(dir: &Path) -> Project {
        Project { id: "p".into(), name: "p".into(), path: dir.join("work"), data_dir: dir.join("data"), roots: Default::default(), state: Default::default() }
    }
    fn write(st: &mut State, p: &Project, text: &str, kind: Kind) {
        std::fs::create_dir_all(&p.path).unwrap();
        std::fs::write(p.path.join("a.log"), text).unwrap();
        st.seen.values_mut().for_each(|s| s.modified = None);
        st.record(p, &p.path.clone(), "a.log", kind, true).unwrap();
    }
    fn objects(p: &Project) -> u64 {
        std::fs::read_dir(dir(p).join("objects")).into_iter().flatten().flatten().flat_map(|d| std::fs::read_dir(d.path()).unwrap()).map(|f| f.unwrap().metadata().unwrap().len()).sum()
    }
    fn story(st: &State, p: &Project) -> Vec<(Kind, String)> {
        st.entries.iter().map(|e| (e.k, String::from_utf8(content(p, &e.h).unwrap().expect("内容还在")).unwrap())).collect()
    }

    #[test]
    fn a_file_rewritten_all_the_time_keeps_a_few_versions() {
        let d = tempfile::tempdir().unwrap();
        let p = project(d.path());
        let mut st = State::default();
        st.load(&p);
        for i in 0..20 {
            write(&mut st, &p, &format!("v{i}"), Kind::Change);
        }
        let want = vec![(Kind::Change, "v0".into()), (Kind::Change, "v1".into()), (Kind::Change, "v19".into())];
        assert_eq!(story(&st, &p), want);
        assert_eq!(objects(&p), st.total);
        // 在应用里保存的一次不少，也不会被后来的接替。
        for i in 0..5 {
            write(&mut st, &p, &format!("e{i}"), Kind::Edit);
        }
        write(&mut st, &p, "after", Kind::Change);
        assert_eq!(st.entries.len(), 3 + 5 + 1);
        // 读回来一样。
        let mut again = State::default();
        again.load(&p);
        assert_eq!(story(&again, &p), story(&st, &p));
        assert_eq!(again.total, objects(&p));
    }

    /// AI 一分钟里改了好几次，马上回滚：最后那一版正是要找回来的。
    #[test]
    fn the_version_before_a_rollback_stays() {
        for by_app in [true, false] {
            let d = tempfile::tempdir().unwrap();
            let p = project(d.path());
            let mut st = State::default();
            st.load(&p);
            for i in 0..6 {
                write(&mut st, &p, &format!("v{i}"), Kind::Change);
            }
            if by_app {
                st.note(&p, &p.path.clone(), "a.log", Kind::Change);
                write(&mut st, &p, "head", Kind::Change);
            } else {
                std::fs::write(p.path.join("a.log"), "head").unwrap();
                st.seen.values_mut().for_each(|s| s.modified = None);
                st.record(&p, &p.path.clone(), "a.log", Kind::Change, false).unwrap();
            }
            let texts: Vec<String> = story(&st, &p).into_iter().map(|x| x.1).collect();
            assert_eq!(texts, ["v0", "v1", "v5", "head"], "{by_app}");
        }
    }

    #[test]
    fn what_was_thrown_away_is_stored_again() {
        let d = tempfile::tempdir().unwrap();
        let p = project(d.path());
        let mut st = State::default();
        st.load(&p);
        std::fs::create_dir_all(&p.path).unwrap();
        std::fs::write(p.path.join("quiet.txt"), "quiet and old").unwrap();
        st.record(&p, &p.path.clone(), "quiet.txt", Kind::Change, true).unwrap();
        for i in 0..5 {
            write(&mut st, &p, &format!("version {i}"), Kind::Edit);
        }
        let one = st.total / 6;
        st.trim(&p, one * 3, usize::MAX);
        assert!(!st.entries.iter().any(|e| e.p == "quiet.txt"));
        // 平时看到它不重新存，否则没提交的内容太多时会一边存一边丢；要改掉它之前补存。
        let n = st.entries.len();
        st.record(&p, &p.path.clone(), "quiet.txt", Kind::Change, true).unwrap();
        assert_eq!((st.entries.len(), objects(&p)), (n, st.total));
        st.note(&p, &p.path.clone(), "quiet.txt", Kind::Change);
        let e = st.entries.last().unwrap();
        assert_eq!((e.p.as_str(), content(&p, &e.h).unwrap().is_some()), ("quiet.txt", true));
    }

    #[test]
    fn the_oldest_go_first_when_it_grows_too_large() {
        let d = tempfile::tempdir().unwrap();
        let p = project(d.path());
        let mut st = State::default();
        st.load(&p);
        for i in 0..10 {
            write(&mut st, &p, &format!("version {i}"), Kind::Edit);
        }
        let one = st.total / 10;
        st.trim(&p, one * 4, usize::MAX);
        let left: Vec<String> = story(&st, &p).into_iter().map(|x| x.1).collect();
        assert_eq!(left, ["version 6", "version 7", "version 8", "version 9"]);
        assert_eq!(objects(&p), st.total);
        let mut again = State::default();
        again.load(&p);
        assert_eq!(again.entries.len(), 4);
    }
}
