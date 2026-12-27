//! source map：编译后的位置与源文件位置互相换算。TypeScript、打包工具的产物靠它才能在源文件里打断点。
use base64::Engine as _;
use serde_json::Value as Json;
use std::path::{Component, Path, PathBuf};

/// 断点所在的行没有代码时，往下最多找这么多行。
const SLIDE: u32 = 10;

#[derive(Clone, Copy)]
struct Seg {
    line: u32,
    column: u32,
    source: u32,
    from_line: u32,
    from_column: u32,
}

pub struct Map {
    sources: Vec<Option<PathBuf>>,
    /// 按生成后的位置排序。
    segs: Vec<Seg>,
}

/// 把 `.`、`..` 化简掉；不访问磁盘。
pub fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir if matches!(out.components().next_back(), Some(Component::Normal(_))) => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}
/// 供比较用的写法：Windows 上不分大小写，也不分两种斜杠。
pub fn key(p: &Path) -> String {
    let s = p.to_string_lossy();
    if cfg!(windows) { s.replace('\\', "/").to_lowercase() } else { s.into_owned() }
}

pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())).flatten();
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 脚本的地址 → 本机路径。Node 内部的脚本、`eval` 出来的没有路径。
pub fn url_to_path(url: &str) -> Option<PathBuf> {
    let url = url.split(['?', '#']).next()?;
    let p = match url.strip_prefix("file://") {
        // file:///D:/a、file:///a；带主机名的是网络共享。
        Some(r) if cfg!(windows) => match percent_decode(r) {
            r if r.starts_with('/') => PathBuf::from(r[1..].replace('/', "\\")),
            r => PathBuf::from(format!("\\\\{}", r.replace('/', "\\"))),
        },
        Some(r) => PathBuf::from(percent_decode(r)),
        None if cfg!(windows) => PathBuf::from(url.replace('/', "\\")),
        None => PathBuf::from(url),
    };
    p.is_absolute().then(|| normalize(&p))
}

/// 匹配这个文件的脚本地址的正则：路径可能是 `file:` 地址或裸路径，非 ASCII 字符可能编码过，盘符大小写不定。
pub fn url_pattern(p: &Path) -> String {
    let mut out = String::from("^(?:file:\\/{2,3})?");
    for c in p.to_string_lossy().chars() {
        if c == '/' || (cfg!(windows) && c == '\\') {
            out.push_str("[\\\\\\/]");
        } else if c.is_ascii_alphabetic() && cfg!(windows) {
            out.push_str(&format!("[{}{}]", c.to_ascii_lowercase(), c.to_ascii_uppercase()));
        } else if c.is_ascii_alphanumeric() {
            out.push(c);
        } else {
            let mut b = [0; 4];
            let coded: String = c.encode_utf8(&mut b).bytes().map(|b| format!("%{b:02X}")).collect();
            // 用码元写，避免在正则里转义。
            let plain: String = c.encode_utf16(&mut [0; 2]).iter().map(|u| format!("\\u{u:04x}")).collect();
            out.push_str(&format!("(?:{plain}|{coded})"));
        }
    }
    out + "(?:\\?.*)?$"
}

fn vlq(s: &mut std::slice::Iter<u8>) -> Option<i64> {
    let (mut v, mut shift) = (0i64, 0);
    loop {
        let d = match *s.next()? {
            c @ b'A'..=b'Z' => c - b'A',
            c @ b'a'..=b'z' => c - b'a' + 26,
            c @ b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as i64;
        v |= (d & 31) << shift;
        shift += 5;
        if d & 32 == 0 {
            return Some(if v & 1 == 1 { -(v >> 1) } else { v >> 1 });
        }
        if shift > 60 {
            return None;
        }
    }
}

impl Map {
    /// `url` 为脚本里写的 sourceMappingURL；`script` 为脚本自己的路径。
    pub fn load(url: &str, script: &Path, project: &Path) -> Option<Self> {
        let dir = script.parent()?;
        if let Some(d) = url.strip_prefix("data:") {
            let (head, body) = d.split_once(',')?;
            let text = if head.ends_with(";base64") { base64::engine::general_purpose::STANDARD.decode(body.trim()).ok()? } else { percent_decode(body).into_bytes() };
            return Self::parse(&text, dir, project);
        }
        let file = url_to_path(url).unwrap_or_else(|| normalize(&dir.join(percent_decode(url.split(['?', '#']).next().unwrap_or(url)))));
        Self::parse(&std::fs::read(&file).ok()?, file.parent()?, project)
    }

    pub fn parse(text: &[u8], dir: &Path, project: &Path) -> Option<Self> {
        // 有的工具在开头加一行防止脚本注入的字符。
        let text = text.strip_prefix(b")]}'").map_or(text, |t| &t[t.iter().position(|b| *b == b'\n').unwrap_or(0)..]);
        let v: Json = serde_json::from_slice(text).ok()?;
        let mut m = Self { sources: vec![], segs: vec![] };
        match v["sections"].as_array() {
            Some(list) => {
                for s in list {
                    let at = |k: &str| s["offset"][k].as_u64().unwrap_or(0) as u32;
                    m.add(&s["map"], dir, project, (at("line"), at("column")));
                }
            }
            None => m.add(&v, dir, project, (0, 0)),
        }
        m.segs.sort_by_key(|s| (s.line, s.column));
        (!m.segs.is_empty()).then_some(m)
    }

    fn add(&mut self, v: &Json, dir: &Path, project: &Path, (dl, dc): (u32, u32)) {
        let root = v["sourceRoot"].as_str().unwrap_or_default();
        let base = self.sources.len() as i64;
        let sources = v["sources"].as_array().cloned().unwrap_or_default();
        self.sources.extend(sources.iter().map(|s| resolve(s.as_str()?, root, dir, project)));
        let (mut source, mut from_line, mut from_column) = (0i64, 0i64, 0i64);
        for (i, line) in v["mappings"].as_str().unwrap_or_default().split(';').enumerate() {
            let mut column = 0i64;
            for seg in line.split(',').filter(|s| !s.is_empty()) {
                let it = &mut seg.as_bytes().iter();
                let Some(c) = vlq(it) else { continue };
                column += c;
                // 只有一个数的是没有来源的代码。
                let (Some(s), Some(l), Some(c)) = (vlq(it), vlq(it), vlq(it)) else { continue };
                source += s;
                from_line += l;
                from_column += c;
                if source < 0 || source as usize >= sources.len() || from_line < 0 || from_column < 0 || column < 0 {
                    continue;
                }
                self.segs.push(Seg { line: i as u32 + dl, column: column as u32 + if i == 0 { dc } else { 0 }, source: (base + source) as u32, from_line: from_line as u32, from_column: from_column as u32 });
            }
        }
    }

    pub fn sources(&self) -> impl Iterator<Item = &PathBuf> {
        self.sources.iter().flatten()
    }

    /// 生成后的位置 → (源文件, 行)，都从 0 起。
    pub fn original(&self, line: u32, column: u32) -> Option<(&Path, u32)> {
        let i = self.segs.partition_point(|s| (s.line, s.column) <= (line, column));
        // 语句开头的缩进没有对应关系时，取同一行的第一个。
        let s = i.checked_sub(1).map(|i| &self.segs[i]).filter(|s| s.line == line).or_else(|| self.segs.get(i).filter(|s| s.line == line))?;
        Some((self.sources[s.source as usize].as_deref()?, s.from_line))
    }

    /// 源文件的一行 → 生成后的若干位置，以及实际对应的源文件行（这一行没有代码时往下找最近的）。
    pub fn generated(&self, file: &str, line: u32) -> Option<(Vec<(u32, u32)>, u32)> {
        let ids: Vec<u32> = self.sources.iter().enumerate().filter(|(_, s)| s.as_deref().is_some_and(|s| key(s) == file)).map(|(i, _)| i as u32).collect();
        let near = self.segs.iter().filter(|s| ids.contains(&s.source) && (line..=line + SLIDE).contains(&s.from_line));
        let actual = near.clone().map(|s| s.from_line).min()?;
        // 一行里取最靠前的一处；同一处代码被复制到几个地方时每处都要。
        let first = near.clone().filter(|s| s.from_line == actual).map(|s| s.from_column).min()?;
        let mut at: Vec<(u32, u32)> = near.filter(|s| (s.from_line, s.from_column) == (actual, first)).map(|s| (s.line, s.column)).collect();
        // 同一行生成代码里的几段是同一条语句。
        at.sort();
        at.dedup_by_key(|a| a.0);
        Some((at, actual))
    }
}

fn resolve(source: &str, root: &str, dir: &Path, project: &Path) -> Option<PathBuf> {
    if let Some((scheme, rest)) = source.split_once("://").filter(|x| x.0.len() > 1) {
        if scheme == "file" {
            return url_to_path(source);
        }
        // webpack://名字/./src/a.ts?hash
        let rest = rest.split_once('/').map_or(rest, |x| x.1);
        let rest = percent_decode(rest.split('?').next()?);
        return dir.ancestors().take_while(|d| d.starts_with(project)).map(|d| normalize(&d.join(&rest))).find(|p| p.is_file());
    }
    let source = percent_decode(source);
    let p = match url_to_path(&source) {
        Some(p) => p,
        None => normalize(&url_to_path(root).unwrap_or_else(|| dir.join(percent_decode(root))).join(&source)),
    };
    Some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn abs(p: &str) -> PathBuf {
        if cfg!(windows) { PathBuf::from(format!("D:{}", p.replace('/', "\\"))) } else { p.into() }
    }

    #[test]
    fn positions_both_ways() {
        // const a: number = 1;\n\nfunction f(x: number) {\n  return x + a;\n}\n → 去掉类型，前面多一行 "use strict"。
        let text = r#"{"version":3,"file":"a.js","sourceRoot":"","sources":["../src/a.ts"],"names":[],"mappings":";AAAA,MAAM,CAAC,GAAW,CAAC,CAAC;AAEpB,SAAS,CAAC,CAAC,CAAS;IAClB,OAAO,CAAC,GAAG,CAAC,CAAC;AACf,CAAC"}"#;
        let m = Map::parse(text.as_bytes(), &abs("/p/dist"), &abs("/p")).unwrap();
        let src = abs("/p/src/a.ts");
        assert_eq!(m.sources().collect::<Vec<_>>(), [&src]);
        assert_eq!(m.original(1, 8), Some((src.as_path(), 0)));
        assert_eq!(m.original(3, 0), Some((src.as_path(), 3)));
        assert_eq!(m.original(9, 0), None);
        let k = key(&src);
        assert_eq!(m.generated(&k, 3), Some((vec![(3, 4)], 3)));
        // 空行落到下面的函数上。
        assert_eq!(m.generated(&k, 1), Some((vec![(2, 0)], 2)));
        assert_eq!(m.generated(&k, 40), None);
        assert_eq!(m.generated("other", 0), None);
    }

    #[test]
    fn addresses() {
        let p = abs("/a b/文.js");
        let coded = if cfg!(windows) { "file:///D:/a%20b/%E6%96%87.js" } else { "file:///a%20b/%E6%96%87.js" };
        assert_eq!(url_to_path(&format!("{coded}?t=1")), Some(p.clone()));
        assert_eq!(url_to_path("node:fs"), None);
        assert_eq!(url_to_path("evalmachine.<anonymous>"), None);
        let re = regex::Regex::new(&url_pattern(&p).replace("\\u", "\\x{").replace("\\x{0020", "\\x{0020}").replace("\\x{6587", "\\x{6587}").replace("\\x{002e", "\\x{002e}").replace("\\x{003a", "\\x{003a}")).unwrap();
        assert!(re.is_match(coded) && re.is_match(&p.to_string_lossy()));
        assert!(!re.is_match(&coded.replace("a%20b", "ab")));
    }
}
