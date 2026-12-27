//! 按版本浏览目录、按名称搜索文件。
use super::file_log::LITERAL;
use crate::base::{self, split_z};
use crate::engine::Engine;
use crate::error::{Result, RpcError};
use crate::git::GitCmd;
use crate::util;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub(super) enum EntryKind {
    Directory,
    Submodule,
    File,
    Symlink,
}

#[derive(Debug, Serialize, PartialEq)]
pub(super) struct TreeEntry {
    name: String,
    path: String,
    kind: EntryKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    size: Option<u64>,
}

fn kind_of(mode: &str) -> EntryKind {
    match mode {
        "160000" => EntryKind::Submodule,
        "120000" => EntryKind::Symlink,
        "040000" => EntryKind::Directory,
        _ => EntryKind::File,
    }
}

/// 目录（含子模块）在前，各自按名称不区分大小写排序。
fn sorted(mut v: Vec<TreeEntry>) -> Vec<TreeEntry> {
    v.sort_by_cached_key(|e| (e.kind >= EntryKind::File, e.name.to_lowercase(), e.name.clone()));
    v
}

pub(super) async fn tree(eng: &Arc<Engine>, root: &Path, rev: Option<&str>, path: &str) -> Result<Vec<TreeEntry>> {
    let dir = path.trim_matches('/');
    let abs = util::join_repo_path(root, dir)?;
    let prefix = if dir.is_empty() { String::new() } else { format!("{dir}/") };
    match rev {
        Some(r) => at_revision(eng, root, r, &prefix).await,
        None if !abs.is_dir() => Err(RpcError::not_found(format!("No such directory: {dir}"))),
        None => worktree(eng, root, &prefix).await,
    }
    .map(sorted)
}

async fn at_revision(eng: &Arc<Engine>, root: &Path, rev: &str, prefix: &str) -> Result<Vec<TreeEntry>> {
    let hash = base::rev_parse(eng, root, rev).await?.ok_or_else(|| RpcError::not_found(format!("Unknown revision {rev}")))?;
    let c = GitCmd::new(eng, root, "ls-tree").args(["-z", "-l", "--full-tree"]).arg(hash);
    let o = if prefix.is_empty() { c } else { c.paths([prefix]) }.silent().run_ok().await?;
    let mut v = vec![];
    for rec in split_z(&o.stdout) {
        let Some((meta, path)) = rec.split_once('\t') else { continue };
        let mut f = meta.split_whitespace();
        let (mode, size) = (f.next().unwrap_or_default(), f.nth(2).and_then(|s| s.parse().ok()));
        v.push(TreeEntry { name: path[prefix.len().min(path.len())..].to_string(), path: path.to_string(), kind: kind_of(mode), size });
    }
    if v.is_empty() && !prefix.is_empty() {
        return Err(RpcError::not_found(format!("No such directory in {rev}: {prefix}")));
    }
    Ok(v)
}

async fn worktree(eng: &Arc<Engine>, root: &Path, prefix: &str) -> Result<Vec<TreeEntry>> {
    let run = |args: &[&'static str]| {
        let c = GitCmd::new(eng, root, "ls-files").env(LITERAL, "1").arg("-z").args(args.iter().copied()).silent();
        if prefix.is_empty() { c } else { c.paths([prefix]) }.run_ok()
    };
    let mut kinds: BTreeMap<String, EntryKind> = BTreeMap::new();
    let mut put = |path: &str, kind: EntryKind| {
        let Some(rel) = path.strip_prefix(prefix).filter(|r| !r.is_empty()) else { return };
        match rel.split_once('/') {
            Some((d, _)) => kinds.insert(d.to_string(), EntryKind::Directory),
            None => kinds.insert(rel.to_string(), kind),
        };
    };
    for rec in split_z(&run(&["-s"]).await?.stdout) {
        if let Some((meta, path)) = rec.split_once('\t') {
            put(path, kind_of(meta.split(' ').next().unwrap_or_default()));
        }
    }
    // 根目录下把整个未跟踪目录折叠成一项；子目录里折叠会只剩目录自身，因此逐个列出。
    let others: &[&'static str] =
        if prefix.is_empty() { &["-o", "--exclude-standard", "--directory", "--no-empty-directory"] } else { &["-o", "--exclude-standard"] };
    for path in split_z(&run(others).await?.stdout) {
        put(&path, EntryKind::File);
    }
    let mut v = vec![];
    for (name, mut kind) in kinds {
        let path = format!("{prefix}{name}");
        // 已从磁盘删除但仍在暂存区的不属于工作区。
        let Ok(meta) = std::fs::symlink_metadata(util::join_repo_path(root, &path)?) else { continue };
        if meta.file_type().is_symlink() {
            kind = EntryKind::Symlink;
        } else if meta.is_dir() && kind != EntryKind::Submodule {
            kind = EntryKind::Directory;
        }
        let size = (kind == EntryKind::File).then_some(meta.len());
        v.push(TreeEntry { name, path, kind, size });
    }
    Ok(v)
}
