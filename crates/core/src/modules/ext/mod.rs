//! 扩展的登记表：认识哪些语言和框架，由清单说明，主程序照着做。
//!
//! 现在只有随应用自带的；代码里不按名字区分是哪一种，见设计文档 31 第十节。
mod builtin;
pub mod manifest;

use crate::engine::{Engine, Project};
use crate::error::{RpcError, RpcResult};
use crate::modules::files::index;
use crate::rpc;
use manifest::{Debugger, LanguageServer, Manifest, ProjectKind, RunKind, SdkKind};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

pub struct Extension {
    pub manifest: Manifest,
    /// 清单里写的图标路径 → 可以直接显示的地址。
    icons: BTreeMap<String, String>,
}

static ALL: LazyLock<Vec<Extension>> = LazyLock::new(|| {
    builtin::ALL
        .iter()
        .filter_map(|b| match manifest::parse(b.manifest) {
            Ok(manifest) => {
                let icons = b.icons.iter().map(|(p, svg)| (p.to_string(), format!("data:image/svg+xml;base64,{}", crate::util::base64(svg.as_bytes())))).collect();
                Some(Extension { manifest, icons })
            }
            // 坏了一个不影响别的；测试保证自带的都是好的。
            Err(e) => {
                eprintln!("extension: {e}");
                None
            }
        })
        .collect()
});

pub fn all() -> &'static [Extension] {
    &ALL
}
/// 由清单说明的运行类型。
pub fn run_kind(kind: &str) -> Option<(&'static Manifest, &'static RunKind)> {
    all().iter().find_map(|e| Some((&e.manifest, e.manifest.runs.iter().find(|r| r.kind == kind)?)))
}

/// 这个文件里能不能用某个扩展的调试器打断点。
pub fn debugger_for(path: &str) -> Option<&'static Debugger> {
    let name = path.rsplit('/').next()?;
    all().iter().flat_map(|e| &e.manifest.debuggers).find(|d| d.files.iter().any(|f| manifest::matches(f, name)))
}

pub fn server(id: &str) -> Option<(&'static Manifest, &'static LanguageServer)> {
    all().iter().find_map(|e| Some((&e.manifest, e.manifest.servers.iter().find(|s| s.id == id)?)))
}
/// 这个文件归哪个语言服务器管。
pub fn server_for(path: &Path) -> Option<&'static LanguageServer> {
    let name = path.file_name()?.to_str()?;
    all().iter().flat_map(|e| &e.manifest.servers).find(|s| s.files.iter().any(|f| manifest::matches(f, name)))
}

/// 由清单说明的 SDK。
pub fn sdk_kind(id: &str) -> Option<&'static SdkKind> {
    all().iter().find_map(|e| e.manifest.sdks.iter().find(|s| s.id == id))
}
/// 这些子项目用到哪几种 SDK。
pub fn sdks_of(found: &[Found]) -> Vec<&'static str> {
    let mut out = vec![];
    for m in all().iter().map(|e| &e.manifest) {
        for r in m.runs.iter().filter(|r| found.iter().any(|f| Some(f.kind) == r.project.as_deref())) {
            if let Some(p) = m.programs.get(&r.program).filter(|p| !out.contains(&p.sdk.as_str())) {
                out.push(&p.sdk);
            }
        }
    }
    out
}

/// 在项目里认出的一个子项目。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Found {
    /// 清单里 `projects` 的编号。
    pub kind: &'static str,
    /// 相对项目目录，`/` 分隔；就是项目目录时为空串。不在项目目录里的仓库是绝对路径。
    pub dir: String,
    pub name: String,
    #[serde(skip)]
    pub path: PathBuf,
}

const MAX_SIZE: u64 = 512 * 1024;
const MAX_FOUND: usize = 200;

/// 认出项目里有哪些框架的工程，只读文件。阻塞，请在 `spawn_blocking` 里调用。
pub fn projects(p: &Project) -> Vec<Found> {
    let mut out: Vec<Found> = vec![];
    let kinds = all().iter().flat_map(|e| &e.manifest.projects);
    for kind in kinds {
        let files = index::files(p, Duration::from_secs(5));
        out.extend(files.named(&kind.file).filter_map(|f| found(kind, f, &p.path)).take(MAX_FOUND));
    }
    out.sort_by(|a, b| a.dir.cmp(&b.dir));
    out
}

/// 这个目录是不是清单里的某种工程。
pub fn at(kind: &str, dir: &Path, project: &Path) -> Option<Found> {
    let kind = all().iter().flat_map(|e| &e.manifest.projects).find(|k| k.id == kind)?;
    found(kind, &dir.join(&kind.file), project)
}

fn found(kind: &'static ProjectKind, file: &Path, project: &Path) -> Option<Found> {
    // 文件表按小写查，这里要一模一样。
    if file.file_name()? != kind.file.as_str() || std::fs::metadata(file).ok()?.len() > MAX_SIZE {
        return None;
    }
    let text = crate::util::decode_text(&std::fs::read(file).ok()?).text;
    let find = |r: &Option<String>| r.as_deref().and_then(|r| regex::Regex::new(r).ok()).map(|r| r.captures(&text));
    if let Some(None) = find(&kind.contains) {
        return None;
    }
    let path = file.parent()?.to_path_buf();
    let title = find(&kind.title).flatten().and_then(|c| Some(c.get(1)?.as_str().to_string()));
    let name = title.unwrap_or_else(|| path.file_name().unwrap_or_default().to_string_lossy().into_owned());
    Some(Found { kind: &kind.id, dir: path.strip_prefix(project).unwrap_or(&path).to_string_lossy().replace('\\', "/"), name, path })
}

pub async fn dispatch(eng: &Arc<Engine>, cmd: &str, a: Value) -> RpcResult {
    match cmd {
        "ext.list" => {
            #[derive(Deserialize)]
            struct A {
                #[serde(default)]
                project: Option<String>,
            }
            let a: A = rpc::args(a)?;
            let found = match a.project {
                Some(id) => {
                    let p = eng.project(&id)?;
                    tokio::task::spawn_blocking(move || projects(&p)).await.map_err(|e| RpcError::internal(e.to_string()))?
                }
                None => vec![],
            };
            Ok(json!({"extensions": all().iter().map(shown).collect::<Vec<_>>(), "projects": found}))
        }
        _ => rpc::unknown(cmd),
    }
}

/// 界面要用的部分。命令怎么拼、要往程序里写什么，留在后端。
fn shown(e: &Extension) -> Value {
    let m = &e.manifest;
    json!({
        "id": m.id, "version": m.version, "name": m.name, "description": m.description, "skipped": m.skipped, "icons": e.icons, "files": m.files, "runs": m.runs,
        "projects": m.projects.iter().map(|p| json!({"id": p.id, "name": p.name, "icon": p.icon})).collect::<Vec<_>>(),
        "sdks": m.sdks.iter().map(|s| json!({"id": s.id, "name": s.name, "icon": s.icon})).collect::<Vec<_>>(),
        "debuggers": m.debuggers.iter().map(|d| json!({"id": d.id, "name": d.name, "files": d.files})).collect::<Vec<_>>(),
        "servers": m.servers.iter().map(|s| json!({"id": s.id, "name": s.name, "files": s.files, "about": s.about})).collect::<Vec<_>>(),
        "tests": m.tests.iter().map(|t| json!({"files": t.files, "project": t.project, "run": t.run})).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 自带的清单和别人写的一样检查；写坏了要在这里发现，不能等用户发现少了东西。
    #[test]
    fn built_in_manifests_are_valid() {
        assert_eq!(all().len(), builtin::ALL.len());
        for e in all() {
            let m = &e.manifest;
            assert!(m.skipped.is_empty(), "{:?}", m.skipped);
            let icons = m.files.iter().map(|f| &f.icon).chain(m.projects.iter().map(|p| &p.icon)).chain(m.sdks.iter().map(|s| &s.icon)).chain(m.runs.iter().map(|r| &r.icon));
            for i in icons.flatten() {
                assert!(e.icons.contains_key(i), "{i}");
            }
        }
    }

    /// 支持哪种框架只写在清单里。这里搜到了，就是有人在主程序里按名字写了特例。
    #[test]
    fn frameworks_are_not_named_in_the_code() {
        let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        // 拼出来，免得搜到自己。
        let words = [["flut", "ter"].concat(), ["pub", "spec"].concat(), ["\"a", "db\""].concat()];
        let mut bad = vec![];
        for dir in ["src", "crates/core/src", "crates/server/src", "src-tauri/src"] {
            for f in ignore::WalkBuilder::new(top.join(dir)).build().flatten().filter(|f| f.file_type().is_some_and(|t| t.is_file())) {
                let path = f.path().to_string_lossy().replace('\\', "/");
                if path.contains("/ext/builtin/") || path.contains(".test.") {
                    continue;
                }
                let text = std::fs::read_to_string(f.path()).unwrap_or_default().to_lowercase();
                // 只看代码；文件类型的清单等现成数据里可以有。
                bad.extend(words.iter().filter(|w| text.contains(*w)).map(|w| format!("{path}: {w}")));
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }
}
