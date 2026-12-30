//! 普通目录（不含任何仓库）的变化监听。仓库里的变化由 `project::watch` 负责。
use crate::engine::Engine;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use parking_lot::Mutex;
use serde_json::json;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

const DEBOUNCE: Duration = Duration::from_millis(300);
const MAX_PATHS: usize = 500;
/// 依赖与构建产物变化频繁又没人看，不值得为它们刷新界面。
const NOISY: [&str; 8] = ["node_modules", "target", "__pycache__", ".gradle", ".venv", "venv", "dist", "build"];

#[derive(Default)]
struct Pending {
    paths: BTreeSet<String>,
    all: bool,
}

struct Watch {
    stop: CancellationToken,
    _watcher: RecommendedWatcher,
}
impl Drop for Watch {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

#[derive(Default)]
struct Watches(Mutex<HashMap<String, Watch>>);

/// 使监听与当前没有仓库的项目一致。
pub fn sync(eng: &Arc<Engine>, wanted: HashMap<String, PathBuf>) {
    let w = eng.state.get::<Watches>();
    // 析构会停止系统监听，可能阻塞，移出锁外进行。
    let gone: Vec<Watch> = {
        let mut m = w.0.lock();
        let ids: Vec<String> = m.keys().filter(|k| !wanted.contains_key(*k)).cloned().collect();
        ids.iter().filter_map(|k| m.remove(k)).collect()
    };
    drop(gone);
    for (id, path) in wanted {
        if w.0.lock().contains_key(&id) {
            continue;
        }
        match start(Arc::downgrade(eng), id.clone(), &path) {
            Ok(x) => drop(w.0.lock().insert(id, x)),
            Err(e) => crate::modules::project::watch::not_watching(eng, &e),
        }
    }
}

fn start(eng: Weak<Engine>, id: String, dir: &Path) -> notify::Result<Watch> {
    let pending: Arc<(Mutex<Pending>, Notify)> = Default::default();
    let (sink, base) = (pending.clone(), dir.to_path_buf());
    let mut watcher = notify::recommended_watcher(move |ev: notify::Result<Event>| {
        let mut p = sink.0.lock();
        match ev {
            Ok(e) if matches!(e.kind, EventKind::Access(_)) => return,
            Ok(e) if !e.need_rescan() => {
                let before = p.paths.len();
                for x in &e.paths {
                    let Ok(r) = x.strip_prefix(&base) else { continue };
                    let r = r.to_string_lossy().replace('\\', "/");
                    if !r.is_empty() && !r.split('/').any(|c| NOISY.contains(&c) || c.starts_with(".peekide-tmp-")) {
                        p.paths.insert(r);
                    }
                }
                if p.paths.len() == before {
                    return;
                }
            }
            _ => p.all = true,
        }
        p.all |= p.paths.len() > MAX_PATHS;
        drop(p);
        sink.1.notify_one();
    })?;
    watcher.watch(dir, RecursiveMode::Recursive)?;
    let stop = CancellationToken::new();
    let (token, root) = (stop.clone(), dir.to_path_buf());
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = pending.1.notified() => {}
                _ = token.cancelled() => return,
            }
            tokio::time::sleep(DEBOUNCE).await;
            let p = std::mem::take(&mut *pending.0.lock());
            let Some(eng) = eng.upgrade().filter(|_| !token.is_cancelled()) else { return };
            if p.all {
                crate::modules::lang::everything_changed(&eng, &root);
            } else {
                crate::modules::lang::files_changed(&eng, &root, &p.paths.iter().cloned().collect::<Vec<_>>());
            }
            if p.all || !p.paths.is_empty() {
                eng.emit("files.changed", json!({"project": id, "root": root, "paths": if p.all { None } else { Some(p.paths) }}));
            }
        }
    });
    Ok(Watch { stop, _watcher: watcher })
}
