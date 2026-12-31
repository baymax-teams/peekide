//! 功能模块。每个模块只通过自己的 `dispatch` 对外，模块间可调用彼此的公开函数。
pub mod app;
pub mod branch;
pub mod changes;
pub mod commit;
pub mod conflict;
pub mod content;
pub mod debug;
pub mod diff;
pub mod ext;
pub mod files;
pub mod history;
pub mod http;
pub mod ide;
pub mod lang;
pub mod local;
pub mod mcp;
pub mod log;
pub mod patch;
pub mod preserve;
pub mod project;
pub mod repo;
pub mod review;
pub mod rewrite;
pub mod run;
pub mod sdk;
pub mod search;
pub mod shelf;
pub mod stage;
pub mod stash;
pub mod sync;
pub mod terminal;

use crate::engine::Engine;
use crate::error::RpcResult;
use serde_json::Value;
use std::sync::Arc;

/// 按命令前缀分发。`cmd` 以完整形式（如 `branch.checkout`）传给模块。
pub async fn route(eng: &Arc<Engine>, cmd: &str, args: Value) -> RpcResult {
    match cmd.split('.').next().unwrap_or_default() {
        "app" => Box::pin(app::dispatch(eng, cmd, args)).await,
        "project" => Box::pin(project::dispatch(eng, cmd, args)).await,
        "repo" => Box::pin(repo::dispatch(eng, cmd, args)).await,
        "changes" => Box::pin(changes::dispatch(eng, cmd, args)).await,
        "commit" => Box::pin(commit::dispatch(eng, cmd, args)).await,
        "stage" => Box::pin(stage::dispatch(eng, cmd, args)).await,
        "content" => Box::pin(content::dispatch(eng, cmd, args)).await,
        "ext" => Box::pin(ext::dispatch(eng, cmd, args)).await,
        "files" => Box::pin(files::dispatch(eng, cmd, args)).await,
        "http" => Box::pin(http::dispatch(eng, cmd, args)).await,
        "ide" => Box::pin(ide::dispatch(eng, cmd, args)).await,
        "lang" => Box::pin(lang::dispatch(eng, cmd, args)).await,
        "local" => Box::pin(local::dispatch(eng, cmd, args)).await,
        "log" => Box::pin(log::dispatch(eng, cmd, args)).await,
        "debug" => Box::pin(debug::dispatch(eng, cmd, args)).await,
        "diff" => Box::pin(diff::dispatch(eng, cmd, args)).await,
        "patch" => Box::pin(patch::dispatch(eng, cmd, args)).await,
        "branch" | "tag" | "remote" | "worktree" | "submodule" => Box::pin(branch::dispatch(eng, cmd, args)).await,
        "sync" => Box::pin(sync::dispatch(eng, cmd, args)).await,
        "merge" | "rebase" | "pick" | "revert" | "rewrite" => Box::pin(rewrite::dispatch(eng, cmd, args)).await,
        "conflict" => Box::pin(conflict::dispatch(eng, cmd, args)).await,
        "mcp" => Box::pin(mcp::dispatch(eng, cmd, args)).await,
        "maven" => Box::pin(run::maven::dispatch(eng, cmd, args)).await,
        "run" | "ports" => Box::pin(run::dispatch(eng, cmd, args)).await,
        "sdk" => Box::pin(sdk::dispatch(eng, cmd, args)).await,
        "search" => Box::pin(search::dispatch(eng, cmd, args)).await,
        "review" => Box::pin(review::dispatch(eng, cmd, args)).await,
        "shelf" => Box::pin(shelf::dispatch(eng, cmd, args)).await,
        "stash" => Box::pin(stash::dispatch(eng, cmd, args)).await,
        "terminal" => Box::pin(terminal::dispatch(eng, cmd, args)).await,
        "history" => Box::pin(history::dispatch(eng, cmd, args)).await,
        _ => crate::rpc::unknown(cmd),
    }
}
