//! 从外部打开：命令行参数、文件管理器的“打开方式”、macOS 的打开事件、`peekide://` 链接。
//!
//! 目录打开为项目。文件若属于某个窗口里已经打开的项目，就交给那个窗口；其余的放进单文件窗口。
//! 怎么呈现由前端决定，这里只负责弄清楚“打开什么、交给谁”。
use crate::{focus, same_path, Windows};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter, Manager, State, Url, WebviewWindow};

pub const SCHEME: &str = "peekide";
/// Windows 登记链接时用的参数，见 shell_menu.rs。
pub const OPEN_URL: &str = "--open-url";

/// 行列从 1 起；没有给出时为空。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileAt {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<u32>,
    /// 看改动，而不是文件本身；path 是目录时为它下面的全部改动。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<Review>,
}
/// 没提交的改动，或 AI 这一轮的改动。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Review {
    Changes,
    Round,
}

#[derive(Debug, Default, PartialEq)]
pub struct Request {
    pub directory: Option<String>,
    pub files: Vec<FileAt>,
}

impl Request {
    pub fn is_empty(&self) -> bool {
        self.directory.is_none() && self.files.is_empty()
    }
    fn add(&mut self, path: PathBuf, line: Option<u32>, column: Option<u32>) {
        let Some(p) = canonical(&path) else { return };
        if Path::new(&p).is_dir() {
            self.directory.get_or_insert(p);
        } else {
            self.files.push(FileAt { path: p, line, column, review: None });
        }
    }
    /// 看改动：给的是目录就看全部，是文件就看这一个。它在哪个工程里等打开时再找。
    fn review(&mut self, path: &Path) {
        if let Some(p) = canonical(path) {
            self.files.push(FileAt { path: p, line: None, column: None, review: Some(Review::Changes) });
        }
    }
}

/// 绝对路径。文件还不存在也可以（用户可能想看看它在不在），但所在目录必须存在。
fn canonical(p: &Path) -> Option<String> {
    let full = p.canonicalize().or_else(|_| Ok::<_, std::io::Error>(p.parent().ok_or(std::io::ErrorKind::NotFound)?.canonicalize()?.join(p.file_name().ok_or(std::io::ErrorKind::NotFound)?))).ok()?;
    // canonicalize 在 Windows 上返回 \\?\ 前缀，git 与资源管理器都不认。
    let s = full.to_string_lossy().into_owned();
    Some(match s.strip_prefix(r"\\?\") {
        Some(rest) if rest.starts_with(r"UNC\") => format!(r"\\{}", &rest[4..]),
        Some(rest) => rest.to_string(),
        None => s,
    })
}

/// `文件:行:列`、`文件:行`。磁盘上真有这个名字的文件时不拆。
fn split_position(a: &str) -> (&str, Option<u32>, Option<u32>) {
    let number = |s: &str| s.parse::<u32>().ok().filter(|n| *n > 0);
    let Some((rest, last)) = a.rsplit_once(':') else { return (a, None, None) };
    let Some(last) = number(last).filter(|_| rest.len() > 1) else { return (a, None, None) };
    match rest.rsplit_once(':') {
        // 盘符后面的冒号不是分隔符。
        Some((path, line)) if path.len() > 1 && number(line).is_some() => (path, number(line), Some(last)),
        _ => (rest, Some(last), None),
    }
}

/// 命令行参数，第一个是程序自己。`--goto`、`-g` 与 VS Code 写法相同，写不写都一样。
pub fn parse(args: &[String], cwd: &Path) -> Request {
    let mut r = Request::default();
    // 系统打开链接时用的写法：只认这一个，后面的一概不理。
    // 有的程序不转义引号，链接里就能夹带别的参数。
    if args.get(1).is_some_and(|a| a == OPEN_URL) {
        return args.get(2).and_then(|u| link(&Url::parse(u).ok()?)).unwrap_or_default();
    }
    let mut options = true;
    let mut args = args.iter().skip(1);
    while let Some(a) = args.next() {
        if options && a == "--" {
            options = false;
        } else if options && a == "--open-json" {
            if let Some(j) = args.next().and_then(|j| serde_json::from_str::<Json>(j).ok()) {
                let at = j.location.unwrap_or_default();
                r.add(cwd.join(j.path), at.line, at.column);
            }
        } else if options && a == "--review" {
            r.review(&args.next().map_or(cwd.to_path_buf(), |p| cwd.join(p)));
        } else if options && a.starts_with('-') {
            // 不认识的选项忽略：系统、安装程序会带上自己的。
        } else if a.starts_with(&format!("{SCHEME}:")) || a.starts_with("file://") {
            // Linux 的文件管理器把文件写成 file:// 地址。
            if let Ok(u) = Url::parse(a) {
                merge(&mut r, urls(&[u]));
            }
        } else if cwd.join(a).exists() {
            r.add(cwd.join(a), None, None);
        } else {
            let (path, line, column) = split_position(a);
            r.add(cwd.join(path), line, column);
        }
    }
    r
}

/// Codex 的“自定义打开方式”给出的格式，只有它带得上行号。
#[derive(Deserialize)]
struct Json {
    path: String,
    location: Option<Location>,
}
#[derive(Deserialize, Default)]
struct Location {
    line: Option<u32>,
    column: Option<u32>,
}

fn merge(r: &mut Request, other: Request) {
    r.directory = r.directory.take().or(other.directory);
    r.files.extend(other.files);
}

/// `peekide://open?file=<路径>&line=12&column=3`、`?folder=<路径>`，以及看改动的 `peekide://review?path=<路径>`。
///
/// 任何网页都能发起链接，因此只接受本机的绝对路径：打开网络路径会把登录凭据发给对方的服务器。
pub fn link(u: &Url) -> Option<Request> {
    let what = u.host_str().filter(|h| u.scheme() == SCHEME && ["open", "review"].contains(h))?;
    let get = |k: &str| u.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.into_owned());
    let path = if what == "review" { get("path") } else { get("file").or_else(|| get("folder")) }?;
    let p = Path::new(&path);
    if !local(p) || path.contains('\0') {
        return None;
    }
    let mut r = Request::default();
    if what == "review" {
        r.review(p);
        return (!r.is_empty()).then_some(r);
    }
    r.add(p.to_path_buf(), get("line").and_then(|v| v.parse().ok()), get("column").and_then(|v| v.parse().ok()));
    (!r.is_empty()).then_some(r)
}

/// 本机上的绝对路径。网页也能写链接：网络路径哪怕只是看一眼，Windows 也会向那台主机发出登录信息。
fn local(p: &Path) -> bool {
    #[cfg(windows)]
    // 看解析结果而不是开头的字符：`\/主机/共享` 这样混着写的也是网络路径。
    let ok = matches!(p.components().next(), Some(std::path::Component::Prefix(x)) if matches!(x.kind(), std::path::Prefix::Disk(_)));
    #[cfg(not(windows))]
    let ok = !p.to_string_lossy().starts_with("//");
    ok && p.is_absolute()
}

/// 系统送来的地址：文件，或者链接。
pub fn urls(list: &[Url]) -> Request {
    let mut r = Request::default();
    for u in list {
        if u.scheme() == "file" {
            if let Ok(p) = u.to_file_path() {
                r.add(p, None, None);
            }
        } else if let Some(l) = link(u) {
            merge(&mut r, l);
        }
    }
    r
}

/// 路径是否在目录里面；Windows 上不分大小写。
fn inside(path: &str, dir: &str) -> bool {
    Path::new(path).ancestors().skip(1).any(|a| same_path(&a.to_string_lossy(), dir))
}

/// AI 通过 MCP 要给用户看的东西。
pub fn from_mcp(v: &serde_json::Value) -> Request {
    let get = |k: &str| v[k].as_str().map(str::to_string);
    let line = v["line"].as_u64().map(|l| l as u32);
    let path = get("file").or_else(|| get("directory")).unwrap_or_default();
    Request { directory: get("directory"), files: vec![FileAt { path, line, column: None, review: serde_json::from_value(v["review"].clone()).ok().flatten() }] }
}

/// 照请求打开。需要新建窗口，因此不能在主线程的窗口过程里直接调用。
pub fn run(app: &AppHandle, mut r: Request) -> tauri::Result<()> {
    // 看改动离不开工程：先找到它在哪个工程里。
    if let Some(f) = r.files.iter().find(|f| f.review.is_some()).filter(|_| r.directory.is_none()) {
        let p = Path::new(&f.path);
        let eng = &app.state::<crate::Core>().0;
        let owner = peekide_core::modules::project::enclosing(eng, &if p.is_dir() { p.join("_") } else { p.to_path_buf() });
        r.directory = owner["path"].as_str().map(str::to_string).or_else(|| p.is_dir().then(|| f.path.clone()));
        if r.directory.is_none() {
            r.files.iter_mut().for_each(|f| f.review = None);
        }
    }
    if let Some(d) = r.directory {
        let label = crate::show_project(app, Some(d.clone()), false)?;
        // 刚开的窗口还没来得及登记它的项目，属于这个目录的直接放进它的信箱。
        let (here, rest): (Vec<_>, Vec<_>) = r.files.into_iter().partition(|f| f.review.is_some() || inside(&f.path, &d));
        if !here.is_empty() {
            deliver(app, &label, here);
        }
        r.files = rest;
    }
    if r.files.is_empty() {
        return Ok(());
    }
    let state = app.state::<Windows>();
    let mut loose = vec![];
    let mut owned: Vec<(String, Vec<FileAt>)> = vec![];
    {
        let (projects, parked) = (state.projects.lock().unwrap(), state.parked.lock().unwrap());
        // 正在看的在前：同一个项目不会既在前台又在后台，次序只影响一样长的情形。
        let open: Vec<(&str, &str)> = projects
            .iter()
            .filter(|(l, _)| !l.starts_with(crate::PANEL))
            .map(|(l, p)| (l.as_str(), p.path.as_str()))
            .chain(parked.iter().flat_map(|(l, v)| v.iter().map(|p| (l.as_str(), p.path.as_str()))))
            .collect();
        for f in r.files {
            let owner = owner(&open, &f.path);
            match owner {
                Some(l) => match owned.iter_mut().find(|(o, _)| *o == l) {
                    Some((_, v)) => v.push(f),
                    None => owned.push((l, vec![f])),
                },
                None => loose.push(f),
            }
        }
    }
    for (label, files) in owned {
        deliver(app, &label, files);
    }
    if !loose.is_empty() {
        let current = state.loose.lock().unwrap().clone().filter(|l| app.get_webview_window(l).is_some());
        match current {
            Some(l) => deliver(app, &l, loose),
            None => {
                let label = format!("files-{}", peekide_core::util::random_id());
                *state.loose.lock().unwrap() = Some(label.clone());
                state.files.lock().unwrap().insert(label.clone(), loose);
                crate::create_loose_window(app, &label)?;
            }
        }
    }
    Ok(())
}

/// 文件属于哪个窗口：项目套着项目时归最里面的那个。
fn owner(open: &[(&str, &str)], file: &str) -> Option<String> {
    open.iter().rev().filter(|(_, dir)| inside(file, dir)).max_by_key(|(_, dir)| dir.len()).map(|(l, _)| l.to_string())
}

/// 先放进信箱再通知：窗口可能还没加载完，它准备好之后会自己来取。
fn deliver(app: &AppHandle, label: &str, files: Vec<FileAt>) {
    app.state::<Windows>().files.lock().unwrap().entry(label.into()).or_default().extend(files);
    if let Some(w) = app.get_webview_window(label) {
        focus(&w);
        let _ = app.emit_to(label, "open-files", ());
    }
}

/// 窗口来取要它打开的文件。
#[tauri::command]
pub fn take_files(window: WebviewWindow, state: State<'_, Windows>) -> Vec<FileAt> {
    state.files.lock().unwrap().remove(window.label()).unwrap_or_default()
}

/// 前端要打开项目之外的文件时（拖进窗口、换到别的窗口），走同一套规则。
#[tauri::command]
pub async fn open_files(app: AppHandle, files: Vec<FileAt>) -> Result<(), String> {
    run(&app, Request { directory: None, files }).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(p: &Path, line: Option<u32>, column: Option<u32>) -> FileAt {
        FileAt { path: canonical(p).unwrap(), line, column, review: None }
    }

    #[test]
    fn files_go_to_the_innermost_open_project() {
        let open = [("main", "/w/a"), ("two", "/w/a/sub"), ("main", "/w/b")];
        assert_eq!(owner(&open, "/w/a/x.rs").as_deref(), Some("main"));
        assert_eq!(owner(&open, "/w/a/sub/x.rs").as_deref(), Some("two"));
        assert_eq!(owner(&open, "/w/b/x.rs").as_deref(), Some("main"));
        assert_eq!((owner(&open, "/w/c/x.rs"), owner(&open, "/w/ab/x.rs")), (None, None));
    }

    #[test]
    fn command_line() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        std::fs::write(dir.join("a 文件.rs"), "").unwrap();
        std::fs::write(dir.join("b.rs"), "").unwrap();
        std::fs::create_dir(dir.join("sub")).unwrap();
        let run = |a: &[&str]| parse(&std::iter::once("app").chain(a.iter().copied()).map(String::from).collect::<Vec<_>>(), dir);
        let a = dir.join("a 文件.rs");
        assert_eq!(run(&[]), Request::default());
        assert_eq!(run(&["a 文件.rs"]).files, [at(&a, None, None)]);
        assert_eq!(run(&["--goto", "a 文件.rs:12:3"]).files, [at(&a, Some(12), Some(3))]);
        assert_eq!(run(&["-g", &format!("{}:7", a.display()), "b.rs"]).files, [at(&a, Some(7), None), at(&dir.join("b.rs"), None, None)]);
        assert_eq!(run(&["sub"]), Request { directory: canonical(&dir.join("sub")), files: vec![] });
        assert_eq!(run(&[Url::from_file_path(&a).unwrap().as_str()]).files, [at(&a, None, None)]);
        // Codex 的写法；看改动。
        assert_eq!(run(&["--open-json", r#"{"path": "b.rs", "location": {"line": 12, "column": 3}}"#]).files, [at(&dir.join("b.rs"), Some(12), Some(3))]);
        assert_eq!(run(&["--open-json", r#"{"path": "b.rs"}"#]).files, [at(&dir.join("b.rs"), None, None)]);
        assert!(run(&["--open-json", "not json"]).is_empty() && run(&["--open-json"]).is_empty());
        assert_eq!(run(&["--review", "sub"]).files, [FileAt { review: Some(Review::Changes), ..at(&dir.join("sub"), None, None) }]);
        assert_eq!(run(&["--review"]).files, [FileAt { review: Some(Review::Changes), ..at(dir, None, None) }]);
        // 系统交来的链接：夹带的参数不算数。
        let u = |extra: &[&str]| run(&[&[OPEN_URL], extra].concat());
        let mut good = Url::parse("peekide://open").unwrap();
        good.query_pairs_mut().append_pair("file", &dir.join("b.rs").to_string_lossy());
        assert_eq!(u(&[good.as_str(), "--review", "sub"]).files, [at(&dir.join("b.rs"), None, None)]);
        assert!(u(&["peekide://x", "b.rs"]).is_empty() && u(&["b.rs"]).is_empty() && u(&[]).is_empty());
        // 不认识的选项忽略；`--` 之后的都当作路径。
        assert_eq!(run(&["--flag", "-psn_0_1", "b.rs"]).files.len(), 1);
        assert_eq!(run(&["--", "-x.rs"]).files, [at(&dir.join("-x.rs"), None, None)]);
        // 文件不存在也打开，好让用户知道；连目录都没有就算了。
        assert_eq!(run(&["new.rs:5"]).files, [at(&dir.join("new.rs"), Some(5), None)]);
        assert!(run(&["no/such/x.rs"]).is_empty());
    }

    #[test]
    fn positions() {
        assert_eq!(split_position(r"C:\a\b.rs"), (r"C:\a\b.rs", None, None));
        assert_eq!(split_position(r"C:\a\b.rs:3:4"), (r"C:\a\b.rs", Some(3), Some(4)));
        assert_eq!(split_position("a:0"), ("a:0", None, None));
        assert_eq!(split_position("/x/a.rs:9"), ("/x/a.rs", Some(9), None));
        assert_eq!(split_position("C:5"), ("C:5", None, None));
    }

    #[test]
    fn links_only_open_local_paths() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("a b.rs");
        std::fs::write(&f, "").unwrap();
        let mut u = Url::parse("peekide://open").unwrap();
        u.query_pairs_mut().append_pair("file", &f.to_string_lossy()).append_pair("line", "4").append_pair("column", "2");
        assert_eq!(link(&u).unwrap().files, [at(&f, Some(4), Some(2))]);
        let mut u = Url::parse("peekide://open").unwrap();
        u.query_pairs_mut().append_pair("folder", &d.path().to_string_lossy());
        assert_eq!(link(&u).unwrap().directory, canonical(d.path()));
        for bad in [r"\\server\share\a.rs", "//server/share/a.rs", r"\/server/share/a.rs", r"\\?\UNC\server\share\a.rs", r"\\.\pipe\x", "a.rs", "", "../a.rs"] {
            let mut u = Url::parse("peekide://open").unwrap();
            u.query_pairs_mut().append_pair("file", bad);
            assert_eq!(link(&u), None, "{bad}");
        }
        // 在别的系统上它只是根目录下一个名字古怪的文件。
        #[cfg(windows)]
        assert!(!local(Path::new(r"/\server\share\a.rs")) && local(Path::new("C:/a.rs")));
        let mut u = Url::parse("peekide://review").unwrap();
        u.query_pairs_mut().append_pair("path", &d.path().to_string_lossy());
        assert!(link(&u).unwrap().files[0].review.is_some());
        assert_eq!(link(&Url::parse("peekide://run?file=/etc/passwd").unwrap()), None);
        assert_eq!(link(&Url::parse("https://open/?file=/etc/passwd").unwrap()), None);
        assert_eq!(urls(&[Url::from_file_path(&f).unwrap()]).files, [at(&f, None, None)]);
    }

    #[test]
    fn belonging_to_a_project() {
        assert!(inside("/a/b/c.rs", "/a/b") && inside("/a/b/c/d.rs", "/a/b/"));
        assert!(!inside("/a/bc/d.rs", "/a/b") && !inside("/a/b", "/a/b"));
    }
}
