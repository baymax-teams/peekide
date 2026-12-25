//! 配置里的变量与 `.env` 文件。
use crate::error::{Result, RpcError};
use crate::proc::get_env;
use serde_json::json;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub struct Vars<'a> {
    pub project: &'a Path,
    pub port: Option<u16>,
    pub env: &'a [(OsString, OsString)],
}

impl Vars<'_> {
    /// 展开 `${workspaceFolder}`、`${workspaceFolderBasename}`、`${userHome}`、`${port}`、`${env:NAME}`；不认识的原样保留。
    pub fn expand(&self, s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        let mut rest = s;
        while let Some(i) = rest.find("${") {
            out.push_str(&rest[..i]);
            rest = &rest[i..];
            let Some(j) = rest.find('}') else { break };
            let name = &rest[2..j];
            let value = match name {
                "workspaceFolder" | "projectDir" => Some(self.project.to_string_lossy().into_owned()),
                "workspaceFolderBasename" => self.project.file_name().map(|n| n.to_string_lossy().into_owned()),
                "userHome" => dirs::home_dir().map(|h| h.to_string_lossy().into_owned()),
                "port" => self.port.map(|p| p.to_string()),
                _ => name.strip_prefix("env:").map(|n| get_env(self.env, n).map(|v| v.to_string_lossy().into_owned()).unwrap_or_default()),
            };
            match value {
                Some(v) => out.push_str(&v),
                None => out.push_str(&rest[..=j]),
            }
            rest = &rest[j + 1..];
        }
        out + rest
    }

    pub fn list(&self, v: &[String]) -> Vec<OsString> {
        v.iter().map(|s| self.expand(s).into()).collect()
    }

    /// 相对路径以项目目录为准；`~` 指用户目录。
    pub fn path(&self, s: &str) -> PathBuf {
        let s = self.expand(s.trim());
        if let Some(r) = s.strip_prefix("~/").or_else(|| s.strip_prefix("~\\")) {
            return dirs::home_dir().unwrap_or_default().join(r);
        }
        let p = Path::new(&s);
        // 逐段拼接，结果里只有本系统的分隔符。
        if p.is_absolute() { p.components().collect() } else { self.project.join(p).components().filter(|c| !matches!(c, std::path::Component::CurDir)).collect() }
    }
}

/// `.env` 文件：`KEY=值`，允许 `export` 前缀、引号、行尾注释；双引号内支持 `\n` 转义。
pub fn parse_env(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    while let Some(l) = lines.next() {
        let l = l.trim_start();
        let l = l.strip_prefix("export ").unwrap_or(l);
        let Some((k, v)) = l.split_once('=').filter(|_| !l.starts_with('#')) else { continue };
        let (k, v) = (k.trim(), v.trim_start());
        if k.is_empty() || k.contains(char::is_whitespace) {
            continue;
        }
        let value = match v.chars().next().filter(|c| matches!(c, '"' | '\'')) {
            Some(q) => {
                let mut body = v[1..].to_string();
                // 引号里可以跨行，例如私钥。
                while !closed(&body, q) {
                    match lines.next() {
                        Some(n) => {
                            body.push('\n');
                            body.push_str(n);
                        }
                        None => break,
                    }
                }
                let end = close(&body, q).unwrap_or(body.len());
                let raw = &body[..end];
                if q == '"' { raw.replace("\\n", "\n").replace("\\r", "\r").replace("\\\"", "\"").replace("\\\\", "\\") } else { raw.to_string() }
            }
            None => v.split(" #").next().unwrap_or_default().trim_end().to_string(),
        };
        out.insert(k.to_string(), value);
    }
    out
}
fn close(s: &str, q: char) -> Option<usize> {
    let mut escaped = false;
    s.char_indices().find(|(_, c)| {
        let hit = *c == q && !escaped;
        escaped = q == '"' && *c == '\\' && !escaped;
        hit
    }).map(|x| x.0)
}
fn closed(s: &str, q: char) -> bool {
    close(s, q).is_some()
}

pub fn read_env_file(path: &Path) -> Result<BTreeMap<String, String>> {
    match std::fs::read(path) {
        Ok(b) => Ok(parse_env(&crate::util::decode_text(&b).text)),
        Err(e) => Err(RpcError::new("envFile", format!("Cannot read {}: {e}", path.display())).with(json!({"path": path}))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variables() {
        let env = [(OsString::from("NAME"), OsString::from("值"))];
        let p = std::env::temp_dir();
        let v = Vars { project: &p, port: Some(81), env: &env };
        assert_eq!(v.expand("a ${env:NAME}-${env:NO}-${port} ${unknown} ${"), "a 值--81 ${unknown} ${");
        assert_eq!(v.expand("${workspaceFolder}/x"), format!("{}/x", p.display()));
        assert_eq!(v.path("./a/b"), p.join("a").join("b"));
        assert_eq!(v.path("${workspaceFolder}/c"), p.join("c"));
    }

    #[test]
    fn env_files() {
        let t = "# c\nA=1\nexport B = two words # note\nC=\"x\\ny \\\"q\\\"\" # c\nD='a # b'\nKEY=\"-----\nline2\n-----\"\nE=\nbad line\nURL=http://x/#a\n";
        let m = parse_env(t);
        let get = |k: &str| m.get(k).map(String::as_str);
        assert_eq!((get("A"), get("B"), get("C"), get("D")), (Some("1"), Some("two words"), Some("x\ny \"q\""), Some("a # b")));
        assert_eq!((get("KEY"), get("E"), get("URL"), m.len()), (Some("-----\nline2\n-----"), Some(""), Some("http://x/#a"), 7));
    }
}
