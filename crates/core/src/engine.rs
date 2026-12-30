//! 引擎：全局状态、事件、写锁、任务、与前端的交互请求。
use crate::askpass::SecretCache;
use crate::console::Console;
use crate::error::{Result, RpcError};
use crate::events::{AppEvent, EventSink};
use crate::helper::Helper;
use crate::settings::SettingsStore;
use crate::types::{RepoChangeKind, RepoChanged};
use parking_lot::{Mutex, RwLock};
use serde_json::{json, Value};
use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::{broadcast, oneshot, OwnedMutexGuard};
use tokio_util::sync::CancellationToken;

pub struct EngineOptions {
    /// 应用数据目录（设置、最近项目、搁置等）。
    pub data_dir: PathBuf,
    /// 作为 GIT_ASKPASS / GIT_EDITOR 被 git 启动的可执行文件。
    pub helper_exe: PathBuf,
    pub sink: EventSink,
}

/// 按类型存取的模块私有状态，避免各模块改动共享结构体。
#[derive(Default)]
pub struct StateMap(RwLock<HashMap<TypeId, Arc<dyn Any + Send + Sync>>>);

impl StateMap {
    pub fn get<T: Default + Send + Sync + 'static>(&self) -> Arc<T> {
        let id = TypeId::of::<T>();
        if let Some(v) = self.0.read().get(&id) {
            return v.clone().downcast::<T>().expect("state type");
        }
        let mut w = self.0.write();
        w.entry(id).or_insert_with(|| Arc::new(T::default())).clone().downcast::<T>().expect("state type")
    }
}

/// 一个打开的项目（对应一个窗口），可包含多个 git 根。
pub struct Project {
    pub id: String,
    pub path: PathBuf,
    pub name: String,
    pub roots: RwLock<Vec<PathBuf>>,
    pub data_dir: PathBuf,
    pub state: StateMap,
}

/// 一个仓库的锁。`op` 归整个操作所有；`files` 平时跟着它，只在操作不碰工作区的那一段让出来。
#[derive(Default)]
struct RepoLock {
    op: Arc<tokio::sync::Mutex<()>>,
    files: Arc<tokio::sync::Mutex<()>>,
    held: Mutex<Option<OwnedMutexGuard<()>>>,
}

/// 仓库写锁，丢弃时释放。
pub struct WriteGuard {
    lock: Arc<RepoLock>,
    _op: OwnedMutexGuard<()>,
}
impl Drop for WriteGuard {
    fn drop(&mut self) {
        self.lock.held.lock().take();
    }
}

pub struct Engine {
    sink: EventSink,
    pub data_dir: PathBuf,
    pub console: Console,
    pub helper: Helper,
    pub secrets: SecretCache,
    pub settings: SettingsStore,
    pub projects: RwLock<HashMap<String, Arc<Project>>>,
    pub state: StateMap,
    tasks: Mutex<HashMap<String, CancellationToken>>,
    /// 未应答的交互：应答通道与事件内容。
    interactions: Mutex<HashMap<String, (oneshot::Sender<Value>, Value)>>,
    locks: Mutex<HashMap<PathBuf, Arc<RepoLock>>>,
    /// 仓库变化的内部广播，模块据此失效缓存。
    pub repo_changes: broadcast::Sender<RepoChanged>,
    detected_git: once_cell::sync::OnceCell<PathBuf>,
}

impl Engine {
    pub async fn new(opts: EngineOptions) -> Result<Arc<Self>> {
        std::fs::create_dir_all(&opts.data_dir)?;
        // 里面有 MCP 的口令、本地历史的内容：同一台机器上的别人不能看。改不了（不是自己的目录）就保持原样。
        #[cfg(unix)]
        let _ = std::fs::set_permissions(&opts.data_dir, std::os::unix::fs::PermissionsExt::from_mode(0o700));
        crate::platform::allow_interrupt();
        let eng = Arc::new(Self {
            console: Console::new(opts.sink.clone()),
            sink: opts.sink,
            helper: Helper::new(opts.helper_exe),
            secrets: SecretCache::default(),
            settings: SettingsStore::load(opts.data_dir.join("settings.json")),
            data_dir: opts.data_dir,
            projects: Default::default(),
            state: StateMap::default(),
            tasks: Default::default(),
            interactions: Default::default(),
            locks: Default::default(),
            repo_changes: broadcast::channel(1024).0,
            detected_git: Default::default(),
        });
        Helper::start(&eng).await?;
        crate::modules::mcp::init(&eng).await;
        Ok(eng)
    }

    pub fn emit(&self, name: &str, payload: Value) {
        (self.sink)(AppEvent { name: name.to_string(), payload });
    }

    pub fn git_executable(&self) -> PathBuf {
        let configured = self.settings.get().git.executable;
        if !configured.trim().is_empty() {
            return crate::platform::resolve_git(Path::new(configured.trim()));
        }
        if let Some(p) = self.detected_git.get() {
            return p.clone();
        }
        let p = crate::platform::detect_git();
        // 没找到时不缓存，用户装好 git 后无需重启应用。
        if p.is_absolute() {
            let _ = self.detected_git.set(p.clone());
        }
        p
    }

    pub fn project(&self, id: &str) -> Result<Arc<Project>> {
        self.projects.read().get(id).cloned().ok_or_else(|| RpcError::not_found(format!("Unknown project {id}")))
    }

    /// 包含该仓库根的项目（同一仓库可能在多个窗口打开）。
    pub fn projects_of_root(&self, root: &Path) -> Vec<Arc<Project>> {
        self.projects.read().values().filter(|p| p.roots.read().iter().any(|r| r == root)).cloned().collect()
    }

    /// 登记一个已打开的项目；`project.open` 与测试共用。同一路径重复打开返回已有实例。
    pub fn register_project(&self, path: &Path, roots: Vec<PathBuf>) -> Arc<Project> {
        let id = crate::util::sha1_hex(path.to_string_lossy().as_bytes())[..16].to_string();
        let mut w = self.projects.write();
        if let Some(p) = w.get(&id) {
            *p.roots.write() = roots;
            return p.clone();
        }
        let p = Arc::new(Project {
            name: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string_lossy().into_owned()),
            data_dir: self.data_dir.join("projects").join(&id),
            path: path.to_path_buf(),
            roots: RwLock::new(roots),
            state: StateMap::default(),
            id: id.clone(),
        });
        w.insert(id, p.clone());
        p
    }

    /// 仓库发生变化时调用：写操作完成后由各模块调用，外部变化由文件监听调用。
    /// 先通知内部缓存失效，再向前端广播 `repo.changed`。
    pub fn notify_repo_changed(&self, root: &Path, kinds: &[RepoChangeKind], paths: Option<Vec<String>>) {
        if let Some(p) = &paths {
            crate::modules::lang::files_changed(self, root, p);
        }
        // 界面据此只重读变了的文件；太多时不如全部重读。
        let few = paths.as_ref().filter(|p| p.len() <= 200).cloned();
        let _ = self.repo_changes.send(RepoChanged { root: root.to_path_buf(), kinds: kinds.to_vec(), paths });
        for p in self.projects_of_root(root) {
            self.emit("repo.changed", json!({"project": p.id, "root": root, "kinds": kinds, "paths": few}));
        }
    }

    /// 没有仓库的项目收不到 `repo.changed`，由这里通知文件变化。
    pub fn notify_files_changed(&self, root: &Path, paths: &[String]) {
        crate::modules::lang::files_changed(self, root, paths);
        for p in self.projects.read().values().filter(|p| p.path == root && !p.roots.read().iter().any(|r| r == root)) {
            self.emit("files.changed", json!({"project": p.id, "root": root, "paths": paths}));
        }
    }

    /// 项目里若干文件的内容或增删有变化，不论所在的根是不是仓库。
    pub fn notify_worktree(&self, p: &Project, root: &Path, paths: Vec<String>) {
        if paths.is_empty() {
            return;
        }
        if p.roots.read().iter().any(|r| r == root) {
            self.notify_repo_changed(root, &[RepoChangeKind::Worktree, RepoChangeKind::Index], Some(paths));
        } else {
            self.notify_files_changed(root, &paths);
        }
    }

    /// 是否有写操作正在进行；文件监听据此推迟刷新，避免中间态闪烁。
    pub fn is_write_locked(&self, root: &Path) -> bool {
        self.locks.lock().get(root).map(|l| l.op.try_lock().is_err()).unwrap_or(false)
    }

    /// 仓库写锁。只允许在 rpc 处理函数的最外层获取一次；内部辅助函数不要再次获取，否则死锁。
    ///
    /// 排队期间任务被取消时返回 canceled；锁空闲时即使已取消也照常取得，由后续的 git 命令报告取消。
    pub async fn write_lock(&self, root: &Path) -> Result<WriteGuard> {
        let l = self.locks.lock().entry(root.to_path_buf()).or_default().clone();
        let cancel = crate::task::current().cancel;
        let both = async {
            let op = l.op.clone().lock_owned().await;
            let files = l.files.clone().lock_owned().await;
            *l.held.lock() = Some(files);
            WriteGuard { lock: l.clone(), _op: op }
        };
        tokio::select! {
            biased;
            g = both => Ok(g),
            _ = cancel.cancelled() => Err(RpcError::canceled()),
        }
    }

    /// 只保存一个文件时用：不必等仓库里不碰文件的操作（联网、钩子），见 [`Engine::leaving_files`]。
    pub async fn file_lock(&self, root: &Path) -> Result<OwnedMutexGuard<()>> {
        let l = self.locks.lock().entry(root.to_path_buf()).or_default().clone();
        let cancel = crate::task::current().cancel;
        tokio::select! {
            biased;
            g = l.files.clone().lock_owned() => Ok(g),
            _ = cancel.cancelled() => Err(RpcError::canceled()),
        }
    }

    /// 持有 [`Engine::write_lock`] 期间执行一条主要在等网络或钩子的 git 命令：允许编辑器同时保存文件。
    /// 命令真要写工作区时会先核对文件有没有变，与用户在别的编辑器里保存是同一回事。
    pub async fn leaving_files<F: std::future::Future>(&self, root: &Path, f: F) -> F::Output {
        let l = self.locks.lock().get(root).cloned();
        let Some(l) = l.filter(|l| l.held.lock().take().is_some()) else { return f.await };
        let r = f.await;
        let files = l.files.clone().lock_owned().await;
        *l.held.lock() = Some(files);
        r
    }

    pub fn begin_task(&self, id: &str) -> CancellationToken {
        let t = CancellationToken::new();
        self.tasks.lock().insert(id.to_string(), t.clone());
        t
    }
    pub fn end_task(&self, id: &str) {
        self.tasks.lock().remove(id);
    }
    pub fn cancel_task(&self, id: &str) -> bool {
        self.tasks.lock().get(id).map(|t| t.cancel()).is_some()
    }
    /// 应用退出前调用：取消进行中的任务并等 git 子进程结束，否则它们会成为孤儿继续运行；
    /// 不能取消的写操作（回滚、恢复搁置、保存文件……）等它们做完，免得停在半途。
    pub async fn shutdown(&self) {
        crate::modules::terminal::close(self, None);
        crate::modules::lang::shutdown(self).await;
        crate::modules::debug::shutdown(self).await;
        crate::modules::run::session::shutdown(self).await;
        self.tasks.lock().values().for_each(|t| t.cancel());
        // 中断后强杀与清理最多需要数秒，见 ProcessTree::terminate。
        for _ in 0..160 {
            if self.tasks.lock().is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        self.settle(std::time::Duration::from_secs(30)).await;
    }

    /// 等所有仓库的写操作结束。拿到的锁一直留着，之后不会再有新的写操作开始。
    async fn settle(&self, limit: std::time::Duration) {
        // 等人回答的操作不会自己结束。
        self.interactions.lock().clear();
        let locks: Vec<_> = self.locks.lock().values().cloned().collect();
        let _ = tokio::time::timeout(limit, async {
            for l in locks {
                std::mem::forget(l.op.clone().lock_owned().await);
                std::mem::forget(l.files.clone().lock_owned().await);
            }
        })
        .await;
    }

    /// 向前端发起交互（凭据、编辑提交消息等）并等待 `app.respond`。
    /// 前端以 `null` 应答表示用户取消。
    pub async fn interact(&self, kind: &str, payload: Value) -> Result<Value> {
        let id = crate::util::random_id();
        let (tx, rx) = oneshot::channel();
        let event = json!({"id": id, "kind": kind, "payload": payload});
        self.interactions.lock().insert(id.clone(), (tx, event.clone()));
        self.emit("interaction", event);
        let ctx = crate::task::current();
        let res = tokio::select! {
            r = rx => r.ok().filter(|v| !v.is_null()).ok_or_else(RpcError::canceled),
            _ = ctx.cancel.cancelled() => Err(RpcError::canceled()),
        };
        if res.is_err() {
            self.interactions.lock().remove(&id);
        }
        // 已应答也要通知：其他窗口可能还显示着同一个对话框。
        self.emit("interaction.closed", json!({"id": id}));
        res
    }

    /// 未应答的交互。发出请求时可能没有任何窗口，之后打开的窗口靠它补上。
    pub fn pending_interactions(&self) -> Vec<Value> {
        self.interactions.lock().values().map(|(_, e)| e.clone()).collect()
    }

    pub fn respond(&self, id: &str, value: Value) -> bool {
        match self.interactions.lock().remove(id) {
            Some((tx, _)) => tx.send(value).is_ok(),
            None => false,
        }
    }
}
