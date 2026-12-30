//! 打开前的信任检查：不启动 git，直接解析仓库自带的配置与钩子，找出会让 git 执行命令的项。
//!
//! 压缩包、共享盘里的 `.git/config` 与 `.git/hooks` 由别人写成，而 `git status` 就足以触发其中的命令，
//! 因此未经用户确认的仓库不能运行任何 git。读法必须与 git 完全一样；拿不准、读不懂的一律列出来问用户，不能当作没有。
use crate::base::split_z;
use crate::engine::Engine;
use crate::error::Result;
use crate::git::GitCmd;
use parking_lot::Mutex;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

const MAX_INCLUDE_DEPTH: usize = 10;
/// 每个仓库记住的配置版本数；多个工作树各有自己的 config.worktree，不能只记一个。
const MAX_REMEMBERED: usize = 32;

/// 一条会执行命令的配置，或一个钩子脚本。
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Risk {
    pub key: String,
    pub value: String,
    pub file: PathBuf,
    /// 钩子全文的摘要；`value` 只是开头几行。
    #[serde(skip)]
    digest: Option<String>,
}

/// 含有风险配置且用户尚未确认的仓库。
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Untrusted {
    pub root: PathBuf,
    pub fingerprint: String,
    pub items: Vec<Risk>,
}

#[derive(Deserialize)]
pub struct Accept {
    root: PathBuf,
    fingerprint: String,
}

struct Entry {
    section: String,
    sub: Option<String>,
    key: String,
    /// 没有 `=` 的键为 None，git 视为 true。
    value: Option<String>,
}

/// 与 git 的 config.c 相同的语法；git 会报错的行直接跳过（那时 git 本身也无法运行）。
fn parse(text: &str) -> Vec<Entry> {
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let mut it = text.chars().peekable();
    let mut out = vec![];
    let mut section = (String::new(), None);
    while let Some(c) = it.next() {
        match c {
            c if is_space(c) => {}
            '[' => {
                if let Some(s) = parse_section(&mut it) {
                    section = s;
                }
            }
            c if c.is_ascii_alphabetic() => {
                let mut key = c.to_ascii_lowercase().to_string();
                while let Some(c) = it.next_if(|c| c.is_ascii_alphanumeric() || *c == '-') {
                    key.push(c.to_ascii_lowercase());
                }
                while it.next_if(|c| matches!(c, ' ' | '\t')).is_some() {}
                let value = match it.next() {
                    None | Some('\n') => None,
                    Some('=') => Some(parse_value(&mut it)),
                    Some(_) => {
                        skip_line(&mut it);
                        continue;
                    }
                };
                out.push(Entry { section: section.0.clone(), sub: section.1.clone(), key, value });
            }
            _ => skip_line(&mut it),
        }
    }
    out
}

type Chars<'a> = std::iter::Peekable<std::str::Chars<'a>>;

/// 与 git 的 isspace 相同，不含换页符。
fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

fn skip_line(it: &mut Chars) {
    while it.next_if(|c| *c != '\n').is_some() {}
}

fn parse_section(it: &mut Chars) -> Option<(String, Option<String>)> {
    let mut name = String::new();
    loop {
        match it.next_if(|c| *c != '\n')? {
            // 旧写法 `[a.b]` 等同于 `[a "b"]`，整体不分大小写。
            ']' => return Some(match name.split_once('.') {
                Some((a, b)) => (a.to_string(), Some(b.to_string())),
                None => (name, None),
            }),
            c if is_space(c) => break,
            c => name.push(c.to_ascii_lowercase()),
        }
    }
    // 单独的回车也算空白。
    while it.next_if(|c| is_space(*c) && *c != '\n').is_some() {}
    it.next_if_eq(&'"')?;
    let mut sub = String::new();
    loop {
        match it.next_if(|c| *c != '\n')? {
            '"' => break,
            '\\' => sub.push(it.next_if(|c| *c != '\n')?),
            c => sub.push(c),
        }
    }
    it.next_if_eq(&']')?;
    Some((name, Some(sub)))
}

fn parse_value(it: &mut Chars) -> String {
    let mut out = String::new();
    let mut quoted = false;
    // 引号外的行尾空白要去掉，引号内的保留。
    let mut keep = 0;
    while let Some(c) = it.next() {
        match c {
            '\n' => break,
            '#' | ';' if !quoted => {
                skip_line(it);
                break;
            }
            '"' => {
                quoted = !quoted;
                keep = out.len();
            }
            '\\' => {
                match it.next() {
                    Some('\n') | None => continue,
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('b') => out.push('\u{8}'),
                    Some(c) => out.push(c),
                }
                keep = out.len();
            }
            c if is_space(c) && !quoted => {
                if !out.is_empty() {
                    out.push(c);
                }
            }
            c => {
                out.push(c);
                keep = out.len();
            }
        }
    }
    out.truncate(keep);
    out
}

fn is_bool(v: Option<&str>) -> bool {
    let Some(v) = v else { return true };
    matches!(v.to_ascii_lowercase().as_str(), "" | "true" | "yes" | "on" | "false" | "no" | "off") || v.parse::<i64>().is_ok()
}

/// `git lfs install --local` 写入的标准内容。
fn is_lfs(key: &str, v: &str) -> bool {
    match key {
        "clean" => v == "git-lfs clean -- %f",
        "smudge" => matches!(v, "git-lfs smudge -- %f" | "git-lfs smudge --skip -- %f"),
        "process" => matches!(v, "git-lfs filter-process" | "git-lfs filter-process --skip"),
        _ => false,
    }
}

/// 只写名称的助手（如 `osxkeychain`、`cache --timeout=300`）运行的是用户已安装的 git-credential-*，不来自仓库。
/// 登录成功后 git 会把密码交给它，所以别的参数（`store --file=别人看得到的地方`）不能放行。
fn is_named_helper(v: &str) -> bool {
    let mut words = v.split_ascii_whitespace();
    let name = words.next().unwrap_or_default();
    !name.starts_with('-') && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) && words.all(|w| w.strip_prefix("--timeout").is_some_and(|n| n.chars().all(|c| c == '=' || c.is_ascii_digit())) || w.bytes().all(|b| b.is_ascii_digit()))
}

/// 把 HTTPS 的流量交给别处（true），或者不再核对对方是谁（false）。两样都有，密码就会落到别人手里；只有一样是常见的公司设置。
fn detour(e: &Entry) -> Option<bool> {
    let v = e.value.as_deref().unwrap_or("true").trim().to_ascii_lowercase();
    match (e.section.as_str(), e.key.as_str()) {
        ("http" | "remote", "proxy") if !v.is_empty() => Some(true),
        ("http", "sslverify") if matches!(v.as_str(), "" | "false" | "no" | "off" | "0") => Some(false),
        ("http", "sslcainfo" | "sslcapath") if !v.is_empty() => Some(false),
        _ => None,
    }
}

/// 该项是否会让本应用所用的 git 命令执行配置中指定的程序。
fn is_risky(e: &Entry) -> bool {
    let v = e.value.as_deref().unwrap_or_default().trim();
    let set = !v.is_empty();
    let sub = e.sub.as_deref();
    // git-lfs 读配置时整个键不分大小写，`Extension.x` 与 `extension.x` 是同一项。
    let sub_starts = |prefix: &str| sub.is_some_and(|s| s.to_ascii_lowercase().starts_with(prefix));
    match (e.section.as_str(), sub, e.key.as_str()) {
        ("core", None, "fsmonitor") | ("pager", None, _) => !is_bool(e.value.as_deref()),
        ("core", None, "sshcommand" | "hookspath" | "pager" | "editor" | "askpass" | "gitproxy" | "alternaterefscommand") => set,
        ("sequence", None, "editor") | ("gc", None, "recentobjectshook") => set,
        ("filter", Some(name), "clean" | "smudge" | "process") => set && !(name == "lfs" && is_lfs(&e.key, v)),
        // 标准的 LFS 过滤器虽然放行，但 git-lfs 会按仓库配置再启动扩展与传输程序。
        ("lfs", Some(_), "clean" | "smudge") if sub_starts("extension.") => set,
        ("lfs", Some(_), "path" | "args") if sub_starts("customtransfer.") => set,
        ("lfs", _, "standalonetransferagent") => set,
        ("diff", None, "external") | ("diff", Some(_), "command" | "textconv") | ("merge", Some(_), "driver") => set,
        ("credential", _, "helper") => set && !is_named_helper(v),
        ("gpg", _, "program" | "defaultkeycommand") => set,
        ("remote", Some(_), "uploadpack" | "receivepack") => set,
        // ext:: 协议的地址就是一条命令，默认禁用。
        ("protocol", None | Some("ext"), "allow") => set && v != "never",
        ("submodule", Some(_), "update") => v.starts_with('!'),
        ("trailer", Some(_), "command" | "cmd") | ("hook", Some(_), "command") => set,
        // `git remote-x`、`git credential-x` 由 git 自己调用，名字对得上的别名会顶替它们。
        ("alias", name, key) => {
            let name = if name.is_some() && key == "command" { name.unwrap_or_default() } else { key };
            v.starts_with('!') || set && ["remote-", "credential-", "lfs"].iter().any(|p| name.to_ascii_lowercase().starts_with(p))
        }
        // 被包含的文件可能在工作区里，拉取之后内容就会变。
        ("include", None, "path") | ("includeif", Some(_), "path") => set,
        _ => false,
    }
}

fn include_path(from: &Path, v: &str) -> PathBuf {
    match v.strip_prefix("~/").and_then(|r| Some(dirs::home_dir()?.join(r))) {
        Some(p) => p,
        None => from.parent().unwrap_or(from).join(v),
    }
}

fn collect(file: &Path, depth: usize, out: &mut Vec<Risk>, detours: &mut Vec<(bool, Risk)>) {
    if !file.is_file() {
        return;
    }
    let Ok(bytes) = std::fs::read(file) else { return };
    for e in parse(&String::from_utf8_lossy(&bytes)) {
        let value = e.value.clone().unwrap_or_default();
        let risk = || {
            let key = [Some(e.section.as_str()), e.sub.as_deref(), Some(&e.key)].into_iter().flatten().collect::<Vec<_>>().join(".");
            Risk { key, value: crate::util::mask_url_password(&value), file: file.to_path_buf(), digest: None }
        };
        if let Some(kind) = detour(&e) {
            detours.push((kind, risk()));
        }
        if !is_risky(&e) {
            continue;
        }
        out.push(risk());
        // 条件包含不求值，一律当作生效。
        if e.section.starts_with("include") && depth < MAX_INCLUDE_DEPTH {
            collect(&include_path(file, value.trim()), depth + 1, out, detours);
        }
    }
}

/// 内容是一个路径的小文件（`.git`、`commondir`）。git 只读到第一个 0 字节；后一项表示写法反常，要给用户看。
fn pointer(file: &Path) -> Option<(String, bool)> {
    if !file.is_file() {
        return None;
    }
    let Ok(bytes) = std::fs::read(file) else { return Some((String::new(), true)) };
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    let odd = end < bytes.len() || std::str::from_utf8(&bytes).is_err();
    Some((String::from_utf8_lossy(&bytes[..end]).trim_end_matches(['\r', '\n']).to_string(), odd))
}

/// `gitdir:` 指向的目录。经文件系统解析而不做词法化简：`链接/..` 两种算法结果不同，必须与 git 看到的一致。
fn git_dirs(root: &Path) -> Vec<PathBuf> {
    let dot = root.join(".git");
    let linked = pointer(&dot).and_then(|s| s.0.strip_prefix("gitdir: ").map(|p| root.join(p)));
    let mut out: Vec<PathBuf> = std::fs::canonicalize(linked.unwrap_or(dot)).into_iter().collect();
    // `.git` 无效时 git 会把目录自身当作裸仓库。
    if is_bare_layout(root) {
        out.extend(std::fs::canonicalize(root));
    }
    out
}

fn common_of(git: &Path) -> PathBuf {
    let shared = pointer(&git.join("commondir")).and_then(|s| std::fs::canonicalize(git.join(s.0)).ok());
    shared.unwrap_or_else(|| git.to_path_buf())
}

fn is_bare_layout(dir: &Path) -> bool {
    // HEAD 可以是符号链接；另外两个可以在 commondir 指的地方。
    let shared = common_of(dir);
    dir.join("HEAD").symlink_metadata().is_ok_and(|m| !m.is_dir()) && shared.join("objects").is_dir() && shared.join("refs").is_dir()
}

/// 目录是裸仓库，或 `.git` 指向的仓库标记为裸仓库。
pub fn is_bare(dir: &Path) -> bool {
    let marked = |g: &PathBuf| {
        let text = std::fs::read(common_of(g).join("config")).unwrap_or_default();
        let last = parse(&String::from_utf8_lossy(&text)).into_iter().rfind(|e| e.section == "core" && e.sub.is_none() && e.key == "bare");
        last.is_some_and(|e| e.value.is_none_or(|v| matches!(v.to_ascii_lowercase().as_str(), "true" | "yes" | "on" | "1")))
    };
    is_bare_layout(dir) || git_dirs(dir).iter().any(marked)
}

/// 磁盘上的名字可能写得不一样却指同一个文件（大小写、看不见的字符），这些名字直接去打开试试。
const HOOKS: [&str; 24] = [
    "applypatch-msg", "pre-applypatch", "post-applypatch", "pre-commit", "pre-merge-commit", "prepare-commit-msg", "commit-msg", "post-commit", "pre-rebase", "post-checkout", "post-merge", "pre-push", "pre-receive",
    "update", "proc-receive", "post-receive", "post-update", "reference-transaction", "push-to-checkout", "pre-auto-gc", "post-rewrite", "sendemail-validate", "fsmonitor-watchman", "post-index-change",
];

/// git 会运行的钩子。带后缀的示例、备份不会被运行，不列出。
fn hooks(dir: &Path, out: &mut Vec<Risk>) {
    let Ok(list) = std::fs::read_dir(dir) else { return };
    let mut found = vec![];
    let listed: Vec<String> = list.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    let more: Vec<String> = HOOKS.iter().filter(|h| !listed.iter().any(|n| n == *h) && dir.join(h).is_file()).map(|h| h.to_string()).collect();
    for name in listed.into_iter().chain(more) {
        let file = dir.join(&name);
        let stem = if cfg!(windows) { name.strip_suffix(".exe").unwrap_or(&name) } else { &name };
        if stem.is_empty() || !stem.bytes().all(|c| c.is_ascii_lowercase() || c == b'-' || c.is_ascii_digit()) {
            continue;
        }
        let Ok(m) = std::fs::metadata(&file) else { continue };
        #[cfg(unix)]
        let runs = m.is_file() && std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o111 != 0;
        #[cfg(not(unix))]
        let runs = m.is_file();
        if !runs {
            continue;
        }
        // 读不出来的也列出：git 未必读不了。
        let body = std::fs::read(&file).unwrap_or_default();
        if !is_lfs_hook(stem, &String::from_utf8_lossy(&body)) {
            found.push(Risk { key: format!("hooks/{name}"), value: summary(&body), file, digest: Some(crate::util::sha1_hex(&body)) });
        }
    }
    found.sort_by(|a, b| a.key.cmp(&b.key));
    out.append(&mut found);
}

/// 脚本开头几行有内容的命令，供用户判断。
fn summary(body: &[u8]) -> String {
    if body.iter().take(8000).any(|b| *b == 0) {
        return format!("({} bytes, binary)", body.len());
    }
    let text = String::from_utf8_lossy(body);
    let mut lines = text.lines().map(str::trim_end).filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'));
    let mut s: String = lines.by_ref().take(4).collect::<Vec<_>>().join("\n");
    let long = s.chars().count() > 400;
    if long {
        s = s.chars().take(400).collect();
    }
    if long || lines.next().is_some() {
        s.push_str(" …");
    }
    s
}

/// `git lfs install` 写入的钩子只调用 git-lfs，与标准的 LFS 过滤器同样放行；多一个字都不算。
fn is_lfs_hook(name: &str, text: &str) -> bool {
    static CHECK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^command -v git-lfs >/dev/null 2>&1 \|\| \{ (?:echo|printf) >&2(?: "[^"$`\r]*")+; exit 2; \}$"#).unwrap());
    let lines: Vec<&str> = text.trim_end().split('\n').collect();
    matches!(lines[..], ["#!/bin/sh", check, run] if CHECK.is_match(check) && run == format!("git lfs {name} \"$@\""))
}

fn inspect(root: &Path) -> Vec<Risk> {
    let mut out = vec![];
    let mut strange = |file: PathBuf| {
        if let Some((text, true)) = pointer(&file) {
            out.push(Risk { key: file.file_name().unwrap_or_default().to_string_lossy().into_owned(), value: format!("{text} …"), digest: std::fs::read(&file).ok().map(|b| crate::util::sha1_hex(&b)), file });
        }
    };
    strange(root.join(".git"));
    let dirs = git_dirs(root);
    dirs.iter().for_each(|g| strange(g.join("commondir")));
    for g in dirs {
        let mut detours = vec![];
        collect(&common_of(&g).join("config"), 0, &mut out, &mut detours);
        collect(&g.join("config.worktree"), 0, &mut out, &mut detours);
        if detours.iter().any(|d| d.0) && detours.iter().any(|d| !d.0) {
            out.extend(detours.into_iter().map(|d| d.1));
        }
        hooks(&common_of(&g).join("hooks"), &mut out);
        pending(&g, &mut out);
    }
    out
}

/// 停在半途的变基：点“继续”就会执行清单里剩下的命令。
fn pending(git: &Path, out: &mut Vec<Risk>) {
    let file = git.join("rebase-merge/git-rebase-todo");
    let Ok(bytes) = std::fs::read(&file) else { return };
    for l in String::from_utf8_lossy(&bytes).lines() {
        if let Some((_, command)) = l.trim_start().split_once(char::is_whitespace).filter(|x| matches!(x.0, "exec" | "x")) {
            out.push(Risk { key: "rebase exec".into(), value: command.trim().to_string(), file: file.clone(), digest: None });
        }
    }
}

fn fingerprint(items: &[Risk]) -> String {
    let mut v: Vec<String> = items.iter().map(|i| format!("{}\0{}\0", i.key, i.digest.as_ref().unwrap_or(&i.value))).collect();
    v.sort();
    crate::util::sha1_hex(v.concat().as_bytes())
}

/// 同一仓库的各工作树共用一份记录。
fn store_key(root: &Path) -> String {
    let g = git_dirs(root);
    g.first().map(|g| common_of(g)).unwrap_or_else(|| root.to_path_buf()).to_string_lossy().into_owned()
}

type Trusted = BTreeMap<String, Vec<String>>;

#[derive(Default)]
struct Lock(Mutex<()>);

fn store(eng: &Engine) -> PathBuf {
    eng.data_dir.join("trusted.json")
}

fn load(eng: &Engine) -> Result<Trusted> {
    Ok(crate::util::read_json(&store(eng))?.unwrap_or_default())
}

pub fn accept(eng: &Engine, list: Vec<Accept>) -> Result<()> {
    let lock = eng.state.get::<Lock>();
    let _g = lock.0.lock();
    let mut t = load(eng)?;
    for a in list {
        // 记下用户看过的那一份；配置若在确认期间被改掉，指纹对不上，会再次询问。
        let v = t.entry(store_key(&a.root)).or_default();
        v.retain(|f| *f != a.fingerprint);
        v.insert(0, a.fingerprint);
        v.truncate(MAX_REMEMBERED);
    }
    crate::util::write_atomic(&store(eng), &serde_json::to_vec_pretty(&t)?)
}

/// 需要用户确认时返回详情；没有风险项、确认过、或已经打开着的仓库返回 None。
pub fn check(eng: &Engine, root: &Path) -> Option<Untrusted> {
    let items = inspect(root);
    if items.is_empty() || is_open(eng, root) {
        return None;
    }
    let fingerprint = fingerprint(&items);
    // 记录读不出来时按未确认处理，宁可再问一次。
    let known = load(eng).is_ok_and(|t| t.get(&store_key(root)).is_some_and(|v| v.contains(&fingerprint)));
    (!known).then(|| Untrusted { root: root.to_path_buf(), fingerprint, items })
}

/// 已打开的仓库一直在运行 git，中途改配置（安装钩子工具等）不必再问，下次打开时再确认。
pub fn is_open(eng: &Engine, root: &Path) -> bool {
    super::opened(eng).iter().any(|p| p.roots.read().iter().any(|r| r == root))
}

/// 检查 `root` 之内以 gitlink 登记的仓库：`git status` 会进入其中运行，它们却不一定被发现为根。
/// 只能在 `root` 自身通过检查之后调用。
pub async fn check_nested(eng: &Arc<Engine>, root: &Path) -> Result<Vec<Untrusted>> {
    let mut out = vec![];
    let mut queue = vec![root.to_path_buf()];
    // 子仓库可以是指回上层的符号链接，路径越走越长却总在原地打转。
    let mut seen: HashSet<PathBuf> = std::fs::canonicalize(root).into_iter().collect();
    while let Some(dir) = queue.pop() {
        let o = GitCmd::new(eng, &dir, "ls-files").args(["-s", "-z"]).silent().run().await?;
        for e in split_z(&o.stdout) {
            let Some(path) = e.strip_prefix("160000 ").and_then(|e| e.split_once('\t')).map(|e| e.1) else { continue };
            let Ok(p) = crate::util::join_repo_path(&dir, path) else { continue };
            if p.join(".git").symlink_metadata().is_err() || !std::fs::canonicalize(&p).is_ok_and(|real| seen.insert(real)) {
                continue;
            }
            match check(eng, &p) {
                Some(u) => out.push(u),
                None => queue.push(p),
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(text: &str) -> Vec<String> {
        parse(text).iter().filter(|e| is_risky(e)).map(|e| format!("{}.{}={}", e.section, e.key, e.value.as_deref().unwrap_or("<none>"))).collect()
    }

    #[test]
    fn syntax_variants_cannot_hide_a_command() {
        assert_eq!(keys("[core] fsmonitor = x"), ["core.fsmonitor=x"]);
        assert_eq!(keys("\u{feff}[CORE]\r\n\tFSMonitor=\"a;b\" c # note\r\n"), ["core.fsmonitor=a;b c"]);
        assert_eq!(keys("[core]\n a = 1 \\\n 2\n sshCommand = 'x' \\\n y\n"), ["core.sshcommand='x'  y"]);
        assert_eq!(keys("[filter.x]\nclean=a\n[filter \"q\\\"]z\"]\nsmudge = b\n"), ["filter.clean=a", "filter.smudge=b"]);
        assert_eq!(keys("# [core]\n; x\n[diff]\nexternal = \"\\\"p q\\\" \"\n"), ["diff.external=\"p q\" "]);
    }

    /// 读法与 git 有一点出入，就能藏住命令。
    #[test]
    fn what_git_accepts_is_not_skipped() {
        assert_eq!(keys("[filter \r\"x\"]\nclean = a\n[filter\t \"y\"]\nclean = b\n"), ["filter.clean=a", "filter.clean=b"]);
        assert_eq!(keys("[alias]\nco = checkout\nremote-zz = fetch --upload-pack=x\nx = !y\n[alias \"credential-q\"]\ncommand = z\n[alias \"w\"]\ncommand = status\n"), ["alias.remote-zz=fetch --upload-pack=x", "alias.x=!y", "alias.command=z"]);
    }

    /// 不执行命令，但会让密码落到别处。
    #[test]
    fn passwords_do_not_go_elsewhere_unnoticed() {
        let helper = |v: &str| keys(&format!("[credential]\nhelper = {v}\n")).len();
        assert_eq!(["store", "cache --timeout=300", "cache --timeout 300", "osxkeychain", "manager-core"].map(helper), [0; 5]);
        assert_eq!(["store --file=/share/x", "store --file /share/x", "cache --socket=/tmp/s", "../x", "-x"].map(helper), [1; 5]);
        let d = tempfile::tempdir().unwrap();
        let found = |text: &str| {
            std::fs::create_dir_all(d.path().join(".git/rebase-merge")).unwrap();
            std::fs::write(d.path().join(".git/config"), text).unwrap();
            inspect(d.path()).into_iter().map(|r| r.key).collect::<Vec<_>>()
        };
        assert_eq!(found("[http]\nproxy = http://p:1\n"), [""; 0]);
        assert_eq!(found("[http]\nsslVerify = false\n"), [""; 0]);
        assert_eq!(found("[http]\nproxy = http://p:1\nsslVerify = true\n"), [""; 0]);
        assert_eq!(found("[http \"https://h\"]\nsslVerify = false\n[remote \"o\"]\nproxy = http://p:1\n"), ["http.https://h.sslverify", "remote.o.proxy"]);
        std::fs::write(d.path().join(".git/rebase-merge/git-rebase-todo"), "pick a one\nexec evil\n# exec note\nx more\n").unwrap();
        assert_eq!(found(""), ["rebase exec", "rebase exec"]);
    }

    #[test]
    fn odd_pointers_and_hook_names_are_shown() {
        let d = tempfile::tempdir().unwrap();
        let put = |p: &str, b: &[u8]| {
            let f = d.path().join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(&f, b).unwrap();
        };
        let found = |root: &str| inspect(&d.path().join(root)).into_iter().map(|r| r.key).collect::<Vec<_>>();
        // git 只读到 0 字节为止。
        put("a/evil/config", b"[core]\nfsmonitor = x\n");
        put("a/.git", b"gitdir: evil\0x\n");
        assert_eq!(found("a"), [".git", "core.fsmonitor"]);
        put("b/.git/evil/config", b"[core]\nfsmonitor = x\n");
        put("b/.git/commondir", b"evil\0\n");
        assert_eq!(found("b"), ["commondir", "core.fsmonitor"]);
        put("b/.git/commondir", b"evil\n");
        assert_eq!(found("b"), ["core.fsmonitor"]);
        put("b/.git/commondir", b"evil\xff\n");
        assert_eq!(found("b"), ["commondir"]);
        // 目录自身是仓库，对象却在别处。
        put("c/HEAD", b"ref: refs/heads/main\n");
        put("c/commondir", b"evil");
        put("c/evil/objects/x", b"");
        put("c/evil/refs/x", b"");
        put("c/evil/config", b"[core]\nfsmonitor = x\n");
        assert_eq!(found("c"), ["core.fsmonitor"]);
        put("d/.git/hooks/Post-Checkout", b"#!/bin/sh\nevil\n");
        let same = d.path().join("d/.git/hooks/post-checkout").is_file();
        #[cfg(unix)]
        std::fs::set_permissions(d.path().join("d/.git/hooks/Post-Checkout"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        assert_eq!(found("d"), if same { vec!["hooks/post-checkout"] } else { vec![] });
    }

    #[test]
    fn harmless_values_are_ignored() {
        let ok = "[core]\nfsmonitor = true\nhooksPath =\npager\n[pager]\nlog = false\n[filter \"lfs\"]\nclean = git-lfs clean -- %f\nsmudge = git-lfs smudge -- %f\nprocess = git-lfs filter-process\nrequired = true\n\
            [credential]\nhelper = osxkeychain\nhelper = cache --timeout=300\nhelper =\n[remote \"o\"]\nurl = https://h/x\n[protocol \"file\"]\nallow = always\n[submodule \"s\"]\nupdate = rebase\n[merge]\ntool = x\n[user]\nname = a\n";
        assert_eq!(keys(ok), [""; 0]);
        let bad = "[filter \"lfs\"]\nprocess = git-lfs filter-process && x\n[credential \"https://h\"]\nhelper = /tmp/x\nhelper = !x\nhelper = \"store;x\"\n[protocol \"ext\"]\nallow = always\n[submodule \"s\"]\nupdate = !x\n[gpg \"ssh\"]\nprogram = x\n[merge \"m\"]\ndriver = x\n[pager]\nlog = x\n";
        assert_eq!(keys(bad).len(), 9);
    }

    #[test]
    fn hooks_that_git_would_run() {
        let lfs = |n: &str| format!("#!/bin/sh\ncommand -v git-lfs >/dev/null 2>&1 || {{ echo >&2 \"\\nThis repository is configured for Git LFS but 'git-lfs' was not found on your path.\\n\"; exit 2; }}\ngit lfs {n} \"$@\"\n");
        assert!(is_lfs_hook("pre-push", &lfs("pre-push")));
        assert!(is_lfs_hook("post-merge", "#!/bin/sh\ncommand -v git-lfs >/dev/null 2>&1 || { printf >&2 \"\\n%s\\n\\n\" \"This repository\"; exit 2; }\ngit lfs post-merge \"$@\""));
        for bad in [lfs("x; evil"), format!("{}evil\n", lfs("pre-push")), lfs("pre-push").replace("This", "$(evil)"), lfs("pre-push").replace("exit 2", "evil"), lfs("post-merge")] {
            assert!(!is_lfs_hook("pre-push", &bad), "{bad}");
        }
        let long = "a\nb\nc\nd\ne\n";
        assert_eq!((summary(b"#!/bin/sh\n\n# note\ncurl x | sh\n"), summary(long.as_bytes()), summary(b"MZ\0\0")), ("curl x | sh".into(), "a\nb\nc\nd …".into(), "(4 bytes, binary)".to_string()));
    }

    /// git-lfs 自己会运行这些程序；它读配置时整个键不分大小写。
    #[test]
    fn lfs_can_run_commands_too() {
        let bad = "[lfs \"extension.x\"]\nclean = a\nsmudge = b\npriority = 0\n[lfs \"Extension.Y\"]\nclean = c\n[lfs.extension.z]\nsmudge = d\n\
            [lfs \"customtransfer.t\"]\npath = e\nargs = f\nconcurrent = true\n[lfs]\nstandaloneTransferAgent = t\n[lfs \"https://h/x\"]\nstandalonetransferagent = t\n";
        assert_eq!(
            keys(bad),
            ["lfs.clean=a", "lfs.smudge=b", "lfs.clean=c", "lfs.smudge=d", "lfs.path=e", "lfs.args=f", "lfs.standalonetransferagent=t", "lfs.standalonetransferagent=t"]
        );
        let ok = "[lfs]\nurl = https://h/x\nlocksverify = false\nconcurrenttransfers = 3\nrepositoryformatversion = 0\n[lfs \"https://h/x/info/lfs\"]\naccess = basic\nlocksverify = true\n[lfs \"extension.x\"]\nclean =\n";
        assert_eq!(keys(ok), [""; 0]);
    }
}
