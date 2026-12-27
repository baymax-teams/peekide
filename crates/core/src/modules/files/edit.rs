//! 新建、改名、移动、复制与删除项目里的文件。都不覆盖已有内容；删除进回收站。
use super::check_root;
use crate::engine::{Engine, Project};
use crate::error::{Result, RpcError};
use crate::git::GitCmd;
use crate::modules::changes::trash;
use crate::modules::local;
use crate::util::{is_case_alias, is_dotgit, join_repo_path};
use crate::types::FileId;
use serde::Deserialize;
use serde_json::json;
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Deserialize)]
pub struct CreateArgs {
    pub project: String,
    pub file: FileId,
    #[serde(default)]
    pub directory: bool,
    /// 新文件的内容。
    #[serde(default)]
    pub text: String,
}

#[derive(Deserialize, Clone)]
pub struct Pair {
    pub from: FileId,
    pub to: FileId,
}
#[derive(Deserialize)]
pub struct PairArgs {
    pub project: String,
    pub items: Vec<Pair>,
}
#[derive(Deserialize)]
pub struct TrashArgs {
    pub project: String,
    pub files: Vec<FileId>,
}

/// 项目内可以改动的位置：不能是根本身，也不能碰 `.git`。
fn target(p: &Project, f: &FileId) -> Result<PathBuf> {
    check_root(p, &f.root)?;
    let abs = join_repo_path(&f.root, &f.path)?;
    if abs == f.root || f.path.split('/').any(is_dotgit) {
        return Err(RpcError::invalid(format!("Refusing to change {:?}", f.path)));
    }
    Ok(abs)
}

fn exists(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok()
}
fn taken(f: &FileId) -> RpcError {
    RpcError::new("alreadyExists", format!("{} already exists", f.path)).with(json!({"path": f.path}))
}

fn notify(eng: &Arc<Engine>, p: &Project, files: &[&FileId]) {
    let mut by: BTreeMap<&Path, Vec<String>> = BTreeMap::new();
    for f in files {
        by.entry(&f.root).or_default().push(f.path.clone());
    }
    for (root, paths) in by {
        eng.notify_worktree(p, root, paths);
    }
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> io::Result<T> + Send + 'static) -> Result<T> {
    Ok(tokio::task::spawn_blocking(f).await.map_err(|e| RpcError::internal(e.to_string()))??)
}

pub async fn create(eng: &Arc<Engine>, p: &Arc<Project>, a: CreateArgs) -> Result<()> {
    let abs = target(p, &a.file)?;
    let made = blocking(move || {
        if let Some(d) = abs.parent() {
            std::fs::create_dir_all(d)?;
        }
        if a.directory {
            return std::fs::create_dir(&abs);
        }
        let mut f = std::fs::File::create_new(&abs)?;
        io::Write::write_all(&mut f, a.text.as_bytes())
    });
    made.await.map_err(|e| if e.code == "alreadyExists" || exists(&target(p, &a.file).unwrap_or_default()) { taken(&a.file) } else { e })?;
    notify(eng, p, &[&a.file]);
    Ok(())
}

/// 逐项改名或移动。先检查全部目标，避免做到一半才发现重名。
pub async fn rename(eng: &Arc<Engine>, p: &Arc<Project>, items: Vec<Pair>) -> Result<()> {
    let mut plan = vec![];
    for i in &items {
        let (from, to) = (target(p, &i.from)?, target(p, &i.to)?);
        if !exists(&from) {
            return Err(RpcError::not_found(format!("No such file: {}", i.from.path)));
        }
        if to.starts_with(&from) && to != from {
            return Err(RpcError::invalid(format!("Cannot move {} into itself", i.from.path)));
        }
        let same = i.from.root == i.to.root && is_case_alias(&i.from.root, &i.from.path, &i.to.path);
        if exists(&to) && !same {
            return Err(taken(&i.to));
        }
        plan.push((i, from, to));
    }
    let mut done: Vec<&FileId> = vec![];
    let mut result = Ok(());
    for (i, from, to) in plan {
        local::note_tree(eng, &i.from.root, &i.from.path);
        let moving = (i.from.root == i.to.root).then(|| local::moving(eng, &i.from.root, &i.from.path));
        result = one(eng, p, i, from, to).await;
        if result.is_err() {
            break;
        }
        if let Some(m) = moving {
            m.done(&i.to.path);
        } else {
            local::note_gone(eng, &i.from.root, &i.from.path);
        }
        done.extend([&i.from, &i.to]);
    }
    notify(eng, p, &done);
    result
}

async fn one(eng: &Arc<Engine>, p: &Arc<Project>, i: &Pair, from: PathBuf, to: PathBuf) -> Result<()> {
    if let Some(d) = to.parent().map(Path::to_path_buf) {
        blocking(move || std::fs::create_dir_all(d)).await?;
    }
    // 已跟踪的由 git 移动，提交时才显示为改名；暂存的内容也原样保留。
    if i.from.root == i.to.root && p.roots.read().iter().any(|r| *r == i.from.root) {
        let root = &i.from.root;
        let tracked = GitCmd::new(eng, root, "ls-files").arg("-z").arg("--").arg(format!(":(literal){}", i.from.path)).silent().run().await.is_ok_and(|o| !o.stdout.is_empty());
        if tracked {
            let _g = eng.write_lock(root).await?;
            if GitCmd::new(eng, root, "mv").arg("--").arg(&i.from.path).arg(&i.to.path).run().await.is_ok() {
                return Ok(());
            }
            // 有冲突等情况时 git 不肯移动，照样在磁盘上改名。
            if !exists(&from) {
                return Ok(());
            }
        }
    }
    blocking(move || match std::fs::rename(&from, &to) {
        // 目标在另一个磁盘上：先完整复制，成功后才删除原件。
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
            copy_tree(&from, &to)?;
            if std::fs::symlink_metadata(&from)?.is_dir() { std::fs::remove_dir_all(&from) } else { std::fs::remove_file(&from) }
        }
        r => r,
    })
    .await
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    let meta = std::fs::symlink_metadata(from)?;
    if meta.is_symlink() {
        // 按内容复制链接指向的文件；在 Windows 上创建链接通常没有权限。
        return if std::fs::metadata(from)?.is_dir() { Ok(()) } else { std::fs::copy(from, to).map(drop) };
    }
    if !meta.is_dir() {
        return std::fs::copy(from, to).map(drop);
    }
    std::fs::create_dir(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        // 仓库的内部数据不能跟着复制，否则两处互相影响。
        if !is_dotgit(&e.file_name().to_string_lossy()) {
            copy_tree(&e.path(), &to.join(e.file_name()))?;
        }
    }
    Ok(())
}

pub async fn copy(eng: &Arc<Engine>, p: &Arc<Project>, items: Vec<Pair>) -> Result<()> {
    let mut plan = vec![];
    for i in &items {
        let (from, to) = (target(p, &i.from)?, target(p, &i.to)?);
        if exists(&to) {
            return Err(taken(&i.to));
        }
        if to.starts_with(&from) {
            return Err(RpcError::invalid(format!("Cannot copy {} into itself", i.from.path)));
        }
        plan.push((from, to));
    }
    let r = blocking(move || {
        for (from, to) in plan {
            if let Some(d) = to.parent() {
                std::fs::create_dir_all(d)?;
            }
            copy_tree(&from, &to)?;
        }
        Ok(())
    })
    .await;
    notify(eng, p, &items.iter().map(|i| &i.to).collect::<Vec<_>>());
    r
}

pub async fn delete(eng: &Arc<Engine>, p: &Arc<Project>, files: Vec<FileId>) -> Result<()> {
    let mut abs = vec![];
    for f in &files {
        let a = target(p, f)?;
        if exists(&a) {
            local::note_tree(eng, &f.root, &f.path);
            abs.push(a);
        }
    }
    let r = trash::trash(&eng.state.get::<trash::TrashOverride>(), &abs).await;
    files.iter().for_each(|f| local::note_gone(eng, &f.root, &f.path));
    notify(eng, p, &files.iter().collect::<Vec<_>>());
    r
}
