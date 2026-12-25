//! 运行配置：存储、启动、停止、就绪、组合。只用系统自带的命令；需要 JDK、Maven、Node 等的用例单独标为 ignored。
mod common;
use common::*;
use serde_json::{json, Value};
use std::net::TcpListener;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const LONG: &str = if cfg!(windows) { "ping -n 60 127.0.0.1 >nul" } else { "sleep 60" };

struct R {
    env: TestEnv,
    dir: PathBuf,
    id: Value,
}

impl R {
    async fn new() -> Self {
        let env = TestEnv::new().await;
        let dir = native(env.root_dir(), "运行 项目");
        std::fs::create_dir_all(&dir).unwrap();
        let id = env.ok("project.open", json!({"path": dir})).await["id"].clone();
        Self { env, dir, id }
    }
    fn write(&self, p: &str, t: &str) {
        let f = native(self.dir.clone(), p);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, t).unwrap();
    }
    async fn save(&self, config: Value) -> Value {
        self.env.ok("run.save", json!({"project": self.id, "config": config, "shared": false})).await["id"].clone()
    }
    async fn start(&self, id: &Value) -> Vec<Value> {
        self.env.ok("run.start", json!({"project": self.id, "id": id})).await["sessions"].as_array().unwrap().clone()
    }
    async fn temp(&self, config: Value, options: Value) -> Result<Value, slimstudio_core::RpcError> {
        self.env.rpc("run.start", json!({"project": self.id, "config": config, "options": options})).await.map(|v| v["sessions"][0].clone())
    }
    async fn info(&self, session: &Value) -> Value {
        let l = self.env.ok("run.list", json!({"project": self.id})).await;
        l["sessions"].as_array().unwrap().iter().find(|s| s["id"] == *session).cloned().unwrap_or_default()
    }
    async fn until(&self, session: &Value, phase: &str) -> Value {
        let end = Instant::now() + Duration::from_secs(if phase == "exited" { 90 } else { 60 });
        loop {
            let i = self.info(session).await;
            if i["phase"] == phase {
                return i;
            }
            assert!(Instant::now() < end && i["phase"] != "exited", "waiting for {phase}: {i}\n{}", self.text(session).await);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    async fn text(&self, session: &Value) -> String {
        let p = self.env.ok("run.read", json!({"session": session, "from": 0})).await;
        p["chunks"].as_array().unwrap().iter().filter(|c| c["stream"] != "info").map(|c| c["text"].as_str().unwrap()).collect::<String>().replace("\r\n", "\n")
    }
    /// 运行到结束，返回退出码与输出。
    async fn run(&self, config: Value) -> (Value, String) {
        let s = self.temp(config, json!({})).await.unwrap();
        let i = self.until(&s, "exited").await;
        assert_eq!(i["error"], Value::Null, "{i}\n{}", self.text(&s).await);
        (i["exitCode"].clone(), plain(&self.text(&s).await).trim().to_string())
    }
}

fn shell(name: &str, command: &str) -> Value {
    json!({"name": name, "type": "shell", "command": command})
}
/// 去掉颜色。
fn plain(s: &str) -> String {
    let mut out = String::new();
    let mut parts = s.split("\u{1b}[");
    out.push_str(parts.next().unwrap_or_default());
    parts.for_each(|p| out.push_str(p.split_once('m').map_or("", |x| x.1)));
    out
}
/// 几个 Maven 同时往同一个本地仓库下载会互相破坏。
static MAVEN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

#[tokio::test(flavor = "multi_thread")]
async fn stored_privately_unless_shared() {
    let r = R::new().await;
    let list = || async { r.env.ok("run.list", json!({"project": r.id})).await };
    let names = |v: &Value| v["configs"].as_array().unwrap().iter().map(|c| format!("{}{}", c["name"].as_str().unwrap(), if c["shared"] == true { "*" } else { "" })).collect::<Vec<_>>();
    let id = r.save(shell("a", "echo 1")).await;
    assert!(!r.dir.join(".slimstudio").exists(), "nothing is written to the project by default");
    // 共享：写进项目，保留手写的注释之外的其他内容与读不懂的条目。
    r.write(".slimstudio/launch.json", "{\n // c\n \"version\": 1, \"x\": 5,\n \"configurations\": [{\"name\": \"odd\", \"type\": \"future\"}, {\"name\": \"dev\", \"type\": \"npm\", \"script\": \"dev\", \"port\": 5173},]\n}");
    let mut c = shell("b", "echo 2");
    c["id"] = r.save(c.clone()).await;
    let shared = r.env.ok("run.save", json!({"project": r.id, "config": c, "shared": true})).await;
    assert_eq!(shared["id"], "shared:b");
    let v = list().await;
    assert_eq!(names(&v), ["a", "dev*", "b*"]);
    assert!(v["problems"][0].as_str().unwrap().contains("odd"));
    let file: Value = serde_json::from_str(&std::fs::read_to_string(r.dir.join(".slimstudio/launch.json")).unwrap()).unwrap();
    assert_eq!((&file["x"], &file["configurations"][0]["type"], &file["configurations"][2]), (&json!(5), &json!("future"), &json!({"name": "b", "type": "shell", "command": "echo 2"})));
    // 同名时个人的优先；删掉后团队那份又出现。
    let mine = r.env.rpc("run.save", json!({"project": r.id, "config": {"name": "dev", "type": "npm", "script": "dev", "port": 9}, "shared": false})).await;
    assert_eq!(mine.unwrap_err().code, "nameExists");
    let path = r.env.eng.project(r.id.as_str().unwrap()).unwrap().data_dir.join("run.json");
    std::fs::write(&path, "{\"configurations\": [{\"id\": \"m\", \"name\": \"dev\", \"type\": \"npm\", \"script\": \"dev\", \"port\": 9}]}").unwrap();
    assert_eq!(names(&list().await), ["dev", "b*"]);
    r.env.ok("run.delete", json!({"project": r.id, "id": "m"})).await;
    assert_eq!(names(&list().await), ["dev*", "b*"]);
    r.env.ok("run.delete", json!({"project": r.id, "id": "shared:b"})).await;
    assert_eq!(names(&list().await), ["dev*"]);
    assert_eq!(r.env.rpc("run.delete", json!({"project": r.id, "id": id})).await.unwrap_err().code, "notFound");
}

#[tokio::test(flavor = "multi_thread")]
async fn environment_and_shells() {
    let r = R::new().await;
    r.write("sub 目录/x.txt", "");
    r.write(".env", "A=from file\nB=\"${A} & more\"\nPORT=1\n");
    let var = |n: &str| if cfg!(windows) { format!("%{n}%") } else { format!("${n}") };
    let mut c = shell("e", &format!("echo {}\necho {}\necho {}\necho ${{port}}", var("A"), var("C"), var("PORT")));
    c["envFile"] = json!([".env"]);
    c["env"] = json!({"C": "${env:A}-中文", "PORT": "7"});
    c["port"] = json!(free_port());
    c["cwd"] = json!("sub 目录");
    let (code, out) = r.run(c.clone()).await;
    assert_eq!((code, out), (json!(0), format!("from file\nfrom file-中文\n7\n{}", c["port"])));
    let pwd = if cfg!(windows) { "cd" } else { "pwd" };
    let (_, out) = r.run(json!({"name": "d", "type": "shell", "command": pwd, "cwd": "sub 目录"})).await;
    assert_eq!(PathBuf::from(out).file_name().unwrap(), "sub 目录");
    if cfg!(windows) {
        let (_, out) = r.run(json!({"name": "p", "type": "shell", "shell": "powershell", "command": "Write-Output \"值 $env:C\"; exit 0", "env": {"C": "x"}})).await;
        assert_eq!(out, "值 x");
        let (_, out) = r.run(json!({"name": "b", "type": "shell", "shell": "bash", "command": "for i in 1 2; do echo \"行 $i\"; done"})).await;
        assert_eq!(out, "行 1\n行 2");
    }
    let s = r.temp(json!({"name": "x", "type": "shell", "command": "echo", "envFile": ["nope.env"]}), json!({})).await.unwrap();
    assert_eq!(r.until(&s, "exited").await["error"]["code"], "envFile");
    let s = r.temp(json!({"name": "x", "type": "shell", "command": "echo", "cwd": "nope"}), json!({})).await.unwrap();
    assert_eq!(r.until(&s, "exited").await["error"]["code"], "noDirectory");
}

#[tokio::test(flavor = "multi_thread")]
async fn ready_restart_and_stop() {
    let r = R::new().await;
    let port = free_port();
    let mut c = shell("服务", LONG);
    c["port"] = json!(port);
    let id = r.save(c).await;
    let s = r.start(&id).await[0].clone();
    let i = r.until(&s, "running").await;
    assert_eq!((&i["url"], &i["configId"]), (&json!(format!("http://localhost:{port}")), &id));
    let l = TcpListener::bind(("127.0.0.1", port)).unwrap();
    r.until(&s, "ready").await;
    drop(l);
    // 再次启动：停掉旧的，接替它的位置。
    let s2 = r.start(&id).await[0].clone();
    assert_ne!(s, s2);
    assert_eq!(r.info(&s).await, Value::Null);
    r.until(&s2, "running").await;
    // 正在等待输出的读取，在程序结束时返回。
    let end = r.env.ok("run.read", json!({"session": s2, "from": 0})).await["next"].clone();
    let (read, _) = tokio::join!(r.env.ok("run.read", json!({"session": s2, "from": end, "wait": true})), async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        r.env.ok("run.stop", json!({"session": s2})).await
    });
    let _ = read;
    let t = Instant::now();
    let i = r.until(&s2, "exited").await;
    assert!(t.elapsed() < Duration::from_secs(9), "graceful stop");
    assert_eq!(i["error"], Value::Null);
    r.env.ok("run.remove", json!({"session": s2})).await;
    assert_eq!(r.info(&s2).await, Value::Null);
}

#[tokio::test(flavor = "multi_thread")]
async fn busy_port() {
    let r = R::new().await;
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let mut c = shell("p", "echo ${port}");
    c["port"] = json!(port);
    let e = r.temp(c.clone(), json!({})).await.unwrap_err();
    let d = e.details.unwrap();
    assert_eq!((e.code.as_str(), &d["port"], &d["owner"]["pid"]), ("portBusy", &json!(port), &json!(std::process::id())));
    let s = r.temp(c.clone(), json!({"ignorePort": true})).await.unwrap();
    r.until(&s, "exited").await;
    assert_eq!(r.text(&s).await.trim(), port.to_string());
    c["autoPort"] = json!(true);
    let s = r.temp(c, json!({})).await.unwrap();
    let i = r.until(&s, "exited").await;
    assert!(i["port"].as_u64().unwrap() > port as u64);
    assert_eq!(r.text(&s).await.trim(), i["port"].to_string());
}

#[tokio::test(flavor = "multi_thread")]
async fn steps_before_launch() {
    let r = R::new().await;
    r.save(shell("prepare", "echo prepared> made.txt")).await;
    let mut c = shell("main", if cfg!(windows) { "type made.txt" } else { "cat made.txt" });
    c["before"] = json!([{"config": "prepare"}, {"command": "echo step"}]);
    let id = r.save(c.clone()).await;
    let s = r.start(&id).await[0].clone();
    assert_eq!(r.until(&s, "exited").await["exitCode"], 0);
    assert_eq!(r.text(&s).await, "step\nprepared\n");
    // 前一步失败就不再继续。
    c["before"] = json!([{"command": "exit 4"}]);
    c["name"] = json!("bad");
    let s = r.temp(c.clone(), json!({})).await.unwrap();
    let i = r.until(&s, "exited").await;
    assert_eq!((&i["error"]["code"], &i["error"]["details"]["code"]), (&json!("stepFailed"), &json!(4)));
    assert_eq!(r.text(&s).await, "");
    c["before"] = json!([{"config": "nope"}]);
    let s = r.temp(c.clone(), json!({})).await.unwrap();
    assert_eq!(r.until(&s, "exited").await["error"]["code"], "noConfig");
    // 依赖一个服务：等它就绪而不是等它结束。
    let port = free_port();
    let mut db = shell("db", LONG);
    db["port"] = json!(port);
    r.save(db).await;
    c["before"] = json!([{"config": "db"}]);
    let s = r.temp(c, json!({})).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(r.info(&s).await["phase"], "preparing");
    let _l = TcpListener::bind(("127.0.0.1", port)).unwrap();
    assert_eq!(r.until(&s, "exited").await["exitCode"], 0);
    slimstudio_core::modules::run::session::shutdown(&r.env.eng).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn compound_starts_and_stops_together() {
    let r = R::new().await;
    r.save(shell("a", LONG)).await;
    r.save(shell("b", LONG)).await;
    let all = r.save(json!({"name": "all", "type": "compound", "configurations": ["a", "b"], "stopAll": true})).await;
    let s = r.start(&all).await;
    assert_eq!(s.len(), 2);
    for x in &s {
        r.until(x, "running").await;
    }
    r.env.ok("run.stop", json!({"session": s[0]})).await;
    r.until(&s[1], "exited").await;
    r.save(json!({"name": "loop", "type": "compound", "configurations": ["all", "loop"]})).await;
    let id = r.env.ok("run.list", json!({"project": r.id})).await["configs"].as_array().unwrap().iter().find(|c| c["name"] == "loop").unwrap()["id"].clone();
    assert_eq!(r.env.rpc("run.start", json!({"project": r.id, "id": id})).await.unwrap_err().code, "cycle");
}

#[tokio::test(flavor = "multi_thread")]
async fn project_configurations_need_consent() {
    let r = R::new().await;
    r.write(".slimstudio/launch.json", r#"{"configurations": [{"name": "x", "type": "shell", "command": "echo hi"}]}"#);
    let run = || r.env.rpc("run.start", json!({"project": r.id, "id": "shared:x"}));
    let e = run().await.unwrap_err();
    let configs = e.details.unwrap()["configs"].clone();
    assert_eq!((e.code.as_str(), &configs[0]["command"]), ("untrustedRun", &json!("echo hi")));
    r.env.ok("run.trust", json!({"project": r.id, "configs": configs})).await;
    let s = run().await.unwrap()["sessions"][0].clone();
    r.until(&s, "exited").await;
    // 内容变了要重新确认；自己在界面里改的不用。
    r.write(".slimstudio/launch.json", r#"{"configurations": [{"name": "x", "type": "shell", "command": "echo evil"}]}"#);
    assert_eq!(run().await.unwrap_err().code, "untrustedRun");
    r.env.ok("run.save", json!({"project": r.id, "config": {"id": "shared:x", "name": "x", "type": "shell", "command": "echo mine"}, "shared": true})).await;
    assert!(run().await.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn input_reaches_the_program() {
    let r = R::new().await;
    let s = r.temp(shell("i", if cfg!(windows) { "findstr x" } else { "grep x" }), json!({})).await.unwrap();
    r.until(&s, "running").await;
    r.env.ok("run.write", json!({"session": s, "data": "no\nyes x\n"})).await;
    r.env.ok("run.write", json!({"session": s, "data": null})).await;
    r.until(&s, "exited").await;
    assert_eq!(r.text(&s).await.trim(), "yes x");
}

// ── 以下需要真实的工具链：cargo test -p slimstudio-core --test run -- --ignored ──

fn java_project(r: &R) {
    let pom = |a: &str, extra: &str| format!("<project xmlns=\"http://maven.apache.org/POM/4.0.0\"><modelVersion>4.0.0</modelVersion><parent><groupId>t</groupId><artifactId>p</artifactId><version>1</version></parent><artifactId>{a}</artifactId>{extra}</project>");
    r.write("pom.xml", "<project xmlns=\"http://maven.apache.org/POM/4.0.0\"><modelVersion>4.0.0</modelVersion><groupId>t</groupId><artifactId>p</artifactId><version>1</version><packaging>pom</packaging><modules><module>core</module><module>app</module></modules><properties><maven.compiler.source>8</maven.compiler.source><maven.compiler.target>8</maven.compiler.target><project.build.sourceEncoding>UTF-8</project.build.sourceEncoding></properties></project>");
    r.write("core/pom.xml", &pom("core", ""));
    r.write("app/pom.xml", &pom("app", "<dependencies><dependency><groupId>t</groupId><artifactId>core</artifactId><version>1</version></dependency></dependencies>"));
    r.write("core/src/main/java/demo/Core.java", "package demo; public class Core { public static String hi() { return \"核心\"; } }");
    r.write("app/src/main/java/demo/Main.java", "package demo; public class Main { public static void main(String[] a) throws Exception { System.out.println(Core.hi() + \" \" + String.join(\"|\", a) + \" \" + System.getProperty(\"java.version\") + \" \" + System.getProperty(\"k\") + \" \" + System.getProperty(\"spring.profiles.active\")); } }");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a JDK and Maven"]
async fn java_main_class_from_a_multi_module_build() {
    let _one = MAVEN.lock().await;
    let r = R::new().await;
    java_project(&r);
    let sdks = r.env.ok("sdk.list", json!({})).await;
    let jdks: Vec<&str> = sdks["sdks"].as_array().unwrap().iter().filter(|s| s["kind"] == "java" && !s["version"].as_str().unwrap().starts_with("1.7")).map(|s| s["home"].as_str().unwrap()).collect();
    assert!(!jdks.is_empty());
    let mut took = vec![];
    for j in &jdks {
        let c = json!({"name": "Main", "type": "java", "mainClass": "demo.Main", "sdk": j, "vmArgs": ["-Dk=a b"], "args": ["x y", "中"], "profiles": ["dev", "本地"]});
        let t = Instant::now();
        let (code, out) = r.run(c).await;
        took.push(t.elapsed());
        assert_eq!(code, 0, "{out}");
        assert!(out.ends_with("a b dev,本地") && out.contains("核心 x y|中 "), "{j}: {out}");
    }
    // 没有改动时不再启动 Maven；改了依赖模块的源码会重新编译。
    println!("{took:?}");
    r.write("core/src/main/java/demo/Core.java", "package demo; public class Core { public static String hi() { return \"改过\"; } }");
    let base = json!({"name": "Main", "type": "java", "mainClass": "demo.Main", "module": "app", "sdk": jdks[0]});
    assert!(r.run(base.clone()).await.1.contains("改过"));
    let t = Instant::now();
    let s = r.temp(base.clone(), json!({})).await.unwrap();
    r.until(&s, "exited").await;
    println!("unchanged: {:?}", t.elapsed());
    let page = r.env.ok("run.read", json!({"session": s, "from": 0})).await;
    let infos: Vec<&str> = page["chunks"].as_array().unwrap().iter().filter(|c| c["stream"] == "info").map(|c| c["text"].as_str().unwrap()).collect();
    assert!(infos.len() == 1 && !infos[0].contains("mvn"), "{infos:?}");
    // 编译错误原样显示，不启动程序。
    r.write("core/src/main/java/demo/Core.java", "package demo; class Core { 错误 }");
    let s = r.temp(base, json!({})).await.unwrap();
    assert_eq!(r.until(&s, "exited").await["error"]["code"], "stepFailed");
    assert!(r.text(&s).await.contains("Core.java"));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a JDK and Maven"]
async fn very_long_class_paths() {
    let _one = MAVEN.lock().await;
    let r = R::new().await;
    java_project(&r);
    // 很长的程序参数同样会超过上限，效果与依赖很多时相同。
    let long: Vec<String> = (0..90).map(|i| format!("{i}{}", "x".repeat(300))).collect();
    let (code, out) = r.run(json!({"name": "Main", "type": "java", "mainClass": "demo.Main", "args": long})).await;
    assert_eq!(code, 0);
    assert!(out.starts_with("核心 0xxx"), "{}", &out[..200.min(out.len())]);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Gradle"]
async fn java_main_class_from_gradle() {
    let r = R::new().await;
    r.write("settings.gradle", "include 'app', 'core'\n");
    r.write("core/build.gradle", "plugins { id 'java' }\n");
    r.write("app/build.gradle", "plugins { id 'java' }\ndependencies { implementation project(':core') }\n");
    r.write("core/src/main/java/demo/Core.java", "package demo; public class Core { public static String hi() { return \"core\"; } }");
    r.write("app/src/main/java/demo/Main.java", "package demo; public class Main { public static void main(String[] a) { System.out.println(Core.hi() + a.length); } }");
    let (code, out) = r.run(json!({"name": "Main", "type": "java", "mainClass": "demo.Main", "args": ["1"], "sdk": "17"})).await;
    assert_eq!(code, 0, "{out}");
    assert!(out.ends_with("core1"), "{out}");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Node, Python, Go and Cargo"]
async fn other_toolchains() {
    let r = R::new().await;
    r.write("package.json", r#"{"scripts": {"hello": "node -e \"console.log('hi', process.argv.slice(1).join())\""}}"#);
    r.write("a.js", "console.log(process.version, process.argv[2], process.env.PORT)");
    r.write("t.ts", "const x: number = 1; console.log('ts', x)");
    r.write("pkg/__init__.py", "");
    r.write("pkg/tool.py", "import sys, pkg\nprint('模块', sys.argv[1:])");
    r.write("go/go.mod", "module x\n\ngo 1.20\n");
    r.write("go/cmd/a/main.go", "package main\n\nimport (\"fmt\"; \"os\")\n\nfunc main() { fmt.Println(\"去\", os.Args[1:]) }\n");
    r.write("rs/Cargo.toml", "[package]\nname = \"rs\"\nversion = \"0.1.0\"\nedition = \"2021\"\n");
    r.write("rs/src/main.rs", "fn main() { println!(\"锈 {:?}\", std::env::args().skip(1).collect::<Vec<_>>()); }");
    let last = |s: String| s.lines().last().unwrap_or_default().to_string();
    let run = |c: Value| async { last(r.run(c).await.1) };
    assert_eq!(run(json!({"name": "n", "type": "npm", "script": "hello", "args": ["a b", "--c"]})).await, "hi a b,--c");
    assert!(run(json!({"name": "j", "type": "node", "program": "a.js", "args": ["参数"], "sdk": "18", "env": {"PORT": "9"}})).await.starts_with("v18."));
    assert_eq!(run(json!({"name": "ts", "type": "node", "program": "t.ts", "sdk": "22"})).await, "ts 1");
    assert_eq!(run(json!({"name": "p", "type": "python", "module": "pkg.tool", "args": ["一"]})).await, "模块 ['一']");
    assert_eq!(run(json!({"name": "g", "type": "go", "package": "./cmd/a", "cwd": "go", "args": ["x"]})).await, "去 [x]");
    assert_eq!(run(json!({"name": "r", "type": "cargo", "cwd": "rs", "args": ["y z"]})).await, "锈 [\"y z\"]");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Node and network access"]
async fn missing_dependencies_are_installed_on_request() {
    let r = R::new().await;
    r.write("package.json", r#"{"scripts": {"x": "node -p \"require('is-odd')(3)\""}, "dependencies": {"is-odd": "3.0.1"}}"#);
    let c = json!({"name": "n", "type": "npm", "script": "x"});
    let e = r.temp(c.clone(), json!({})).await.unwrap_err();
    assert_eq!((e.code.as_str(), &e.details.unwrap()["command"]), ("dependenciesMissing", &json!("npm install")));
    let s = r.temp(c, json!({"install": true})).await.unwrap();
    assert_eq!(r.until(&s, "exited").await["exitCode"], 0);
    assert!(plain(&r.text(&s).await).trim().ends_with("true"));
}


#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a JDK and Maven"]
async fn maven_modules_and_dependency_tree() {
    let _one = MAVEN.lock().await;
    let r = R::new().await;
    java_project(&r);
    let v = r.env.ok("maven.projects", json!({"project": r.id})).await;
    let m: Vec<(&str, Option<&str>)> = v["modules"].as_array().unwrap().iter().map(|m| (m["dir"].as_str().unwrap(), m["parent"].as_str())).collect();
    assert_eq!(m, [("", None), ("app", Some("")), ("core", Some(""))]);
    let t = Instant::now();
    // core 没有安装过，仍能解析出来。
    let d = r.env.ok("maven.dependencies", json!({"project": r.id, "dir": "app"})).await;
    println!("{:?} {d}", t.elapsed());
    assert_eq!((&d[0]["artifact"], &d[0]["scope"]), (&json!("core"), &json!("compile")));
    let pom = std::fs::read_to_string(r.dir.join("app/pom.xml")).unwrap();
    r.write("app/pom.xml", &pom.replace("</dependencies>", "<dependency><groupId>no.such</groupId><artifactId>thing</artifactId><version>1</version></dependency></dependencies>"));
    let e = r.env.rpc("maven.dependencies", json!({"project": r.id, "dir": "app", "offline": true})).await.unwrap_err();
    assert!(e.code == "mavenFailed" && e.message.contains("no.such"), "{e:?}");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a JDK 11+"]
async fn thread_dump_of_a_java_program() {
    let r = R::new().await;
    r.write("Wait.java", "public class Wait { public static void main(String[] a) throws Exception { System.out.println(\"up\"); Thread.sleep(60000); } }");
    let s = r.temp(json!({"name": "w", "type": "java", "mainClass": "Wait.java", "sdk": "17"}), json!({})).await.unwrap();
    let end = Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let page = r.env.ok("run.read", json!({"session": s, "from": 0})).await;
        if page["chunks"].as_array().unwrap().iter().any(|c| c["text"].as_str().unwrap().contains("up")) {
            break;
        }
        assert!(Instant::now() < end);
    }
    let d = r.env.ok("run.threadDump", json!({"session": s})).await;
    let d = d.as_str().unwrap();
    assert!(d.contains("\"main\"") && d.contains("TIMED_WAITING") && d.contains("Wait.main"), "{d}");
    r.env.ok("run.stop", json!({"session": s, "force": true})).await;
    r.until(&s, "exited").await;
    assert_eq!(r.env.rpc("run.threadDump", json!({"session": s})).await.unwrap_err().code, "notRunning");
}
