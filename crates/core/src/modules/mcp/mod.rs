//! 给 AI 客户端用的 MCP 服务：查看与启停运行配置、读控制台、看未提交的改动、搜索代码、领取用户写下的审查意见。
//!
//! 只能启动用户已经保存的配置，不能执行任意命令，也不能写文件。
pub mod bridge;
mod server;

use crate::engine::{Engine, Project};
use crate::error::{Result, RpcError, RpcResult};
use crate::git::GitCmd;
use crate::{rpc, util};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use server::{Request, Response};
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

/// 默认端口；被占用时换一个，并记下来，客户端的配置不用老改。
const PORT: u16 = 47610;
/// 一次回答里最多给多少字，免得占满对话。
const MAX_TEXT: usize = 60_000;
const VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
struct Config {
    enabled: bool,
    port: u16,
    token: String,
}
/// 正在运行的服务。口令可以就地更换，不必重新监听。
struct Live {
    port: u16,
    token: Arc<Mutex<String>>,
    end: CancellationToken,
    task: tokio::task::JoinHandle<()>,
}
#[derive(Default)]
struct Running(Mutex<Option<Live>>);

fn file(eng: &Engine) -> std::path::PathBuf {
    eng.data_dir.join("mcp.json")
}
fn load(eng: &Engine) -> Config {
    util::read_json(&file(eng)).ok().flatten().unwrap_or_default()
}
fn save(eng: &Engine, c: &Config) -> Result<()> {
    util::write_atomic(&file(eng), &serde_json::to_vec_pretty(c)?)
}
fn new_token() -> String {
    use rand::RngExt;
    let b: [u8; 24] = rand::rng().random();
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// 应用启动时调用；上次开着就继续开着。
pub async fn init(eng: &Arc<Engine>) {
    let c = load(eng);
    if c.enabled {
        if let Err(e) = start(eng, c).await {
            eprintln!("MCP: {}", e.message);
        }
    }
}

async fn start(eng: &Arc<Engine>, mut c: Config) -> Result<()> {
    stop(eng).await;
    let want = if c.port == 0 { PORT } else { c.port };
    let l = match TcpListener::bind(("127.0.0.1", want)).await {
        Ok(l) => l,
        Err(_) => TcpListener::bind(("127.0.0.1", 0)).await?,
    };
    c.port = l.local_addr()?.port();
    if c.token.is_empty() {
        c.token = new_token();
    }
    c.enabled = true;
    save(eng, &c)?;
    let end = CancellationToken::new();
    let token = Arc::new(Mutex::new(c.token));
    let weak = Arc::downgrade(eng);
    let task = tokio::spawn(server::run(l, token.clone(), end.clone(), move |q| answer(weak.clone(), q)));
    *eng.state.get::<Running>().0.lock() = Some(Live { port: c.port, token, end, task });
    Ok(())
}
/// 等到端口真的放开再返回，马上重新开启时才能用回同一个端口。
async fn stop(eng: &Engine) {
    let live = eng.state.get::<Running>().0.lock().take();
    if let Some(l) = live {
        l.end.cancel();
        let _ = l.task.await;
    }
}

pub async fn dispatch(eng: &Arc<Engine>, cmd: &str, a: Value) -> RpcResult {
    match cmd {
        "mcp.status" => {
            let c = load(eng);
            let port = eng.state.get::<Running>().0.lock().as_ref().map(|r| r.port);
            Ok(json!({"enabled": port.is_some(), "url": port.map(|p| format!("http://127.0.0.1:{p}/mcp")), "command": util::own_exe(), "token": if port.is_some() { c.token } else { String::new() }}))
        }
        "mcp.enable" => {
            #[derive(Deserialize)]
            struct A {
                enabled: bool,
            }
            let on = rpc::args::<A>(a)?.enabled;
            let c = load(eng);
            if on {
                start(eng, c).await?;
            } else {
                stop(eng).await;
                save(eng, &Config { enabled: false, ..c })?;
            }
            Ok(Value::Null)
        }
        // 口令泄露时换一个，旧的立即失效。
        "mcp.resetToken" => {
            let c = Config { token: new_token(), ..load(eng) };
            save(eng, &c)?;
            if let Some(l) = &*eng.state.get::<Running>().0.lock() {
                *l.token.lock() = c.token;
            }
            Ok(Value::Null)
        }
        _ => rpc::unknown(cmd),
    }
}

/// 调用别的命令。返回具体类型：`route` 里又包含本模块，不写明会让编译器推不出来。
fn route<'a>(eng: &'a Arc<Engine>, cmd: &'a str, a: Value) -> Pin<Box<dyn Future<Output = RpcResult> + Send + 'a>> {
    Box::pin(crate::modules::route(eng, cmd, a))
}

// ── 协议 ──

async fn answer(eng: Weak<Engine>, q: Request) -> Response {
    if q.path != "/mcp" {
        return Response::empty("404 Not Found");
    }
    if q.method != "POST" {
        // 不提供服务端主动推送的通道，客户端据此只用请求与应答。
        return Response::empty("405 Method Not Allowed");
    }
    let Some(eng) = eng.upgrade() else { return Response::empty("503 Service Unavailable") };
    let Ok(m) = serde_json::from_slice::<Value>(&q.body) else {
        return Response::json(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "Parse error"}}).to_string());
    };
    if let Value::Array(list) = m {
        let mut out = vec![];
        for x in list {
            out.extend(message(&eng, x).await);
        }
        return if out.is_empty() { Response::empty("202 Accepted") } else { Response::json(Value::Array(out).to_string()) };
    }
    match message(&eng, m).await {
        Some(r) => Response::json(r.to_string()),
        None => Response::empty("202 Accepted"),
    }
}

/// 处理一条消息；通知没有回答。
async fn message(eng: &Arc<Engine>, m: Value) -> Option<Value> {
    let id = m.get("id").filter(|i| !i.is_null())?.clone();
    let ok = |r: Value| Some(json!({"jsonrpc": "2.0", "id": id, "result": r}));
    let p = &m["params"];
    match m["method"].as_str().unwrap_or_default() {
        "initialize" => ok(hello(p)),
        "ping" => ok(json!({})),
        "tools/list" => ok(json!({"tools": tools()})),
        "tools/call" => {
            let r = call(eng, p["name"].as_str().unwrap_or_default(), p["arguments"].clone()).await;
            // 工具自己的失败写在结果里，模型才看得到原因。
            ok(match r {
                Ok(t) => json!({"content": [{"type": "text", "text": clip(&t)}]}),
                Err(e) => json!({"content": [{"type": "text", "text": explain(&e)}], "isError": true}),
            })
        }
        _ => Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "Method not found"}})),
    }
}

/// 对 initialize 的回答。
fn hello(p: &Value) -> Value {
    let want = p["protocolVersion"].as_str().unwrap_or_default();
    let v = VERSIONS.iter().find(|v| **v == want).unwrap_or(&VERSIONS[0]);
    json!({
        "protocolVersion": v, "capabilities": {"tools": {}}, "serverInfo": {"name": "peekide", "version": env!("CARGO_PKG_VERSION")},
        "instructions": "PeekIDE is the user's IDE. Use these tools to start and stop the programs the user has configured, read their console output, look at uncommitted changes and search the open projects. Call start_round before you begin a task so the user can review exactly what you changed, and read review_comments when the user says they have left feedback. When you have finished, use open to show the user the changes. Programs keep running in the IDE where the user can see them.",
    })
}

/// 太长时保留开头和结尾。
fn clip(t: &str) -> String {
    let n = t.chars().count();
    if n <= MAX_TEXT {
        return t.to_string();
    }
    let head: String = t.chars().take(MAX_TEXT / 3).collect();
    let tail: String = t.chars().skip(n - MAX_TEXT * 2 / 3).collect();
    format!("{head}\n… {} characters omitted …\n{tail}", n - MAX_TEXT / 3 - MAX_TEXT * 2 / 3)
}

fn explain(e: &RpcError) -> String {
    let d = e.details.clone().unwrap_or_default();
    match e.code.as_str() {
        "untrustedRun" => "This configuration came with the project and the user has not approved it yet. Ask the user to run it once in PeekIDE.".into(),
        "portBusy" => format!("Port {} is already in use by {}.", d["port"], d["owner"]["program"].as_str().unwrap_or("another program")),
        "dependenciesMissing" => format!("Dependencies are not installed. Run `{}` in {} first.", d["command"].as_str().unwrap_or(""), d["path"].as_str().unwrap_or("")),
        "untrustedSdk" => format!("The SDK at {} is not registered on this computer and the user has not approved it yet. Ask the user to run the configuration once in PeekIDE.", d["path"].as_str().unwrap_or("")),
        "choiceNeeded" => format!("“{}” has not been chosen for this configuration. Ask the user to run it once in PeekIDE and choose, or set the field “{0}” in the configuration.", d["field"].as_str().unwrap_or("")),
        _ => e.message.clone(),
    }
}

fn tools() -> Value {
    let project = json!({"type": "string", "description": "Project name or path. May be omitted when only one project is open."});
    let name = json!({"type": "string", "description": "Name of the run configuration."});
    let tool = |n: &str, d: &str, props: Value, required: &[&str], read: bool| json!({"name": n, "description": d, "inputSchema": {"type": "object", "properties": props, "required": required}, "annotations": {"readOnlyHint": read, "openWorldHint": false}});
    json!([
        tool("list_projects", "List the projects open in the IDE.", json!({}), &[], true),
        tool("list_run_configurations", "List the run configurations of a project with their current state (stopped, starting, running, ready, exit code, port).", json!({"project": project}), &[], true),
        tool("start", "Start a run configuration, or restart it when it is already running. Waits until it is ready or has exited, then returns its state and the latest output.", json!({"project": project, "name": name, "debug": {"type": "boolean", "description": "Start with the debugger attached (Java, Node.js, Python, Go and Rust)."}, "wait_seconds": {"type": "integer", "minimum": 0, "maximum": 120, "description": "How long to wait for it to become ready or to exit. Default 20."}}), &["name"], false),
        tool("stop", "Stop a running configuration.", json!({"project": project, "name": name}), &["name"], false),
        tool("read_output", "Read the console output of a configuration's latest run.", json!({"project": project, "name": name, "lines": {"type": "integer", "description": "Number of lines from the end. Default 200."}, "contains": {"type": "string", "description": "Only lines containing this text, ignoring case."}}), &["name"], true),
        tool("test_results", "Results of the tests run by a configuration that reports them, such as Maven or Gradle, with failure messages.", json!({"project": project, "name": name}), &["name"], true),
        tool("list_changes", "List files with uncommitted changes.", json!({"project": project}), &[], true),
        tool("diff", "Unified diff of uncommitted changes compared with the last commit.", json!({"project": project, "path": {"type": "string", "description": "Limit to this file or directory, relative to the repository."}}), &[], true),
        tool("open", "Bring PeekIDE to the front and show the user something: the changes to review, or a file at a line. A project that is not open yet is opened when its absolute path is given.", json!({"project": {"type": "string", "description": "Project name, or its absolute path. May be omitted when only one project is open."}, "path": {"type": "string", "description": "A file, relative to the project or absolute. Omit to show all changes."}, "line": {"type": "integer", "minimum": 1}, "changes": {"type": "boolean", "description": "Show the changes in the file rather than the file itself. Default false."}}), &[], false),
        tool("start_round", "Mark the start of a task. The user can then see everything that changed from this point, committed or not, as one set. Does not touch files, the index or branches.", json!({"project": project, "title": {"type": "string", "description": "A few words about the task."}}), &[], false),
        tool("review_comments", "Read the review comments the user has left on lines of code, with an id, file, line and the code they refer to.", json!({"project": project}), &[], true),
        tool("resolve_comment", "Mark a review comment as handled, with a short note on what you did.", json!({"project": project, "id": {"type": "string"}, "note": {"type": "string"}}), &["id"], false),
        tool("search", "Search text in the files of a project, respecting .gitignore.", json!({"project": project, "text": {"type": "string"}, "regex": {"type": "boolean"}, "case_sensitive": {"type": "boolean"}, "files": {"type": "string", "description": "File mask such as *.java, !*Test.java"}}), &["text"], true),
    ])
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Args {
    project: Option<String>,
    name: String,
    debug: bool,
    wait_seconds: Option<u64>,
    lines: Option<usize>,
    contains: Option<String>,
    path: Option<String>,
    text: String,
    regex: bool,
    case_sensitive: bool,
    files: String,
    title: String,
    id: String,
    line: Option<u32>,
    changes: bool,
    note: Option<String>,
}

fn find_project(eng: &Engine, want: Option<&str>) -> Result<Arc<Project>> {
    let all: Vec<Arc<Project>> = eng.projects.read().values().cloned().collect();
    let name = |p: &Project| p.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let list = || all.iter().map(|p| format!("{} ({})", name(p), p.path.display())).collect::<Vec<_>>().join(", ");
    match want.map(str::trim).filter(|w| !w.is_empty()) {
        None if all.len() == 1 => Ok(all[0].clone()),
        None if all.is_empty() => Err(RpcError::not_found("No project is open in PeekIDE")),
        None => Err(RpcError::invalid(format!("Several projects are open, name one of: {}", list()))),
        Some(w) => {
            let same = |a: &str| a.replace('\\', "/").trim_end_matches('/').eq_ignore_ascii_case(w.replace('\\', "/").trim_end_matches('/'));
            all.iter().find(|p| p.id == w || same(&p.path.to_string_lossy()) || same(&name(p))).cloned().ok_or_else(|| RpcError::not_found(format!("No open project “{w}”. Open projects: {}", list())))
        }
    }
}

async fn call(eng: &Arc<Engine>, tool: &str, a: Value) -> Result<String> {
    let a: Args = if a.is_null() { Args::default() } else { rpc::args(a)? };
    if tool == "list_projects" {
        let mut v: Vec<String> = eng.projects.read().values().map(|p| format!("{}\t{}", p.path.file_name().unwrap_or_default().to_string_lossy(), p.path.display())).collect();
        v.sort();
        return Ok(if v.is_empty() { "No project is open.".into() } else { v.join("\n") });
    }
    if tool == "open" {
        // 还没打开的项目给出绝对路径就行，由外壳打开；没见过的仓库照样先问用户信不信任。
        let dir = match a.project.as_deref().map(Path::new).filter(|d| d.is_absolute() && d.is_dir()) {
            Some(d) => d.to_path_buf(),
            None => find_project(eng, a.project.as_deref())?.path.clone(),
        };
        let file = match a.path.as_deref().map(str::trim).filter(|f| !f.is_empty()) {
            Some(f) => {
                let f = dir.join(f);
                if !f.starts_with(&dir) || f.components().any(|c| c == std::path::Component::ParentDir) {
                    return Err(RpcError::invalid("The file is outside the project"));
                }
                if !f.exists() && !a.changes {
                    return Err(RpcError::not_found(format!("No such file: {}", f.display())));
                }
                Some(f)
            }
            None => None,
        };
        eng.emit("outside.open", json!({"directory": dir, "file": file, "line": a.line, "review": if file.is_none() { Some("round") } else if a.changes { Some("changes") } else { None }}));
        return Ok("Shown in PeekIDE.".into());
    }
    let p = find_project(eng, a.project.as_deref())?;
    match tool {
        "list_run_configurations" => {
            let l = route(eng, "run.list", json!({"project": p.id})).await?;
            let v: Vec<String> = l["configs"].as_array().into_iter().flatten().map(|c| format!("{}\t{}\t{}", c["name"].as_str().unwrap_or(""), c["type"].as_str().unwrap_or(""), latest(&l, &c["id"]).map_or("not started".into(), |s| state(&s)))).collect();
            Ok(if v.is_empty() { "The project has no run configurations. The user can add them in PeekIDE.".into() } else { v.join("\n") })
        }
        "start" => {
            let (id, _) = session(eng, &p, &a.name).await?;
            route(eng, "run.start", json!({"project": p.id, "id": id, "options": {"debug": a.debug}})).await?;
            let end = Instant::now() + Duration::from_secs(a.wait_seconds.unwrap_or(20).min(120));
            loop {
                let (_, s) = session(eng, &p, &a.name).await?;
                let s = s.ok_or_else(|| RpcError::internal("The session disappeared"))?;
                let phase = s["phase"].as_str().unwrap_or_default();
                // 没有端口的程序没有“就绪”，跑起来稍等片刻看有没有马上退出。
                let settled = matches!(phase, "ready" | "exited") || phase == "running" && s["port"].is_null() && util::now_ms() - s["started"].as_i64().unwrap_or(0) > 3000;
                if settled || Instant::now() > end {
                    return Ok(format!("{}\n\n{}", state(&s), console(eng, &s, 60, None).await?));
                }
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
        }
        "stop" => {
            let (_, s) = session(eng, &p, &a.name).await?;
            let Some(s) = s.filter(|s| s["phase"] != "exited") else { return Ok("It is not running.".into()) };
            route(eng, "run.stop", json!({"session": s["id"]})).await?;
            for _ in 0..200 {
                if session(eng, &p, &a.name).await?.1.is_none_or(|s| s["phase"] == "exited") {
                    return Ok("Stopped.".into());
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            Ok("Stop was requested; the program is still shutting down.".into())
        }
        "read_output" => {
            let s = session(eng, &p, &a.name).await?.1.ok_or_else(|| RpcError::not_found("It has not been started since the IDE was opened"))?;
            Ok(format!("{}\n\n{}", state(&s), console(eng, &s, a.lines.unwrap_or(200), a.contains.as_deref()).await?))
        }
        "test_results" => {
            let s = session(eng, &p, &a.name).await?.1.ok_or_else(|| RpcError::not_found("It has not been started since the IDE was opened"))?;
            let v = route(eng, "run.tests", json!({"session": s["id"]})).await?;
            Ok(tests(&v))
        }
        "list_changes" => {
            let mut out = vec![];
            let roots = p.roots.read().clone();
            for r in roots {
                let o = GitCmd::new(eng, &r, "status").args(["--porcelain=v1", "--untracked-files=all"]).silent().run_ok().await?;
                let t = String::from_utf8_lossy(&o.stdout).into_owned();
                if !t.trim().is_empty() {
                    out.push(format!("{}\n{}", r.display(), t.trim_end()));
                }
            }
            Ok(if out.is_empty() { "No uncommitted changes.".into() } else { out.join("\n\n") })
        }
        "diff" => {
            let mut out = String::new();
            let roots = p.roots.read().clone();
            for r in roots {
                let mut c = GitCmd::new(eng, &r, "diff").args(["--no-color", "--no-ext-diff"]);
                // 还没有提交过的仓库没有 HEAD。
                if crate::base::head(eng, &r).await?.is_some() {
                    c = c.arg("HEAD");
                }
                c = c.arg("--");
                if let Some(x) = a.path.as_deref().filter(|x| !x.trim().is_empty()) {
                    util::join_repo_path(&r, &x.replace('\\', "/"))?;
                    c = c.arg(format!(":(literal){}", x.replace('\\', "/")));
                }
                out += &util::decode_text(&c.silent().run_ok().await?.stdout).text;
            }
            Ok(if out.is_empty() { "No changes to tracked files. Use list_changes to see new files.".into() } else { out })
        }
        "start_round" => {
            crate::modules::review::start(eng, &p, &a.title).await?;
            Ok("A new round has started. The user can compare with this point.".into())
        }
        "review_comments" => {
            let t = crate::modules::review::prompt(eng, &p)?;
            Ok(if t.is_empty() { "There are no open review comments.".into() } else { t })
        }
        "resolve_comment" => {
            crate::modules::review::resolve(eng, &p, a.id.trim(), a.note)?;
            Ok("Marked as handled.".into())
        }
        "search" => {
            let q = json!({"text": a.text, "regex": a.regex, "caseSensitive": a.case_sensitive, "mask": a.files});
            let v = route(eng, "search.text", json!({"project": p.id, "query": q, "limit": 300})).await?;
            let mut out = vec![];
            for f in v["files"].as_array().into_iter().flatten() {
                for m in f["matches"].as_array().into_iter().flatten() {
                    out.push(format!("{}:{}: {}", f["file"]["path"].as_str().unwrap_or(""), m["line"].as_u64().unwrap_or(0) + 1, m["text"].as_str().unwrap_or("")));
                }
            }
            if v["truncated"] == true {
                out.push("(more matches were not listed)".into());
            }
            Ok(if out.is_empty() { "Nothing found.".into() } else { out.join("\n") })
        }
        _ => Err(RpcError::invalid(format!("Unknown tool {tool}"))),
    }
}

/// 配置最近一次的会话。
fn latest(l: &Value, id: &Value) -> Option<Value> {
    let v: Vec<&Value> = l["sessions"].as_array()?.iter().filter(|s| s["configId"] == *id).collect();
    v.iter().find(|s| s["phase"] != "exited").or(v.iter().max_by_key(|s| s["started"].as_i64())).map(|s| (**s).clone())
}
async fn session(eng: &Arc<Engine>, p: &Project, name: &str) -> Result<(Value, Option<Value>)> {
    let l = route(eng, "run.list", json!({"project": p.id})).await?;
    let all = l["configs"].as_array().cloned().unwrap_or_default();
    let c = all.iter().find(|c| c["name"] == name).or_else(|| all.iter().find(|c| c["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(name.trim()))));
    let c = c.ok_or_else(|| RpcError::not_found(format!("No run configuration “{name}”. Available: {}", all.iter().filter_map(|c| c["name"].as_str()).collect::<Vec<_>>().join(", "))))?;
    Ok((c["id"].clone(), latest(&l, &c["id"])))
}
fn state(s: &Value) -> String {
    let port = s["port"].as_u64().map(|p| format!(" on port {p}")).unwrap_or_default();
    match s["phase"].as_str().unwrap_or_default() {
        "preparing" => "preparing (building or running earlier steps)".into(),
        "running" if s["port"].is_null() => "running".into(),
        "running" => format!("starting, not listening{port} yet"),
        "ready" => format!("ready{port}"),
        "stopping" => "stopping".into(),
        _ => match (s["error"]["message"].as_str(), s["exitCode"].as_i64()) {
            (Some(e), _) => format!("failed to start: {e}"),
            (_, Some(c)) => format!("exited with code {c}"),
            _ => "stopped".into(),
        },
    }
}
/// 控制台末尾若干行，去掉颜色，`\r` 覆盖的进度只留最后一次。
async fn console(eng: &Arc<Engine>, s: &Value, lines: usize, contains: Option<&str>) -> Result<String> {
    // 一次只给一页，输出多的要一直读到末尾。程序还在不停地写时也有个头。
    let (mut all, mut from) = (String::new(), 0);
    for _ in 0..64 {
        let v = route(eng, "run.read", json!({"session": s["id"], "from": from})).await?;
        all.extend(v["chunks"].as_array().into_iter().flatten().filter_map(|c| c["text"].as_str()));
        let next = v["next"].as_u64().unwrap_or(from);
        if next == from {
            break;
        }
        from = next;
    }
    let want = contains.map(str::to_lowercase);
    let list: Vec<String> = plain(&all).into_iter().filter(|l| want.as_ref().is_none_or(|w| l.to_lowercase().contains(w))).collect();
    let from = list.len().saturating_sub(lines.clamp(1, 5000));
    Ok(if list.is_empty() { "(no output)".into() } else { list[from..].join("\n") })
}
fn plain(t: &str) -> Vec<String> {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[@-Z\\-_])").unwrap());
    RE.replace_all(t, "").trim_end().split('\n').map(|l| l.trim_end_matches('\r').rsplit('\r').next().unwrap_or("").to_string()).collect()
}
fn tests(v: &Value) -> String {
    let (mut total, mut bad, mut skipped, mut out) = (0, 0, 0, vec![]);
    for s in v.as_array().into_iter().flatten() {
        for c in s["cases"].as_array().into_iter().flatten() {
            total += 1;
            match c["status"].as_str().unwrap_or("") {
                "skipped" => skipped += 1,
                "failed" | "error" => {
                    bad += 1;
                    let detail: Vec<&str> = c["detail"].as_str().unwrap_or("").lines().take(15).collect();
                    out.push(format!("FAILED {}.{}: {}\n{}", c["class"].as_str().unwrap_or(""), c["name"].as_str().unwrap_or(""), c["message"].as_str().unwrap_or(""), detail.join("\n")));
                }
                _ => {}
            }
        }
    }
    if total == 0 {
        return "No test report was found for this run.".into();
    }
    format!("{total} tests, {bad} failed, {skipped} skipped\n\n{}", out.join("\n\n")).trim_end().to_string()
}

#[cfg(test)]
mod checks {
    use super::*;

    #[test]
    fn console_text() {
        assert_eq!(plain("\u{1b}[32mok\u{1b}[0m a\r\n10%\r100%\n\u{1b}]0;title\u{7}x\n"), ["ok a", "100%", "x"]);
        let long = "a".repeat(MAX_TEXT + 10);
        assert!(clip(&long).contains("characters omitted") && clip("x") == "x");
    }
}
