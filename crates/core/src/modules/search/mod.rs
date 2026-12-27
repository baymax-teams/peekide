//! 全局搜索与替换、按名打开文件、按名跳到定义、大纲。
use crate::engine::{Engine, Project};
use crate::error::{RpcError, RpcResult};
use crate::modules::files::index::{self, Owner};
use crate::rpc;
use crate::types::FileId;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

pub mod fuzzy;
pub mod resolve;
pub mod symbols;
pub mod text;

use fuzzy::Pattern;
use symbols::{Lang, Symbol};

const LIMIT: usize = 5000;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TextArgs {
    project: String,
    query: text::Query,
    limit: Option<usize>,
    replacement: Option<String>,
}
#[derive(Deserialize)]
struct ReplaceArgs {
    project: String,
    query: text::Query,
    replacement: String,
    files: Vec<text::ReplaceFile>,
}
#[derive(Deserialize)]
struct NameArgs {
    project: String,
    query: String,
    limit: Option<usize>,
    /// 只找类型（类、接口等）。
    #[serde(default)]
    types: bool,
}
#[derive(Deserialize)]
struct DefinitionArgs {
    project: String,
    name: String,
    /// 从哪个文件发起；同一文件、同一语言、相近目录的排在前面。
    file: FileId,
    /// `userService.save` 中的 `userService`。
    qualifier: Option<String>,
    /// 编辑器里现在的内容与光标位置；给出时先按类型推断。
    text: Option<String>,
    #[serde(default)]
    line: usize,
    #[serde(default)]
    column: usize,
}
#[derive(Deserialize)]
struct CompleteArgs {
    project: String,
    file: FileId,
    text: String,
    line: usize,
    column: usize,
}
#[derive(Serialize)]
struct Completion {
    name: String,
    kind: symbols::Kind,
    detail: String,
    owner: String,
}
#[derive(Deserialize)]
struct OutlineArgs {
    path: String,
    text: String,
}

#[derive(Serialize)]
struct FileHit {
    #[serde(flatten)]
    file: FileId,
    score: i32,
    /// 命中的字符位置；`inPath` 为真时针对整个路径，否则针对文件名。
    positions: Vec<u32>,
    #[serde(rename = "inPath", skip_serializing_if = "std::ops::Not::not")]
    in_path: bool,
}
#[derive(Serialize)]
struct SymbolHit {
    file: FileId,
    #[serde(flatten)]
    symbol: Symbol,
    score: i32,
    positions: Vec<u32>,
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> crate::error::Result<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| RpcError::internal(e.to_string()))
}

pub async fn dispatch(eng: &Arc<Engine>, cmd: &str, a: Value) -> RpcResult {
    match cmd {
        "search.text" => {
            let a: TextArgs = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            let cancel = crate::task::current().cancel;
            rpc::ok(blocking(move || text::search(&p, &a.query, a.limit.unwrap_or(LIMIT), a.replacement.as_deref(), &cancel)).await??)
        }
        "search.replace" => {
            let a: ReplaceArgs = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            rpc::ok(text::replace(eng, &p, &a.query, &a.replacement, a.files).await?)
        }
        "search.files" => {
            let a: NameArgs = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            rpc::ok(blocking(move || files(&p, &a.query, a.limit.unwrap_or(100))).await?)
        }
        "search.symbols" => {
            let a: NameArgs = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            rpc::ok(blocking(move || find_symbols(&p, &a.query, a.limit.unwrap_or(100), a.types)).await?)
        }
        "search.definition" => {
            let a: DefinitionArgs = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            rpc::ok(blocking(move || definition(&p, &a)).await?)
        }
        // 点号后面能写的成员；推不出类型时为空。
        "search.complete" => {
            let a: CompleteArgs = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            let path = crate::util::join_repo_path(&a.file.root, &a.file.path)?;
            let list = blocking(move || resolve::Resolver::new(&p, path, &a.text).and_then(|r| r.complete(a.line, a.column)).unwrap_or_default()).await?;
            rpc::ok(list.into_iter().map(|m| Completion { name: m.name, kind: m.kind, detail: m.detail, owner: m.owner }).collect::<Vec<_>>())
        }
        "search.outline" => {
            let a: OutlineArgs = rpc::args(a)?;
            rpc::ok(blocking(move || Lang::of(Path::new(&a.path)).map(|l| symbols::parse(&crate::util::to_lf(&a.text), l)).unwrap_or_default()).await?)
        }
        _ => rpc::unknown(cmd),
    }
}

/// 只保留最好的 `limit` 个；同分时短的、靠前的优先。
fn top<T>(mut v: Vec<(i32, usize, T)>, limit: usize) -> Vec<T> {
    v.sort_by(|a, b| (b.0, a.1).cmp(&(a.0, b.1)));
    v.truncate(limit);
    v.into_iter().map(|x| x.2).collect()
}

fn files(p: &Project, query: &str, limit: usize) -> Vec<FileHit> {
    let pat = Pattern::new(query);
    if pat.is_empty() {
        return vec![];
    }
    let owner = Owner::new(p);
    let list = index::files(p, Duration::from_secs(5));
    let mut v = vec![];
    for f in &list.files {
        let name = f.file_name().unwrap_or_default().to_string_lossy();
        let by_name = if pat.has_slash() { None } else { pat.matches(&name) };
        let (hit, in_path) = match by_name {
            Some(h) => (h, false),
            None => {
                let Some(id) = owner.file_id(f) else { continue };
                let Some(mut h) = pat.matches(&id.path) else { continue };
                // 靠目录名凑出来的排在文件名命中的后面。
                if !pat.has_slash() {
                    h.score -= 60;
                }
                (h, true)
            }
        };
        if let Some(file) = owner.file_id(f) {
            v.push((hit.score, file.path.len(), FileHit { file, score: hit.score, positions: hit.positions, in_path }));
        }
    }
    top(v, limit)
}

fn find_symbols(p: &Project, query: &str, limit: usize, types: bool) -> Vec<SymbolHit> {
    // `OrderService.find`：前半段限定所在的类。
    let (owner_pat, name) = match query.rsplit_once(['.', '#', ':']) {
        Some((o, n)) if !n.trim().is_empty() => (Some(Pattern::new(o.trim_end_matches(':'))).filter(|p| !p.is_empty()), n),
        _ => (None, query),
    };
    let pat = Pattern::new(name);
    if pat.is_empty() {
        return vec![];
    }
    let owner = Owner::new(p);
    let index = symbols::all(p);
    let mut v = vec![];
    for (path, (_, _, list)) in index.iter() {
        for s in list.iter().filter(|s| !types || s.kind.is_type()) {
            let Some(h) = pat.matches(&s.name) else { continue };
            let extra = match &owner_pat {
                Some(o) => match s.container.as_deref().and_then(|c| o.matches(c)) {
                    Some(h) => h.score / 2,
                    None => continue,
                },
                None => 0,
            };
            let score = h.score + extra + if s.kind.is_type() { 6 } else { 0 };
            v.push((score, path.as_os_str().len(), (path, s, h)));
        }
    }
    top(v, limit).into_iter().filter_map(|(path, s, h)| Some(SymbolHit { file: owner.file_id(path)?, symbol: s.clone(), score: h.score, positions: h.positions })).collect()
}

/// 能推出类型时只给那一处；否则列出名字完全相同的定义，最可能的在前。
fn definition(p: &Project, a: &DefinitionArgs) -> Vec<SymbolHit> {
    let owner = Owner::new(p);
    let typed = a.text.as_ref().and_then(|t| {
        let path = crate::util::join_repo_path(&a.file.root, &a.file.path).ok()?;
        resolve::Resolver::new(p, path, t)?.definition(&a.name, a.line, a.column)?.pop()
    });
    if let Some(m) = typed {
        if let Some(file) = owner.file_id(&m.path) {
            let symbol = Symbol { name: a.name.clone(), kind: m.kind, line: m.line, column: m.column, container: Some(m.owner).filter(|o| !o.is_empty()), depth: 0 };
            return vec![SymbolHit { file, symbol, score: 200, positions: vec![] }];
        }
    }
    let lang = Lang::of(Path::new(&a.file.path));
    let near = |f: &FileId| f.path.split('/').zip(a.file.path.split('/')).take_while(|(x, y)| x == y).count() as i32;
    let qualifier = a.qualifier.as_deref().map(str::to_lowercase);
    let mut v = vec![];
    for (path, (_, _, list)) in symbols::all(p).iter() {
        for s in list.iter().filter(|s| s.name == a.name) {
            let Some(file) = owner.file_id(path) else { continue };
            let mut score = near(&file).min(10);
            if file == a.file {
                score += 30;
            }
            if Lang::of(path) == lang {
                score += 40;
            } else if Lang::of(path) == Some(Lang::Mapper) {
                // Java 接口里点方法名：接口自己的定义在前，映射语句随后。
                score += 20;
            }
            if s.kind.is_type() {
                score += 5;
            }
            if let (Some(q), Some(c)) = (&qualifier, &s.container) {
                let c = c.to_lowercase();
                if c == *q {
                    score += 60;
                } else if c.starts_with(q.as_str()) || c.trim_end_matches("impl") == *q {
                    score += 30;
                }
            }
            v.push((score, file.path.len(), SymbolHit { file, symbol: s.clone(), score, positions: vec![] }));
        }
    }
    top(v, 50)
}
