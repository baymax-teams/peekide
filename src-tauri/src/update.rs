//! 应用自身的更新：查有没有新版本、下载并核对签名、退出时安装。
//!
//! 安装放在所有窗口关闭、后台工作收尾之后：Windows 的安装程序会立即结束本进程，不能让它打断写操作或留下孤儿进程。
use crate::download;
use serde::Serialize;
use peekide_core::RpcError;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_updater::{Update, UpdaterExt};
use tokio::sync::Notify;

/// 更新失败后重新启动自己时，用它把原因带给新进程。
const FAILED: &str = "PEEKIDE_UPDATE_FAILED";
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);
/// 查询也会碰上断线，隔一会儿再问，总共问这么多次。
const CHECK_TRIES: u32 = 3;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Release {
    version: String,
    notes: String,
    date: Option<String>,
}

#[derive(Clone, Default, Serialize)]
#[serde(tag = "phase", rename_all = "camelCase")]
pub enum Status {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available { release: Release },
    #[serde(rename_all = "camelCase")]
    Downloading {
        release: Release,
        received: u64,
        total: Option<u64>,
        /// 连接断了，正在自动重试。
        waiting: bool,
    },
    /// 已下载并核对过签名，等待重新启动。
    Ready { release: Release },
    Failed {
        message: String,
        release: Option<Release>,
        /// 已下载的部分还在，重试时接着下。
        kept: bool,
    },
}

#[derive(Default)]
struct Inner {
    status: Status,
    update: Option<Update>,
    bytes: Option<Vec<u8>>,
    /// 用户上一次安装失败的原因，只报告一次。
    failed_install: Option<String>,
}

pub struct Updates {
    inner: std::sync::Mutex<Inner>,
    cancel: Notify,
    install_on_exit: AtomicBool,
}

impl Updates {
    pub fn new() -> Self {
        let failed_install = std::env::var(FAILED).ok();
        // 不能传给本程序启动的 git、终端等。
        std::env::remove_var(FAILED);
        Self { inner: std::sync::Mutex::new(Inner { failed_install, ..Default::default() }), cancel: Notify::new(), install_on_exit: AtomicBool::new(false) }
    }
    fn status(&self) -> Status {
        self.inner.lock().unwrap().status.clone()
    }
    fn set(&self, app: &AppHandle, status: Status) -> Status {
        self.inner.lock().unwrap().status = status.clone();
        let _ = app.emit("update-changed", &status);
        status
    }
    /// 用户取消了退出，或某个窗口拒绝关闭。
    pub fn cancel_install(&self) {
        self.install_on_exit.store(false, Ordering::SeqCst);
    }
}

fn error(e: impl std::fmt::Display) -> RpcError {
    RpcError::new("update", e.to_string())
}

#[tauri::command]
pub fn update_status(state: State<'_, Updates>) -> Status {
    let mut s = state.inner.lock().unwrap();
    if let Some(message) = s.failed_install.take() {
        s.status = Status::Failed { message, release: None, kept: false };
    }
    s.status.clone()
}

/// 联网查询。已经在下载或已下载完时原样返回，不打断。
#[tauri::command]
pub async fn update_check(app: AppHandle, state: State<'_, Updates>) -> Result<Status, RpcError> {
    {
        let mut s = state.inner.lock().unwrap();
        if matches!(s.status, Status::Checking | Status::Downloading { .. } | Status::Ready { .. }) {
            return Ok(s.status.clone());
        }
        s.status = Status::Checking;
    }
    let _ = app.emit("update-changed", Status::Checking);
    let found = async {
        let updater = app.updater_builder().build().map_err(|e| e.to_string())?;
        let mut tries = 0;
        loop {
            let r = tokio::time::timeout(CHECK_TIMEOUT, updater.check()).await.map_err(|_| "timed out".to_string()).and_then(|r| r.map_err(|e| e.to_string()));
            tries += 1;
            if r.is_ok() || tries == CHECK_TRIES {
                return r;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }
    .await;
    if let (Ok(u), Ok(d)) = (&found, dir(&app)) {
        download::clean(&d, u.as_ref().map(|u| download::part_file(&d, u)).as_deref());
    }
    Ok(match found {
        Ok(Some(u)) => {
            let release = Release { version: u.version.clone(), notes: u.body.clone().unwrap_or_default(), date: u.date.map(|d| d.to_string()) };
            state.inner.lock().unwrap().update = Some(u);
            state.set(&app, Status::Available { release })
        }
        Ok(None) => state.set(&app, Status::UpToDate),
        Err(message) => state.set(&app, Status::Failed { message, release: None, kept: false }),
    })
}

/// 开始下载后立即返回，进度通过 `update-changed` 事件给出。
#[tauri::command]
pub fn update_download(app: AppHandle, state: State<'_, Updates>) -> Result<(), RpcError> {
    let (update, release) = {
        let mut s = state.inner.lock().unwrap();
        if matches!(s.status, Status::Downloading { .. } | Status::Ready { .. }) {
            return Ok(());
        }
        let u = s.update.clone().ok_or_else(|| error("no update to download"))?;
        let release = Release { version: u.version.clone(), notes: u.body.clone().unwrap_or_default(), date: u.date.map(|d| d.to_string()) };
        s.status = Status::Downloading { release: release.clone(), received: 0, total: None, waiting: false };
        (u, release)
    };
    let _ = app.emit("update-changed", state.status());
    tauri::async_runtime::spawn(download(app, update, release));
    Ok(())
}

/// 没下完的留在这里，断线、停止、重开应用之后都从断点接着下。
fn dir(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    let base = match &app.state::<crate::Isolated>().data_dir {
        Some(d) => d.clone(),
        None => app.path().app_data_dir().map_err(|e| e.to_string())?,
    };
    Ok(base.join("updates"))
}

async fn package(app: &AppHandle, update: &Update, release: &Release) -> Result<Vec<u8>, String> {
    let state = app.state::<Updates>();
    let part = download::part_file(&dir(app)?, update);
    let client = reqwest::Client::builder().user_agent("PeekIDE").build().map_err(|e| e.to_string())?;
    let mut again = false;
    loop {
        let mut shown: Option<(Instant, bool)> = None;
        download::fetch(&client, update.download_url.as_str(), &part, |p| {
            if shown.is_none_or(|(at, waiting)| waiting != p.waiting || at.elapsed() > Duration::from_millis(150)) {
                shown = Some((Instant::now(), p.waiting));
                state.set(app, Status::Downloading { release: release.clone(), received: p.received, total: p.total, waiting: p.waiting });
            }
        })
        .await?;
        let bytes = tokio::fs::read(&part).await.map_err(|e| e.to_string())?;
        match update.verify(&bytes) {
            Ok(()) => return Ok(bytes),
            Err(e) => {
                // 接起来的内容不对，留着它以后每次都会失败。
                let _ = std::fs::remove_file(&part);
                if std::mem::replace(&mut again, true) {
                    return Err(e.to_string());
                }
            }
        }
    }
}

async fn download(app: AppHandle, update: Update, release: Release) {
    let state = app.state::<Updates>();
    let result = tokio::select! {
        r = package(&app, &update, &release) => r,
        _ = state.cancel.notified() => {
            state.set(&app, Status::Available { release });
            return;
        }
    };
    match result {
        Ok(bytes) => {
            state.inner.lock().unwrap().bytes = Some(bytes);
            state.set(&app, Status::Ready { release });
        }
        Err(message) => {
            crate::logfile::write(&format!("update: {message}"));
            let kept = dir(&app).is_ok_and(|d| std::fs::metadata(download::part_file(&d, &update)).is_ok_and(|m| m.len() > 0));
            state.set(&app, Status::Failed { message, release: Some(release), kept });
        }
    }
}

#[tauri::command]
pub fn update_cancel(state: State<'_, Updates>) {
    if matches!(state.status(), Status::Downloading { .. }) {
        state.cancel.notify_waiters();
    }
}

/// 登记“退出时安装”，然后走正常的退出流程：每个窗口仍有机会处理未保存的内容。
#[tauri::command]
pub fn update_install(app: AppHandle, state: State<'_, Updates>, windows: State<'_, crate::Windows>) -> Result<(), RpcError> {
    if state.inner.lock().unwrap().bytes.is_none() {
        return Err(error("the update has not been downloaded"));
    }
    state.install_on_exit.store(true, Ordering::SeqCst);
    crate::quit(&app, &windows);
    Ok(())
}

fn install(_app: &AppHandle, update: &Update, bytes: Vec<u8>) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    if let Some(done) = install_rpm(&bytes, &dir(_app)?, "pkexec") {
        return done;
    }
    update.install(bytes).map_err(|e| e.to_string())
}

/// 新版 Fedora 的 rpm 不装没有 rpm 签名的包，更新插件用的 `rpm -U` 会被拒绝。
/// 安装包下载后已经用应用自己的密钥核对过，这里让 rpm 不必再要它那一种签名。
/// 不是 rpm 包，或者没有 pkexec（`elevate`）可用，返回 None，仍由插件来装。
#[cfg(target_os = "linux")]
fn install_rpm(bytes: &[u8], dir: &std::path::Path, elevate: &str) -> Option<Result<(), String>> {
    if !bytes.starts_with(&[0xed, 0xab, 0xee, 0xdb]) {
        return None;
    }
    // 放在用户自己的目录里，别的用户换不掉它。
    let file = dir.join("package.rpm");
    std::fs::create_dir_all(dir).and_then(|_| std::fs::write(&file, bytes)).ok()?;
    let status = std::process::Command::new(elevate).args(["rpm", "-U", "--nosignature"]).arg(&file).status();
    let _ = std::fs::remove_file(&file);
    match status {
        Ok(s) if s.success() => Some(Ok(())),
        // 126、127：用户关掉了授权窗口，或者没有通过。
        Ok(s) => Some(Err(format!("rpm: {s}"))),
        Err(_) => None,
    }
}

/// 所有窗口都已关闭、后台工作也已收尾之后调用。需要安装时不会返回。
pub fn finish(app: &AppHandle) {
    let state = app.state::<Updates>();
    if !state.install_on_exit.swap(false, Ordering::SeqCst) {
        return;
    }
    let (update, bytes) = {
        let mut s = state.inner.lock().unwrap();
        (s.update.take(), s.bytes.take())
    };
    let (Some(update), Some(bytes)) = (update, bytes) else { return };
    // 否则新进程会以为旧的还在，把自己关掉。
    if app.state::<crate::Isolated>().data_dir.is_none() {
        tauri_plugin_single_instance::destroy(app);
    }
    // Windows 上启动安装程序后本进程直接结束，由安装程序重新打开应用。
    if let Err(e) = install(app, &update, bytes) {
        crate::logfile::write(&format!("update: {e}"));
        std::env::set_var(FAILED, e);
    }
    tauri::process::restart(&app.env());
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn rpm_packages_are_installed_without_an_rpm_signature() {
        let t = tempfile::tempdir().unwrap();
        let script = |name: &str, text: String| {
            let f = t.path().join(name);
            std::fs::write(&f, text).unwrap();
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
            f.to_str().unwrap().to_string()
        };
        let (log, updates) = (t.path().join("log"), t.path().join("updates"));
        let ok = script("ok", format!("#!/bin/sh\necho \"$1 $2 $3\" > {0}\nhead -c 8 \"$4\" >> {0}\n", log.display()));
        let no = script("no", "#!/bin/sh\nexit 126\n".into());
        let rpm = b"\xed\xab\xee\xdbpack";
        assert_eq!(install_rpm(rpm, &updates, &ok), Some(Ok(())));
        assert_eq!(std::fs::read(&log).unwrap(), [b"rpm -U --nosignature\n".as_slice(), rpm].concat());
        assert!(!updates.join("package.rpm").exists());
        assert!(matches!(install_rpm(rpm, &updates, &no), Some(Err(e)) if e.contains("126")));
        // 没有提权工具、不是 rpm 包：交还给插件。
        assert_eq!(install_rpm(rpm, &updates, "/no/such/pkexec"), None);
        assert_eq!(install_rpm(b"!<arch>\n", &updates, &ok), None);
    }
}
