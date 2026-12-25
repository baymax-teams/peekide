//! 项目里有哪些文件：按 .gitignore 等规则遍历，结果短期缓存，供按名打开、搜索与日志链接共用。
use crate::engine::Project;
use crate::types::FileId;
use ignore::{DirEntry, WalkBuilder};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

const MAX_FILES: usize = 300_000;
/// 即使没有忽略规则也不进去的目录：内容都是下载或生成的。
const GENERATED: [&str; 7] = ["node_modules", "__pycache__", ".gradle", ".venv", ".svn", ".hg", ".slimstudio-tmp"];

/// 遍历 `dir`。`everything` 为真时连忽略的文件也包括，但仍不进版本库的内部目录。
pub fn walk(dir: &Path, everything: bool) -> WalkBuilder {
    let mut b = WalkBuilder::new(dir);
    // 上级目录的规则与本项目无关：例如用户主目录里可能有一个忽略一切的 .gitignore。
    b.hidden(false).parents(false).require_git(false).standard_filters(!everything).hidden(false).parents(false);
    b.filter_entry(move |e| visible(e, everything));
    b
}

fn visible(e: &DirEntry, everything: bool) -> bool {
    if e.depth() == 0 {
        return true;
    }
    let name = e.file_name().to_string_lossy();
    if crate::util::is_dotgit(&name) || name.starts_with(".slimstudio-tmp-") {
        return false;
    }
    if everything || !e.file_type().is_some_and(|t| t.is_dir()) {
        return true;
    }
    if name == "target" {
        let near = |f: &str| e.path().with_file_name(f).is_file();
        return !(near("pom.xml") || near("Cargo.toml"));
    }
    !GENERATED.contains(&&*name)
}

/// 搜索的起点：项目目录，以及不在其中的仓库。
pub fn bases(p: &Project) -> Vec<PathBuf> {
    let mut v = vec![p.path.clone()];
    v.extend(p.roots.read().iter().filter(|r| !r.starts_with(&p.path)).cloned());
    v
}

/// 绝对路径属于哪个根；不在项目里时返回 None。
pub fn file_id(p: &Project, abs: &Path) -> Option<FileId> {
    Owner::new(p).file_id(abs)
}

/// 批量换算时先取一次根的列表，不必每个文件都加锁。
pub struct Owner(Vec<PathBuf>);
impl Owner {
    pub fn new(p: &Project) -> Self {
        let mut v = p.roots.read().clone();
        if !v.contains(&p.path) {
            v.push(p.path.clone());
        }
        // 最深的在前。
        v.sort_by_key(|r| std::cmp::Reverse(r.components().count()));
        Self(v)
    }
    pub fn file_id(&self, abs: &Path) -> Option<FileId> {
        let root = self.0.iter().find(|r| abs.starts_with(r))?;
        Some(FileId { root: root.clone(), path: abs.strip_prefix(root).ok()?.to_string_lossy().replace('\\', "/") })
    }
}

pub struct Index {
    pub files: Vec<PathBuf>,
    /// 小写文件名 → 在 `files` 中的位置。
    by_name: HashMap<String, Vec<u32>>,
}
impl Index {
    pub fn named(&self, name: &str) -> impl Iterator<Item = &PathBuf> {
        self.by_name.get(&name.to_lowercase()).into_iter().flatten().map(|i| &self.files[*i as usize])
    }
}

#[derive(Default)]
struct Cache(Mutex<Option<(Instant, Arc<Index>)>>);

/// 不早于 `max_age` 的文件列表。阻塞，请在 `spawn_blocking` 里调用。
pub fn files(p: &Project, max_age: Duration) -> Arc<Index> {
    let cache = p.state.get::<Cache>();
    let mut c = cache.0.lock();
    if let Some((at, i)) = &*c {
        if at.elapsed() < max_age {
            return i.clone();
        }
    }
    let found = Mutex::new(vec![]);
    for base in bases(p) {
        walk(&base, false).build_parallel().run(|| {
            Box::new(|e| {
                if let Ok(e) = e {
                    if e.file_type().is_some_and(|t| t.is_file()) {
                        let mut f = found.lock();
                        if f.len() >= MAX_FILES {
                            return ignore::WalkState::Quit;
                        }
                        f.push(e.into_path());
                    }
                }
                ignore::WalkState::Continue
            })
        });
    }
    let mut files = found.into_inner();
    files.sort_unstable();
    let mut by_name: HashMap<String, Vec<u32>> = HashMap::new();
    for (i, f) in files.iter().enumerate() {
        by_name.entry(f.file_name().unwrap_or_default().to_string_lossy().to_lowercase()).or_default().push(i as u32);
    }
    let i = Arc::new(Index { files, by_name });
    *c = Some((Instant::now(), i.clone()));
    i
}
