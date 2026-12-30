//! 移到系统废纸篓 / 回收站。失败时返回错误，绝不退化为永久删除。
use crate::error::{Result, RpcError};
use parking_lot::RwLock;
use std::path::PathBuf;

/// 测试时改为移动到指定目录，避免污染真实废纸篓。
#[derive(Default)]
pub struct TrashOverride(pub RwLock<Option<PathBuf>>);

pub async fn trash(over: &TrashOverride, files: &[PathBuf]) -> Result<()> {
    let dir = over.0.read().clone();
    if let Some(dir) = dir {
        std::fs::create_dir_all(&dir)?;
        for f in files {
            let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            std::fs::rename(f, dir.join(format!("{}-{name}", crate::util::random_id())))?;
        }
        return Ok(());
    }
    // Windows 上不启动别的程序，没有命令行长度的限制。
    if cfg!(windows) {
        return system_trash(files).await;
    }
    for b in crate::util::batches(files, |f| f.as_os_str().len()) {
        system_trash(b).await?;
    }
    Ok(())
}

#[cfg(not(windows))]
async fn finish(mut c: tokio::process::Command) -> Result<()> {
    let fail = |m: String| RpcError::new("trashFailed", m);
    crate::platform::hide_console(&mut c);
    c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
    let o = c.spawn().map_err(|e| fail(e.to_string()))?.wait_with_output().await?;
    if o.status.success() {
        return Ok(());
    }
    Err(fail(String::from_utf8_lossy(&o.stderr).trim().to_string()))
}

/// 通过 NSFileManager 移动，不需要“自动化控制 Finder”的授权。
#[cfg(target_os = "macos")]
async fn system_trash(files: &[PathBuf]) -> Result<()> {
    const JS: &str = r#"ObjC.import('Foundation');
function run(argv) {
  const failed = [];
  for (const p of argv) {
    const err = Ref();
    if (!$.NSFileManager.defaultManager.trashItemAtURLResultingItemURLError($.NSURL.fileURLWithPath(p), null, err))
      failed.push(p + ': ' + ObjC.unwrap(err[0].localizedDescription));
  }
  if (failed.length) throw new Error(failed.join('\n'));
}"#;
    let mut c = tokio::process::Command::new("/usr/bin/osascript");
    c.args(["-l", "JavaScript", "-e", JS]).args(files);
    finish(c).await
}

/// 系统的外壳接口要在自己的单线程套间里用，所以另开一个线程。
#[cfg(windows)]
async fn system_trash(files: &[PathBuf]) -> Result<()> {
    let (files, (done, wait)) = (files.to_vec(), tokio::sync::oneshot::channel());
    std::thread::spawn(move || drop(done.send(recycle::all(&files))));
    wait.await.map_err(|e| RpcError::internal(e.to_string()))?
}

/// 移到回收站。系统的默认做法是放不下、没有回收站时直接永久删除，而且不提示；这里在动手前问清楚，不能回收的就不删。
/// 没有回收站的，动手前系统会告诉我们；放不下的它不说，要自己先比大小。
#[cfg(windows)]
mod recycle {
    use crate::error::{Result, RpcError};
    use std::cell::Cell;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;
    use windows::Win32::Foundation::{E_ABORT, E_FAIL};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
    use windows::Win32::UI::Shell::{
        FileOperation, IFileOperation, IFileOperationProgressSink, IFileOperationProgressSink_Impl, IShellItem, SHCreateItemFromParsingName, FOFX_ADDUNDORECORD, FOFX_RECYCLEONDELETE, FOF_NO_UI, TSF_DELETE_RECYCLE_IF_POSSIBLE,
    };
    use windows_core::{implement, Ref, HRESULT, HSTRING, PCWSTR};

    pub fn all(files: &[PathBuf]) -> Result<()> {
        // SAFETY：COM 的常规用法，成对初始化与释放，对象都不离开本线程。
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok().map_err(|e| RpcError::new("trashFailed", e.message()))?;
            let mut failed: Option<RpcError> = None;
            for f in files {
                // 一个不行不影响其余的；最后报第一个。
                if let Err(e) = one(f) {
                    failed.get_or_insert(e);
                }
            }
            CoUninitialize();
            failed.map_or(Ok(()), Err)
        }
    }

    /// 所在的盘给回收站留了多少，来自资源管理器“回收站 属性”。从没用过回收站的盘没有这一项，照系统的默认比例算：
    /// 前 40 GB 的十分之一，其余的二十分之一。
    fn room(f: &Path) -> Option<u64> {
        use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW};
        let wide: Vec<u16> = HSTRING::from(f).iter().copied().chain([0]).collect();
        let (mut mount, mut volume) = ([0u16; 1024], [0u16; 64]);
        // SAFETY：缓冲区与长度对应，输入以 0 结尾。
        if unsafe { GetVolumePathNameW(wide.as_ptr(), mount.as_mut_ptr(), mount.len() as u32) == 0 || GetVolumeNameForVolumeMountPointW(mount.as_ptr(), volume.as_mut_ptr(), volume.len() as u32) == 0 } {
            return None;
        }
        let name = String::from_utf16_lossy(&volume);
        let id = &name[name.find('{')?..=name.find('}')?];
        let set = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER).open_subkey(format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{id}")).and_then(|k| k.get_value::<u32, _>("MaxCapacity")).ok();
        if let Some(mb) = set {
            return Some(u64::from(mb) << 20);
        }
        let mut size = 0u64;
        // SAFETY：同上。
        let known = unsafe { GetDiskFreeSpaceExW(mount.as_ptr(), std::ptr::null_mut(), &mut size, std::ptr::null_mut()) != 0 };
        known.then(|| by_default(size))
    }
    fn by_default(size: u64) -> u64 {
        const FIRST: u64 = 40 << 30;
        size.min(FIRST) / 10 + size.saturating_sub(FIRST) / 20
    }
    /// 连同目录里的一切，不超过 `room` 字节。
    fn within(f: &Path, room: u64) -> bool {
        let mut left = room;
        for e in walkdir(f) {
            let Some(rest) = left.checked_sub(e) else { return false };
            left = rest;
        }
        true
    }
    /// 各个文件的大小；链接不跟过去。
    fn walkdir(f: &Path) -> impl Iterator<Item = u64> {
        let mut todo = vec![f.to_path_buf()];
        std::iter::from_fn(move || {
            let p = todo.pop()?;
            let Ok(m) = std::fs::symlink_metadata(&p) else { return Some(0) };
            if m.is_dir() {
                todo.extend(std::fs::read_dir(&p).into_iter().flatten().flatten().map(|e| e.path()));
                return Some(0);
            }
            Some(m.len())
        })
    }

    fn refusal(f: &Path) -> RpcError {
        RpcError::new("noRecycleBin", format!("Not deleted: {} cannot go to the Recycle Bin", f.display())).with(serde_json::json!({"path": f}))
    }

    unsafe fn one(f: &Path) -> Result<()> {
        if room(f).is_some_and(|r| !within(f, r)) {
            return Err(refusal(f));
        }
        let lost = Rc::new(Cell::new(false));
        let refused = Rc::new(Cell::new(false));
        let outcome = Rc::new(Cell::new(E_FAIL));
        let run = || -> windows_core::Result<()> {
            let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            op.SetOperationFlags(FOF_NO_UI | FOFX_ADDUNDORECORD | FOFX_RECYCLEONDELETE)?;
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(f), None)?;
            let sink: IFileOperationProgressSink = Watch { refused: refused.clone(), outcome: outcome.clone(), lost: lost.clone() }.into();
            op.DeleteItem(&item, &sink)?;
            op.PerformOperations()?;
            if op.GetAnyOperationsAborted()?.as_bool() { Err(E_ABORT.into()) } else { outcome.get().ok() }
        };
        let r = run();
        if refused.get() {
            return Err(refusal(f));
        }
        if r.is_ok() && lost.get() {
            return Err(RpcError::new("trashFailed", format!("Windows deleted {} permanently instead of moving it to the Recycle Bin", f.display())));
        }
        r.map_err(|e| RpcError::new("trashFailed", format!("{}: {}", f.display(), e.message())))
    }

    #[implement(IFileOperationProgressSink)]
    struct Watch {
        refused: Rc<Cell<bool>>,
        outcome: Rc<Cell<HRESULT>>,
        /// 删掉了，回收站里却没有：系统没照说好的做。
        lost: Rc<Cell<bool>>,
    }
    type R = windows_core::Result<()>;
    type Item<'a> = Ref<'a, IShellItem>;
    impl IFileOperationProgressSink_Impl for Watch_Impl {
        /// 没有这个标志，就是系统打算永久删除：中止。
        fn PreDeleteItem(&self, flags: u32, _: Item) -> R {
            if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 != 0 {
                return Ok(());
            }
            self.refused.set(true);
            Err(E_ABORT.into())
        }
        fn PostDeleteItem(&self, _: u32, _: Item, hr: HRESULT, new: Item) -> R {
            self.outcome.set(hr);
            self.lost.set(hr.is_ok() && new.is_null());
            Ok(())
        }
        fn StartOperations(&self) -> R { Ok(()) }
        fn FinishOperations(&self, _: HRESULT) -> R { Ok(()) }
        fn PreRenameItem(&self, _: u32, _: Item, _: &PCWSTR) -> R { Ok(()) }
        fn PostRenameItem(&self, _: u32, _: Item, _: &PCWSTR, _: HRESULT, _: Item) -> R { Ok(()) }
        fn PreMoveItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR) -> R { Ok(()) }
        fn PostMoveItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR, _: HRESULT, _: Item) -> R { Ok(()) }
        fn PreCopyItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR) -> R { Ok(()) }
        fn PostCopyItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR, _: HRESULT, _: Item) -> R { Ok(()) }
        fn PreNewItem(&self, _: u32, _: Item, _: &PCWSTR) -> R { Ok(()) }
        fn PostNewItem(&self, _: u32, _: Item, _: &PCWSTR, _: &PCWSTR, _: u32, _: HRESULT, _: Item) -> R { Ok(()) }
        fn UpdateProgress(&self, _: u32, _: u32) -> R { Ok(()) }
        fn ResetTimer(&self) -> R { Ok(()) }
        fn PauseTimer(&self) -> R { Ok(()) }
        fn ResumeTimer(&self) -> R { Ok(()) }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
async fn system_trash(files: &[PathBuf]) -> Result<()> {
    let mut c = tokio::process::Command::new("gio");
    c.arg("trash").arg("--").args(files);
    finish(c).await
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// 真的放进系统的回收站，所以平时不跑，`PEEKIDE_REAL_TRASH=1` 时才跑。
    /// 流水线会改了回收站的设置再跑：`nuke` 是“不移入，直接删除”，`full` 是最多只放 1 MB。不能回收的必须拒绝，原样留着。
    #[tokio::test]
    async fn real_recycle_bin() {
        let Ok(mode) = std::env::var("PEEKIDE_REAL_TRASH") else { return };
        let d = tempfile::Builder::new().prefix("peekide-trash-").tempdir().unwrap();
        let (dir, file) = (d.path().join("目录 a"), d.path().join("文件 b.txt"));
        std::fs::create_dir_all(dir.join("里面")).unwrap();
        std::fs::write(dir.join("里面/c.txt"), "c").unwrap();
        std::fs::write(&file, vec![b'x'; 3 << 20]).unwrap();
        let r = trash(&Default::default(), &[dir.clone(), file.clone()]).await;
        if mode == "1" {
            r.unwrap();
        } else {
            assert_eq!(r.unwrap_err().code, "noRecycleBin");
        }
        assert_eq!((dir.join("里面/c.txt").is_file(), file.is_file()), (mode == "nuke", mode != "1"));
        let e = trash(&Default::default(), &[d.path().join("没有")]).await.unwrap_err();
        assert_eq!(e.code, "trashFailed");
    }
}
