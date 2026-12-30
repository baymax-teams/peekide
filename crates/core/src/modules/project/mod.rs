//! 项目：打开与关闭、初始化、克隆、仓库根发现与手动映射、仓库配置与 safe.directory 信任。
pub mod autofetch;
mod classify;
mod clone;
mod poll;
pub mod roots;
pub mod trust;
pub mod watch;

use crate::engine::{Engine, Project};
use crate::error::{Result, RpcError, RpcResult};
use crate::git::GitCmd;
use crate::modules::app::recent;
use crate::rpc::{self, args};
use parking_lot::Mutex;
use roots::{detect, looks_like_root, real_path, verify, Scan};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectInfo {
    pub id: String,
    pub path: PathBuf,
    pub name: String,
    pub roots: Vec<PathBuf>,
    pub dubious_roots: Vec<PathBuf>,
    /// 项目打开后新出现、配置会执行命令的仓库；确认前不加入 roots。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub untrusted_roots: Vec<trust::Untrusted>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub manual_roots: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unregistered_roots: Vec<PathBuf>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub invalid_roots: Vec<PathBuf>,
}

#[derive(Default)]
struct ProjectState {
    /// 打开次数：同一目录可在多个窗口打开，全部关闭后才真正释放。
    opens: Mutex<usize>,
    /// 最近一次关闭时说的：是换去别的项目（留着终端），还是真的关掉。
    keep: Mutex<bool>,
    scan: Mutex<Discovered>,
    /// 扫描与落库需串行，否则慢的旧扫描会覆盖新结果。
    lock: tokio::sync::Mutex<()>,
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Discovered {
    scan: Scan,
    manual: bool,
    unregistered: Vec<PathBuf>,
}

/// 手动映射，存于项目数据目录的 project.json。
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Mapping {
    roots: Vec<PathBuf>,
}

fn mapping_file(eng: &Engine, id: &str) -> PathBuf {
    eng.data_dir.join("projects").join(id).join("project.json")
}

fn load_mapping(eng: &Engine, id: &str) -> Result<Vec<PathBuf>> {
    Ok(crate::util::read_json::<Mapping>(&mapping_file(eng, id))?.unwrap_or_default().roots)
}

fn save_mapping(eng: &Engine, id: &str, roots: Vec<PathBuf>) -> Result<()> {
    let f = mapping_file(eng, id);
    if roots.is_empty() {
        return match std::fs::remove_file(f) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        };
    }
    crate::util::write_atomic(&f, &serde_json::to_vec_pretty(&Mapping { roots })?)
}

/// 经 `project.open` 打开且尚未关闭的项目。
fn opened(eng: &Engine) -> Vec<Arc<Project>> {
    eng.projects.read().values().filter(|p| *p.state.get::<ProjectState>().opens.lock() > 0).cloned().collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PathArgs {
    path: PathBuf,
    initial_branch: Option<String>,
}
#[derive(Deserialize)]
struct ProjectArgs {
    project: String,
}
#[derive(Deserialize)]
struct TrustArgs {
    project: String,
    root: PathBuf,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CloseArgs {
    project: String,
    #[serde(default)]
    keep_terminals: bool,
    /// 关的是一个独立窗口。终端留不留由主窗口说了算，它不发表意见。
    #[serde(default)]
    panel: bool,
}
#[derive(Serialize, Deserialize, Default)]
struct Tabs {
    files: Vec<Tab>,
    /// 正在看的是第几个。
    #[serde(default)]
    active: usize,
}
#[derive(Serialize, Deserialize)]
struct Tab {
    root: PathBuf,
    path: String,
    /// 光标，从 0 起。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    column: Option<u32>,
}
#[derive(Deserialize)]
struct TabsArgs {
    project: String,
    tabs: Tabs,
}
fn tabs_file(p: &Project) -> PathBuf {
    p.data_dir.join("tabs.json")
}
#[derive(Deserialize)]
struct TrustConfigArgs {
    repositories: Vec<trust::Accept>,
}
#[derive(Deserialize)]
struct SetRootsArgs {
    project: String,
    roots: Vec<PathBuf>,
}

pub async fn dispatch(eng: &Arc<Engine>, cmd: &str, a: Value) -> RpcResult {
    match cmd {
        "project.open" => rpc::ok(open(eng, &args::<PathArgs>(a)?.path).await?),
        "project.enclosing" => rpc::ok(enclosing(eng, &args::<PathArgs>(a)?.path)),
        "project.close" => {
            let a: CloseArgs = args(a)?;
            close(eng, &a.project, (!a.panel).then_some(a.keep_terminals)).await?;
            Ok(Value::Null)
        }
        // 编辑区里开着哪些文件：换走再换回来、重开应用时照原样打开。
        "project.tabs" => {
            let p = eng.project(&args::<ProjectArgs>(a)?.project)?;
            let mut t: Tabs = crate::util::read_json(&tabs_file(&p)).ok().flatten().unwrap_or_default();
            t.files.retain(|f| f.root.join(&f.path).is_file());
            rpc::ok(t)
        }
        "project.setTabs" => {
            let a: TabsArgs = args(a)?;
            let p = eng.project(&a.project)?;
            crate::util::write_atomic(&tabs_file(&p), &serde_json::to_vec(&a.tabs)?)?;
            Ok(Value::Null)
        }
        "project.init" => {
            let a: PathArgs = args(a)?;
            rpc::ok(init(eng, &a.path, a.initial_branch.as_deref()).await?)
        }
        "project.clone" => rpc::ok(clone::clone(eng, args(a)?).await?),
        "project.rescan" => rpc::ok(rescan(eng, &args::<ProjectArgs>(a)?.project).await?),
        "project.trustDirectory" => {
            let a: TrustArgs = args(a)?;
            rpc::ok(trust(eng, &a.project, &a.root).await?)
        }
        "project.trustConfig" => {
            trust::accept(eng, args::<TrustConfigArgs>(a)?.repositories)?;
            Ok(Value::Null)
        }
        "project.setRoots" => {
            let a: SetRootsArgs = args(a)?;
            rpc::ok(set_roots(eng, &a.project, a.roots).await?)
        }
        _ => rpc::unknown(cmd),
    }
}

fn info(p: &Project) -> ProjectInfo {
    let d = p.state.get::<ProjectState>().scan.lock().clone();
    ProjectInfo {
        id: p.id.clone(),
        path: p.path.clone(),
        name: p.name.clone(),
        roots: p.roots.read().clone(),
        dubious_roots: d.scan.dubious.into_iter().map(|(r, _)| r).collect(),
        untrusted_roots: d.scan.untrusted,
        manual_roots: d.manual,
        unregistered_roots: d.unregistered,
        invalid_roots: d.scan.invalid,
    }
}

async fn discover(eng: &Arc<Engine>, id: &str, path: &Path) -> Result<Discovered> {
    let mut auto = detect(eng, path).await?;
    // 自动扫描到的损坏目录不是用户指定的，不必报告。
    auto.invalid.clear();
    let manual = load_mapping(eng, id)?;
    if manual.is_empty() {
        return Ok(Discovered { scan: auto, ..Default::default() });
    }
    let scan = verify(eng, manual.clone()).await?;
    if scan.roots.is_empty() && scan.dubious.is_empty() && scan.untrusted.is_empty() {
        // 映射全部失效（例如整个目录搬走）时退回自动发现，否则项目再也打不开；映射本身保留。
        return Ok(Discovered { scan: Scan { invalid: scan.invalid, ..auto }, ..Default::default() });
    }
    let unregistered = auto.roots.into_iter().chain(auto.dubious.into_iter().map(|d| d.0)).filter(|r| !manual.contains(r)).collect();
    Ok(Discovered { scan, manual: true, unregistered })
}

fn project_dir(path: &Path) -> Result<PathBuf> {
    if !path.is_absolute() {
        return Err(RpcError::invalid(format!("Not an absolute path: {}", path.display())));
    }
    if !path.is_dir() {
        return Err(RpcError::not_found(format!("Directory not found: {}", path.display())).with(json!({"path": path})));
    }
    Ok(real_path(path))
}

fn no_repository(path: &Path) -> RpcError {
    RpcError::new("noRepository", format!("No Git repository found: {}", path.display())).with(json!({"path": path}))
}

fn untrusted_config(path: &Path, list: &[trust::Untrusted]) -> RpcError {
    RpcError::new("untrustedConfig", format!("Repository configuration can run commands: {}", path.display())).with(json!({"path": path, "repositories": list}))
}

/// 与 `Engine::register_project` 相同的 id 算法：打开之前就要据此找到映射文件。
pub(crate) fn id_of(path: &Path) -> String {
    crate::util::sha1_hex(path.to_string_lossy().as_bytes())[..16].to_string()
}

pub async fn open(eng: &Arc<Engine>, path: &Path) -> Result<ProjectInfo> {
    let path = project_dir(path)?;
    let d = discover(eng, &id_of(&path), &path).await?;
    if !d.scan.untrusted.is_empty() {
        return Err(untrusted_config(&path, &d.scan.untrusted));
    }
    if d.scan.roots.is_empty() && d.scan.dubious.is_empty() {
        if trust::is_bare(&path) {
            return Err(RpcError::new("bareRepository", format!("Bare repositories are not supported: {}", path.display())).with(json!({"path": path})));
        }
        // 没有仓库的普通目录照样打开：看文件、搜索、运行都用不到 Git。
    }
    // 同一目录可能已在别处打开，而这期间刚刚创建了仓库：已打开的窗口也要得知。
    let before = eng.project(&id_of(&path)).ok().map(|p| info(&p));
    let p = eng.register_project(&path, d.scan.roots.clone());
    let st = p.state.get::<ProjectState>();
    *st.opens.lock() += 1;
    *st.scan.lock() = d;
    let after = info(&p);
    if before.is_some_and(|b| b != after) {
        eng.emit("project.changed", serde_json::to_value(&after)?);
    }
    // 最近列表只是便利功能，记不下来不能妨碍打开项目；读取失败时 app.recent 会报告。
    let _ = recent::remember(eng, &p);
    watch::sync(eng).await;
    autofetch::ensure_started(eng);
    crate::modules::debug::project_opened(eng, &p);
    Ok(after)
}

/// 说明一个目录是工程的文件。
const MARKERS: [&str; 13] = ["pom.xml", "build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts", "package.json", "go.mod", "Cargo.toml", "pyproject.toml", ".peekide", ".idea", ".vscode", "composer.json"];

/// 一个文件属于哪个工程：打开过的优先，其次是所在的仓库，再次是最外层带工程文件的目录。都没有则为空。
pub fn enclosing(eng: &Engine, file: &Path) -> Value {
    let home = dirs::home_dir();
    let up = || file.ancestors().skip(1).filter(|d| d.parent().is_some()).take_while(|d| Some(*d) != home.as_deref());
    let recent = recent::paths(eng);
    let known = up().find(|d| recent.iter().any(|r| roots::same_path(r, d)));
    let repo = || up().find(|d| d.join(".git").exists());
    let marked = || up().filter(|d| MARKERS.iter().any(|m| d.join(m).exists())).last();
    match known.or_else(repo).or_else(marked) {
        Some(d) => json!({"path": d, "name": d.file_name().map(|n| n.to_string_lossy())}),
        None => Value::Null,
    }
}

async fn close(eng: &Arc<Engine>, id: &str, keep: Option<bool>) -> Result<()> {
    // 窗口关闭可能重复触发，已不存在时视为成功。
    let Ok(p) = eng.project(id) else { return Ok(()) };
    let st = p.state.get::<ProjectState>();
    if let Some(k) = keep {
        *st.keep.lock() = k;
    }
    let keep = *st.keep.lock();
    let left = {
        let mut n = st.opens.lock();
        *n = n.saturating_sub(1);
        *n
    };
    if left == 0 {
        eng.projects.write().remove(id);
        // 在同一个窗口里换去别的项目：里面的程序接着跑，换回来再接上。
        if !keep {
            crate::modules::terminal::close(eng, Some(id));
            crate::modules::debug::project_closed(eng, id).await;
            crate::modules::run::session::project_closed(eng, id);
        }
        crate::modules::lang::close_project(eng, id).await;
        watch::sync(eng).await;
    }
    Ok(())
}

/// 重新发现仓库根；有变化时广播 `project.changed`。
pub async fn rescan(eng: &Arc<Engine>, id: &str) -> Result<ProjectInfo> {
    let p = eng.project(id)?;
    let st = p.state.get::<ProjectState>();
    let _g = st.lock.lock().await;
    let before = info(&p);
    let d = if p.path.is_dir() { discover(eng, id, &p.path).await? } else { Discovered::default() };
    *p.roots.write() = d.scan.roots.clone();
    *st.scan.lock() = d;
    let after = info(&p);
    if after != before {
        watch::sync(eng).await;
        eng.emit("project.changed", serde_json::to_value(&after)?);
    }
    Ok(after)
}

async fn trust(eng: &Arc<Engine>, id: &str, root: &Path) -> Result<ProjectInfo> {
    let p = eng.project(id)?;
    let known = p.state.get::<ProjectState>().scan.lock().scan.dubious.iter().find(|(r, _)| r == root).cloned();
    // 只接受 git 刚报告过的目录，避免把任意路径写进用户全局配置。
    let Some((_, dir)) = known else {
        return Err(RpcError::invalid(format!("Not an untrusted repository: {}", root.display())));
    };
    GitCmd::new(eng, root, "config").args(["--global", "--add", "safe.directory", &dir]).run_ok().await?;
    rescan(eng, id).await
}

async fn set_roots(eng: &Arc<Engine>, id: &str, list: Vec<PathBuf>) -> Result<ProjectInfo> {
    let p = eng.project(id)?;
    let mut roots: Vec<PathBuf> = vec![];
    for r in list {
        if !r.is_absolute() {
            return Err(RpcError::invalid(format!("Not an absolute path: {}", r.display())));
        }
        let r = real_path(&r);
        if !roots.contains(&r) {
            roots.push(r);
        }
    }
    let scan = verify(eng, roots.clone()).await?;
    if let Some(bad) = scan.invalid.first() {
        return Err(no_repository(bad));
    }
    if !scan.untrusted.is_empty() {
        return Err(untrusted_config(&p.path, &scan.untrusted));
    }
    save_mapping(eng, &p.id, roots)?;
    rescan(eng, id).await
}

async fn init(eng: &Arc<Engine>, path: &Path, branch: Option<&str>) -> Result<ProjectInfo> {
    if !path.is_absolute() {
        return Err(RpcError::invalid(format!("Not an absolute path: {}", path.display())));
    }
    let branch = branch.map(str::trim).filter(|b| !b.is_empty());
    std::fs::create_dir_all(path)?;
    let path = real_path(path);
    if let Some(u) = trust::check(eng, &path) {
        return Err(untrusted_config(&path, &[u]));
    }
    if let Some(b) = branch {
        crate::base::check_ref(b)?;
        let o = GitCmd::new(eng, &path, "check-ref-format").args(["--branch", b]).silent().run().await?;
        // `@{-1}` 之类会被展开成别的名字，同样视为非法。
        if !o.ok() || o.text().trim() != b {
            return Err(RpcError::invalid(format!("Invalid branch name: {b}")));
        }
    }
    let existed = looks_like_root(&path);
    {
        let _g = eng.write_lock(&path).await?;
        GitCmd::new(eng, &path, "init").run_ok().await?;
        // `init -b` 自 2.28 才有；对已有仓库重新 init 不能改它的 HEAD。
        if let Some(b) = branch.filter(|_| !existed) {
            GitCmd::new(eng, &path, "symbolic-ref").args(["HEAD", &format!("refs/heads/{b}")]).run_ok().await?;
        }
    }
    let id = id_of(&path);
    let mut mapping = load_mapping(eng, &id)?;
    if !mapping.is_empty() && !mapping.contains(&path) {
        mapping.push(path.clone());
        save_mapping(eng, &id, mapping)?;
    }
    open(eng, &path).await
}
