//! 让命令行和别的工具能直接用 `slimstudio`。
//!
//! Windows：把安装目录加进当前用户的 PATH，卸载时去掉。macOS：在 /usr/local/bin 放一个链接，由用户点按钮。
//! Linux 的安装包本来就把程序放在 /usr/bin，不用管。
#[cfg(windows)]
pub use windows::*;
#[cfg(windows)]
mod windows {
    use std::io::{Error, ErrorKind, Result};
    use std::path::Path;
    use winreg::enums::{RegType, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};
    use winreg::{RegKey, RegValue};

    /// 目录加进或移出 PATH；已经是想要的样子时返回 None。别的条目原样保留，包括没展开的 %变量% 和空的。
    fn edit(path: &str, dir: &str, on: bool) -> Option<String> {
        let same = |p: &str| p.trim().trim_matches('"').trim_end_matches('\\').eq_ignore_ascii_case(dir.trim_end_matches('\\'));
        match (path.split(';').any(same), on) {
            (false, true) if path.is_empty() => Some(dir.to_string()),
            // Windows 默认的用户 PATH 末尾带分号；照样留着，去掉时才能与原来一字不差。
            (false, true) if path.ends_with(';') => Some(format!("{path}{dir};")),
            (false, true) => Some(format!("{path};{dir}")),
            (true, false) => Some(path.split(';').filter(|p| !same(p)).collect::<Vec<_>>().join(";")),
            _ => None,
        }
    }

    pub fn sync(exe: &Path, on: bool) -> Result<bool> {
        let changed = sync_in("Environment", exe, on)?;
        if changed {
            use windows::core::w;
            use windows::Win32::Foundation::{LPARAM, WPARAM};
            use windows::Win32::UI::WindowsAndMessaging::{SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE};
            // 之后新开的终端就能用，不必注销。
            unsafe { SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(w!("Environment").as_ptr() as isize), SMTO_ABORTIFHUNG, 1000, None) };
        }
        Ok(changed)
    }

    fn sync_in(key: &str, exe: &Path, on: bool) -> Result<bool> {
        let dir = exe.parent().ok_or(ErrorKind::InvalidInput)?.to_string_lossy().into_owned();
        // 目录名里有分号就没法写进 PATH。
        if dir.contains(';') {
            return Ok(false);
        }
        let k = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(key, KEY_READ | KEY_WRITE)?;
        let (old, kind) = match k.get_raw_value("Path") {
            Ok(v) if matches!(v.vtype, RegType::REG_SZ | RegType::REG_EXPAND_SZ) => (k.get_value::<String, _>("Path")?, v.vtype),
            // 看不懂的内容绝不改写。
            Ok(_) => return Err(Error::new(ErrorKind::InvalidData, "Path is not a string")),
            Err(e) if e.kind() == ErrorKind::NotFound => (String::new(), RegType::REG_EXPAND_SZ),
            Err(e) => return Err(e),
        };
        let Some(new) = edit(&old, &dir, on) else { return Ok(false) };
        let bytes = new.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        // 类型照旧：REG_EXPAND_SZ 写成 REG_SZ 会让里面的 %变量% 失效。
        k.set_raw_value("Path", &RegValue { bytes: bytes.into(), vtype: kind })?;
        Ok(true)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn only_our_entry_changes() {
            let d = r"C:\软件\Slim Studio";
            assert_eq!(edit("", d, true).as_deref(), Some(d));
            assert_eq!(edit(r"%USERPROFILE%\bin;;C:\x\", d, true).as_deref(), Some(r"%USERPROFILE%\bin;;C:\x\;C:\软件\Slim Studio"));
            assert_eq!(edit(r"C:\x;", d, true).as_deref(), Some(r"C:\x;C:\软件\Slim Studio;"));
            assert_eq!(edit(r#"C:\x;"c:\软件\slim studio\""#, d, true), None);
            assert_eq!(edit(r"C:\a;C:\软件\Slim Studio\;%B%;C:\软件\Slim Studio 2", d, false).as_deref(), Some(r"C:\a;%B%;C:\软件\Slim Studio 2"));
            assert_eq!(edit(r"C:\a", d, false), None);
            // 加上再去掉，要与原来一字不差。Windows 默认的用户 PATH 末尾就带一个分号。
            for old in ["", ";", r"C:\a", r"%USERPROFILE%\AppData\Local\Microsoft\WindowsApps;", r"C:\a;;C:\b;;"] {
                let new = edit(old, d, true).unwrap();
                assert_eq!(edit(&new, d, false).as_deref(), Some(old), "{new:?}");
            }
        }

        /// 写在一个临时的键里，不碰真正的 PATH。
        #[test]
        fn keeps_the_kind_of_value() {
            let key = format!(r"Software\SlimStudioTest-{}", slimstudio_core::util::random_id());
            let root = RegKey::predef(HKEY_CURRENT_USER);
            let k = root.create_subkey(&key).unwrap().0;
            let exe = Path::new(r"C:\s\slimstudio.exe");
            let get = || (k.get_value::<String, _>("Path").unwrap(), k.get_raw_value("Path").unwrap().vtype);
            assert!(sync_in(&key, exe, true).unwrap());
            assert_eq!(get(), (r"C:\s".into(), RegType::REG_EXPAND_SZ));
            k.set_value("Path", &r"C:\a").unwrap();
            assert!(sync_in(&key, exe, true).unwrap() && !sync_in(&key, exe, true).unwrap());
            assert_eq!(get(), (r"C:\a;C:\s".into(), RegType::REG_SZ));
            assert!(sync_in(&key, exe, false).unwrap());
            assert_eq!(get().0, r"C:\a");
            k.set_value("Path", &7u32).unwrap();
            assert!(sync_in(&key, exe, true).is_err());
            assert_eq!(k.get_value::<u32, _>("Path").unwrap(), 7);
            root.delete_subkey_all(&key).unwrap();
        }
    }
}

#[cfg(target_os = "macos")]
pub const LINK: &str = "/usr/local/bin/slimstudio";

#[cfg(target_os = "macos")]
pub fn installed() -> bool {
    std::fs::read_link(LINK).is_ok_and(|to| to == slimstudio_core::util::own_exe())
}

/// 放一个链接。没有写权限时由系统弹出它自己的授权窗口，密码只交给系统。
#[cfg(target_os = "macos")]
pub fn install() -> Result<(), String> {
    use std::path::Path;
    let exe = slimstudio_core::util::own_exe();
    let exe = exe.to_str().ok_or("path")?;
    // 从“下载”里直接打开时，系统会把它放到一个临时位置运行，链接过去下次就断了。
    if exe.contains("/AppTranslocation/") || exe.starts_with("/Volumes/") {
        return Err("translocated".into());
    }
    let link = Path::new(LINK);
    if link.symlink_metadata().is_ok_and(|m| !m.is_symlink()) {
        return Err("occupied".into());
    }
    let direct = || -> std::io::Result<()> {
        std::fs::create_dir_all(link.parent().unwrap())?;
        if link.symlink_metadata().is_ok() {
            std::fs::remove_file(link)?;
        }
        std::os::unix::fs::symlink(exe, link)
    };
    if direct().is_ok() {
        return Ok(());
    }
    let shell = format!("mkdir -p /usr/local/bin && ln -sfn '{}' {LINK}", exe.replace('\'', r"'\''"));
    let script = format!("do shell script \"{}\" with administrator privileges", shell.replace('\\', "\\\\").replace('"', "\\\""));
    let out = std::process::Command::new("/usr/bin/osascript").args(["-e", &script]).output().map_err(|e| e.to_string())?;
    match out.status.success() {
        true => Ok(()),
        // -128：用户按了取消。
        false if String::from_utf8_lossy(&out.stderr).contains("-128") => Err("canceled".into()),
        false => Err(String::from_utf8_lossy(&out.stderr).trim().to_string()),
    }
}
