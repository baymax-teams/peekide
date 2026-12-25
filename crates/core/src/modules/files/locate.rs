//! 把日志、堆栈里写的文件名对应到项目里的文件。
use crate::engine::Project;
use crate::types::FileId;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

const MAX_FILES: usize = 200_000;
/// 文件名索引的有效期。日志里刚出现的新文件最多晚这么久才能点。
const TTL: Duration = Duration::from_secs(15);

type Index = Arc<HashMap<String, Vec<PathBuf>>>;
#[derive(Default)]
struct Cache(Mutex<Option<(Instant, Index)>>);

fn index(p: &Project) -> Index {
    let cache = p.state.get::<Cache>();
    let mut c = cache.0.lock();
    if let Some((at, i)) = &*c {
        if at.elapsed() < TTL {
            return i.clone();
        }
    }
    let mut m: HashMap<String, Vec<PathBuf>> = HashMap::new();
    for e in ignore::WalkBuilder::new(&p.path).build().flatten().take(MAX_FILES).filter(|e| e.file_type().is_some_and(|t| t.is_file())) {
        m.entry(e.file_name().to_string_lossy().to_lowercase()).or_default().push(e.into_path());
    }
    let i = Arc::new(m);
    *c = Some((Instant::now(), i.clone()));
    i
}

/// 绝对路径属于哪个根；不在项目里时返回 None。
pub fn file_id(p: &Project, abs: &Path) -> Option<FileId> {
    let roots = p.roots.read().clone();
    let root = roots.iter().filter(|r| abs.starts_with(r)).max_by_key(|r| r.components().count()).cloned().or_else(|| abs.starts_with(&p.path).then(|| p.path.clone()))?;
    let path = abs.strip_prefix(&root).ok()?.to_string_lossy().replace('\\', "/");
    Some(FileId { root, path })
}

/// `name` 可以是绝对路径、相对 `cwd` 或项目目录的路径，或者路径的后半段（例如 `demo/Main.java`）。
pub fn locate(p: &Project, cwd: &Path, name: &str) -> Option<FileId> {
    let clean = name.trim().trim_start_matches("file://").replace('\\', "/");
    let rel = clean.trim_start_matches("./");
    if rel.is_empty() || rel.len() > 1000 {
        return None;
    }
    // 去掉 `..` 再判断是否在项目里，否则 `项目/../别处` 也算以项目目录开头。
    let direct = |base: &Path| -> Option<PathBuf> {
        let mut f = PathBuf::new();
        for c in base.join(rel).components() {
            if c == std::path::Component::ParentDir {
                f.pop();
            } else {
                f.push(c);
            }
        }
        f.is_file().then_some(f)
    };
    if Path::new(rel).is_absolute() {
        return direct(Path::new("")).and_then(|f| file_id(p, &f));
    }
    if let Some(f) = direct(cwd).or_else(|| direct(&p.path)) {
        return file_id(p, &f);
    }
    if rel.contains("..") {
        return None;
    }
    let tail: PathBuf = rel.split('/').collect();
    let i = index(p);
    let hits = i.get(&tail.file_name()?.to_string_lossy().to_lowercase())?;
    // 同名的有好几个时取最浅的。
    hits.iter().filter(|h| h.ends_with(&tail)).min_by_key(|h| h.components().count()).and_then(|h| file_id(p, h))
}
