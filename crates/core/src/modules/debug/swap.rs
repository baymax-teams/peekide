//! 热替换：把重新编译过的类换进正在调试的程序。
use super::session::Session;
use crate::engine::Engine;
use crate::error::{Result, RpcError};
use crate::modules::run;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

#[derive(Serialize)]
pub struct Swapped {
    /// 换进去的类。
    classes: Vec<String>,
}

/// 各构建工具的编译输出目录。
const OUTPUTS: [&str; 8] = ["target/classes", "target/test-classes", "build/classes/java/main", "build/classes/java/test", "build/classes/kotlin/main", "build/classes/kotlin/test", "out/production/classes", "bin/main"];

pub async fn run(eng: &Arc<Engine>, s: &Session, build: bool) -> Result<Swapped> {
    let p = eng.project(&s.project)?;
    if build {
        if let Some(r) = &s.run {
            run::session::rebuild(eng, &p, r).await?;
        }
    }
    let since = s.swapped_at();
    let base = p.path.clone();
    let files = tokio::task::spawn_blocking(move || {
        let mut v = vec![];
        for m in run::java_modules(&base) {
            for o in OUTPUTS {
                changed(&base.join(&m).join(o), since, &mut v);
            }
        }
        v
    })
    .await
    .map_err(|e| RpcError::internal(e.to_string()))?;
    Ok(Swapped { classes: s.redefine(files).await? })
}

/// `dir` 下比 `since` 新的类文件。
fn changed(dir: &Path, since: i64, out: &mut Vec<(String, Vec<u8>)>) {
    if !dir.is_dir() {
        return;
    }
    // 有的文件系统时间只精确到两秒。
    let after = UNIX_EPOCH + Duration::from_millis((since - 2000).max(0) as u64);
    let files: Vec<PathBuf> = ignore::WalkBuilder::new(dir).standard_filters(false).build().flatten().map(|e| e.into_path()).filter(|f| f.extension().is_some_and(|e| e == "class")).collect();
    for f in files {
        if !std::fs::metadata(&f).and_then(|m| m.modified()).is_ok_and(|t| t > after) {
            continue;
        }
        let Ok(rel) = f.strip_prefix(dir) else { continue };
        let name = rel.with_extension("").to_string_lossy().replace('\\', "/");
        if let Ok(b) = std::fs::read(&f) {
            out.push((format!("L{name};"), b));
        }
    }
}
