//! 把 SlimStudio 加进 ChatGPT 桌面端（Codex）的“在…中打开”。
//!
//! 它内置的名单加不进去，但允许在自己的配置文件里登记一个打开方式：
//! <https://learn.chatgpt.com/docs/config-file/config-advanced>
//! 只增删我们自己那一段；改完的内容解析出来必须只差这一段，否则不写。
use std::path::{Path, PathBuf};
use toml::{Table, Value};

const HEADER: &str = "[desktop.custom_file_handlers.slimstudio]";

fn file(home: &Path) -> Option<PathBuf> {
    let dir = std::env::var_os("CODEX_HOME").filter(|v| !v.is_empty()).map_or_else(|| home.join(".codex"), PathBuf::from);
    dir.is_dir().then(|| dir.join("config.toml"))
}

fn handlers(t: &Table) -> Option<&Table> {
    t.get("desktop")?.get("custom_file_handlers")?.as_table()
}

/// None：这台电脑上没有它的配置目录。
pub fn status(home: &Path) -> Option<bool> {
    let text = std::fs::read_to_string(file(home)?).unwrap_or_default();
    Some(text.parse::<Table>().is_ok_and(|t| handlers(&t).is_some_and(|h| h.contains_key("slimstudio"))))
}

pub fn set(home: &Path, on: Option<(&Path, &Path)>) -> Result<(), String> {
    let f = file(home).ok_or("missing")?;
    let old = match std::fs::read_to_string(&f) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.to_string()),
    };
    let new = edit(&old, on).ok_or("manual")?;
    if new != old {
        // 配置可能是指向别处的链接，写到它真正所在的地方。
        let f = f.canonicalize().unwrap_or(f);
        slimstudio_core::util::write_atomic(&f, new.as_bytes()).map_err(|e| e.message)?;
    }
    Ok(())
}

/// 加上（exe、图标）或去掉。读不懂、或会影响到别的内容时返回 None，请用户自己改。
fn edit(old: &str, on: Option<(&Path, &Path)>) -> Option<String> {
    let before: Table = old.parse().ok()?;
    let nl = if old.contains("\r\n") { "\r\n" } else { "\n" };
    // 先去掉原来那一段，到下一个表头或空行为止。
    let mut kept: Vec<&str> = vec![];
    let mut inside = false;
    for l in old.split_inclusive('\n') {
        let t = l.trim();
        if t == HEADER {
            inside = true;
            // 加的时候在前面空了一行，一并收回。
            if kept.last().is_some_and(|l| l.trim().is_empty()) {
                kept.pop();
            }
            continue;
        }
        inside &= !(t.is_empty() || t.starts_with('['));
        if !inside {
            kept.push(l);
        }
    }
    let mut new = kept.concat();
    let mut want = before;
    remove(&mut want);
    if let Some((exe, icon)) = on {
        let text = |p: &Path| Value::String(p.to_string_lossy().into_owned());
        let mut entry = Table::new();
        entry.insert("label".into(), Value::String("SlimStudio".into()));
        entry.insert("icon".into(), text(icon));
        entry.insert("command".into(), text(exe));
        entry.insert("args".into(), Value::Array(vec![Value::String("--open-json".into())]));
        // 只有这种方式才带行号。
        entry.insert("input".into(), Value::String("json_argument".into()));
        if !new.is_empty() {
            new.push_str(if new.ends_with('\n') { nl } else { "" });
            if !new.ends_with('\n') {
                new.push_str(&nl.repeat(2));
            }
        }
        new.push_str(&format!("{HEADER}{nl}"));
        for (k, v) in &entry {
            new.push_str(&format!("{k} = {v}{nl}"));
        }
        want.entry("desktop").or_insert_with(|| Table::new().into()).as_table_mut()?.entry("custom_file_handlers").or_insert_with(|| Table::new().into()).as_table_mut()?.insert("slimstudio".into(), entry.into());
    }
    (new.parse::<Table>().ok()? == want).then_some(new)
}

/// 去掉这一项；因此空掉的上级也不留，与删掉文字后解析出来的一致。
fn remove(t: &mut Table) {
    let Some(d) = t.get_mut("desktop").and_then(Value::as_table_mut) else { return };
    let Some(h) = d.get_mut("custom_file_handlers").and_then(Value::as_table_mut) else { return };
    if h.remove("slimstudio").is_some() && h.is_empty() {
        d.remove("custom_file_handlers");
        if d.is_empty() {
            t.remove("desktop");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_and_removes_only_our_section() {
        let (exe, icon) = (Path::new(r"C:\软件\it's\slimstudio.exe"), Path::new("/i.png"));
        let on = Some((exe, icon));
        for old in [
            "",
            "model = \"x\"\n",
            "model = \"x\" # 注释\r\n\r\n[desktop]\r\ntheme = \"dark\"\r\n",
            "[desktop.custom_file_handlers.other]\nlabel = \"O\"\n\n# 说明\n[mcp_servers.a]\ncommand = \"a\"\n",
        ] {
            let new = edit(old, on).unwrap();
            assert!(new.starts_with(old), "{new}");
            let t: Table = new.parse().unwrap();
            let h = &handlers(&t).unwrap()["slimstudio"];
            assert_eq!((h["command"].as_str(), h["args"][0].as_str(), h["input"].as_str()), (exe.to_str(), Some("--open-json"), Some("json_argument")));
            assert_eq!(edit(&new, on).as_deref(), Some(new.as_str()), "再加一次不变");
            assert_eq!(edit(&new, None).unwrap(), old);
            assert_eq!(edit(old, None).as_deref(), Some(old));
        }
        // 夹在中间的旧的一段：换成新的，后面的内容不动。
        let mid = format!("a = 1\n\n{HEADER}\ncommand = \"old\"\n\n[b]\nc = 2\n");
        let new = edit(&mid, on).unwrap();
        assert!(!new.contains("old") && new.contains("[b]\nc = 2\n"));
        assert_eq!(edit(&mid, None).as_deref(), Some("a = 1\n\n[b]\nc = 2\n"));
        // 写法不同、动了会牵连别的，或者本来就读不懂：不碰。
        assert_eq!(edit("desktop = { custom_file_handlers = { slimstudio = { label = \"x\" } } }\n", None), None);
        assert_eq!(edit(&format!("{HEADER}\nlabel = \"x\"\n\nextra = 1\n"), None), None);
        assert_eq!(edit("not toml", on), None);
    }

    #[test]
    fn needs_its_directory() {
        let d = tempfile::tempdir().unwrap();
        if std::env::var_os("CODEX_HOME").is_some() {
            return;
        }
        assert_eq!(status(d.path()), None);
        assert_eq!(set(d.path(), None), Err("missing".into()));
        std::fs::create_dir(d.path().join(".codex")).unwrap();
        assert_eq!(status(d.path()), Some(false));
        set(d.path(), Some((Path::new("/s"), Path::new("/i")))).unwrap();
        assert_eq!(status(d.path()), Some(true));
        set(d.path(), None).unwrap();
        assert_eq!(status(d.path()), Some(false));
    }
}
