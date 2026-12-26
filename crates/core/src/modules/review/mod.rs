//! 按轮次看 AI 改了什么，并把意见交回去。
//!
//! 一轮的起点是工作区当时的完整快照，因此中途提交过、撤销过都不影响比较：看到的始终是“这一轮前后差了什么”。
//! 快照写成 git 树对象，用自己的临时索引生成，不碰用户的暂存区、分支和提交历史；没有引用指向它，
//! git 会在大约两周后自行清理。意见存在本机的项目数据里，通过剪贴板或 MCP 交给 AI。
use crate::base;
use crate::engine::{Engine, Project};
use crate::error::{Result, RpcError, RpcResult};
use crate::git::GitCmd;
use crate::types::{FileChange, FileId};
use crate::{rpc, util};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const KEEP_ROUNDS: usize = 30;
/// 未跟踪的大文件不进快照：多半是数据或构建产物，读进对象库又慢又占地方。
const MAX_UNTRACKED: u64 = 5 << 20;
const MAX_UNTRACKED_COUNT: usize = 5000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Snapshot {
    pub root: PathBuf,
    pub tree: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Round {
    pub id: String,
    pub time: i64,
    pub title: String,
    pub roots: Vec<Snapshot>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Comment {
    pub id: String,
    pub time: i64,
    pub file: FileId,
    /// 从 0 起。写下意见时的行号，之后按 `code` 重新定位。
    pub line: usize,
    /// 当时那一行的内容。
    pub code: String,
    pub text: String,
    #[serde(default)]
    pub resolved: bool,
    /// AI 处理后的说明。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<String>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Data {
    rounds: Vec<Round>,
    comments: Vec<Comment>,
}
#[derive(Default)]
struct Store(Mutex<Option<Data>>);

/// 在锁内读改写；内容有变才落盘并通知各窗口。
fn with<T>(eng: &Engine, p: &Project, f: impl FnOnce(&mut Data) -> Result<T>) -> Result<T> {
    let s = p.state.get::<Store>();
    let mut g = s.0.lock();
    let file = p.data_dir.join("review.json");
    if g.is_none() {
        *g = Some(util::read_json(&file)?.unwrap_or_default());
    }
    let d = g.as_mut().unwrap();
    let before = serde_json::to_vec(d)?;
    let r = f(d)?;
    let after = serde_json::to_vec(d)?;
    if after != before {
        util::write_atomic(&file, &after)?;
        eng.emit("review.changed", json!({"project": p.id}));
    }
    Ok(r)
}

/// 工作区此刻的完整内容（已跟踪的与不太大的未跟踪文件）对应的树对象。
async fn tree(eng: &Arc<Engine>, p: &Project, root: &Path) -> Result<String> {
    let dir = p.data_dir.join("review");
    std::fs::create_dir_all(&dir)?;
    let index = dir.join(format!("index-{}", util::random_id()));
    let real = base::git_dir(root)?.join("index");
    // 从现有索引出发，没变过的文件不必重新读取。
    if real.is_file() {
        std::fs::copy(&real, &index)?;
    }
    let git = |cmd: &str| GitCmd::new(eng, root, cmd).env("GIT_INDEX_FILE", index.as_os_str()).silent();
    let r = async {
        git("add").args(["-u", "--ignore-errors", "--", "."]).run().await?;
        let o = git("ls-files").args(["--others", "--exclude-standard", "-z"]).run_ok().await?;
        let small = |f: &String| util::join_repo_path(root, f).ok().and_then(|a| a.symlink_metadata().ok()).is_some_and(|m| !m.is_dir() && m.len() <= MAX_UNTRACKED);
        let extra: Vec<String> = base::split_z(&o.stdout).into_iter().filter(small).take(MAX_UNTRACKED_COUNT).collect();
        if !extra.is_empty() {
            git("update-index").args(["--add", "-z", "--stdin"]).stdin(extra.join("\0")).run_ok().await?;
        }
        let o = git("write-tree").run().await?;
        if !o.ok() {
            // 有未解决的冲突时写不出树。
            return Err(RpcError::new("unmerged", "Resolve the conflicts first").with(json!({"root": root})));
        }
        Ok(o.text().trim().to_string())
    }
    .await;
    let _ = std::fs::remove_file(&index);
    let _ = std::fs::remove_file(index.with_extension("lock"));
    r
}

/// 从现在起算新的一轮。
pub async fn start(eng: &Arc<Engine>, p: &Arc<Project>, title: &str) -> Result<Round> {
    let mut roots = vec![];
    let all = p.roots.read().clone();
    for root in all {
        roots.push(Snapshot { tree: tree(eng, p, &root).await?, root });
    }
    if roots.is_empty() {
        return Err(RpcError::new("noRepository", "The project has no Git repository"));
    }
    let round = Round { id: util::random_id(), time: util::now_ms(), title: title.trim().to_string(), roots };
    with(eng, p, |d| {
        d.rounds.push(round.clone());
        let extra = d.rounds.len().saturating_sub(KEEP_ROUNDS);
        d.rounds.drain(..extra);
        Ok(())
    })?;
    Ok(round)
}

#[derive(Serialize)]
struct RootChanges {
    root: PathBuf,
    /// 左侧内容用它作版本号读取。
    tree: String,
    changes: Vec<FileChange>,
}

/// 某一轮开始时与现在相比的改动。
async fn changes(eng: &Arc<Engine>, p: &Arc<Project>, id: &str) -> Result<Vec<RootChanges>> {
    let round = with(eng, p, |d| d.rounds.iter().find(|r| r.id == id).cloned().ok_or_else(|| RpcError::not_found("Unknown round")))?;
    let mut out = vec![];
    for s in round.roots {
        // 期间从项目里移走的仓库不再比较。
        if !p.roots.read().contains(&s.root) {
            continue;
        }
        if !GitCmd::new(eng, &s.root, "cat-file").arg("-e").arg(format!("{}^{{tree}}", s.tree)).silent().run().await?.ok() {
            return Err(RpcError::new("roundExpired", "Git has cleaned up the snapshot of this round"));
        }
        let now = tree(eng, p, &s.root).await?;
        let o = GitCmd::new(eng, &s.root, "diff-tree").args(["-r", "-z", "--raw", "--numstat", "-M", &s.tree, &now]).silent().run_ok().await?;
        out.push(RootChanges { changes: base::parse_raw_numstat(&o.stdout), root: s.root, tree: s.tree });
    }
    Ok(out)
}

/// 意见现在所在的行。文件改过之后先看原处，再由近及远找同样的内容；找不到就停在原行号。
fn locate(c: &Comment) -> usize {
    let Some(text) = util::join_repo_path(&c.file.root, &c.file.path).ok().and_then(|p| std::fs::read(p).ok()).map(|b| util::decode_text(&b).text) else { return c.line };
    let lines: Vec<&str> = text.split('\n').collect();
    let want = c.code.trim();
    if want.is_empty() || lines.get(c.line).is_some_and(|l| l.trim() == want) {
        return c.line;
    }
    (1..=lines.len()).flat_map(|d| [c.line.checked_sub(d), c.line.checked_add(d)]).flatten().find(|i| lines.get(*i).is_some_and(|l| l.trim() == want)).unwrap_or(c.line)
}

fn open_comments(eng: &Engine, p: &Project) -> Result<Vec<Comment>> {
    with(eng, p, |d| Ok(d.comments.iter().filter(|c| !c.resolved).cloned().map(|c| Comment { line: locate(&c), ..c }).collect()))
}

/// 交给 AI 的文字：位置、那一行的代码、意见。
pub fn prompt(eng: &Engine, p: &Project) -> Result<String> {
    let several = p.roots.read().len() > 1;
    let list: Vec<String> = open_comments(eng, p)?
        .iter()
        .map(|c| {
            let path = if several { format!("{}/{}", c.file.root.file_name().unwrap_or_default().to_string_lossy(), c.file.path) } else { c.file.path.clone() };
            format!("[{}] {path}:{}\n    {}\n{}", c.id, c.line + 1, c.code.trim(), c.text.trim())
        })
        .collect();
    Ok(list.join("\n\n"))
}

/// AI 说某条意见处理完了。界面上仍然看得到它的说明，由用户决定是否删除。
pub fn resolve(eng: &Engine, p: &Project, id: &str, reply: Option<String>) -> Result<()> {
    with(eng, p, |d| {
        let c = d.comments.iter_mut().find(|c| c.id == id).ok_or_else(|| RpcError::not_found(format!("No comment {id}")))?;
        (c.resolved, c.reply) = (true, reply.map(|r| r.trim().to_string()).filter(|r| !r.is_empty()));
        Ok(())
    })
}

#[derive(Deserialize)]
struct Target {
    project: String,
    #[serde(default)]
    id: String,
    #[serde(default)]
    title: String,
}
#[derive(Deserialize)]
struct Edit {
    project: String,
    /// 省略时新建。
    id: Option<String>,
    file: Option<FileId>,
    #[serde(default)]
    line: usize,
    #[serde(default)]
    code: String,
    text: Option<String>,
    resolved: Option<bool>,
}

pub async fn dispatch(eng: &Arc<Engine>, cmd: &str, a: Value) -> RpcResult {
    match cmd {
        "review.get" => {
            let a: Target = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            let d = with(eng, &p, |d| Ok(d.clone()))?;
            let rounds: Vec<Value> = d.rounds.iter().rev().map(|r| json!({"id": r.id, "time": r.time, "title": r.title})).collect();
            let comments: Vec<Comment> = d.comments.into_iter().map(|c| Comment { line: locate(&c), ..c }).collect();
            rpc::ok(json!({"rounds": rounds, "comments": comments}))
        }
        "review.start" => {
            let a: Target = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            rpc::ok(json!({"id": start(eng, &p, &a.title).await?.id}))
        }
        "review.changes" => {
            let a: Target = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            rpc::ok(changes(eng, &p, &a.id).await?)
        }
        "review.removeRound" => {
            let a: Target = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            rpc::ok(with(eng, &p, |d| Ok(d.rounds.retain(|r| r.id != a.id)))?)
        }
        "review.comment" => {
            let a: Edit = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            rpc::ok(with(eng, &p, |d| {
                let Some(id) = a.id else {
                    let file = a.file.ok_or_else(|| RpcError::invalid("file is missing"))?;
                    let c = Comment { id: util::random_id(), time: util::now_ms(), file, line: a.line, code: a.code, text: a.text.unwrap_or_default(), resolved: false, reply: None };
                    d.comments.push(c.clone());
                    return Ok(c.id);
                };
                let c = d.comments.iter_mut().find(|c| c.id == id).ok_or_else(|| RpcError::not_found("Unknown comment"))?;
                c.text = a.text.unwrap_or_else(|| std::mem::take(&mut c.text));
                c.resolved = a.resolved.unwrap_or(c.resolved);
                Ok(id)
            })?)
        }
        "review.removeComment" => {
            let a: Target = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            rpc::ok(with(eng, &p, |d| Ok(d.comments.retain(|c| if a.id.is_empty() { !c.resolved } else { c.id != a.id })))?)
        }
        "review.prompt" => {
            let a: Target = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            rpc::ok(prompt(eng, &p)?)
        }
        _ => rpc::unknown(cmd),
    }
}
