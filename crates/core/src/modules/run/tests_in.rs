//! 源文件里的单元测试：哪一行、怎样只跑这一个。
use super::config::Config;
use super::discover::make;
use super::java::module_of;
use regex::Regex;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::LazyLock;

fn rel(p: &Path, base: &Path) -> String {
    p.strip_prefix(base).unwrap_or(p).to_string_lossy().replace('\\', "/")
}
fn dir_of(p: &Path, project: &Path) -> Value {
    let d = rel(p, project);
    if d.is_empty() { Value::Null } else { d.into() }
}
/// 从文件往上找最近的、含有 `name` 的目录，不超出项目。
fn nearest<'a>(path: &'a Path, project: &Path, name: &str) -> Option<&'a Path> {
    path.ancestors().skip(1).take_while(|d| d.starts_with(project)).find(|d| d.join(name).is_file())
}

pub fn find(path: &Path, project: &Path, text: &str) -> Vec<(usize, Config)> {
    match path.extension().and_then(|e| e.to_str()).unwrap_or_default() {
        "java" | "kt" => jvm(path, project, text),
        "py" => python(path, project, text),
        "go" => go(path, project, text),
        "rs" => rust(path, project, text),
        "js" | "mjs" | "cjs" | "jsx" | "ts" | "mts" | "cts" | "tsx" => script(path, project, text),
        _ => vec![],
    }
}

macro_rules! re {
    ($n:ident, $s:expr) => {
        static $n: LazyLock<Regex> = LazyLock::new(|| Regex::new($s).unwrap());
    };
}
re!(ANNOTATION, r"^\s*@(?:\w+\.)*(Test|ParameterizedTest|RepeatedTest|TestFactory|TestTemplate)\b");
re!(METHOD, r"^\s*(?:@\w+(?:\([^)]*\))?\s+)*(?:(?:public|protected|private|static|final|internal|open|suspend|override)\s+)*(?:(?:<[^>]+>\s+)?[\w.<>\[\],?\s]+\s+|fun\s+)(`[^`]+`|\w+)\s*\(");
re!(CLASS, r"^\s*(?:@\w+(?:\([^)]*\))?\s+)*(?:(?:public|protected|private|static|final|abstract|internal|open|inner|sealed)\s+)*class\s+(\w+)");

fn jvm(path: &Path, project: &Path, text: &str) -> Vec<(usize, Config)> {
    if !text.contains("@Test") && !text.contains("Test") || !text.contains("import") && !text.contains("@Test") {
        return vec![];
    }
    let package = text.lines().find_map(|l| l.trim().strip_prefix("package ")).map(|p| p.trim_end_matches(';').trim().to_string());
    // (缩进, 类名, 行)：内部类用 `$` 连接。
    let mut classes: Vec<(usize, String, usize)> = vec![];
    let mut found: Vec<(usize, String, Option<String>)> = vec![];
    let mut has: Vec<usize> = vec![];
    let mut pending = false;
    for (n, l) in text.lines().enumerate() {
        let t = l.trim_start();
        if t.starts_with("//") || t.starts_with('*') || t.starts_with("/*") {
            continue;
        }
        let indent = l.len() - t.len();
        let marked = ANNOTATION.is_match(l);
        pending |= marked;
        if let Some(c) = CLASS.captures(l) {
            while classes.last().is_some_and(|c| c.0 >= indent) {
                classes.pop();
            }
            classes.push((indent, c[1].to_string(), n));
            pending = false;
            continue;
        }
        if !pending || (t.starts_with('@') && !l.contains('(') && !marked) {
            continue;
        }
        if let Some(m) = METHOD.captures(l).filter(|_| !t.starts_with('@') || l.contains(") ") || marked) {
            let name = m[1].trim_matches('`').to_string();
            if t.starts_with('@') && !l.trim_end().ends_with('{') {
                continue;
            }
            let outer: Vec<&str> = classes.iter().map(|c| c.1.as_str()).collect();
            if !outer.is_empty() {
                found.push((n, outer.join("$"), Some(name)));
                has.extend(classes.iter().map(|c| c.2));
            }
            pending = false;
        }
    }
    has.sort_unstable();
    has.dedup();
    let mut open: Vec<(usize, String)> = vec![];
    for (n, l) in text.lines().enumerate() {
        let Some(c) = CLASS.captures(l) else { continue };
        let indent = l.len() - l.trim_start().len();
        while open.last().is_some_and(|o| o.0 >= indent) {
            open.pop();
        }
        open.push((indent, c[1].to_string()));
        if has.binary_search(&n).is_ok() {
            found.push((n, open.iter().map(|o| o.1.as_str()).collect::<Vec<_>>().join("$"), None));
        }
    }
    let Some(m) = module_of(path.parent().unwrap_or(project), project) else { return vec![] };
    found
        .into_iter()
        .map(|(n, class, method)| {
            let full = package.as_ref().map(|p| format!("{p}.{class}")).unwrap_or_else(|| class.clone());
            (n, jvm_run(&m, project, &full, method.as_deref()))
        })
        .collect()
}

/// 只跑一个测试类或方法。`dir` 是所在模块的目录，`class` 是完整类名，内部类用 `$` 连接。
pub fn jvm_test(dir: &Path, project: &Path, class: &str, method: Option<&str>) -> Option<Config> {
    Some(jvm_run(&module_of(dir, project)?, project, class, method))
}
fn jvm_run(m: &super::java::Module, project: &Path, full: &str, method: Option<&str>) -> Config {
    let module = rel(&m.dir, &m.root);
    let short = full.rsplit(['.', '$']).next().unwrap_or(full).to_string();
    let label = method.map(|m| format!("{short}.{m}")).unwrap_or(short);
    if m.gradle {
        let one = method.map(|x| format!("{full}.{x}")).unwrap_or(full.into());
        let task = if module.is_empty() { "test".to_string() } else { format!(":{}:test", module.replace('/', ":")) };
        make(label, "gradle", json!({"tasks": [task, "--tests", one], "cwd": dir_of(&m.root, project)}))
    } else {
        let one = method.map(|x| format!("{full}#{x}")).unwrap_or(full.into());
        // 连同依赖的模块一起跑时，别的模块里没有这个测试，不能算失败。新旧两种写法都给。
        let mut goals = vec![format!("-Dtest={one}"), "-DfailIfNoTests=false".into(), "-Dsurefire.failIfNoSpecifiedTests=false".into()];
        goals.push("test".into());
        make(label, "maven", json!({"goals": goals, "cwd": dir_of(&m.root, project), "modules": if module.is_empty() { json!([]) } else { json!([module]) }, "alsoMake": !module.is_empty()}))
    }
}

re!(PY_CLASS, r"^class\s+(Test\w*|\w+)\s*(\(([^)]*)\))?\s*:");
re!(PY_TEST, r"^(\s*)(?:async\s+)?def\s+(test\w*)\s*\(");

fn python(path: &Path, project: &Path, text: &str) -> Vec<(usize, Config)> {
    let file = rel(path, project);
    let mut class: Option<(String, usize, bool)> = None;
    let mut out = vec![];
    // 标准库的 unittest 也能由 pytest 运行。
    let run = |label: String, id: String| make(label, "python", json!({"module": "pytest", "args": [id]}));
    for (n, l) in text.lines().enumerate() {
        if let Some(c) = PY_CLASS.captures(l) {
            class = Some((c[1].to_string(), n, false));
        } else if !l.is_empty() && !l.starts_with([' ', '\t', '#', ')', ']', '}']) && !l.starts_with("def ") && !l.starts_with("async def ") && !l.starts_with('@') {
            class = None;
        }
        let Some(m) = PY_TEST.captures(l) else { continue };
        if m[1].is_empty() {
            class = None;
            out.push((n, run(m[2].to_string(), format!("{file}::{}", &m[2]))));
        } else if let Some((c, at, shown)) = &mut class {
            if !*shown {
                *shown = true;
                out.push((*at, run(c.clone(), format!("{file}::{c}"))));
            }
            out.push((n, run(format!("{c}.{}", &m[2]), format!("{file}::{c}::{}", &m[2]))));
        }
    }
    out
}

re!(GO_TEST, r"^func\s+((?:Test|Benchmark|Example|Fuzz)\w*)\s*\(");
fn go(path: &Path, project: &Path, text: &str) -> Vec<(usize, Config)> {
    if !path.to_string_lossy().ends_with("_test.go") {
        return vec![];
    }
    let dir = path.parent().unwrap_or(project);
    let root = nearest(path, project, "go.mod").unwrap_or(project);
    let pkg = match rel(dir, root) {
        d if d.is_empty() => ".".to_string(),
        d => format!("./{d}"),
    };
    text.lines()
        .enumerate()
        .filter_map(|(n, l)| {
            let name = GO_TEST.captures(l)?[1].to_string();
            let flags: Vec<String> = if name.starts_with("Benchmark") { vec!["-run".into(), "^$".into(), "-bench".into(), format!("^{name}$")] } else { vec!["-v".into(), "-count=1".into(), "-run".into(), format!("^{name}$")] };
            Some((n, make(name, "go", json!({"command": "test", "package": pkg, "buildArgs": flags, "cwd": dir_of(root, project)}))))
        })
        .collect()
}

re!(RS_ATTR, r"^\s*#\[(?:\w+::)*test\b");
re!(RS_FN, r"^\s*(?:pub\s+)?(?:async\s+)?fn\s+(\w+)");
fn rust(path: &Path, project: &Path, text: &str) -> Vec<(usize, Config)> {
    let Some(root) = nearest(path, project, "Cargo.toml") else { return vec![] };
    let mut pending = false;
    let mut out = vec![];
    for (n, l) in text.lines().enumerate() {
        if RS_ATTR.is_match(l) {
            pending = true;
        } else if let Some(m) = RS_FN.captures(l).filter(|_| pending) {
            pending = false;
            let name = m[1].to_string();
            out.push((n, make(name.clone(), "cargo", json!({"command": "test", "cargoArgs": [name], "args": ["--nocapture"], "cwd": dir_of(root, project)}))));
        }
    }
    out
}

re!(JS_TEST, r#"^\s*(?:test|it|describe)(?:\.(?:only|concurrent|skip))?\s*\(\s*(?:'((?:[^'\\]|\\.)+)'|"((?:[^"\\]|\\.)+)"|`([^`$\\]+)`)"#);
fn script(path: &Path, project: &Path, text: &str) -> Vec<(usize, Config)> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if !name.contains(".test.") && !name.contains(".spec.") && !path.components().any(|c| c.as_os_str() == "__tests__") {
        return vec![];
    }
    let root = nearest(path, project, "package.json").unwrap_or(project);
    let pkg: Value = std::fs::read(root.join("package.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let uses = |n: &str| ["dependencies", "devDependencies"].iter().any(|k| pkg[*k].get(n).is_some());
    let file = rel(path, root);
    let runner = if uses("vitest") {
        "vitest run"
    } else if uses("jest") || uses("react-scripts") {
        "jest"
    } else if text.contains("node:test") {
        "node"
    } else {
        return vec![];
    };
    text.lines()
        .enumerate()
        .filter_map(|(n, l)| {
            let c = JS_TEST.captures(l)?;
            let title = c.get(1).or(c.get(2)).or(c.get(3))?.as_str().replace("\\'", "'").replace("\\\"", "\"");
            // 名字按正则匹配，里面的符号要转义。
            let pattern = regex::escape(&title);
            let label: String = title.chars().take(40).collect();
            let cfg = if runner == "node" {
                make(label, "node", json!({"program": rel(path, project), "runtimeArgs": ["--test", format!("--test-name-pattern={pattern}")]}))
            } else {
                make(label, "shell", json!({"command": format!("npx {runner} \"{file}\" -t \"{}\"", pattern.replace('"', "\\\"")), "cwd": dir_of(root, project)}))
            };
            Some((n, cfg))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(dir: &Path, file: &str, text: &str) -> Vec<(usize, Value)> {
        let p = dir.join(file);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
        let mut v: Vec<_> = find(&p, dir, text).into_iter().map(|(n, c)| (n, serde_json::to_value(c).unwrap())).collect();
        v.sort_by_key(|x| x.0);
        v
    }

    #[test]
    fn junit_with_maven_and_gradle() {
        let d = tempfile::tempdir().unwrap();
        let put = |p: &str, t: &str| {
            std::fs::create_dir_all(d.path().join(p).parent().unwrap()).unwrap();
            std::fs::write(d.path().join(p), t).unwrap();
        };
        put("pom.xml", "<project><modules><module>app</module></modules></project>");
        put("app/pom.xml", "<project/>");
        let src = "package a.b;\nimport org.junit.jupiter.api.*;\n// @Test\nclass OrderTest {\n    @Test\n    @DisplayName(\"x (y)\")\n    void saves() throws Exception {\n        call(1);\n    }\n    @Nested\n    class Inner {\n        @ParameterizedTest\n        @ValueSource(ints = {1})\n        public void each(int a) {}\n    }\n    void helper() {}\n}\n";
        let v = at(d.path(), "app/src/test/java/a/b/OrderTest.java", src);
        assert_eq!(v.iter().map(|x| (x.0, x.1["name"].as_str().unwrap())).collect::<Vec<_>>(), [(3, "OrderTest"), (6, "OrderTest.saves"), (10, "Inner"), (13, "Inner.each")]);
        assert_eq!(v[1].1["goals"], json!(["-Dtest=a.b.OrderTest#saves", "-DfailIfNoTests=false", "-Dsurefire.failIfNoSpecifiedTests=false", "test"]));
        assert_eq!((&v[3].1["goals"][0], &v[3].1["modules"], &v[3].1["alsoMake"]), (&json!("-Dtest=a.b.OrderTest$Inner#each"), &json!(["app"]), &json!(true)));
        put("g/settings.gradle", "include 'core'");
        put("g/core/build.gradle", "");
        let v = at(d.path(), "g/core/src/test/kotlin/T.kt", "import org.junit.Test\nclass T {\n  @Test fun `adds two`() {\n  }\n}\n");
        assert_eq!((v[1].0, &v[1].1["tasks"], &v[1].1["cwd"]), (2, &json!([":core:test", "--tests", "T.adds two"]), &json!("g")));
        assert!(at(d.path(), "app/src/main/java/A.java", "class A { void test() {} }").is_empty());
    }

    #[test]
    fn other_languages() {
        let d = tempfile::tempdir().unwrap();
        let names = |v: &[(usize, Value)]| v.iter().map(|x| (x.0, x.1["name"].as_str().unwrap().to_string())).collect::<Vec<_>>();
        let v = at(d.path(), "tests/test_a.py", "import x\n\ndef test_one():\n    pass\n\nclass TestB:\n    def helper(self): pass\n    async def test_two(self):\n        pass\n\ndef other(): pass\n");
        assert_eq!(names(&v), [(2, "test_one".into()), (5, "TestB".into()), (7, "TestB.test_two".into())]);
        assert_eq!((&v[2].1["module"], &v[2].1["args"]), (&json!("pytest"), &json!(["tests/test_a.py::TestB::test_two"])));

        std::fs::write(d.path().join("go.mod"), "module m").unwrap();
        let v = at(d.path(), "pkg/a_test.go", "package pkg\nfunc TestAdd(t *testing.T) {}\nfunc helper() {}\nfunc BenchmarkX(b *testing.B) {}\n");
        assert_eq!((&v[0].1["command"], &v[0].1["package"], &v[0].1["buildArgs"]), (&json!("test"), &json!("./pkg"), &json!(["-v", "-count=1", "-run", "^TestAdd$"])));
        assert_eq!(names(&v), [(1, "TestAdd".into()), (3, "BenchmarkX".into())]);

        std::fs::write(d.path().join("Cargo.toml"), "").unwrap();
        let v = at(d.path(), "src/lib.rs", "#[tokio::test(flavor = \"x\")]\n#[ignore]\nasync fn works() {}\nfn no() {}\n");
        assert_eq!((v[0].0, &v[0].1["cargoArgs"], &v[0].1["args"]), (2, &json!(["works"]), &json!(["--nocapture"])));

        std::fs::write(d.path().join("package.json"), r#"{"devDependencies":{"vitest":"1"}}"#).unwrap();
        let v = at(d.path(), "src/a.test.ts", "import { it } from 'vitest';\ndescribe('cart', () => {\n  it('adds (1)', () => {});\n  it(`x ${1}`, () => {});\n});\n");
        assert_eq!(names(&v), [(1, "cart".into()), (2, "adds (1)".into())]);
        assert_eq!(v[1].1["command"], "npx vitest run \"src/a.test.ts\" -t \"adds \\(1\\)\"");
        std::fs::write(d.path().join("package.json"), "{}").unwrap();
        let v = at(d.path(), "b.test.mjs", "import { test } from 'node:test';\ntest('ok', () => {});\n");
        assert_eq!(v[0].1["runtimeArgs"], json!(["--test", "--test-name-pattern=ok"]));
        assert!(at(d.path(), "c.ts", "test('ok')").is_empty());
    }
}
