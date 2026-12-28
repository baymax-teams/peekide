//! Windows 上的“打开方式”与文件夹右键菜单。
//!
//! 只往列表里加一项，从不改动某类文件现在的默认程序；要不要设成默认由用户在系统设置里决定。
//! 都写在当前用户名下，不需要管理员。每次启动核对一遍，装到别处或加了新类型时自动更新；卸载时全部清掉。
//! <https://learn.microsoft.com/windows/win32/shell/how-to-include-an-application-on-the-open-with-dialog-box>
use std::io::{ErrorKind, Result};
use std::path::Path;
use winreg::enums::HKEY_CURRENT_USER;
use winreg::{RegKey, HKEY};

const PROG_ID: &str = "SlimStudio.File";
const NAME: &str = "SlimStudio";
const CAPABILITIES: &str = r"Software\SlimStudio\Capabilities";

/// 编辑器认识的文本类文件。图片、压缩包等不加：我们不是合适的打开方式。
const EXTENSIONS: &str = "java kt kts groovy gradle scala js mjs cjs jsx ts mts cts tsx vue svelte astro py pyi go rs c h cc cpp cxx hpp cs swift rb php lua dart r sql sh bash zsh bat cmd ps1 \
 html htm css scss sass less json jsonc json5 yaml yml toml ini cfg conf properties env xml xsd xsl svg md markdown txt log csv tsv http rest proto graphql gql tf dockerfile makefile cmake diff patch gitignore gitattributes editorconfig";

fn extensions() -> impl Iterator<Item = &'static str> {
    EXTENSIONS.split_whitespace()
}

/// 让系统里的登记与设置一致。返回是否改动过。
pub fn sync(exe: &Path, open_with: bool, folder_menu: bool) -> Result<bool> {
    let changed = sync_in(HKEY_CURRENT_USER, "", exe, open_with, folder_menu)?;
    if changed {
        use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
        // 让资源管理器重新读取，不必注销。
        unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    }
    Ok(changed)
}

struct Writer {
    root: RegKey,
    prefix: String,
    changed: bool,
}

impl Writer {
    fn path(&self, p: &str) -> String {
        format!("{}{p}", self.prefix)
    }
    /// 内容相同就不写，免得每次启动都惊动资源管理器。
    fn set(&mut self, key: &str, name: &str, value: &str) -> Result<()> {
        let (k, _) = self.root.create_subkey(self.path(key))?;
        if k.get_value::<String, _>(name).ok().as_deref() != Some(value) {
            k.set_value(name, &value)?;
            self.changed = true;
        }
        Ok(())
    }
    fn remove_tree(&mut self, key: &str) -> Result<()> {
        match self.root.delete_subkey_all(self.path(key)) {
            Ok(()) => self.changed = true,
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        Ok(())
    }
    /// 只去掉自己那一个值；键是大家共用的。
    fn remove_value(&mut self, key: &str, name: &str) -> Result<()> {
        let Ok(k) = self.root.open_subkey_with_flags(self.path(key), winreg::enums::KEY_READ | winreg::enums::KEY_WRITE) else { return Ok(()) };
        match k.delete_value(name) {
            Ok(()) => self.changed = true,
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        Ok(())
    }
}

/// `prefix` 只在测试里用，把一切写到一个临时的键下面。
fn sync_in(root: HKEY, prefix: &str, exe: &Path, open_with: bool, folder_menu: bool) -> Result<bool> {
    let mut w = Writer { root: RegKey::predef(root), prefix: prefix.into(), changed: false };
    let exe = exe.to_string_lossy();
    let file = exe.rsplit('\\').next().unwrap_or("slimstudio.exe").to_string();
    let open = format!("\"{exe}\" \"%1\"");
    let icon = format!("\"{exe}\",0");
    let class = format!(r"Software\Classes\{PROG_ID}");
    let application = format!(r"Software\Classes\Applications\{file}");

    // 其他工具用链接把文件和行号交过来。
    if open_with {
        w.set(r"Software\Classes\slimstudio", "", "URL:SlimStudio")?;
        w.set(r"Software\Classes\slimstudio", "URL Protocol", "")?;
        w.set(r"Software\Classes\slimstudio\DefaultIcon", "", &icon)?;
        w.set(r"Software\Classes\slimstudio\shell\open\command", "", &format!("\"{exe}\" {} \"%1\"", crate::open::OPEN_URL))?;
    } else {
        w.remove_tree(r"Software\Classes\slimstudio")?;
    }

    if open_with {
        w.set(&class, "", "SlimStudio")?;
        w.set(&format!(r"{class}\DefaultIcon"), "", &icon)?;
        w.set(&format!(r"{class}\shell\open"), "FriendlyAppName", NAME)?;
        w.set(&format!(r"{class}\shell\open\command"), "", &open)?;
        w.set(&format!(r"{application}\shell\open"), "FriendlyAppName", NAME)?;
        w.set(&format!(r"{application}\shell\open\command"), "", &open)?;
        w.set(CAPABILITIES, "ApplicationName", NAME)?;
        w.set(CAPABILITIES, "ApplicationDescription", "Read, review, run and ship the code AI writes")?;
        w.set(CAPABILITIES, "ApplicationIcon", &icon)?;
        w.set(&format!(r"{CAPABILITIES}\UrlAssociations"), "slimstudio", "slimstudio")?;
        w.set(r"Software\RegisteredApplications", NAME, CAPABILITIES)?;
    }
    for e in extensions() {
        let key = format!(r"Software\Classes\.{e}\OpenWithProgids");
        if open_with {
            w.set(&key, PROG_ID, "")?;
            w.set(&format!(r"{application}\SupportedTypes"), &format!(".{e}"), "")?;
            w.set(&format!(r"{CAPABILITIES}\FileAssociations"), &format!(".{e}"), PROG_ID)?;
        } else {
            w.remove_value(&key, PROG_ID)?;
        }
    }
    if !open_with {
        w.remove_value(r"Software\RegisteredApplications", NAME)?;
        w.remove_tree(CAPABILITIES)?;
        w.remove_tree(&application)?;
        w.remove_tree(&class)?;
    }

    for (key, arg) in [(r"Software\Classes\Directory\shell\SlimStudio", "%1"), (r"Software\Classes\Directory\Background\shell\SlimStudio", "%V")] {
        if folder_menu {
            w.set(key, "", if chinese() { "在 SlimStudio 中打开" } else { "Open in SlimStudio" })?;
            w.set(key, "Icon", &icon)?;
            w.set(&format!(r"{key}\command"), "", &format!("\"{exe}\" \"{arg}\""))?;
        } else {
            w.remove_tree(key)?;
        }
    }
    Ok(w.changed)
}

fn chinese() -> bool {
    RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Control Panel\International").and_then(|k| k.get_value::<String, _>("LocaleName")).is_ok_and(|n| n.starts_with("zh"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 全部写在 HKCU 下一个临时的键里，不碰用户真正的登记。
    #[test]
    fn registers_without_taking_over_and_cleans_up() {
        let base = format!(r"Software\SlimStudioTest-{}", slimstudio_core::util::random_id());
        let prefix = format!(r"{base}\");
        let root = RegKey::predef(HKEY_CURRENT_USER);
        let get = |k: &str, n: &str| root.open_subkey(format!("{prefix}{k}")).and_then(|k| k.get_value::<String, _>(n)).ok();
        let set = |k: &str, n: &str, v: &str| root.create_subkey(format!("{prefix}{k}")).unwrap().0.set_value(n, &v).unwrap();
        // 用户原来的设置。
        set(r"Software\Classes\.java", "", "Other.java");
        set(r"Software\Classes\.java\OpenWithProgids", "Other.java", "");
        set(r"Software\RegisteredApplications", "Other", "x");

        let exe = Path::new(r"C:\软件\Slim Studio\slimstudio.exe");
        let sync = |o, f| sync_in(HKEY_CURRENT_USER, &prefix, exe, o, f).unwrap();
        assert!(sync(true, true));
        assert!(!sync(true, true), "没有变化时不再写");
        assert_eq!(get(r"Software\Classes\.java", "").as_deref(), Some("Other.java"), "不抢默认程序");
        assert_eq!(get(r"Software\Classes\.java\OpenWithProgids", PROG_ID).as_deref(), Some(""));
        assert_eq!(get(r"Software\Classes\SlimStudio.File\shell\open\command", "").as_deref(), Some(r#""C:\软件\Slim Studio\slimstudio.exe" "%1""#));
        assert_eq!(get(r"Software\SlimStudio\Capabilities\FileAssociations", ".rs").as_deref(), Some(PROG_ID));
        assert_eq!(get(r"Software\Classes\Applications\slimstudio.exe\SupportedTypes", ".py").as_deref(), Some(""));
        assert_eq!(get(r"Software\Classes\Directory\Background\shell\SlimStudio\command", "").as_deref(), Some(r#""C:\软件\Slim Studio\slimstudio.exe" "%V""#));
        // 换了安装位置，跟着改。
        assert!(sync_in(HKEY_CURRENT_USER, &prefix, Path::new(r"D:\s\slimstudio.exe"), true, false).unwrap());
        assert_eq!(get(r"Software\Classes\slimstudio\shell\open\command", "").as_deref(), Some(r#""D:\s\slimstudio.exe" --open-url "%1""#));
        assert_eq!(get(r"Software\Classes\Directory\shell\SlimStudio", ""), None);
        // 两个开关互不影响。
        assert!(sync(false, true));
        assert_eq!(get(r"Software\Classes\slimstudio\shell\open\command", ""), None);
        assert!(get(r"Software\Classes\Directory\shell\SlimStudio", "").is_some());
        // 清除：自己的都没了，别人的都在。
        assert!(sync(false, false));
        assert!(!sync(false, false));
        for k in [r"Software\Classes\SlimStudio.File", r"Software\Classes\slimstudio", r"Software\Classes\Applications\slimstudio.exe", CAPABILITIES] {
            assert!(root.open_subkey(format!("{prefix}{k}")).is_err(), "{k}");
        }
        assert_eq!(get(r"Software\Classes\.java\OpenWithProgids", PROG_ID), None);
        assert_eq!(get(r"Software\Classes\.java\OpenWithProgids", "Other.java").as_deref(), Some(""));
        assert_eq!(get(r"Software\RegisteredApplications", "Other").as_deref(), Some("x"));
        assert_eq!(get(r"Software\RegisteredApplications", NAME), None);
        root.delete_subkey_all(&base).unwrap();
    }
}
