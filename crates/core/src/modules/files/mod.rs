//! 项目文件：直接读磁盘的目录浏览，不要求目录属于 Git 仓库。
use crate::base::split_z;
use crate::engine::{Engine, Project};
use crate::error::{Result, RpcError, RpcResult};
use crate::git::GitCmd;
use crate::rpc;
use crate::util;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub mod edit;
pub mod index;
pub mod locate;
pub mod watch;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
enum Kind {
    Directory,
    Submodule,
    File,
    Symlink,
}

#[derive(Debug, Serialize, PartialEq)]
struct Entry {
    name: String,
    path: String,
    kind: Kind,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    ignored: bool,
    /// 目录里只有一个子目录时，一路往下的名字。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    only: Vec<String>,
}

#[derive(Deserialize)]
struct ListArgs {
    project: String,
    root: PathBuf,
    path: String,
}

#[derive(Deserialize)]
struct LocateArgs {
    project: String,
    /// 相对路径先以它为准；缺省为项目目录。
    cwd: Option<PathBuf>,
    names: Vec<String>,
}

pub async fn dispatch(eng: &Arc<Engine>, cmd: &str, a: Value) -> RpcResult {
    match cmd {
        "files.list" => {
            let a: ListArgs = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            rpc::ok(list(eng, &p, &a.root, &a.path).await?)
        }
        "files.isDirectory" => {
            #[derive(Deserialize)]
            struct A {
                path: PathBuf,
            }
            Ok(rpc::args::<A>(a)?.path.is_dir().into())
        }
        "files.locate" => {
            let a: LocateArgs = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            let find = move || {
                let cwd = a.cwd.as_deref().map(|d| p.path.join(d)).unwrap_or_else(|| p.path.clone());
                a.names.iter().map(|n| locate::locate(&p, &cwd, n)).collect::<Vec<_>>()
            };
            rpc::ok(tokio::task::spawn_blocking(find).await.map_err(|e| RpcError::internal(e.to_string()))?)
        }
        "files.create" => {
            let a: edit::CreateArgs = rpc::args(a)?;
            rpc::ok(edit::create(eng, &eng.project(&a.project)?, a).await?)
        }
        "files.move" | "files.copy" => {
            let a: edit::PairArgs = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            rpc::ok(if cmd == "files.move" { edit::rename(eng, &p, a.items).await? } else { edit::copy(eng, &p, a.items).await? })
        }
        "files.trash" => {
            let a: edit::TrashArgs = rpc::args(a)?;
            rpc::ok(edit::delete(eng, &eng.project(&a.project)?, a.files).await?)
        }
        _ => rpc::unknown(cmd),
    }
}

/// `root` 只能是项目目录或其中的仓库：前端给出的路径不能指到别处去。
pub fn check_root(p: &Project, root: &Path) -> Result<bool> {
    let repo = p.roots.read().iter().any(|r| r == root);
    if repo || root == p.path {
        return Ok(repo);
    }
    Err(RpcError::invalid(format!("Not a part of the project: {}", root.display())))
}

/// 磁盘上某个目录的内容，目录在前。其他仓库的根有自己的节点，不在上级目录里重复列出。
async fn list(eng: &Arc<Engine>, p: &Arc<Project>, root: &Path, path: &str) -> Result<Vec<Entry>> {
    let repo = check_root(p, root)?;
    let dir = path.trim_matches('/').to_string();
    let abs = util::join_repo_path(root, &dir)?;
    let other_roots: Vec<PathBuf> = p.roots.read().iter().filter(|r| *r != root).cloned().collect();
    let prefix = if dir.is_empty() { String::new() } else { format!("{dir}/") };
    let read = move || -> Result<Vec<Entry>> {
        let entries = std::fs::read_dir(&abs).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory => RpcError::not_found(format!("No such directory: {dir}")),
            _ => RpcError::from(e),
        })?;
        let mut v = vec![];
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            // 本应用原子写入时的临时文件一闪而过，不显示。
            if name == ".git" || name.starts_with(".peekide-tmp-") {
                continue;
            }
            let at = e.path();
            let Ok(t) = e.file_type() else { continue };
            let kind = if t.is_symlink() {
                Kind::Symlink
            } else if t.is_dir() {
                if at.join(".git").exists() {
                    Kind::Submodule
                } else {
                    Kind::Directory
                }
            } else {
                Kind::File
            };
            if other_roots.contains(&at) && kind != Kind::Symlink {
                if repo {
                    v.push(Entry { path: format!("{prefix}{name}"), name, kind: Kind::Submodule, ignored: false, only: vec![] });
                }
                continue;
            }
            // 不是登记的仓库（例如没有信任或已忽略）时按普通目录看待，仍可以展开。
            let kind = if kind == Kind::Submodule { Kind::Directory } else { kind };
            v.push(Entry { path: format!("{prefix}{name}"), name, kind, ignored: false, only: vec![] });
        }
        // 每个子目录都要打开看一眼；几百个并排的（例如 node_modules）不值得。
        if v.iter().filter(|e| e.kind == Kind::Directory).count() <= MANY {
            for e in v.iter_mut().filter(|e| e.kind == Kind::Directory) {
                e.only = only(&abs.join(&e.name), &other_roots);
            }
        }
        v.sort_by_cached_key(|e| (e.kind >= Kind::File, e.name.to_lowercase(), e.name.clone()));
        Ok(v)
    };
    let mut v = tokio::task::spawn_blocking(read).await.map_err(|e| RpcError::internal(e.to_string()))??;
    if repo && !v.is_empty() {
        let deeper = |e: &Entry| -> Vec<String> { (1..=e.only.len()).map(|n| format!("{}/{}", e.path, e.only[..n].join("/"))).collect() };
        let paths: Vec<String> = v.iter().flat_map(|e| std::iter::once(e.path.clone()).chain(deeper(e))).collect();
        let ignored = ignored(eng, root, paths.iter().map(String::as_str)).await;
        for e in &mut v {
            e.ignored = ignored.contains(&e.path);
            // 被忽略的不并进来：它要单独变灰，也可能不显示。
            let keep = deeper(e).iter().take_while(|p| !ignored.contains(*p)).count();
            e.only.truncate(if e.ignored { 0 } else { keep });
        }
    }
    Ok(v)
}

const MANY: usize = 300;

/// `dir` 里除了一个子目录什么都没有时，这个子目录的名字；接着往下看，直到有别的内容为止。
fn only(dir: &Path, other_roots: &[PathBuf]) -> Vec<String> {
    let mut names = vec![];
    let mut at = dir.to_path_buf();
    while names.len() < 32 {
        let Ok(mut entries) = std::fs::read_dir(&at) else { break };
        let (Some(Ok(e)), None) = (entries.next(), entries.next()) else { break };
        at = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        // 链接、别的仓库有自己的样子，不能并进来。
        if name == ".git" || !e.file_type().is_ok_and(|t| t.is_dir()) || at.join(".git").exists() || other_roots.contains(&at) {
            break;
        }
        names.push(name);
    }
    names
}

/// 被忽略的那些。由 git 判断，已跟踪的文件即使匹配规则也不算。
async fn ignored(eng: &Arc<Engine>, root: &Path, paths: impl Iterator<Item = &str>) -> HashSet<String> {
    let input: Vec<u8> = paths.flat_map(|p| p.bytes().chain([0])).collect();
    let out = GitCmd::new(eng, root, "check-ignore").args(["-z", "--stdin"]).stdin(input).silent().run().await;
    // 判断不了只影响灰色显示，不妨碍浏览。
    out.map(|o| split_z(&o.stdout).into_iter().collect()).unwrap_or_default()
}
