//! 在项目文件里搜索文字，以及按搜索结果替换。文本统一以 `\n` 换行后再匹配，写回时恢复原来的编码与换行。
use crate::util::decode_text;
use crate::engine::{Engine, Project};
use crate::error::{Result, RpcError};
use crate::modules::content::{text::encode_like, write_worktree};
use crate::modules::files::index::{bases, walk, Owner};
use crate::modules::local;
use crate::types::FileId;
use parking_lot::Mutex;
use regex::{Captures, Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

const MAX_SIZE: u64 = 8 << 20;
/// 预览里匹配处前后各留多少个字符。
const BEFORE: usize = 60;
const AFTER: usize = 200;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Query {
    pub text: String,
    #[serde(default)]
    pub regex: bool,
    #[serde(default)]
    pub case_sensitive: bool,
    #[serde(default)]
    pub words: bool,
    /// 文件名过滤，如 `*.java, !*Test.java`。
    #[serde(default)]
    pub mask: String,
    /// 只在这个目录里找。
    pub dir: Option<FileId>,
    /// 也搜索被忽略的文件。
    #[serde(default)]
    pub ignored: bool,
}

#[derive(Debug, Serialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Match {
    /// 0 起；列与长度按 UTF-16 码元。
    pub line: u32,
    pub column: u32,
    /// 匹配处在该行内的长度；跨行时只到行尾。
    pub length: u32,
    /// 所在行，去掉行首空白，过长时只截取附近。
    pub text: String,
    /// 匹配处在 `text` 中的位置。
    pub at: u32,
    /// 替换成什么；只在给出替换内容时返回。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replacement: Option<String>,
}
#[derive(Debug, Serialize)]
pub struct FileMatches {
    pub file: FileId,
    pub matches: Vec<Match>,
}
#[derive(Debug, Serialize)]
pub struct Found {
    pub files: Vec<FileMatches>,
    pub total: usize,
    pub truncated: bool,
}

pub fn compile(q: &Query) -> Result<Regex> {
    if q.text.is_empty() {
        return Err(RpcError::invalid("Empty query"));
    }
    let text = q.text.replace("\r\n", "\n");
    let mut p = if q.regex { text.clone() } else { regex::escape(&text) };
    if q.words {
        let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        let (a, b) = if q.regex { (true, true) } else { (word(text.chars().next()), word(text.chars().last())) };
        p = format!("{}(?:{p}){}", if a { r"\b" } else { "" }, if b { r"\b" } else { "" });
    }
    RegexBuilder::new(&p).case_insensitive(!q.case_sensitive).multi_line(true).size_limit(64 << 20).build().map_err(|e| {
        // 只留最后一行说明，前面是带箭头的多行示意。
        let m = e.to_string();
        RpcError::new("invalidRegex", m.lines().last().unwrap_or(&m).trim_start_matches("error: ").to_string())
    })
}

/// 替换内容的写法：正则模式下 `$1`、`${name}` 引用分组，`\n`、`\t`、`\\`、`\$` 为转义。
fn template(replacement: &str, regex: bool) -> String {
    let r = replacement.replace("\r\n", "\n");
    if !regex {
        return r.replace('$', "$$");
    }
    let mut out = String::new();
    let mut it = r.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\\' => match it.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('$') => out.push_str("$$"),
                Some(o) => out.push(o),
                None => out.push('\\'),
            },
            // `$1a` 指第 1 组后面跟着 a，而不是名为 1a 的组。
            '$' if it.peek().is_some_and(|c| c.is_ascii_digit()) => {
                out.push_str("${");
                while let Some(d) = it.next_if(|c| c.is_ascii_digit()) {
                    out.push(d);
                }
                out.push('}');
            }
            c => out.push(c),
        }
    }
    out
}
fn expand(c: &Captures, t: &str) -> String {
    let mut s = String::new();
    c.expand(t, &mut s);
    s
}

fn u16s(s: &str) -> u32 {
    s.encode_utf16().count() as u32
}

/// 逐个匹配，附上行号与列。空匹配没有意义，跳过。
fn each<'t>(re: &Regex, text: &'t str, mut f: impl FnMut(u32, u32, &'t str, Captures<'t>) -> bool) {
    let (mut line, mut start) = (0u32, 0usize);
    for c in re.captures_iter(text) {
        let m = c.get(0).unwrap();
        if m.is_empty() {
            continue;
        }
        while let Some(n) = text[start..m.start()].find('\n') {
            start += n + 1;
            line += 1;
        }
        let whole = &text[start..];
        let whole = &whole[..whole.find('\n').unwrap_or(whole.len())];
        if !f(line, (m.start() - start) as u32, whole, c) {
            return;
        }
    }
}

/// `at` 为匹配处在行内的字节位置。
fn preview(line: &str, at: usize, len: usize) -> (String, u32) {
    let end = (at + len).min(line.len());
    let lead = line.len() - line.trim_start().len();
    let mut from = lead.min(at);
    if line[from..at].chars().count() > BEFORE {
        from = line[..at].char_indices().rev().nth(BEFORE - 1).map_or(at, |x| x.0);
    }
    let to = line[end..].char_indices().nth(AFTER).map_or(line.len(), |x| end + x.0);
    // 匹配处本身可能就很长。
    let to = line[at..to].char_indices().nth(BEFORE + AFTER * 3).map_or(to, |x| at + x.0);
    (line[from..to].trim_end().to_string(), u16s(&line[from..at]))
}

fn matches_in(re: &Regex, text: &str, limit: usize, replace: Option<&str>) -> Vec<Match> {
    let mut v = vec![];
    each(re, text, |line, col, whole, c| {
        let at = col as usize;
        let len = c.get(0).unwrap().len().min(whole.len() - at);
        let (shown, pos) = preview(whole, at, len);
        v.push(Match { line, column: u16s(&whole[..at]), length: u16s(&whole[at..at + len]), text: shown, at: pos, replacement: replace.map(|t| expand(&c, t)) });
        v.len() < limit
    });
    v
}

fn read(path: &Path) -> Option<Vec<u8>> {
    let len = std::fs::metadata(path).ok()?.len();
    if len == 0 || len > MAX_SIZE {
        return None;
    }
    let b = std::fs::read(path).ok()?;
    // UTF-16 文件以 BOM 开头，里面的 0 不代表是二进制。
    let utf16 = b.starts_with(&[0xff, 0xfe]) || b.starts_with(&[0xfe, 0xff]);
    (utf16 || !b[..b.len().min(8000)].contains(&0)).then_some(b)
}

fn overrides(base: &Path, mask: &str) -> Result<ignore::overrides::Override> {
    let mut b = ignore::overrides::OverrideBuilder::new(base);
    let _ = b.case_insensitive(true);
    for m in mask.split([',', ';']).map(str::trim).filter(|m| !m.is_empty()) {
        b.add(m).map_err(|e| RpcError::new("invalidMask", e.to_string()))?;
    }
    b.build().map_err(|e| RpcError::new("invalidMask", e.to_string()))
}

/// 阻塞；取消时返回已经找到的部分。
pub fn search(p: &Project, q: &Query, limit: usize, replacement: Option<&str>, cancel: &CancellationToken) -> Result<Found> {
    let re = compile(q)?;
    let t = replacement.map(|r| template(r, q.regex));
    let bases = match &q.dir {
        Some(d) => {
            crate::modules::files::check_root(p, &d.root)?;
            vec![crate::util::join_repo_path(&d.root, &d.path)?]
        }
        None => bases(p),
    };
    let owner = Owner::new(p);
    let total = AtomicUsize::new(0);
    let found: Mutex<Vec<FileMatches>> = Default::default();
    // 多行的查询在原始字节上先判断会漏掉 CRLF 文件。
    let quick = !q.text.contains('\n') && !q.regex;
    for base in bases {
        let mut w = walk(&base, q.ignored);
        w.overrides(overrides(&base, &q.mask)?);
        w.build_parallel().run(|| {
            Box::new(|e| {
                if cancel.is_cancelled() || total.load(Ordering::Relaxed) >= limit {
                    return ignore::WalkState::Quit;
                }
                let Ok(e) = e else { return ignore::WalkState::Continue };
                if !e.file_type().is_some_and(|t| t.is_file()) {
                    return ignore::WalkState::Continue;
                }
                let Some(bytes) = read(e.path()) else { return ignore::WalkState::Continue };
                if quick && std::str::from_utf8(&bytes).is_ok_and(|s| !re.is_match(s)) {
                    return ignore::WalkState::Continue;
                }
                let d = decode_text(&bytes);
                let m = matches_in(&re, &d.text, limit, t.as_deref());
                if !m.is_empty() {
                    if let Some(file) = owner.file_id(e.path()) {
                        total.fetch_add(m.len(), Ordering::Relaxed);
                        found.lock().push(FileMatches { file, matches: m });
                    }
                }
                ignore::WalkState::Continue
            })
        });
    }
    let mut files = found.into_inner();
    files.sort_by(|a, b| (&a.file.root, &a.file.path).cmp(&(&b.file.root, &b.file.path)));
    let total = total.into_inner();
    Ok(Found { files, total, truncated: total >= limit })
}

#[derive(Debug, Deserialize)]
pub struct ReplaceFile {
    pub file: FileId,
    /// 要替换的匹配处 `[行, 列]`；缺省为全部。
    pub only: Option<Vec<(u32, u32)>>,
}
#[derive(Debug, Serialize, Default)]
pub struct Replaced {
    pub files: usize,
    pub replaced: usize,
    /// 没有替换的文件：内容已变化、含有无法还原的字节或写入失败。
    pub skipped: Vec<Skipped>,
}
#[derive(Debug, Serialize)]
pub struct Skipped {
    pub file: FileId,
    pub reason: String,
}

fn replace_one(abs: &Path, re: &Regex, t: &str, only: Option<&HashSet<(u32, u32)>>) -> Result<usize> {
    let raw = std::fs::read(abs)?;
    let d = decode_text(&raw);
    let mut out = String::with_capacity(d.text.len());
    let (mut last, mut n) = (0, 0);
    each(re, &d.text, |line, col, whole, c| {
        if only.is_none_or(|o| o.contains(&(line, u16s(&whole[..col as usize])))) {
            let m = c.get(0).unwrap();
            out.push_str(&d.text[last..m.start()]);
            out.push_str(&expand(&c, t));
            last = m.end();
            n += 1;
        }
        true
    });
    if n < only.map_or(1, |o| o.len()) {
        return Err(RpcError::new("fileChanged", "The file has changed since the search"));
    }
    out.push_str(&d.text[last..]);
    let bytes = encode_like(&out, &d.encoding, d.bom, if d.eol == "none" { "lf" } else { &d.eol }, Some(&raw))?;
    if bytes != raw {
        write_worktree(abs, &bytes)?;
    }
    Ok(n)
}

pub async fn replace(eng: &Arc<Engine>, p: &Arc<Project>, q: &Query, replacement: &str, files: Vec<ReplaceFile>) -> Result<Replaced> {
    let re = compile(q)?;
    let t = template(replacement, q.regex);
    let mut by_root: BTreeMap<PathBuf, Vec<ReplaceFile>> = BTreeMap::new();
    for f in files {
        crate::modules::files::check_root(p, &f.file.root)?;
        by_root.entry(f.file.root.clone()).or_default().push(f);
    }
    let mut out = Replaced::default();
    for (root, list) in by_root {
        let (re, t, dir) = (re.clone(), t.clone(), root.clone());
        let e = eng.clone();
        let work = move || {
            let (mut done, mut n, mut skipped) = (vec![], 0, vec![]);
            local::note(&e, &dir, list.iter().map(|f| &*f.file.path), local::Kind::Change);
            for f in list {
                let only = f.only.map(|v| v.into_iter().collect::<HashSet<_>>());
                match crate::util::join_repo_path(&dir, &f.file.path).and_then(|abs| replace_one(&abs, &re, &t, only.as_ref())) {
                    Ok(k) => {
                        n += k;
                        done.push(f.file.path);
                    }
                    Err(e) => skipped.push(Skipped { file: f.file, reason: e.message }),
                }
            }
            local::note(&e, &dir, done.iter().map(String::as_str), local::Kind::Replace);
            (done, n, skipped)
        };
        let (done, n, skipped) = {
            let _g = eng.write_lock(&root).await?;
            tokio::task::spawn_blocking(work).await.map_err(|e| RpcError::internal(e.to_string()))?
        };
        out.files += done.len();
        out.replaced += n;
        out.skipped.extend(skipped);
        eng.notify_worktree(p, &root, done);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(text: &str) -> Query {
        Query { text: text.into(), regex: false, case_sensitive: false, words: false, mask: String::new(), dir: None, ignored: false }
    }
    fn hits(q: &Query, text: &str) -> Vec<(u32, u32, u32)> {
        matches_in(&compile(q).unwrap(), text, 100, None).iter().map(|m| (m.line, m.column, m.length)).collect()
    }

    #[test]
    fn matching() {
        assert_eq!(hits(&q("ab"), "xAb\n中ab ab\n"), [(0, 1, 2), (1, 1, 2), (1, 4, 2)]);
        assert_eq!(hits(&Query { case_sensitive: true, ..q("ab") }, "Ab ab"), [(0, 3, 2)]);
        assert_eq!(hits(&Query { words: true, ..q("ab") }, "abc ab_ ab"), [(0, 8, 2)]);
        assert_eq!(hits(&Query { words: true, ..q("(ab") }, "x(ab y(abc"), [(0, 1, 3)]);
        assert_eq!(hits(&Query { regex: true, ..q("^a|b$") }, "ab\nxa\nab"), [(0, 0, 1), (0, 1, 1), (2, 0, 1), (2, 1, 1)]);
        assert_eq!(hits(&q("b\nc"), "ab\ncd"), [(0, 1, 1)]);
        assert!(hits(&Query { regex: true, ..q("x*") }, "abc").is_empty());
        assert_eq!(compile(&Query { regex: true, ..q("(") }).unwrap_err().code, "invalidRegex");
    }

    #[test]
    fn previews() {
        let long = format!("   {}ab{}", "x".repeat(500), "y".repeat(500));
        let (t, at) = preview(&long, 503, 2);
        assert_eq!((t.len(), at), (60 + 2 + 200, 60));
        assert_eq!(preview("   a中b  ", 7, 1), ("a中b".into(), 2));
        assert_eq!(preview("    ", 1, 2), ("".into(), 0));
    }

    #[test]
    fn replacement_templates() {
        let run = |re: &str, r: &str, regex: bool, s: &str| {
            let q = Query { regex, ..q(re) };
            let t = template(r, regex);
            compile(&q).unwrap().replace_all(s, |c: &Captures| expand(c, &t)).into_owned()
        };
        assert_eq!(run("a", "$1\\n", false, "xa"), "x$1\\n");
        assert_eq!(run(r"(\w)-(\w)", r"$2a$1\n\$", true, "x-y"), "yax\n$");
        assert_eq!(run(r"(?<k>\w)=", "${k}:", true, "a="), "a:");
    }
}
