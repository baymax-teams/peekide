//! 跳转、查用法、补全、悬停说明。用户打开了某种语言的服务器时由它回答，
//! 否则（或它还没准备好、没答上来）用内置的类型推断。
//! 只读地使用服务器：不做检查、不做重构。
pub mod client;
pub mod servers;

use crate::engine::{Engine, Project};
use crate::error::{Result, RpcError, RpcResult};
use crate::languages;
use crate::modules::ext;
use crate::modules::files::index::Owner;
use crate::modules::search::symbols;
use crate::rpc;
use crate::types::FileId;
use crate::util;
use client::Client;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
use servers::{Found, Server, OWN};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

/// 反复崩溃时不再自动重启。
const CRASHES: usize = 3;
const CRASH_WINDOW: Duration = Duration::from_secs(300);
/// 补全列表最多给这么多项。
const ITEMS: usize = 200;
const USAGES: usize = 3000;

#[derive(Default)]
struct Slot {
    client: Option<Arc<Client>>,
    /// 正在启动；启动途中项目关了、又要重新启动时由此作废。
    starting: Option<CancellationToken>,
    error: Option<RpcError>,
    crashes: Vec<Instant>,
}
#[derive(Default)]
struct Slots(Mutex<HashMap<(String, Server), Slot>>);
/// 打开着、还没告诉服务器的文件和当时的内容。有的服务器有文件打开着才开始分析，等到第一次提问才说，那一次就答不上来。
#[derive(Default)]
struct Opening(Mutex<HashMap<(String, PathBuf), String>>);
/// 找过的结果；安装、卸载、改设置后清掉。
#[derive(Default)]
struct Cache(Mutex<HashMap<(String, Server), Option<Found>>>);

#[derive(Deserialize)]
struct ServerArgs {
    #[serde(default)]
    project: Option<String>,
    server: Server,
}
#[derive(Deserialize)]
struct Place {
    project: String,
    file: FileId,
    /// 编辑器里现在的内容。
    text: String,
    line: u32,
    column: u32,
}
impl Place {
    fn path(&self) -> Result<PathBuf> {
        util::join_repo_path(&self.file.root, &self.file.path)
    }
    fn params(&self, path: &Path) -> Json {
        json!({"textDocument": {"uri": client::to_uri(path)}, "position": {"line": self.line, "character": self.column}})
    }
}

/// 跳转的目标。
#[derive(Debug, Serialize, PartialEq)]
struct Target {
    file: FileId,
    line: u32,
    column: u32,
    /// 项目之外的文件（标准库、依赖包），只能看。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    external: bool,
    /// 那一行的内容。
    text: String,
}

fn enabled(eng: &Engine, s: Server) -> bool {
    let l = eng.settings.get().languages;
    l.servers.iter().any(|x| x == s.id()) && !turned_off(s, &l.off)
}
/// 这种语言整个关掉了。
fn turned_off(s: Server, off: &[String]) -> bool {
    !off.is_empty() && languages::of_server(s).is_some_and(|l| off.iter().any(|o| o == l))
}

/// 某个项目里准不准启动。有的服务器会执行项目自带的程序与构建脚本
/// （node_modules 里的 TypeScript、build.rs、Gradle 脚本），别人的项目打开就跑起来不行，每个项目先问一次。
fn consent(p: &Project, s: Server) -> Option<bool> {
    let v: HashMap<String, bool> = util::read_json(&p.data_dir.join("lang.json")).ok().flatten().unwrap_or_default();
    v.get(s.id()).copied()
}
fn set_consent(p: &Project, s: Server, allow: bool) -> Result<()> {
    let file = p.data_dir.join("lang.json");
    let mut v: HashMap<String, bool> = util::read_json(&file)?.unwrap_or_default();
    v.insert(s.id().into(), allow);
    std::fs::create_dir_all(&p.data_dir)?;
    util::write_atomic(&file, &serde_json::to_vec_pretty(&v)?)
}

async fn found(eng: &Arc<Engine>, p: &Arc<Project>, s: Server) -> Option<Found> {
    let key = (p.id.clone(), s);
    if let Some(f) = eng.state.get::<Cache>().0.lock().get(&key) {
        return f.clone();
    }
    let f = s.find(eng, p, consent(p, s) == Some(true)).await;
    eng.state.get::<Cache>().0.lock().insert(key, f.clone());
    f
}
fn forget(eng: &Engine, s: Server) {
    eng.state.get::<Cache>().0.lock().retain(|k, _| k.1 != s);
}

/// 已经就绪的服务器。没启动的顺便启动；`wait` 为愿意等它多久。
async fn ready(eng: &Arc<Engine>, p: &Arc<Project>, path: &Path, wait: Duration) -> Option<Arc<Client>> {
    let s = Server::of(path).filter(|s| enabled(eng, *s) && consent(p, *s) == Some(true))?;
    let end = Instant::now() + wait;
    loop {
        let (client, start) = {
            let all = eng.state.get::<Slots>();
            let mut all = all.0.lock();
            let slot = all.entry((p.id.clone(), s)).or_default();
            if slot.client.as_ref().is_some_and(|c| c.closed.is_cancelled()) {
                slot.client = None;
            }
            let start = (slot.client.is_none() && slot.starting.is_none() && slot.error.is_none()).then(CancellationToken::new);
            if start.is_some() {
                slot.starting = start.clone();
            }
            if slot.client.is_none() && slot.error.is_some() {
                return None;
            }
            (slot.client.clone(), start)
        };
        if let Some(c) = client {
            c.touch();
            return Some(c);
        }
        if let Some(off) = start {
            let (eng, p) = (eng.clone(), p.clone());
            tokio::spawn(async move { boot(&eng, &p, s, off).await });
        }
        if Instant::now() >= end {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn boot(eng: &Arc<Engine>, p: &Arc<Project>, s: Server, off: CancellationToken) {
    let key = (p.id.clone(), s);
    let changed = || eng.emit("lang.changed", json!({"project": p.id}));
    changed();
    let r = async {
        let f = found(eng, p, s).await.ok_or_else(|| RpcError::new("serverMissing", format!("{} is not installed", s.program())))?;
        let l = s.launch(eng, p, &f).await?;
        Client::start(eng, &p.id, &p.path, s, l, &off).await
    }
    .await;
    // 启动要十几秒，期间项目可能关了、又另起了一个：位置已经不是自己的，不能登记，起好的也要停掉。
    let late = {
        let all = eng.state.get::<Slots>();
        let mut all = all.0.lock();
        if off.is_cancelled() {
            Err(r.ok())
        } else {
            let slot = all.entry(key.clone()).or_default();
            slot.starting = None;
            Ok(match r {
                Ok(c) => {
                    slot.client = Some(c.clone());
                    Some(c)
                }
                Err(e) => {
                    slot.error = Some(e);
                    None
                }
            })
        }
    };
    let c = match late {
        Ok(c) => c,
        Err(c) => {
            if let Some(c) = c {
                c.stop().await;
            }
            return;
        }
    };
    changed();
    let Some(c) = c else { return };
    let waiting: Vec<_> = eng.state.get::<Opening>().0.lock().extract_if(|(q, f), _| *q == p.id && Server::of(f) == Some(s)).collect();
    for ((_, f), text) in waiting {
        c.open(&f, &text);
    }
    // 闲置一段时间就停掉；意外退出的记一次。
    loop {
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(20)) => {
                let limit = eng.settings.get().languages.idle_minutes;
                if limit > 0 && c.idle() > Duration::from_secs(u64::from(limit) * 60) {
                    unlist(eng, &key, &c);
                    c.stop().await;
                    changed();
                    return;
                }
            }
            _ = c.closed.cancelled() => break,
        }
    }
    let all = eng.state.get::<Slots>();
    let mut all = all.0.lock();
    // 主动停掉的已经不在这里了。
    if let Some(slot) = all.get_mut(&key).filter(|x| x.client.as_ref().is_some_and(|x| Arc::ptr_eq(x, &c))) {
        slot.client = None;
        slot.crashes.retain(|t| t.elapsed() < CRASH_WINDOW);
        slot.crashes.push(Instant::now());
        if slot.crashes.len() >= CRASHES {
            slot.error = Some(RpcError::new("serverCrashed", format!("{} stopped unexpectedly several times. {}", s.program(), c.errors())));
        }
    }
    drop(all);
    changed();
}

/// 位置上还是它时才拿掉：可能已经换成了新启动的。
fn unlist(eng: &Engine, key: &(String, Server), c: &Arc<Client>) {
    let all = eng.state.get::<Slots>();
    let mut all = all.0.lock();
    if all.get(key).is_some_and(|x| x.client.as_ref().is_some_and(|x| Arc::ptr_eq(x, c))) {
        all.remove(key);
    }
}

/// 停掉符合条件的服务器，正在启动的作废。
async fn stop_where(eng: &Engine, f: impl Fn(&(String, Server)) -> bool) {
    let list: Vec<Arc<Client>> = {
        let all = eng.state.get::<Slots>();
        let mut all = all.0.lock();
        let keys: Vec<_> = all.keys().filter(|k| f(k)).cloned().collect();
        let gone: Vec<Slot> = keys.iter().filter_map(|k| all.remove(k)).collect();
        gone.iter().filter_map(|s| s.starting.as_ref()).for_each(CancellationToken::cancel);
        gone.into_iter().filter_map(|s| s.client).collect()
    };
    let mut set = tokio::task::JoinSet::new();
    for c in list {
        set.spawn(async move { c.stop().await });
    }
    while set.join_next().await.is_some() {}
}
pub async fn close_project(eng: &Engine, project: &str) {
    eng.state.get::<Opening>().0.lock().retain(|(p, _), _| p != project);
    stop_where(eng, |k| k.0 == project).await;
}
pub async fn shutdown(eng: &Engine) {
    stop_where(eng, |_| true).await;
}

fn clients_at(eng: &Engine, root: &Path) -> Vec<Arc<Client>> {
    eng.state.get::<Slots>().0.lock().values().filter_map(|s| s.client.clone()).filter(|c| root.starts_with(&c.root) || c.root.starts_with(root)).collect()
}
/// 这个服务器关心的文件：它那种语言的，以及说明工程结构的。
fn concerns(s: Server, p: &Path) -> bool {
    Server::of(p) == Some(s) || matches!(p.file_name().and_then(|n| n.to_str()), Some("pom.xml" | "package.json" | "tsconfig.json" | "jsconfig.json" | "go.mod" | "Cargo.toml" | "build.gradle" | "pyproject.toml")) || matches!(s, Server::Declared(id) if ext::server(id).is_some_and(|(_, x)| p.file_name().is_some_and(|n| x.watch.iter().any(|w| **w == *n))))
}

/// 磁盘上的文件变了，告诉正在运行的服务器。`paths` 相对于 `root`。
pub fn files_changed(eng: &Engine, root: &Path, paths: &[String]) {
    let clients = clients_at(eng, root);
    if clients.is_empty() || paths.is_empty() {
        return;
    }
    // 先挑出它关心的再转换：一次变几千个时，不能碰巧把它要的那些截掉。
    for c in clients {
        c.files_changed(&paths.iter().filter(|p| concerns(c.server, Path::new(p))).filter_map(|p| util::join_repo_path(root, p).ok()).collect::<Vec<_>>());
    }
}

/// 说不清哪些文件变了（一下子变了几千个，或者漏了通知）：把它关心的文件都报一遍，由它自己重读。
pub fn everything_changed(eng: &Engine, root: &Path) {
    let clients = clients_at(eng, root);
    if clients.is_empty() {
        return;
    }
    let root = root.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let files: Vec<PathBuf> = ignore::WalkBuilder::new(&root).build().flatten().filter(|e| e.file_type().is_some_and(|t| t.is_file())).map(|e| e.into_path()).filter(|p| clients.iter().any(|c| concerns(c.server, p))).take(20_000).collect();
        for c in clients {
            c.files_changed(&files.iter().filter(|p| concerns(c.server, p)).cloned().collect::<Vec<_>>());
        }
    });
}

// ── 应答的换算 ──

/// `file:` 地址 → 路径，盘符的大小写与项目一致。
pub fn path_of(uri: &str, p: &Project) -> Option<PathBuf> {
    let path = crate::modules::debug::node::path_of_url(uri)?;
    let (s, root) = (path.to_string_lossy().into_owned(), p.path.to_string_lossy().into_owned());
    let same = cfg!(windows) && s.len() > 1 && root.len() > 1 && s.as_bytes()[1] == b':' && s[..1].eq_ignore_ascii_case(&root[..1]);
    Some(if same { PathBuf::from(format!("{}{}", &root[..1], &s[1..])) } else { path })
}

/// 光标所在的名字。
fn word(a: &Place) -> String {
    let line: Vec<u16> = a.text.lines().nth(a.line as usize).unwrap_or_default().encode_utf16().collect();
    let part = |c: &u16| char::from_u32(*c as u32).is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '$');
    let at = (a.column as usize).min(line.len());
    let from = line[..at].iter().rposition(|c| !part(c)).map_or(0, |i| i + 1);
    let to = line[at..].iter().position(|c| !part(c)).map_or(line.len(), |i| at + i);
    String::from_utf16_lossy(&line[from..to])
}

/// 反编译出来的类，服务器只说得出是哪个文件：自己按名字找到成员所在的行。
fn member(lines: &[String], name: &str) -> Option<(u32, u32)> {
    let all = symbols::parse(&lines.join("\n"), symbols::Lang::Java);
    all.iter().filter(|s| s.name == name).min_by_key(|s| s.depth).map(|s| (s.line, s.column))
}

/// 几处位置 → 目标，附上那一行的内容。同一个文件只读一次。
async fn targets(eng: &Arc<Engine>, p: &Arc<Project>, c: &Client, v: Json, name: &str) -> Vec<Target> {
    let list = match v {
        Json::Array(a) => a,
        Json::Null => vec![],
        v => vec![v],
    };
    let owner = Owner::new(p);
    let mut texts: HashMap<PathBuf, Vec<String>> = HashMap::new();
    let mut out = vec![];
    for l in list.iter().take(USAGES) {
        let uri = l["uri"].as_str().or(l["targetUri"].as_str()).unwrap_or_default();
        let at = if l["range"].is_object() { &l["range"]["start"] } else { &l["targetSelectionRange"]["start"] };
        let path = if uri.starts_with("jdt:") { class_file(eng, c, uri).await } else { path_of(uri, p) };
        let Some(path) = path else { continue };
        let inside = owner.file_id(&path).filter(|_| !uri.starts_with("jdt:"));
        let external = inside.is_none();
        let Some(file) = inside.or_else(|| Some(FileId { root: path.parent()?.into(), path: path.file_name()?.to_string_lossy().into_owned() })) else { continue };
        let (mut line, mut column) = (at["line"].as_u64().unwrap_or(0) as u32, at["character"].as_u64().unwrap_or(0) as u32);
        let lines = texts.entry(path.clone()).or_insert_with(|| std::fs::read(&path).map(|b| util::decode_text(&b).text.lines().map(String::from).collect()).unwrap_or_default());
        if uri.starts_with("jdt:") && line == 0 {
            (line, column) = member(lines, name).unwrap_or((line, column));
        }
        let text = lines.get(line as usize).cloned().unwrap_or_default();
        let t = Target { file, line, column, external, text };
        if !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

/// 依赖包里的类：JDT LS 给出源码或反编译的结果，写成临时文件供查看。
async fn class_file(eng: &Engine, c: &Client, uri: &str) -> Option<PathBuf> {
    let text = c.request("java/classFileContents", json!({"uri": uri})).await.ok()?.as_str()?.to_string();
    let name = uri.split('?').next()?.rsplit('/').next()?.trim_end_matches(".class").trim_end_matches(".java");
    let dir = eng.data_dir.join("tmp").join("classes").join(&util::sha1_hex(uri.split('?').next()?.as_bytes())[..12]);
    std::fs::create_dir_all(&dir).ok()?;
    let f = dir.join(format!("{}.java", name.replace(['$', ':', '<', '>', '|', '*', '?', '"'], "_")));
    std::fs::write(&f, text).ok()?;
    Some(f)
}

fn markup(v: &Json) -> String {
    match v {
        Json::String(s) => s.clone(),
        Json::Array(a) => a.iter().map(markup).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n\n"),
        Json::Object(o) => {
            let text = o.get("value").and_then(|v| v.as_str()).unwrap_or_default();
            match o.get("language").and_then(|l| l.as_str()) {
                Some(l) => format!("```{l}\n{text}\n```"),
                None if o.get("kind").is_some_and(|k| k == "plaintext") && !text.is_empty() => format!("```\n{text}\n```"),
                None => text.into(),
            }
        }
        _ => String::new(),
    }
}

const KINDS: [&str; 26] = ["", "text", "method", "function", "constructor", "field", "variable", "class", "interface", "module", "property", "unit", "value", "enum", "keyword", "snippet", "color", "file", "reference", "folder", "enumMember", "constant", "struct", "event", "operator", "typeParameter"];

/// 一处文字替换；行列从 0 起，列按 UTF-16 码元。
#[derive(Debug, Serialize)]
struct Edit {
    from: [u32; 2],
    to: [u32; 2],
    text: String,
}
fn edit(v: &Json) -> Option<Edit> {
    // insertReplace 给出两个范围，取插入的那个。
    let r = if v["range"].is_object() { &v["range"] } else { &v["insert"] };
    let at = |k: &str| Some([r[k]["line"].as_u64()? as u32, r[k]["character"].as_u64()? as u32]);
    Some(Edit { from: at("start")?, to: at("end")?, text: v["newText"].as_str()?.into() })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    /// 传给 lang.resolve。
    id: usize,
    label: String,
    kind: &'static str,
    detail: String,
    /// 过滤时比较的文字。
    filter: String,
    text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    edit: Option<Edit>,
    /// 自动导入之类。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    more: Vec<Edit>,
    deprecated: bool,
}

/// 名字右边的说明。同一句可能放在两个字段里，也可能一份完整、一份把参数写成“…”，都只要一份。
fn detail(i: &Json) -> String {
    let get = |v: &Json| v.as_str().unwrap_or_default().trim().to_string();
    let (short, place, full) = (get(&i["labelDetails"]["detail"]), get(&i["labelDetails"]["description"]), get(&i["detail"]));
    let twice = !full.is_empty() && (short == full || short.contains('…'));
    [if twice { String::new() } else { short }, place, full].into_iter().filter(|d| !d.is_empty()).collect::<Vec<_>>().join("  ")
}
fn items(v: &Json, typed: &str, keep: &mut Vec<Json>) -> (Vec<Item>, bool) {
    let list = v["items"].as_array().or(v.as_array()).cloned().unwrap_or_default();
    let defaults = &v["itemDefaults"]["editRange"];
    let mut ranked: Vec<(i32, String, Json)> = list
        .into_iter()
        .filter_map(|i| {
            let filter = i["filterText"].as_str().or(i["label"].as_str())?.to_string();
            let score = if typed.is_empty() { 0 } else { crate::modules::search::fuzzy::Pattern::new(typed).matches(&filter)?.score };
            let sort = i["sortText"].as_str().or(i["label"].as_str()).unwrap_or_default().to_string();
            Some((score, sort, i))
        })
        .collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let cut = ranked.len() > ITEMS;
    ranked.truncate(ITEMS);
    let out = ranked
        .into_iter()
        .map(|(_, _, i)| {
            let label = i["label"].as_str().unwrap_or_default();
            let text = i["textEditText"].as_str().or(i["insertText"].as_str()).unwrap_or(label);
            let detail = detail(&i);
            let item = Item {
                id: keep.len(),
                label: label.into(),
                kind: KINDS.get(i["kind"].as_u64().unwrap_or(1) as usize).copied().unwrap_or("text"),
                detail: detail.chars().take(120).collect(),
                filter: i["filterText"].as_str().unwrap_or(label).into(),
                text: text.into(),
                edit: edit(&i["textEdit"]).or_else(|| edit(&json!({"range": if defaults["start"].is_object() { defaults } else { &defaults["insert"] }, "newText": text}))),
                more: i["additionalTextEdits"].as_array().into_iter().flatten().filter_map(edit).collect(),
                deprecated: i["deprecated"] == true || i["tags"].as_array().is_some_and(|t| t.contains(&json!(1))),
            };
            keep.push(i);
            item
        })
        .collect();
    (out, cut || v["isIncomplete"] == true)
}

async fn within<T>(limit: Duration, f: impl std::future::Future<Output = Result<T>>) -> Option<T> {
    tokio::time::timeout(limit, f).await.ok()?.ok()
}

pub async fn dispatch(eng: &Arc<Engine>, cmd: &str, a: Json) -> RpcResult {
    const SECOND: Duration = Duration::from_secs(1);
    match cmd {
        "lang.status" => {
            #[derive(Deserialize)]
            struct A {
                project: String,
                /// 没打开的也查装没装，供设置页使用。要运行好几个程序，平时不查。
                #[serde(default)]
                all: bool,
            }
            let a: A = rpc::args(a)?;
            status(eng, &eng.project(&a.project)?, a.all).await
        }
        "lang.setEnabled" => {
            #[derive(Deserialize)]
            struct A {
                server: Server,
                enabled: bool,
                /// 在哪个项目里打开的：等于同意在这里使用。
                project: Option<String>,
            }
            let a: A = rpc::args(a)?;
            if let (true, Some(id)) = (a.enabled, &a.project) {
                set_consent(&*eng.project(id)?, a.server, true)?;
                forget(eng, a.server);
            }
            let mut list = eng.settings.get().languages.servers;
            list.retain(|x| x != a.server.id());
            if a.enabled {
                list.push(a.server.id().into());
            }
            eng.settings.patch(json!({"languages": {"servers": list}}))?;
            stop_where(eng, |k| k.1 == a.server).await;
            forget(eng, a.server);
            eng.emit("lang.changed", json!({}));
            Ok(Json::Null)
        }
        // 整种语言打开或关掉。
        "lang.turn" => {
            #[derive(Deserialize)]
            struct A {
                language: String,
                on: bool,
            }
            let a: A = rpc::args(a)?;
            if !languages::known(&a.language) {
                return Err(RpcError::invalid(format!("Unknown language {}", a.language)));
            }
            let mut off = languages::off(eng);
            off.retain(|x| *x != a.language);
            if !a.on {
                off.push(a.language.clone());
            }
            let next = eng.settings.patch(json!({"languages": {"off": off}}))?;
            stop_where(eng, |k| languages::of_server(k.1) == Some(&a.language)).await;
            eng.emit("settings.changed", serde_json::to_value(next)?);
            for e in ["lang.changed", "sdk.changed"] {
                eng.emit(e, json!({}));
            }
            Ok(Json::Null)
        }
        // 用户对“要不要在这个项目里使用”的回答。
        "lang.allow" => {
            #[derive(Deserialize)]
            struct A {
                project: String,
                server: Server,
                allow: bool,
            }
            let a: A = rpc::args(a)?;
            set_consent(&*eng.project(&a.project)?, a.server, a.allow)?;
            // 同意之前没有运行过项目里的那份，版本、能不能用都还不知道。
            forget(eng, a.server);
            if !a.allow {
                stop_where(eng, |k| k.1 == a.server && k.0 == a.project).await;
            }
            eng.emit("lang.changed", json!({"project": a.project}));
            Ok(Json::Null)
        }
        "lang.install" => {
            let a: ServerArgs = rpc::args(a)?;
            // 正在运行的程序文件在 Windows 上换不掉。
            stop_where(eng, |k| k.1 == a.server).await;
            let task = crate::task::current().id;
            let e = eng.clone();
            let say = move |t: String| {
                if let Some(id) = &task {
                    e.emit("task.progress", json!({"taskId": id, "text": t}));
                }
            };
            let r = a.server.install(eng, &say).await;
            forget(eng, a.server);
            eng.emit("lang.changed", json!({}));
            r?;
            Ok(Json::Null)
        }
        // 只删应用目录里的那一份。
        "lang.uninstall" => {
            let a: ServerArgs = rpc::args(a)?;
            stop_where(eng, |k| k.1 == a.server).await;
            let home = a.server.home(eng);
            if home.is_dir() {
                std::fs::remove_dir_all(&home)?;
            }
            forget(eng, a.server);
            eng.emit("lang.changed", json!({}));
            Ok(Json::Null)
        }
        "lang.restart" => {
            let a: ServerArgs = rpc::args(a)?;
            stop_where(eng, |k| k.1 == a.server && a.project.as_ref().is_none_or(|p| *p == k.0)).await;
            forget(eng, a.server);
            eng.emit("lang.changed", json!({}));
            Ok(Json::Null)
        }
        "lang.close" => {
            #[derive(Deserialize)]
            struct A {
                project: String,
                file: FileId,
            }
            let a: A = rpc::args(a)?;
            let path = util::join_repo_path(&a.file.root, &a.file.path)?;
            eng.state.get::<Opening>().0.lock().remove(&(a.project.clone(), path.clone()));
            if let Some(s) = Server::of(&path) {
                if let Some(c) = eng.state.get::<Slots>().0.lock().get(&(a.project, s)).and_then(|s| s.client.clone()) {
                    c.close(&path);
                }
            }
            Ok(Json::Null)
        }
        // 打开文件时先把服务器启动起来，等到要用时就不必等。
        "lang.open" => {
            let a: Place = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            let path = a.path()?;
            // 先记下：它可能正在启动，起来以后由 `boot` 告诉它。
            let key = (p.id.clone(), path.clone());
            eng.state.get::<Opening>().0.lock().insert(key.clone(), util::to_lf(&a.text).into_owned());
            if let Some(c) = ready(eng, &p, &path, Duration::ZERO).await {
                if let Some(text) = eng.state.get::<Opening>().0.lock().remove(&key) {
                    // 带着的是打开时的内容，可能比打字之后的提问晚到。
                    c.open(&path, &text);
                }
            }
            Ok(Json::Null)
        }
        // null 表示没有服务器可问，界面改用内置的推断。
        "lang.definition" => {
            let a: Place = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            let path = a.path()?;
            let Some(c) = ready(eng, &p, &path, 3 * SECOND).await else { return Ok(Json::Null) };
            c.sync(&path, &util::to_lf(&a.text));
            let Some(v) = within(8 * SECOND, c.request("textDocument/definition", a.params(&path))).await else { return Ok(Json::Null) };
            rpc::ok(targets(eng, &p, &c, v, &word(&a)).await)
        }
        "lang.references" => {
            let a: Place = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            let path = a.path()?;
            let Some(c) = ready(eng, &p, &path, 3 * SECOND).await else { return Ok(Json::Null) };
            c.sync(&path, &util::to_lf(&a.text));
            let mut q = a.params(&path);
            q["context"] = json!({"includeDeclaration": true});
            let Some(v) = within(30 * SECOND, c.request("textDocument/references", q)).await else { return Ok(Json::Null) };
            rpc::ok(targets(eng, &p, &c, v, &word(&a)).await)
        }
        "lang.hover" => {
            let a: Place = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            let path = a.path()?;
            let Some(c) = ready(eng, &p, &path, Duration::ZERO).await else { return Ok(Json::Null) };
            c.sync(&path, &util::to_lf(&a.text));
            let Some(v) = within(4 * SECOND, c.request("textDocument/hover", a.params(&path))).await else { return Ok(Json::Null) };
            let text = markup(&v["contents"]);
            Ok(if text.trim().is_empty() { Json::Null } else { json!({"markdown": text}) })
        }
        "lang.complete" => {
            #[derive(Deserialize)]
            struct A {
                #[serde(flatten)]
                at: Place,
                /// 光标前已经输入的部分。
                #[serde(default)]
                typed: String,
                /// 刚输入的触发字符。
                trigger: Option<String>,
            }
            let A { at: a, typed, trigger } = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            let path = a.path()?;
            let Some(c) = ready(eng, &p, &path, Duration::ZERO).await else { return Ok(Json::Null) };
            c.sync(&path, &util::to_lf(&a.text));
            let mut q = a.params(&path);
            q["context"] = match &trigger {
                Some(t) => json!({"triggerKind": 2, "triggerCharacter": t}),
                None => json!({"triggerKind": 1}),
            };
            let Some(v) = within(3 * SECOND, c.request("textDocument/completion", q)).await else { return Ok(Json::Null) };
            let mut keep = vec![];
            let (list, incomplete) = items(&v, &typed, &mut keep);
            c.keep_items(keep);
            Ok(json!({"items": list, "incomplete": incomplete}))
        }
        // 选中一项后：说明文字，以及要顺带做的改动（自动导入）。
        "lang.resolve" => {
            #[derive(Deserialize)]
            struct A {
                project: String,
                file: FileId,
                id: usize,
            }
            let a: A = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            let path = util::join_repo_path(&a.file.root, &a.file.path)?;
            let Some(c) = ready(eng, &p, &path, Duration::ZERO).await else { return Ok(Json::Null) };
            let Some(i) = c.item(a.id) else { return Ok(Json::Null) };
            let i = within(3 * SECOND, c.request("completionItem/resolve", i.clone())).await.filter(|v| v.is_object()).unwrap_or(i);
            let more: Vec<Edit> = i["additionalTextEdits"].as_array().into_iter().flatten().filter_map(edit).collect();
            Ok(json!({"detail": i["detail"].as_str().unwrap_or_default(), "markdown": markup(&i["documentation"]), "more": more}))
        }
        _ => rpc::unknown(cmd),
    }
}

async fn status(eng: &Arc<Engine>, p: &Arc<Project>, all: bool) -> RpcResult {
    let mut out = vec![];
    // 问版本要启动程序，几种一起问。
    let q = p.clone();
    let kinds = tokio::task::spawn_blocking(move || ext::sdks_of(&ext::projects(&q))).await.map_err(|e| RpcError::internal(e.to_string()))?;
    // 由清单说明的，项目用得上或者打开过才列。
    let more = ext::all().iter().flat_map(|e| e.manifest.servers.iter().map(move |s| (&e.manifest, s))).filter(|(m, s)| kinds.contains(&m.programs[&s.program].sdk.as_str())).map(|(_, s)| Server::Declared(&s.id));
    let (on, off) = (eng.settings.get().languages.servers, languages::off(eng));
    let opened = ext::all().iter().flat_map(|e| &e.manifest.servers).filter(|s| on.contains(&s.id)).map(|s| Server::Declared(&s.id));
    let mut list = OWN.to_vec();
    for s in more.chain(opened) {
        if !list.contains(&s) {
            list.push(s);
        }
    }
    list.retain(|s| !turned_off(*s, &off));
    let asked: Vec<_> = list.iter().map(|&s| {
        let (eng, p) = (eng.clone(), p.clone());
        let on = enabled(&eng, s);
        tokio::spawn(async move { if on || all { (on, found(&eng, &p, s).await, s.lacks(&eng).await) } else { (on, None, None) } })
    }).collect();
    for (s, x) in list.into_iter().zip(asked) {
        let (on, f, lacks) = x.await.map_err(|e| RpcError::internal(e.to_string()))?;
        let (client, starting, error) = {
            let all = eng.state.get::<Slots>();
            let all = all.0.lock();
            all.get(&(p.id.clone(), s)).map(|x| (x.client.clone(), x.starting.is_some(), x.error.clone())).unwrap_or_default()
        };
        let state = match (&client, starting, &error) {
            (Some(c), ..) if c.progress().is_some() => "busy",
            (Some(_), ..) => "ready",
            (_, true, _) => "starting",
            (_, _, Some(_)) => "failed",
            _ if !on => "off",
            _ if f.is_none() => "missing",
            _ if consent(p, s).is_none() => "ask",
            _ if consent(p, s) == Some(false) => "denied",
            // 打开相应的文件时才启动。
            _ => "idle",
        };
        out.push(json!({
            "server": s, "program": s.program(), "enabled": on, "state": state, "found": f, "lacks": lacks, "plan": s.plan(), "error": error,
            "progress": client.as_ref().and_then(|c| c.progress()), "memory": client.as_ref().and_then(|c| c.pid).and_then(crate::platform::process_memory),
        }));
    }
    Ok(Json::Array(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn details_are_not_repeated() {
        let d = |short: &str, place: &str, full: &str| detail(&json!({"labelDetails": {"detail": short, "description": place}, "detail": full}));
        assert_eq!(d("List<Item>", "", "List<Item>"), "List<Item>");
        assert_eq!(d("(…) → dynamic", "a.dart", "(Invocation i) → dynamic"), "a.dart  (Invocation i) → dynamic");
        assert_eq!(d("(as Iterator)", "", "fn next()"), "(as Iterator)  fn next()");
        assert_eq!(d("(…)", "", ""), "(…)");
        assert_eq!(detail(&json!({"detail": "x"})), "x");
    }

    #[test]
    fn members_of_decompiled_classes_are_found_by_name() {
        let at = |text: &str, column| word(&Place { project: String::new(), file: FileId { root: "/".into(), path: "A.java".into() }, text: text.into(), line: 0, column });
        assert_eq!([at("a.中文名 + b", 2), at("a.中文名 + b", 4), at("a.size()", 6), at("", 3)], ["中文名", "中文名", "size", ""]);
        let java = "// Source code is decompiled\npackage java.lang;\n\npublic final class Box extends Number {\n   static class In {\n      void size() {\n      }\n   }\n   public Box(int v) {\n   }\n   public int size() {\n      return 1;\n   }\n}\n";
        let lines: Vec<String> = java.lines().map(String::from).collect();
        assert_eq!([member(&lines, "size"), member(&lines, "Box"), member(&lines, "none")], [Some((10, 14)), Some((3, 19)), None]);
    }
}
