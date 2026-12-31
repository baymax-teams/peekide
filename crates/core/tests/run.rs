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
    async fn temp(&self, config: Value, options: Value) -> Result<Value, peekide_core::RpcError> {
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
    assert!(!r.dir.join(".peekide").exists(), "nothing is written to the project by default");
    // 共享：写进项目，保留手写的注释之外的其他内容与读不懂的条目。
    r.write(".peekide/launch.json", "{\n // c\n \"version\": 1, \"x\": 5,\n \"configurations\": [{\"name\": \"odd\", \"type\": \"npm\", \"port\": \"x\"}, {\"name\": \"dev\", \"type\": \"npm\", \"script\": \"dev\", \"port\": 5173},]\n}");
    let mut c = shell("b", "echo 2");
    c["id"] = r.save(c.clone()).await;
    let shared = r.env.ok("run.save", json!({"project": r.id, "config": c, "shared": true})).await;
    assert_eq!(shared["id"], "shared:b");
    let v = list().await;
    assert_eq!(names(&v), ["a", "dev*", "b*"]);
    assert!(v["problems"][0].as_str().unwrap().contains("odd"));
    let file: Value = serde_json::from_str(&std::fs::read_to_string(r.dir.join(".peekide/launch.json")).unwrap()).unwrap();
    assert_eq!((&file["x"], &file["configurations"][0]["port"], &file["configurations"][2]), (&json!(5), &json!("x"), &json!({"name": "b", "type": "shell", "command": "echo 2"})));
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
    peekide_core::modules::run::session::shutdown(&r.env.eng).await;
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
    r.write(".peekide/launch.json", r#"{"configurations": [{"name": "x", "type": "shell", "command": "echo hi"}]}"#);
    let run = || r.env.rpc("run.start", json!({"project": r.id, "id": "shared:x"}));
    let e = run().await.unwrap_err();
    let configs = e.details.unwrap()["configs"].clone();
    assert_eq!((e.code.as_str(), &configs[0]["command"]), ("untrustedRun", &json!("echo hi")));
    r.env.ok("run.trust", json!({"project": r.id, "configs": configs})).await;
    let s = run().await.unwrap()["sessions"][0].clone();
    r.until(&s, "exited").await;
    // 内容变了要重新确认；自己在界面里改的不用。
    r.write(".peekide/launch.json", r#"{"configurations": [{"name": "x", "type": "shell", "command": "echo evil"}]}"#);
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

// ── 以下需要真实的工具链：cargo test -p peekide-core --test run -- --ignored ──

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
    // 第一次要准备依赖：先说明用的 JDK 与依据，Maven 的过程照常显示（issue 1）。
    let s = r.temp(json!({"name": "Main", "type": "java", "mainClass": "demo.Main"}), json!({})).await.unwrap();
    let i = r.until(&s, "exited").await;
    let page = r.env.ok("run.read", json!({"session": s, "from": 0})).await;
    let first = page["chunks"][0]["text"].as_str().unwrap().to_string();
    let java = i["sdks"].as_array().unwrap().iter().find(|x| x["kind"] == "java").cloned().unwrap();
    assert!(first.starts_with("JDK ") && first.contains(java["sdk"]["home"].as_str().unwrap()), "{first}");
    assert_eq!((&java["origin"], &java["spec"]), (&json!("pom.xml"), &json!("8+")));
    assert!(plain(&r.text(&s).await).contains("BUILD SUCCESS"));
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
    assert!(infos.len() == 1 && infos[0].starts_with("JDK ") && !infos[0].contains("mvn"), "{infos:?}");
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
    assert!(out.lines().last().unwrap().starts_with("核心 0xxx"));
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


/// 用户在询问里点取消时，原来在跑的不能已经被停掉。
#[tokio::test(flavor = "multi_thread")]
async fn a_restart_that_needs_an_answer_leaves_the_old_one_running() {
    let r = R::new().await;
    r.write("package.json", r#"{"dependencies": {"no-such-thing": "1.0.0"}}"#);
    r.write("wait.js", "setInterval(() => {}, 1000);");
    let c = json!({"name": "n", "type": "node", "program": "wait.js"});
    let s = r.temp(c.clone(), json!({"ignoreDependencies": true})).await.unwrap();
    r.until(&s, "running").await;
    assert_eq!(r.temp(c, json!({})).await.unwrap_err().code, "dependenciesMissing");
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(r.until(&s, "running").await["phase"], "running");
    r.env.ok("run.stop", json!({"session": s, "force": true})).await;
}

/// issue 6：“Maven”窗口里勾选的 Profile 要用于启动前的编译，和自己没写 Profile 的 Maven 配置。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a JDK and Maven"]
async fn profiles_chosen_in_the_window_apply_to_runs() {
    let _one = MAVEN.lock().await;
    let r = R::new().await;
    let profile = |id: &str, default: bool| format!("<profile><id>{id}</id><activation><activeByDefault>{default}</activeByDefault></activation><properties><env>{id}</env></properties><build><resources><resource><directory>res/{id}</directory></resource><resource><directory>src/main/resources</directory><filtering>true</filtering></resource></resources></build></profile>");
    r.write("pom.xml", &format!("<project xmlns=\"http://maven.apache.org/POM/4.0.0\"><modelVersion>4.0.0</modelVersion><groupId>t</groupId><artifactId>p</artifactId><version>1</version><properties><maven.compiler.source>8</maven.compiler.source><maven.compiler.target>8</maven.compiler.target><project.build.sourceEncoding>UTF-8</project.build.sourceEncoding></properties><profiles>{}{}</profiles></project>", profile("dev", true), profile("test", false)));
    r.write("src/main/resources/filled.txt", "${env}");
    r.write("res/test/same.txt", "of-test");
    r.write("res/dev/same.txt", "of-dev");
    r.write("src/main/java/demo/Main.java", "package demo; public class Main { static String read(String n) { return new java.util.Scanner(Main.class.getResourceAsStream(n)).next(); } public static void main(String[] a) { System.out.println(read(\"/filled.txt\") + \" \" + read(\"/same.txt\")); } }");
    let java = json!({"name": "Main", "type": "java", "mainClass": "demo.Main"});
    let choose = |p: Value| r.env.ok("maven.setOptions", json!({"project": r.id, "options": {"profiles": p, "skipTests": true}}));

    assert_eq!(r.env.ok("maven.options", json!({"project": r.id})).await, Value::Null);
    let (code, out) = r.run(java.clone()).await;
    assert!(code == 0 && out.contains("dev of-dev"), "{out}");
    // 换过去、再换回来：两边的文件都比编译结果旧，也要换成对应的那一份。
    for (p, want) in [(json!(["test"]), "test of-test"), (json!([]), "dev of-dev"), (json!(["test"]), "test of-test")] {
        choose(p).await;
        let (code, out) = r.run(java.clone()).await;
        assert!(code == 0 && out.contains(want), "{want}: {out}");
    }
    assert_eq!(r.env.ok("maven.options", json!({"project": r.id})).await, json!({"profiles": ["test"], "skipTests": true, "offline": false, "alsoMake": true}));
    // 自己写了 Profile 的 Maven 配置用自己的，没写的跟着窗口。
    for (own, want) in [(json!(["dev"]), "dev"), (json!([]), "test")] {
        let (code, out) = r.run(json!({"name": "m", "type": "maven", "goals": ["process-resources"], "profiles": own})).await;
        assert_eq!((code, std::fs::read_to_string(r.dir.join("target/classes/filled.txt")).unwrap()), (json!(0), want.to_string()), "{out}");
    }
}

/// 编译结果可能是用别的 Profile 编出来的：运行过另一个程序，或者从“Maven”窗口、终端里打过包。换回来运行时不能拿着那一份（issue 6）。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a JDK and Maven"]
async fn output_built_with_other_profiles_is_built_again() {
    let _one = MAVEN.lock().await;
    let r = R::new().await;
    let pom = |a: &str, extra: &str| format!("<project xmlns=\"http://maven.apache.org/POM/4.0.0\"><modelVersion>4.0.0</modelVersion><parent><groupId>t</groupId><artifactId>p</artifactId><version>1</version></parent><artifactId>{a}</artifactId>{extra}</project>");
    let profile = |id: &str| format!("<profile><id>{id}</id><properties><env>{id}</env></properties></profile>");
    r.write("pom.xml", &format!("<project xmlns=\"http://maven.apache.org/POM/4.0.0\"><modelVersion>4.0.0</modelVersion><groupId>t</groupId><artifactId>p</artifactId><version>1</version><packaging>pom</packaging><modules><module>core</module><module>one</module><module>two</module></modules><properties><env>none</env><maven.compiler.source>8</maven.compiler.source><maven.compiler.target>8</maven.compiler.target><project.build.sourceEncoding>UTF-8</project.build.sourceEncoding></properties><build><resources><resource><directory>src/main/resources</directory><filtering>true</filtering></resource></resources></build><profiles>{}{}</profiles></project>", profile("test"), profile("prod")));
    r.write("core/pom.xml", &pom("core", ""));
    r.write("core/src/main/resources/env.txt", "${env}");
    r.write("core/src/main/java/demo/Env.java", "package demo; public class Env { public static String read() { return new java.util.Scanner(Env.class.getResourceAsStream(\"/env.txt\")).next(); } }");
    for (dir, class) in [("one", "One"), ("two", "Two")] {
        r.write(&format!("{dir}/pom.xml"), &pom(dir, "<dependencies><dependency><groupId>t</groupId><artifactId>core</artifactId><version>1</version></dependency></dependencies>"));
        r.write(&format!("{dir}/src/main/java/demo/{class}.java"), &format!("package demo; public class {class} {{ public static void main(String[] a) {{ System.out.println(\"{class}=\" + Env.read()); }} }}"));
    }
    // 程序读到的值，以及启动前有没有编译。
    let run = async |profile: &str, class: &str| {
        r.env.ok("maven.setOptions", json!({"project": r.id, "options": {"profiles": [profile]}})).await;
        let s = r.temp(json!({"name": class, "type": "java", "mainClass": format!("demo.{class}")}), json!({})).await.unwrap();
        r.until(&s, "exited").await;
        let page = r.env.ok("run.read", json!({"session": s, "from": 0})).await;
        let all: String = page["chunks"].as_array().unwrap().iter().map(|c| c["text"].as_str().unwrap()).collect();
        let value = all.split_once(&format!("{class}=")).unwrap_or_else(|| panic!("{all}")).1.split_whitespace().next().unwrap().to_string();
        (value, all.contains(" -P "))
    };
    let was = |v: &str, built: bool| (v.to_string(), built);

    assert_eq!(run("test", "One").await, was("test", true));
    // 两个程序共用 core：运行 Two 时 core 换成了 prod 的，回来运行 One 要换回去。
    assert_eq!(run("prod", "Two").await, was("prod", true));
    assert_eq!(run("test", "One").await, was("test", true));
    // 什么都没变就直接启动，两个程序轮着运行也一样。
    assert_eq!(run("test", "Two").await.0, "test");
    for class in ["One", "Two", "One"] {
        assert_eq!(run("test", class).await, was("test", false), "{class}");
    }
    // 用 prod 打过包，带不带 clean 都要换回来，而且只多编译这一次。
    for goals in [json!(["clean", "compile"]), json!(["compile", "-Dmaven.resources.overwrite=true"])] {
        let (code, out) = r.run(json!({"name": "m", "type": "maven", "goals": goals, "profiles": ["prod"]})).await;
        assert_eq!((code, std::fs::read_to_string(r.dir.join("core/target/classes/env.txt")).unwrap()), (json!(0), "prod".to_string()), "{out}");
        assert_eq!(run("test", "One").await, was("test", true));
        assert_eq!(run("test", "One").await, was("test", false));
    }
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

/// 从文件里直接运行（issue 2）：留下一份临时配置；内容相同的不重复；最多五份，正在运行的不让位。
#[tokio::test]
async fn running_from_a_file_keeps_a_configuration() {
    let t = R::new().await;
    let run = async |config: Value| t.env.ok("run.start", json!({"project": t.id, "config": config, "keep": true})).await["sessions"][0].clone();
    let list = async || t.env.ok("run.list", json!({"project": t.id})).await["configs"].as_array().unwrap().clone();
    let names = async || list().await.iter().map(|c| c["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();

    let first = run(shell("dev", LONG)).await;
    let c = list().await;
    assert_eq!((c.len(), &c[0]["name"], &c[0]["temporary"], &c[0]["shared"]), (1, &json!("dev"), &json!(true), &json!(false)));
    assert_eq!(t.info(&first).await["configId"], c[0]["id"]);

    // 内容相同，名字不同也算同一份；接替原来的会话。
    let again = run(shell("dev 2", LONG)).await;
    assert_eq!(names().await, ["dev"]);
    assert_eq!(t.info(&again).await["configId"], c[0]["id"]);
    t.until(&again, "running").await;

    // 同名但内容不同的另起一个名字。
    let s = run(shell("dev", "echo 0")).await;
    t.until(&s, "exited").await;
    assert_eq!(names().await, ["dev", "dev (2)"]);
    for i in 1..=4 {
        let s = run(shell(&format!("t{i}"), &format!("echo {i}"))).await;
        t.until(&s, "exited").await;
    }
    // 最早的还在运行，去掉的是第二早的。
    assert_eq!(names().await, ["dev", "t1", "t2", "t3", "t4"]);

    // 用户保存过的是正式配置，不占名额，内容相同的直接用它。
    let mut mine = list().await[1].clone();
    mine.as_object_mut().unwrap().retain(|k, _| k != "temporary" && k != "shared");
    t.save(mine.clone()).await;
    let s = run(shell("other", "echo 1")).await;
    t.until(&s, "exited").await;
    assert_eq!(t.info(&s).await["configId"], mine["id"]);
    assert_eq!(names().await, ["dev", "t1", "t2", "t3", "t4"]);

    // 没有启动成功的不留下。
    let port = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut busy = shell("busy", LONG);
    busy["port"] = port.local_addr().unwrap().port().into();
    let e = t.env.rpc("run.start", json!({"project": t.id, "config": busy, "keep": true})).await.unwrap_err();
    assert_eq!(e.code, "portBusy");
    assert_eq!(names().await.len(), 5);
    t.env.ok("run.stop", json!({"session": again, "force": true})).await;
    t.until(&again, "exited").await;
}

/// 收到停止信号后要过一会儿才写完、退出的程序（流水线上都有 Node）。
const SLOW: &str = "const fs = require('fs');\nconst [name, ms] = process.argv.slice(2);\nprocess.on('SIGINT', () => setTimeout(() => { fs.writeFileSync(name + '.saved', ''); process.exit(0); }, Number(ms)));\nsetInterval(() => {}, 1000);\nconsole.log('up');\n";
fn slow(name: &str, ms: u32) -> Value {
    json!({"name": name, "type": "node", "program": "p.js", "args": [name, ms.to_string()]})
}
impl R {
    async fn up(&self, s: &Value) {
        let end = Instant::now() + Duration::from_secs(60);
        while !self.text(s).await.contains("up") {
            assert!(Instant::now() < end, "{}", self.info(s).await);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

/// 一组里先退完的那个，不能把还在收尾的强行结束。
#[tokio::test(flavor = "multi_thread")]
async fn a_linked_group_keeps_its_grace() {
    let r = R::new().await;
    r.write("p.js", SLOW);
    r.save(slow("fast", 0)).await;
    r.save(slow("slow", 2000)).await;
    let all = r.save(json!({"name": "all", "type": "compound", "configurations": ["fast", "slow"], "stopAll": true})).await;
    let s = r.start(&all).await;
    for x in &s {
        r.up(x).await;
    }
    r.env.ok("run.stop", json!({"session": s[0]})).await;
    r.until(&s[1], "exited").await;
    assert!(r.dir.join("slow.saved").exists());
}

/// 旧的停得慢，又点了一次“重新运行”：旧的照样好好收尾，新的只有一份。
#[tokio::test(flavor = "multi_thread")]
async fn two_restarts_at_once_run_one() {
    let r = R::new().await;
    r.write("p.js", SLOW);
    let id = r.save(slow("x", 1500)).await;
    let first = r.start(&id).await[0].clone();
    r.up(&first).await;
    let (a, b) = tokio::join!(r.start(&id), async {
        tokio::time::sleep(Duration::from_millis(150)).await;
        r.start(&id).await
    });
    assert_eq!(a, b);
    assert_ne!(a[0], first);
    assert!(r.dir.join("x.saved").exists());
    // 启动好之后再点，才是真的又重启一次。
    r.up(&a[0]).await;
    assert_ne!(r.start(&id).await, a);
    peekide_core::modules::run::session::shutdown(&r.env.eng).await;
}

/// 依赖的服务是“端口被占也照样启动”的：跑起来就算好了，不能一直等。
#[tokio::test(flavor = "multi_thread")]
async fn a_service_on_a_busy_port_does_not_block_the_next_one() {
    let r = R::new().await;
    r.write("p.js", SLOW);
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut db = slow("db", 0);
    db["port"] = json!(taken.local_addr().unwrap().port());
    let db = r.save(db).await;
    let d = r.env.ok("run.start", json!({"project": r.id, "id": db, "options": {"ignorePort": true}})).await["sessions"][0].clone();
    r.up(&d).await;
    let mut main = shell("main", "echo hi");
    main["before"] = json!([{"config": "db"}]);
    let (code, text) = r.run(main).await;
    assert_eq!((code, text.as_str()), (json!(0), "hi"));

    // 真的关掉项目后，结束了的会话不再留着；还在跑的还在。
    r.env.ok("project.close", json!({"project": r.id})).await;
    r.env.ok("project.open", json!({"path": r.dir})).await;
    let left: Vec<Value> = r.env.ok("run.list", json!({"project": r.id})).await["sessions"].as_array().unwrap().iter().map(|s| s["name"].clone()).collect();
    assert_eq!(left, ["db"]);
    peekide_core::modules::run::session::shutdown(&r.env.eng).await;
}

/// 一起启动的几个里，只有端口真被别的程序占着的那个不等端口；其余的仍要等它监听才算就绪。
#[tokio::test(flavor = "multi_thread")]
async fn only_the_service_on_a_busy_port_skips_waiting() {
    let r = R::new().await;
    r.write("p.js", SLOW);
    r.write("late.js", "setTimeout(() => require('net').createServer().listen(Number(process.argv[2]), '127.0.0.1'), 700);\n");
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let free = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut busy = slow("busy", 0);
    busy["port"] = json!(taken.local_addr().unwrap().port());
    r.save(busy).await;
    r.save(json!({"name": "late", "type": "node", "program": "late.js", "args": [free.to_string()], "port": free})).await;
    let all = r.save(json!({"name": "all", "type": "compound", "configurations": ["busy", "late"]})).await;
    let started = r.env.ok("run.start", json!({"project": r.id, "id": all, "options": {"ignorePort": true}})).await["sessions"].clone();
    r.up(&started[0]).await;
    r.until(&started[1], "ready").await;
    assert_eq!(r.info(&started[0]).await["phase"], "running");
    peekide_core::modules::run::session::shutdown(&r.env.eng).await;
}
