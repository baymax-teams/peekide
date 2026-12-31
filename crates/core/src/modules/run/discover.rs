//! 从项目文件猜出可以运行的东西。只读文件，不执行任何内容。
use super::config::{Config, Target};
use super::java::module_of;
use ignore::WalkBuilder;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const MAX_FILES: usize = 60_000;
const MAX_SIZE: u64 = 512 * 1024;
const SKIP: [&str; 9] = ["node_modules", "target", "build", "dist", "out", "venv", "__pycache__", "vendor", "bin"];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Suggestion {
    #[serde(flatten)]
    pub config: Config,
    /// 来自哪个文件，相对项目目录。
    pub source: String,
}

fn walk(dir: &Path, depth: Option<usize>) -> impl Iterator<Item = PathBuf> {
    WalkBuilder::new(dir)
        .max_depth(depth)
        .filter_entry(|e| e.depth() == 0 || !e.file_type().is_some_and(|t| t.is_dir()) || !SKIP.iter().any(|s| e.file_name() == *s))
        .build()
        .flatten()
        .take(MAX_FILES)
        .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
        .map(|e| e.into_path())
}

fn has_ext(p: &Path, list: &[&str]) -> bool {
    p.extension().is_some_and(|e| list.iter().any(|x| e.eq_ignore_ascii_case(x)))
}
/// 按文件名找，主要给 Java 用；`bin` 等目录名在包名里也可能出现，这里不排除。
pub fn source_files(dir: &Path) -> impl Iterator<Item = PathBuf> {
    WalkBuilder::new(dir).build().flatten().take(MAX_FILES).map(|e| e.into_path()).filter(|p| has_ext(p, &["java", "kt"]) && p.is_file())
}

fn read(p: &Path) -> Option<String> {
    (std::fs::metadata(p).ok()?.len() <= MAX_SIZE).then(|| std::fs::read(p).ok().map(|b| crate::util::decode_text(&b).text)).flatten()
}

fn rel(p: &Path, base: &Path) -> String {
    p.strip_prefix(base).unwrap_or(p).to_string_lossy().replace('\\', "/")
}
fn opt(s: String) -> Option<String> {
    (!s.is_empty()).then_some(s)
}
fn stem(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// 由类型与字段组成一项配置，其余取缺省值。
pub fn make(name: String, kind: &str, fields: Value) -> Config {
    let mut v = json!({"name": name, "type": kind});
    if let (Some(a), Value::Object(b)) = (v.as_object_mut(), fields) {
        a.extend(b.into_iter().filter(|(_, x)| !x.is_null()));
    }
    serde_json::from_value(v).expect("valid defaults")
}

/// 去掉注释与字符串，避免把示例代码当成真的 `main`。
fn code_only(text: &str) -> String {
    let b: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < b.len() {
        match (b[i], b.get(i + 1)) {
            ('/', Some('/')) => {
                while i < b.len() && b[i] != '\n' {
                    i += 1;
                }
            }
            ('/', Some('*')) => {
                i += 2;
                while i < b.len() && !(b[i] == '*' && b.get(i + 1) == Some(&'/')) {
                    if b[i] == '\n' {
                        out.push('\n');
                    }
                    i += 1;
                }
                i += 2;
            }
            ('"', _) => {
                out.push('"');
                i += 1;
                while i < b.len() && b[i] != '"' && b[i] != '\n' {
                    i += if b[i] == '\\' { 2 } else { 1 };
                }
                out.push('"');
                i += 1;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// 一个源文件里的 `main`：完整类名、所在行（0 起）、是不是 Spring Boot 入口。
pub fn java_main(path: &Path, text: &str) -> Option<(String, usize, bool)> {
    let kotlin = has_ext(path, &["kt"]);
    if !text.contains("main") {
        return None;
    }
    let code = code_only(text);
    let line = code.lines().position(|l| {
        let l = l.split_whitespace().collect::<Vec<_>>().join(" ");
        if kotlin { l.starts_with("fun main(") } else { l.contains("static void main(") || l.contains("static void main (") }
    })?;
    let package = code.lines().map(str::trim).find_map(|l| l.strip_prefix("package ")).map(|p| p.trim_end_matches(';').trim().to_string()).unwrap_or_default();
    // Kotlin 的顶层函数编译到 `文件名Kt`。
    let class = if kotlin { format!("{}Kt", stem(path)) } else { stem(path) };
    let name = if package.is_empty() { class } else { format!("{package}.{class}") };
    Some((name, line, code.contains("@SpringBootApplication")))
}

fn java_config(path: &Path, project: &Path, class: String, spring: bool) -> Config {
    let m = module_of(path.parent().unwrap_or(project), project);
    let short = class.rsplit('.').next().unwrap_or(&class).to_string();
    match m {
        // 模块就是项目目录时写成 `.`，仍然表明它是一个模块。
        Some(m) => {
            let dir = rel(&m.dir, project);
            let port = if spring { Some(spring_port(&m.dir)) } else { None };
            make(short, "java", json!({"mainClass": class, "module": if dir.is_empty() { ".".to_string() } else { dir }, "port": port}))
        }
        None => make(short, "java", json!({"mainClass": rel(path, project)})),
    }
}

/// `server.port`；没写就是 8080。
fn spring_port(module: &Path) -> u16 {
    let dir = module.join("src/main/resources");
    let number = |v: &str| v.trim().trim_start_matches("${").split([':', '}']).filter_map(|s| s.trim().parse().ok()).next_back();
    let props = read(&dir.join("application.properties")).and_then(|t| t.lines().find_map(|l| l.trim().strip_prefix("server.port")?.trim_start().strip_prefix('=').and_then(number)));
    let yaml = || {
        ["application.yml", "application.yaml"].iter().find_map(|f| {
            let t = read(&dir.join(f))?;
            let mut inside = false;
            t.lines().find_map(|l| {
                if !l.starts_with(char::is_whitespace) && !l.trim().is_empty() {
                    inside = l.trim_end() == "server:";
                }
                inside.then(|| l.trim().strip_prefix("port:").and_then(number)).flatten()
            })
        })
    };
    props.or_else(yaml).unwrap_or(8080)
}

fn npm(path: &Path, project: &Path, out: &mut Vec<Suggestion>) {
    let Some(v) = read(path).and_then(|t| serde_json::from_str::<Value>(&t).ok()) else { return };
    let Some(scripts) = v["scripts"].as_object() else { return };
    let dir = rel(path.parent().unwrap_or(project), project);
    let hooked = |n: &str| ["pre", "post"].iter().any(|p| n.strip_prefix(p).is_some_and(|r| scripts.contains_key(r)));
    let rank = |n: &str| ["dev", "start", "serve", "build", "test"].iter().position(|x| *x == n).unwrap_or(9);
    let mut names: Vec<&String> = scripts.keys().filter(|n| !hooked(n)).collect();
    names.sort_by_key(|n| rank(n));
    for n in names {
        let name = if dir.is_empty() { n.clone() } else { format!("{dir}: {n}") };
        out.push(Suggestion { config: make(name, "npm", json!({"script": n, "cwd": opt(dir.clone())})), source: rel(path, project) });
    }
}

fn go_main(text: &str) -> bool {
    let c = code_only(text);
    c.lines().any(|l| l.trim() == "package main") && c.lines().any(|l| l.trim_start().starts_with("func main("))
}

fn cargo(path: &Path, project: &Path, out: &mut Vec<Suggestion>) {
    let Some(t) = read(path) else { return };
    let dir = path.parent().unwrap_or(project);
    let field = |section: &str, key: &str| -> Vec<String> {
        t.split(&format!("[{section}]"))
            .skip(1)
            .filter_map(|s| s.lines().take_while(|l| !l.trim_start().starts_with('[')).find_map(|l| l.split_once('=').filter(|(k, _)| k.trim() == key).and_then(|(_, v)| v.split('"').nth(1)).map(str::to_string)))
            .collect()
    };
    let Some(package) = field("package", "name").into_iter().next() else { return };
    let mut bins: BTreeSet<String> = field("[bin]", "name").into_iter().collect();
    if dir.join("src/main.rs").is_file() && !t.contains("path = \"src/main.rs\"") {
        bins.insert(package.clone());
    }
    for f in std::fs::read_dir(dir.join("src/bin")).into_iter().flatten().flatten() {
        let p = f.path();
        if has_ext(&p, &["rs"]) || p.join("main.rs").is_file() {
            bins.insert(stem(&p));
        }
    }
    for b in bins {
        // 工作空间里用包名区分，命令在项目目录下运行。
        let at = rel(dir, project);
        let fields = json!({"package": package, "bin": (b != package).then(|| b.clone()), "cwd": opt(at)});
        out.push(Suggestion { config: make(b, "cargo", fields), source: rel(path, project) });
    }
}

const PYTHON_ENTRY: [&str; 6] = ["manage.py", "main.py", "app.py", "run.py", "server.py", "__main__.py"];

fn python(path: &Path, project: &Path) -> Option<Config> {
    let name = path.file_name()?.to_string_lossy().into_owned();
    let r = rel(path, project);
    Some(match name.as_str() {
        "manage.py" => make("runserver".into(), "python", json!({"program": r, "args": ["runserver"], "port": 8000})),
        // 包的入口要用 -m 运行，包内的相对导入才有效。
        "__main__.py" => {
            let m = rel(path.parent()?, project).replace('/', ".");
            if m.is_empty() { make(name, "python", json!({"program": r})) } else { make(m.clone(), "python", json!({"module": m})) }
        }
        _ => make(stem(path), "python", json!({"program": r})),
    })
}

pub fn suggest(project: &Path) -> Vec<Suggestion> {
    let mut out: Vec<Suggestion> = vec![];
    let mut java: Vec<(bool, Suggestion)> = vec![];
    let mut packages = BTreeSet::new();
    let mut files: Vec<PathBuf> = walk(project, Some(16)).collect();
    // 浅的在前：根目录下的入口多半才是要找的。
    files.sort_by_key(|p| (p.components().count(), p.clone()));
    for p in &files {
        let depth = p.strip_prefix(project).map(|r| r.components().count()).unwrap_or(99);
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let source = rel(p, project);
        match name.as_str() {
            "package.json" if depth <= 4 => npm(p, project, &mut out),
            "Cargo.toml" if depth <= 4 => cargo(p, project, &mut out),
            n if depth <= 3 && PYTHON_ENTRY.contains(&n) => out.extend(python(p, project).map(|config| Suggestion { config, source })),
            _ if has_ext(p, &["java", "kt"]) && !source.contains("src/test/") => {
                if let Some((class, _, spring)) = read(p).and_then(|t| java_main(p, &t)) {
                    java.push((spring, Suggestion { config: java_config(p, project, class, spring), source }));
                }
            }
            _ if has_ext(p, &["go"]) && !name.ends_with("_test.go") => {
                let dir = p.parent().unwrap_or(project);
                if !packages.contains(dir) && read(p).is_some_and(|t| go_main(&t)) {
                    packages.insert(dir.to_path_buf());
                    // 模块不一定就在项目目录下，命令要在模块里运行。
                    let base = dir.ancestors().take_while(|d| d.starts_with(project)).find(|d| d.join("go.mod").is_file()).unwrap_or(project);
                    let r = rel(dir, base);
                    let label = if r.is_empty() { base.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() } else { stem(dir) };
                    let package = if r.is_empty() { ".".into() } else { format!("./{r}") };
                    out.push(Suggestion { config: make(label, "go", json!({"package": package, "cwd": opt(rel(base, project))})), source });
                }
            }
            _ => {}
        }
    }
    java.sort_by_key(|j| !j.0);
    java.into_iter().map(|j| j.1).take(200).chain(out).collect()
}

/// 运行某个文件的配置；不是可以运行的文件时返回 None。
pub fn for_file(path: &Path, project: &Path) -> Option<Config> {
    if let Some(c) = super::declared::for_file(path, project) {
        return Some(c);
    }
    let r = rel(path, project);
    let name = path.file_name()?.to_string_lossy().into_owned();
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    Some(match ext.as_str() {
        "java" | "kt" => {
            let (class, _, spring) = java_main(path, &read(path)?)?;
            java_config(path, project, class, spring)
        }
        "jar" => make(name, "jar", json!({"jar": r})),
        "py" => make(stem(path), "python", json!({"program": r})),
        "js" | "mjs" | "cjs" | "ts" | "mts" | "cts" => make(name, "node", json!({"program": r})),
        "go" if name.ends_with("_test.go") => return None,
        "go" => {
            if !go_main(&read(path)?) {
                return None;
            }
            let dir = path.parent()?;
            let base = dir.ancestors().take_while(|d| d.starts_with(project)).find(|d| d.join("go.mod").is_file());
            match base {
                Some(b) => make(name, "go", json!({"package": opt(rel(dir, b)).map_or(".".to_string(), |d| format!("./{d}")), "cwd": opt(rel(b, project))})),
                None => make(name, "go", json!({"package": path.to_string_lossy()})),
            }
        }
        "rs" => {
            let m = path.ancestors().skip(1).take_while(|d| d.starts_with(project)).find(|d| d.join("Cargo.toml").is_file())?;
            let mut list = vec![];
            cargo(&m.join("Cargo.toml"), project, &mut list);
            let at = rel(path, m);
            let bin = at.strip_prefix("src/bin/").map(|s| s.split(['/', '.']).next().unwrap_or_default().to_string());
            list.into_iter().map(|s| s.config).find(|c| match (&c.target, &bin) {
                (Target::Cargo { bin: Some(b), .. }, Some(want)) => b == want,
                (Target::Cargo { bin: None, .. }, None) => at == "src/main.rs",
                _ => false,
            })?
        }
        "sh" => make(name, "shell", json!({"command": format!("bash \"{r}\""), "shell": "bash"})),
        "bat" | "cmd" if cfg!(windows) => make(name, "shell", json!({"command": format!("call \"{}\"", r.replace('/', "\\")), "shell": "cmd"})),
        "ps1" => make(name, "shell", json!({"command": format!("& \"./{r}\""), "shell": "powershell"})),
        _ => return None,
    })
}

/// 文件里可以直接运行的位置：行号（0 起）与配置。用于行号旁的运行按钮。
pub fn gutter(path: &Path, project: &Path, text: &str) -> Vec<(usize, Config)> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if name == "package.json" {
        let Ok(v) = serde_json::from_str::<Value>(text) else { return vec![] };
        let Some(scripts) = v["scripts"].as_object() else { return vec![] };
        let dir = rel(path.parent().unwrap_or(project), project);
        let start = text.lines().position(|l| l.trim_start().starts_with("\"scripts\"")).unwrap_or(0);
        return scripts
            .keys()
            .filter_map(|n| {
                let key = serde_json::to_string(n).ok()?;
                let line = text.lines().enumerate().skip(start).find(|(_, l)| l.trim_start().trim_start_matches(['{', ' ']).starts_with(&key) || l.contains(&format!("{{ {key}"))).map(|x| x.0)?;
                let label = if dir.is_empty() { n.clone() } else { format!("{dir}: {n}") };
                Some((line, make(label, "npm", json!({"script": n, "cwd": opt(dir.clone())}))))
            })
            .collect();
    }
    let at = |pred: &dyn Fn(&str) -> bool| code_only(text).lines().position(|l| pred(l.trim_start()));
    let line = if has_ext(path, &["java", "kt"]) {
        java_main(path, text).map(|m| m.1)
    } else if has_ext(path, &["py"]) {
        // Python 没有块注释，按原文找即可。
        text.lines().position(|l| l.starts_with("if __name__") && l.contains("__main__"))
    } else if has_ext(path, &["go"]) {
        at(&|l| l.starts_with("func main("))
    } else if has_ext(path, &["rs"]) {
        at(&|l| l.starts_with("fn main(") || l.starts_with("async fn main(") || l.starts_with("pub fn main("))
    } else {
        None
    };
    let mut v: Vec<(usize, Config)> = line.and_then(|l| Some((l, for_file(path, project)?))).into_iter().collect();
    v.extend(super::tests_in::find(path, project, text));
    v.extend(super::declared::gutter(path, project, text));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mains() {
        let j = |t: &str| java_main(Path::new("x/Demo.java"), t);
        assert_eq!(j("package a.b;\n// static void main(\nclass Demo {\n  public static void main(String[] a) {}\n}"), Some(("a.b.Demo".into(), 3, false)));
        assert_eq!(j("class Demo { String s = \"static void main(\"; }"), None);
        assert_eq!(j("/* x\n */ @SpringBootApplication\nclass Demo { public  static void main (String... a) {} }"), Some(("Demo".into(), 2, true)));
        assert_eq!(java_main(Path::new("app.kt"), "package k\nfun main() {}"), Some(("k.appKt".into(), 1, false)));
        assert!(go_main("// x\npackage main\n\nfunc main() {\n}") && !go_main("package lib\nfunc main() {}"));
    }

    fn project() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        for (p, t) in [
            ("package.json", "{\"scripts\": {\"build\": \"b\", \"prebuild\": \"p\", \"dev\": \"vite\"}}"),
            ("web/package.json", "{\n  \"scripts\": {\n    \"start\": \"x\"\n  }\n}"),
            ("web/node_modules/dep/package.json", "{\"scripts\": {\"no\": \"x\"}}"),
            ("api/pom.xml", "<project/>"),
            ("api/src/main/java/demo/App.java", "package demo;\n@SpringBootApplication\npublic class App {\n  public static void main(String[] a) {}\n}"),
            ("api/src/main/resources/application.yml", "spring:\n  port: 1\nserver:\n  port: ${PORT:9090}\n"),
            ("api/src/test/java/demo/T.java", "public class T { public static void main(String[] a) {} }"),
            ("svc/go.mod", "module svc\n"),
            ("svc/cmd/srv/main.go", "package main\nfunc main() {}\n"),
            ("tool/Cargo.toml", "[package]\nname = \"tool\"\n\n[[bin]]\nname = \"extra\"\npath = \"x.rs\"\n"),
            ("tool/src/main.rs", "fn main() {}\n"),
            ("manage.py", "x"),
            ("pkg/__main__.py", "x"),
        ] {
            let f = p.split('/').fold(d.path().to_path_buf(), |a, s| a.join(s));
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, t).unwrap();
        }
        d
    }

    #[test]
    fn suggestions() {
        let d = project();
        let list: Vec<Value> = suggest(d.path()).iter().map(|s| serde_json::to_value(s).unwrap()).collect();
        let names: Vec<&str> = list.iter().map(|v| v["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["App", "runserver", "dev", "build", "pkg", "extra", "tool", "web: start", "srv"]);
        assert_eq!(list[0], json!({"name": "App", "type": "java", "mainClass": "demo.App", "module": "api", "port": 9090, "source": "api/src/main/java/demo/App.java"}));
        assert_eq!(list[8], json!({"name": "srv", "type": "go", "package": "./cmd/srv", "cwd": "svc", "source": "svc/cmd/srv/main.go"}));
        assert_eq!((&list[4]["module"], &list[5]["bin"], &list[6]["package"], &list[7]["cwd"]), (&json!("pkg"), &json!("extra"), &json!("tool"), &json!("web")));
    }

    #[test]
    fn current_file_and_gutter() {
        let d = project();
        let at = |p: &str| p.split('/').fold(d.path().to_path_buf(), |a, s| a.join(s));
        let of = |p: &str| for_file(&at(p), d.path()).map(|c| serde_json::to_value(c).unwrap());
        assert_eq!(of("tool/src/main.rs").unwrap()["package"], "tool");
        assert_eq!(of("svc/cmd/srv/main.go").unwrap()["package"], "./cmd/srv");
        assert_eq!(of("api/pom.xml"), None);
        std::fs::write(at("x.py"), "a = 1\nif __name__ == '__main__':\n  pass\n").unwrap();
        let lines = |p: &str| gutter(&at(p), d.path(), &std::fs::read_to_string(at(p)).unwrap()).into_iter().map(|(l, c)| (l, c.name)).collect::<Vec<_>>();
        assert_eq!(lines("x.py"), [(1, "x".to_string())]);
        assert_eq!(lines("web/package.json"), [(2, "web: start".to_string())]);
        assert_eq!(lines("api/src/main/java/demo/App.java"), [(3, "App".to_string())]);
        assert_eq!(lines("tool/src/main.rs"), [(0, "tool".to_string())]);
    }
}
