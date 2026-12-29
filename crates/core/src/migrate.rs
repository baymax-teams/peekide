//! 把改名前（SlimStudio）的数据带过来。设置与项目只复制，旧目录留着，退回旧版也还能用。
//! 程序里只有这里认得旧名字；不再支持从旧版升级时，整个删掉。
use std::path::{Path, PathBuf};

const OLD_ID: &str = "dev.slimstudio.desktop";
/// 有其中任何一项就说明新目录已经在用，不能再覆盖。
const IN_USE: [&str; 4] = ["settings.json", "projects", "recent.json", "trusted.json"];
/// 临时文件、日志、下载到一半的更新不必带过来。
const SKIP: [&str; 4] = ["tmp", "logs", "updates", TOOLS];
/// 调试器与语言服务器，可能有几百 MB，逐个复制会拖住启动：直接移过来。移不动就算了，用到时会再问要不要下载。
const TOOLS: &str = "tools";

/// 首次启动时把旧版的应用数据复制到 `data_dir`。返回是否复制了内容。
///
/// 先整体复制到旁边的临时目录再改名：中途失败或断电时新目录仍是空的，下次启动会重来。
pub fn adopt_data_dir(data_dir: &Path) -> std::io::Result<bool> {
    let Some(old) = data_dir.parent().map(|p| p.join(OLD_ID)).filter(|p| p.is_dir()) else { return Ok(false) };
    if IN_USE.iter().any(|n| data_dir.join(n).exists()) {
        return Ok(false);
    }
    let mut name = data_dir.file_name().unwrap_or_default().to_os_string();
    name.push(".migrating");
    let staging = data_dir.with_file_name(name);
    if staging.exists() {
        std::fs::remove_dir_all(&staging)?;
    }
    copy_dir(&old, &staging, &SKIP)?;
    std::fs::create_dir_all(data_dir)?;
    for e in std::fs::read_dir(&staging)? {
        let e = e?;
        let to = data_dir.join(e.file_name());
        // 新目录里可能已有窗口位置之类的文件，保留新的。
        if !to.exists() {
            std::fs::rename(e.path(), to)?;
        }
    }
    let _ = std::fs::remove_dir_all(&staging);
    if !data_dir.join(TOOLS).exists() {
        let _ = std::fs::rename(old.join(TOOLS), data_dir.join(TOOLS));
    }
    Ok(true)
}

fn copy_dir(from: &Path, to: &Path, skip: &[&str]) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let name = e.file_name();
        if skip.iter().any(|s| name == *s) {
            continue;
        }
        let kind = e.file_type()?;
        if kind.is_dir() {
            copy_dir(&e.path(), &to.join(&name), &[])?;
        } else if kind.is_file() {
            std::fs::copy(e.path(), to.join(&name))?;
        }
    }
    Ok(())
}

/// 仓库的 git 目录下属于本应用的目录：临时索引、拣选队列、待恢复的改动。
/// 旧版本留下的整个改名过来，进行到一半的操作才能继续。
pub fn repo_dir(git_dir: &Path) -> PathBuf {
    let dir = git_dir.join("peekide");
    let old = git_dir.join("slimstudio");
    if !dir.exists() && old.is_dir() {
        // 失败多半是旧版本正在使用它；此时用新目录，不影响本次操作。
        let _ = std::fs::rename(&old, &dir);
    }
    dir
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(p: PathBuf, s: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, s).unwrap();
    }

    #[test]
    fn old_data_is_copied_once() {
        let d = tempfile::tempdir().unwrap();
        let (old, new) = (d.path().join(OLD_ID), d.path().join("dev.peekide.desktop"));
        assert!(!adopt_data_dir(&new).unwrap());
        write(old.join("settings.json"), "{\"a\":1}");
        write(old.join("projects/x/shelf/改动/1.patch"), "p");
        write(old.join("tmp/junk"), "j");
        write(old.join("logs/slimstudio.log"), "l");
        write(old.join("tools/gopls/gopls"), "g");
        write(old.join(".window-state.json"), "old");
        write(new.join(".window-state.json"), "new");
        assert!(adopt_data_dir(&new).unwrap());
        let read = |p: &str| std::fs::read_to_string(new.join(p)).unwrap();
        assert_eq!((read("settings.json").as_str(), read("projects/x/shelf/改动/1.patch").as_str(), read(".window-state.json").as_str()), ("{\"a\":1}", "p", "new"));
        assert!(!new.join("tmp").exists() && old.join("projects/x/shelf/改动/1.patch").exists());
        assert!(!new.join("logs").exists() && new.join("tools/gopls/gopls").is_file() && !old.join("tools").exists());
        assert!(!d.path().join("dev.peekide.desktop.migrating").exists());
        // 之后各用各的，旧版再有改动也不会盖过来。
        write(old.join("settings.json"), "{\"a\":2}");
        assert!(!adopt_data_dir(&new).unwrap());
        assert_eq!(read("settings.json"), "{\"a\":1}");
    }

    #[test]
    fn half_finished_operations_are_taken_over() {
        let d = tempfile::tempdir().unwrap();
        write(d.path().join("slimstudio/pick-queue.json"), "[]");
        assert!(repo_dir(d.path()).join("pick-queue.json").is_file());
        assert!(!d.path().join("slimstudio").exists());
        write(d.path().join("slimstudio/pick-queue.json"), "旧");
        assert_eq!(std::fs::read_to_string(repo_dir(d.path()).join("pick-queue.json")).unwrap(), "[]");
    }
}
