//! 语言服务器：用真实的服务器验证启动、跳转、补全、查用法、悬停、跟随文件变化、停止与崩溃。
//! 本机没有的服务器跳过；下载过的放在缓存目录里。
mod common;
use common::*;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

struct L {
    env: TestEnv,
    id: String,
    dir: PathBuf,
    server: &'static str,
}

fn link(from: &Path, to: &Path) {
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(from, to).unwrap();
    #[cfg(windows)]
    assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(to).arg(from).output().unwrap().status.success());
}
/// 下载过的服务器放在这里，各条用例共用。
fn cache(name: &str) -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join("lang").join(name).components().collect()
}
fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap().components().collect()
}

impl L {
    async fn new(server: &'static str, files: &[(&str, &str)]) -> Self {
        let env = TestEnv::new().await;
        let dir = env.root_dir().join("项目 b");
        for (f, text) in files {
            let p = native(dir.clone(), f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        let p = env.eng.register_project(&dir, vec![]);
        Self { env, id: p.id.clone(), dir, server }
    }
    /// 像用户那样打开：带着文件监听；`repo` 时先提交成一个仓库。
    async fn opened(server: &'static str, files: &[(&str, &str)], repo: bool) -> Self {
        let mut l = Self::new(server, files).await;
        l.env.eng.projects.write().clear();
        if repo {
            for a in [&["init", "-q"][..], &["add", "-A"], &["commit", "-qm", "one"]] {
                l.git(a);
            }
        }
        l.id = l.env.ok("project.open", json!({"path": l.dir})).await["id"].as_str().unwrap().into();
        l
    }
    fn git(&self, args: &[&str]) {
        assert!(std::process::Command::new("git").current_dir(&self.dir).args(args).output().unwrap().status.success(), "{args:?}");
    }
    async fn status(&self) -> Value {
        let v = self.env.ok("lang.status", json!({"project": self.id, "all": true})).await;
        v.as_array().unwrap().iter().find(|s| s["server"] == self.server).unwrap().clone()
    }
    async fn enable(&self) {
        self.env.ok("lang.setEnabled", json!({"server": self.server, "enabled": true, "project": self.id})).await;
    }
    fn at(&self, path: &str, marked: &str) -> Value {
        let i = marked.find('§').expect("§");
        let before = &marked[..i];
        json!({"project": self.id, "file": {"root": self.dir, "path": path}, "text": marked.replacen('§', "", 1), "line": before.matches('\n').count(), "column": before.rsplit('\n').next().unwrap().encode_utf16().count()})
    }
    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(native(self.dir.clone(), path)).unwrap()
    }
    /// 在文件里找到 `at`（含 §）。
    fn find(&self, path: &str, at: &str) -> Value {
        let text = self.read(path);
        let plain = at.replacen('§', "", 1);
        assert_eq!(text.matches(&plain).count(), 1, "{plain:?}");
        self.at(path, &text.replacen(&plain, at, 1))
    }
    /// 等到服务器答得上来。
    async fn until(&self, cmd: &str, args: &Value, ok: impl Fn(&Value) -> bool) -> Value {
        // Java 第一次要下载 Maven 插件、导入工程。
        let end = Instant::now() + Duration::from_secs(if self.server == "java" { 180 } else { 40 });
        loop {
            let v = self.env.ok(cmd, args.clone()).await;
            if ok(&v) {
                return v;
            }
            assert!(Instant::now() < end, "{cmd}: {v}\n{}", self.status().await);
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }
    async fn definition(&self, path: &str, at: &str) -> String {
        let v = self.until("lang.definition", &self.find(path, at), |v| v.as_array().is_some_and(|a| !a.is_empty())).await;
        format!("{}{}: {}", if v[0]["external"] == true { "external " } else { "" }, v[0]["file"]["path"].as_str().unwrap().rsplit('/').next().unwrap(), v[0]["text"].as_str().unwrap().trim())
    }
    async fn complete(&self, path: &str, marked: &str, typed: &str, want: &str) -> Value {
        let mut a = self.at(path, marked);
        a["typed"] = json!(typed);
        let v = self.until("lang.complete", &a, |v| v["items"].as_array().is_some_and(|l| l.iter().any(|i| i["label"].as_str().unwrap().starts_with(want)))).await;
        v["items"].as_array().unwrap().iter().find(|i| i["label"].as_str().unwrap().starts_with(want)).unwrap().clone()
    }
}

/// 本机没装就跳过；流水线上列明必须有的（`PEEKIDE_REQUIRE_LANG`），缺了要报错，不能悄悄算通过。
fn missing(name: &str, yes: bool) -> bool {
    let must = std::env::var("PEEKIDE_REQUIRE_LANG").is_ok_and(|v| v.split_whitespace().any(|n| n == name));
    assert!(!(yes && must), "{name} is required here but was not found");
    yes
}

#[tokio::test(flavor = "multi_thread")]
async fn typescript() {
    if missing("typescript", !repo().join("node_modules/typescript").is_dir()) {
        return;
    }
    let lib = "/** 一件商品。 */\nexport interface Item { name: string; qty: number }\nexport const pick = <T extends Item>(xs: T[]) => xs.filter((x) => x.qty > 0);\n";
    let main = "import { pick } from './lib';\nconst got = pick([{ name: 'a', qty: 1, extra: new Date() }]);\ngot[0].extra.getTime();\ngot.map((g) => g.name);\n";
    let l = L::new("typescript", &[("tsconfig.json", r#"{"compilerOptions": {"strict": true, "module": "esnext", "moduleResolution": "bundler", "types": []}}"#), ("lib.ts", lib), ("main.ts", main), ("other.ts", "export {};\n")]).await;
    // 默认是关着的，什么都不启动。
    assert_eq!(l.env.ok("lang.definition", l.find("main.ts", "g.§name")).await, Value::Null);
    assert_eq!(l.status().await["state"], "off");
    l.enable().await;
    link(&repo().join("node_modules"), &l.dir.join("node_modules"));
    l.env.ok("lang.restart", json!({"server": "typescript"})).await;
    let s = l.status().await;
    assert_eq!((&s["state"], &s["found"]["source"]), (&json!("idle"), &json!("project")), "{s}");
    // 泛型推出来的类型，内置的推断做不到。
    assert_eq!(l.definition("main.ts", "g.§name").await, "main.ts: const got = pick([{ name: 'a', qty: 1, extra: new Date() }]);");
    assert!(l.definition("main.ts", "extra.§getTime").await.starts_with("external lib.es5.d.ts: getTime(): number"));
    let i = l.complete("main.ts", &main.replace("got[0].extra.getTime();", "got[0].§"), "", "extra").await;
    assert_eq!(i["kind"], "field", "{i}");
    let all = l.complete("main.ts", &main.replace("got[0].extra.getTime();", "got[0].extra.getMon§"), "getMon", "getMonth").await;
    assert_eq!(all["kind"], "method");
    let h = l.env.ok("lang.hover", l.find("main.ts", "= §pick(")).await;
    assert!(h["markdown"].as_str().unwrap().contains("extra: Date"), "{h}");
    let uses = l.env.ok("lang.references", l.find("lib.ts", "const §pick")).await;
    let mut at: Vec<String> = uses.as_array().unwrap().iter().map(|u| format!("{}:{}", u["file"]["path"].as_str().unwrap(), u["line"])).collect();
    at.sort();
    assert_eq!(at, ["lib.ts:2", "main.ts:0", "main.ts:1"]);
    // 自动导入：选中之后给出要加的那一行。
    let i = l.complete("other.ts", "export {};\npic§\n", "pic", "pick").await;
    let r = l.env.ok("lang.resolve", json!({"project": l.id, "file": {"root": l.dir, "path": "other.ts"}, "id": i["id"]})).await;
    let more = [&i["more"], &r["more"]].into_iter().find(|m| m.as_array().is_some_and(|m| !m.is_empty())).unwrap_or(&Value::Null);
    assert!(more[0]["text"].as_str().unwrap_or_default().contains("./lib"), "{i} {r}");
    // 别的程序改了文件，服务器要跟上。
    std::fs::write(l.dir.join("lib.ts"), lib.replace("name: string;", "name: string; colour: string;")).unwrap();
    l.env.eng.notify_files_changed(&l.dir, &["lib.ts".into()]);
    let marked = "import type { Item } from './lib';\ndeclare const i: Item;\ni.§\n";
    l.complete("main.ts", marked, "", "colour").await;
    let s = l.status().await;
    assert!(s["state"] == "ready" && s["memory"].as_u64().unwrap() > 1 << 20, "{s}");
    // 关掉之后进程要结束。
    l.env.ok("lang.setEnabled", json!({"server": "typescript", "enabled": false})).await;
    assert_eq!(l.status().await["state"], "off");
    assert_eq!(l.env.ok("lang.definition", l.find("main.ts", "g.§name")).await, Value::Null);
}

#[tokio::test(flavor = "multi_thread")]
async fn go() {
    let main = "package main\n\nimport (\n\t\"fmt\"\n\t\"strings\"\n)\n\ntype Shop struct{ name string }\n\nfunc (s Shop) Title() string { return strings.ToUpper(s.name) }\n\nfunc main() {\n\tm := map[string]Shop{\"a\": {\"x\"}}\n\tfor _, v := range m {\n\t\tfmt.Println(v.Title())\n\t}\n}\n";
    let l = L::new("go", &[("go.mod", "module shop\n\ngo 1.21\n"), ("main.go", main)]).await;
    if missing("go", l.status().await["found"].is_null()) {
        return;
    }
    l.enable().await;
    assert_eq!(l.definition("main.go", "v.§Title()").await, "main.go: func (s Shop) Title() string { return strings.ToUpper(s.name) }");
    assert!(l.definition("main.go", "strings.§ToUpper").await.starts_with("external strings.go: func ToUpper"));
    l.complete("main.go", &main.replace("v.Title()", "v.§"), "", "Title").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn rust() {
    let main = "struct Shop { items: Vec<Item> }\nstruct Item { qty: u32 }\nimpl Shop {\n    fn total(&self) -> u32 { self.items.iter().map(|i| i.qty).sum() }\n}\nfn main() {\n    let s = Shop { items: vec![Item { qty: 1 }] };\n    println!(\"{}\", s.total());\n    let first = s.items.first().map(|x| x.qty);\n    let _ = first;\n}\n";
    let l = L::new("rust", &[("Cargo.toml", "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"), ("src/main.rs", main)]).await;
    if missing("rust", l.status().await["found"].is_null()) {
        return;
    }
    l.enable().await;
    assert_eq!(l.definition("src/main.rs", "x.§qty").await, "main.rs: struct Item { qty: u32 }");
    l.complete("src/main.rs", &main.replace("let _ = first;", "s.§;"), "", "total").await;
}

/// 从安装开始：用 pip 下载 ty，装进应用目录。
#[tokio::test(flavor = "multi_thread")]
async fn python_with_installation() {
    let lib = "class Shop:\n    def title(self) -> str:\n        return 'x'\n\ndef shops() -> dict[str, list[Shop]]:\n    return {}\n";
    let main = "from lib import shops\n\nfor key, group in shops().items():\n    for s in group:\n        s.title().upper()\n";
    let l = L::new("python", &[("lib.py", lib), ("main.py", main)]).await;
    let s = l.status().await;
    if missing("python", !s["lacks"].is_null()) {
        return;
    }
    let (home, saved) = (l.env.eng.data_dir.join("tools/ty").components().collect::<PathBuf>(), cache("ty"));
    if s["found"].is_null() {
        // 流水线恢复出来的缓存可能只剩空壳。
        if saved.join("bin").is_dir() {
            link(&saved, &home);
            l.env.ok("lang.restart", json!({"server": "python"})).await;
        }
        if l.status().await["found"].is_null() {
            let _ = std::fs::remove_dir(&home);
            let _ = std::fs::remove_dir_all(&saved);
            assert_eq!(s["plan"], "pip install ty");
            l.env.ok("lang.install", json!({"server": "python"})).await;
            copy(&home, &saved.with_extension("tmp"));
            std::fs::rename(saved.with_extension("tmp"), &saved).unwrap();
        }
        assert_eq!(l.status().await["found"]["source"], "app");
    }
    l.enable().await;
    assert_eq!(l.definition("main.py", "s.§title()").await, "lib.py: def title(self) -> str:");
    let d = l.definition("main.py", "title().§upper()").await;
    assert!(d.starts_with("external builtins.pyi: def upper(self"), "{d}");
    l.complete("main.py", &main.replace("s.title().upper()", "s.§"), "", "title").await;
}
fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let t = to.join(e.file_name());
        if e.path().is_dir() {
            copy(&e.path(), &t);
        } else {
            std::fs::copy(e.path(), t).unwrap();
        }
    }
}

/// 在别的项目里打开过，不等于可以在这个项目里运行它自带的程序。
#[tokio::test(flavor = "multi_thread")]
async fn every_project_is_asked_once() {
    if missing("typescript", !repo().join("node_modules/typescript").is_dir()) {
        return;
    }
    let l = L::new("typescript", &[("a.ts", "const a = 1;\na;\n")]).await;
    link(&repo().join("node_modules"), &l.dir.join("node_modules"));
    l.env.ok("lang.setEnabled", json!({"server": "typescript", "enabled": true})).await;
    assert_eq!(l.status().await["state"], "ask");
    let at = l.at("a.ts", "const a = 1;\n§a;\n");
    assert_eq!(l.env.ok("lang.definition", at.clone()).await, Value::Null);
    assert_eq!(l.status().await["state"], "ask");
    l.env.ok("lang.allow", json!({"project": l.id, "server": "typescript", "allow": false})).await;
    assert_eq!((l.env.ok("lang.definition", at.clone()).await, l.status().await["state"].clone()), (Value::Null, json!("denied")));
    l.env.ok("lang.allow", json!({"project": l.id, "server": "typescript", "allow": true})).await;
    l.until("lang.definition", &at, |v| v[0]["line"] == 0).await;
}

/// 服务器起不来、反复崩溃时要说清楚，并且不再一直重试。
#[tokio::test(flavor = "multi_thread")]
async fn a_crashing_server_is_given_up() {
    let l = L::new("typescript", &[("a.ts", "const a = 1;\na;\n")]).await;
    l.enable().await;
    // 没有安装。
    let end = Instant::now() + Duration::from_secs(20);
    while l.status().await["state"] != "failed" {
        l.env.ok("lang.open", l.at("a.ts", "§const a = 1;\n")).await;
        assert!(Instant::now() < end, "{}", l.status().await);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let s = l.status().await;
    assert_eq!((&s["error"]["code"], &s["found"]), (&json!("serverMissing"), &Value::Null), "{s}");
}

/// Eclipse JDT LS：下载约 48 MB，要 JDK 21 以上才能运行（可用 PEEKIDE_JDTLS_JAVA 指定）。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "downloads Eclipse JDT LS and needs JDK 21"]
async fn java() {
    let order = "package shop;\n\nimport java.util.*;\n\npublic class Order {\n    private final List<String> tags = new ArrayList<>();\n    /** 总数。 */\n    public int total(int times) { return tags.size() * times; }\n    public Optional<Order> parent() { return Optional.empty(); }\n}\n";
    let app = "package shop;\n\npublic class App {\n    public static void main(String[] args) {\n        Order o = new Order();\n        o.parent().map(p -> p.total(2)).orElse(0).byteValue();\n        System.out.println(o);\n    }\n}\n";
    let pom = "<project xmlns=\"http://maven.apache.org/POM/4.0.0\"><modelVersion>4.0.0</modelVersion><groupId>t</groupId><artifactId>t</artifactId><version>1</version><properties><maven.compiler.source>8</maven.compiler.source><maven.compiler.target>8</maven.compiler.target></properties></project>";
    let l = L::new("java", &[("pom.xml", pom), ("src/main/java/shop/Order.java", order), ("src/main/java/shop/App.java", app)]).await;
    let s = l.status().await;
    assert_eq!(s["lacks"], Value::Null, "{s}");
    let (home, saved) = (l.env.eng.data_dir.join("tools/jdtls").components().collect::<PathBuf>(), cache(&format!("jdtls-{}", peekide_core::modules::lang::servers::JDTLS.0)));
    // 流水线恢复出来的缓存可能只剩空壳。
    if saved.join("VERSION").is_file() && saved.join("plugins").read_dir().is_ok_and(|d| d.count() > 100) {
        link(&saved, &home);
        l.env.ok("lang.restart", json!({"server": "java"})).await;
    } else {
        let _ = std::fs::remove_dir_all(&saved);
        l.env.ok("lang.install", json!({"server": "java"})).await;
        copy(&home, &saved.with_extension("tmp"));
        std::fs::rename(saved.with_extension("tmp"), &saved).unwrap();
    }
    l.enable().await;
    let f = "src/main/java/shop/App.java";
    let t = Instant::now();
    assert_eq!(l.definition(f, "p.§total(2)").await, "Order.java: public int total(int times) { return tags.size() * times; }");
    eprintln!("first answer after {:?}", t.elapsed());
    let d = l.definition(f, "orElse(0).§byteValue()").await;
    assert!(d.starts_with("external Integer.java: public byte byteValue()"), "{d}");
    l.complete(f, &app.replace("System.out.println(o);", "o.§"), "", "total").await;
    let i = l.complete(f, &app.replace("System.out.println(o);", "ArrayLis§"), "ArrayLis", "ArrayList").await;
    let r = l.env.ok("lang.resolve", json!({"project": l.id, "file": {"root": l.dir, "path": f}, "id": i["id"]})).await;
    assert!(i["more"].to_string().contains("java.util") || r["more"].to_string().contains("java.util"), "{i} {r}");
    let h = l.env.ok("lang.hover", l.find(f, "p.§total(2)")).await;
    assert!(h["markdown"].as_str().unwrap().contains("总数"), "{h}");
    eprintln!("{}", l.status().await);
}

const CALLER: &str = "package main\n\nimport \"shop/lib\"\n\nfunc main() {\n\tlib.Foo()\n}\n";
const LIB: &str = "package lib\n\nfunc Foo() {}\n";
const MOVED: &str = "package lib\n\n// 1\n// 2\n// 3\n// 4\n// 5\nfunc Foo() {}\n";
const GO_FILES: [(&str, &str); 3] = [("go.mod", "module shop\n\ngo 1.21\n"), ("main.go", CALLER), ("lib/lib.go", LIB)];

/// 等到“跳到定义”给出 `line`。
async fn foo_is_at(l: &L, line: u64, why: &str) {
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        let v = l.env.ok("lang.definition", l.find("main.go", "lib.§Foo")).await;
        if v[0]["line"] == line {
            return;
        }
        assert!(Instant::now() < end, "{why}: {v} {}", l.status().await);
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// 没打开的文件被别的程序改了、切换了分支，服务器都要跟上。
#[tokio::test(flavor = "multi_thread")]
async fn a_server_follows_outside_changes_and_checkouts() {
    // 不是仓库的目录。
    let l = L::opened("go", &GO_FILES, false).await;
    if missing("go", l.status().await["found"].is_null()) {
        return;
    }
    l.enable().await;
    foo_is_at(&l, 2, "起初").await;
    std::fs::write(l.dir.join("lib/lib.go"), MOVED).unwrap();
    foo_is_at(&l, 7, "普通目录里改了").await;

    let l = L::opened("go", &GO_FILES, true).await;
    l.git(&["checkout", "-qb", "other"]);
    std::fs::write(l.dir.join("lib/lib.go"), MOVED).unwrap();
    l.git(&["commit", "-qam", "two"]);
    l.git(&["checkout", "-q", "-"]);
    l.enable().await;
    foo_is_at(&l, 2, "起初").await;
    l.git(&["checkout", "-q", "other"]);
    foo_is_at(&l, 7, "切换分支后").await;
}

/// 本测试进程启动、还活着的 gopls。
fn servers() -> usize {
    let me = std::process::id().to_string();
    let o = if cfg!(windows) {
        std::process::Command::new("powershell").args(["-NoProfile", "-Command", &format!("@(Get-CimInstance Win32_Process -Filter \"Name='gopls.exe' and ParentProcessId={me}\").Count")]).output()
    } else {
        std::process::Command::new("sh").args(["-c", &format!("ps -A -o ppid=,comm= | awk '$1 == {me} && $2 ~ /gopls/' | wc -l")]).output()
    };
    String::from_utf8_lossy(&o.unwrap().stdout).trim().parse().unwrap()
}
async fn servers_become(n: usize, why: &str) {
    let end = Instant::now() + Duration::from_secs(20);
    while servers() != n {
        assert!(Instant::now() < end, "{why}：还有 {} 个", servers());
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

/// 启动途中重启、关掉项目：起了一半的不能留下没人管。只数这一个进程的，别的用例也会启动，所以单独一个测试程序里跑。
#[tokio::test(flavor = "multi_thread")]
async fn a_start_that_is_no_longer_wanted_leaves_nothing_behind() {
    if std::env::var_os("PEEKIDE_LANG_ALONE").is_none() {
        let me = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", "a_start_that_is_no_longer_wanted_leaves_nothing_behind", "--nocapture"]).env("PEEKIDE_LANG_ALONE", "1").output().unwrap();
        assert!(me.status.success(), "{}{}", String::from_utf8_lossy(&me.stdout), String::from_utf8_lossy(&me.stderr));
        return;
    }
    let l = L::opened("go", &GO_FILES, false).await;
    if missing("go", l.status().await["found"].is_null()) {
        return;
    }
    l.enable().await;
    for _ in 0..3 {
        l.env.ok("lang.open", l.find("main.go", "lib.§Foo")).await;
        l.env.ok("lang.restart", json!({"server": "go", "project": l.id})).await;
    }
    foo_is_at(&l, 2, "重启几次之后").await;
    servers_become(1, "启动途中重启了三次").await;
    l.env.ok("lang.restart", json!({"server": "go", "project": l.id})).await;
    l.env.ok("lang.open", l.find("main.go", "lib.§Foo")).await;
    l.env.ok("project.close", json!({"project": l.id})).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    servers_become(0, "启动途中关了项目").await;
}

const APP: &str = "name: shop\nenvironment:\n  sdk: ^3.9.0\ndependencies:\n  flutter:\n    sdk: flutter\n";

/// 由扩展清单说明的服务器：项目用得上才列，随 SDK 走，照清单启动，问设置时答得出来。用一份假的。
#[tokio::test(flavor = "multi_thread")]
async fn a_declared_server_comes_with_its_sdk() {
    let node = std::process::Command::new("node").args(["-p", "process.execPath"]).output().unwrap();
    let node = String::from_utf8(node.stdout).unwrap();
    let plain = L::new("dart", &[("a.txt", "")]).await;
    let all = plain.env.ok("lang.status", json!({"project": plain.id, "all": true})).await;
    assert!(all.as_array().unwrap().iter().all(|s| s["server"] != "dart"), "{all}");

    const SERVER: &str = r#"
let buf = Buffer.alloc(0), asked = null, said = { changes: 0 };
const send = (m) => { const b = JSON.stringify({ jsonrpc: '2.0', ...m }); process.stdout.write(`Content-Length: ${Buffer.byteLength(b)}\r\n\r\n${b}`); };
process.stdin.on('data', (d) => {
  buf = Buffer.concat([buf, d]);
  for (;;) {
    const i = buf.indexOf('\r\n\r\n'); if (i < 0) return;
    const n = +/Content-Length: (\d+)/i.exec(buf.subarray(0, i))[1]; if (buf.length < i + 4 + n) return;
    const m = JSON.parse(buf.subarray(i + 4, i + 4 + n)); buf = buf.subarray(i + 4 + n);
    if (m.method === 'initialize') { said.options = m.params.initializationOptions; send({ id: m.id, result: { capabilities: { definitionProvider: true, hoverProvider: true, textDocumentSync: 1 } } }); }
    else if (m.method === 'initialized') send({ id: 'c', method: 'workspace/configuration', params: { items: [{ section: 'dart' }] } });
    else if (m.id === 'c') asked = m.result;
    else if (m.method === 'textDocument/didOpen') { said.language = m.params.textDocument.languageId; said.opened = Date.now(); }
    else if (m.method === 'textDocument/didChange') { said.now = m.params.contentChanges[0].text.split('\n')[0]; said.changes++; }
    else if (m.method === 'textDocument/definition') send({ id: m.id, result: asked && [{ uri: m.params.textDocument.uri, range: { start: { line: 1, character: 5 }, end: { line: 1, character: 8 } } }] });
    else if (m.method === 'textDocument/hover') send({ id: m.id, result: { contents: { kind: 'plaintext', value: JSON.stringify({ asked, ...said, waited: Date.now() - said.opened > 700, args: process.argv.slice(2) }) } } });
    else if (m.id !== undefined) send({ id: m.id, result: null });
    else if (m.method === 'exit') process.exit(0);
  }
});
"#;
    let main = "void main() => add();\nvoid add() {}\n";
    let l = L::new("dart", &[("app/pubspec.yaml", APP), ("app/lib/main.dart", main), ("app/.fvm/flutter_sdk/version", "3.50.4"), ("app/.fvm/flutter_sdk/packages/flutter_tools/x", ""), ("app/.fvm/flutter_sdk/bin/flutter", ""), ("app/.fvm/flutter_sdk/bin/flutter.bat", "")]).await;
    // 没有服务器程序的 SDK：还没下载，如实说没有。
    assert!(l.status().await["found"].is_null());
    let bin = native(l.dir.clone(), "app/.fvm/flutter_sdk/bin/cache/dart-sdk/bin");
    std::fs::create_dir_all(&bin).unwrap();
    if cfg!(windows) {
        // 清单里写的是 `dart.exe language-server`：换成 Node，它会去运行工作目录里的 `language-server.js`。
        std::fs::copy(node.trim(), bin.join("dart.exe")).unwrap();
        std::fs::write(l.dir.join("language-server.js"), SERVER).unwrap();
    } else {
        std::fs::write(bin.join("server.js"), SERVER).unwrap();
        std::fs::write(bin.join("dart"), "#!/bin/sh\nexec node \"$(dirname \"$0\")/server.js\" \"$@\"\n").unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(bin.join("dart"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    }
    l.env.ok("lang.restart", json!({"server": "dart"})).await;
    let s = l.status().await;
    assert_eq!((&s["state"], &s["found"]["version"], &s["found"]["source"], &s["plan"]), (&json!("off"), &json!("3.50.4"), &json!("project"), &json!("")), "{s}");
    l.enable().await;
    // 启动途中打开的文件，起来以后要告诉它，不能等到第一次提问。中途关掉的不说。
    let open = l.at("app/lib/main.dart", &format!("§{main}"));
    l.env.ok("lang.open", open.clone()).await;
    l.until("lang.status", &json!({"project": l.id}), |v| v.as_array().unwrap().iter().any(|s| s["state"] == "ready")).await;
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert_eq!(l.definition("app/lib/main.dart", "=> §add").await, "main.dart: void add() {}");
    let said = l.env.ok("lang.hover", l.find("app/lib/main.dart", "=> §add")).await["markdown"].as_str().unwrap().to_string();
    // 打开的通知带着当时的内容，可能比打字之后的提问还晚到：不能把新的盖回旧的。
    let typed = main.replacen("add()", "adds()", 1);
    let ask = l.at("app/lib/main.dart", &format!("§{typed}"));
    l.env.ok("lang.hover", ask).await;
    l.env.ok("lang.open", open).await;
    let now = l.env.ok("lang.hover", l.at("app/lib/main.dart", &format!("§{typed}"))).await["markdown"].as_str().unwrap().to_string();
    assert!(now.contains("=> adds();") && now.contains("\"changes\":1"), "{now}");
    for part in ["\"language\":\"dart\"", "showTodos", "onlyAnalyzeProjectsWithOpenFiles", "--protocol=lsp", "\"waited\":true"] {
        assert!(said.contains(part), "{part}: {said}");
    }
}

/// 真的 Dart 服务器。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Flutter (FLUTTER_ROOT)"]
async fn a_real_app_is_understood() {
    let root = PathBuf::from(std::env::var_os("FLUTTER_ROOT").expect("FLUTTER_ROOT"));
    let main = "import 'package:flutter/widgets.dart';\n\nclass Cart {\n  final items = <String>['a'];\n  int count() => items.length;\n}\n\nvoid main() {\n  final cart = Cart();\n  print(cart.count());\n  runApp(Text('x'));\n}\n";
    let l = L::new("dart", &[("app/pubspec.yaml", APP), ("app/lib/main.dart", main)]).await;
    let exe = root.join(if cfg!(windows) { "bin/flutter.bat" } else { "bin/flutter" });
    assert!(std::process::Command::new(exe).args(["pub", "get"]).current_dir(l.dir.join("app")).status().unwrap().success());
    println!("{}", l.status().await);
    l.enable().await;
    let t = Instant::now();
    assert_eq!(l.definition("app/lib/main.dart", "cart.§count()").await, "main.dart: int count() => items.length;");
    println!("first answer after {:?}", t.elapsed());
    assert!(l.definition("app/lib/main.dart", "§Text('x')").await.starts_with("external text.dart: "));
    l.complete("app/lib/main.dart", &main.replace("cart.count()", "cart.§"), "", "items").await;
    l.complete("app/lib/main.dart", &main.replace("print(cart.count());", "FutureBuil§"), "FutureBuil", "FutureBuilder").await;
    let uses = l.until("lang.references", &l.find("app/lib/main.dart", "class §Cart"), |v| v.as_array().is_some_and(|a| !a.is_empty())).await;
    assert!(uses.as_array().unwrap().iter().any(|u| u["line"] == 8), "{uses}");
    println!("{}", l.status().await);
}
