//! 各语言 SDK：发现、登记、按项目选用。只影响本应用启动的进程，从不修改系统环境。
pub mod detect;
pub mod version;

use crate::engine::{Engine, Project};
use crate::error::{Result, RpcError, RpcResult};
use crate::modules::files::check_root;
use crate::proc::{prepend_path, set_env};
use crate::rpc;
use crate::util;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Java,
    Maven,
    Gradle,
    Node,
    Python,
    Go,
    Rust,
}
pub const KINDS: [Kind; 7] = [Kind::Java, Kind::Maven, Kind::Gradle, Kind::Node, Kind::Python, Kind::Go, Kind::Rust];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sdk {
    pub id: String,
    pub kind: Kind,
    pub version: String,
    /// 厂商；Python 为 venv / conda，Rust 为工具链名称。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vendor: Option<String>,
    pub home: PathBuf,
    /// "detected" | "manual"
    pub source: String,
}

impl Sdk {
    pub fn program(&self) -> Option<PathBuf> {
        detect::main_program(self.kind, &self.home)
    }

    /// 让子进程用上这份 SDK。
    pub fn apply(&self, env: &mut Vec<(OsString, OsString)>) {
        let home = || self.home.clone().into_os_string();
        let bin = self.home.join("bin");
        match self.kind {
            Kind::Java => {
                set_env(env, OsStr::new("JAVA_HOME"), home());
                prepend_path(env, &[bin]);
            }
            Kind::Maven | Kind::Gradle => prepend_path(env, &[bin]),
            Kind::Node => prepend_path(env, &[if cfg!(windows) { self.home.clone() } else { bin }]),
            Kind::Python => {
                let dirs = if cfg!(windows) { vec![self.home.join("Scripts"), self.home.clone()] } else { vec![bin] };
                if self.home.join("pyvenv.cfg").is_file() {
                    set_env(env, OsStr::new("VIRTUAL_ENV"), home());
                }
                // 设了它，解释器会去错误的地方找标准库。
                env.retain(|(k, _)| k != "PYTHONHOME");
                prepend_path(env, &dirs);
            }
            Kind::Go => {
                set_env(env, OsStr::new("GOROOT"), home());
                prepend_path(env, &[bin]);
            }
            // cargo、rustc 是 rustup 的代理程序，由它按名字转发。
            Kind::Rust => {
                if let Some(n) = &self.vendor {
                    set_env(env, OsStr::new("RUSTUP_TOOLCHAIN"), n.into());
                }
            }
        }
    }
}

/// 存于应用数据目录的 sdks.json。
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Table {
    /// 用户手动添加的位置；重新扫描时保留。
    manual: Vec<(Kind, PathBuf)>,
    /// 用户移除的自动发现项。
    hidden: Vec<PathBuf>,
    defaults: BTreeMap<Kind, String>,
    /// 环境变量或 PATH 指向的那一份。
    environment: BTreeMap<Kind, PathBuf>,
    /// 上次扫描的结果。
    known: Vec<Sdk>,
    /// 主程序的修改时间；没变就不必再问版本。
    stamps: BTreeMap<String, u64>,
    scanned: i64,
}

#[derive(Default)]
struct State {
    table: Mutex<Option<Table>>,
    scanning: tokio::sync::Mutex<()>,
}

fn file(eng: &Engine) -> PathBuf {
    eng.data_dir.join("sdks.json")
}

fn table(eng: &Engine) -> Result<Table> {
    let st = eng.state.get::<State>();
    let mut t = st.table.lock();
    if t.is_none() {
        *t = Some(util::read_json(&file(eng))?.unwrap_or_default());
    }
    Ok(t.clone().unwrap_or_default())
}

fn update<R>(eng: &Engine, f: impl FnOnce(&mut Table) -> R) -> Result<R> {
    table(eng)?;
    let st = eng.state.get::<State>();
    let mut t = st.table.lock();
    let mut next = t.clone().unwrap_or_default();
    let r = f(&mut next);
    util::write_atomic(&file(eng), &serde_json::to_vec_pretty(&next)?)?;
    *t = Some(next);
    drop(t);
    eng.emit("sdk.changed", json!({}));
    Ok(r)
}

fn stamp(kind: Kind, home: &Path) -> u64 {
    let of = |p: PathBuf| std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    detect::main_program(kind, home).map_or(0, of)
}

fn sorted(mut v: Vec<Sdk>) -> Vec<Sdk> {
    v.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| version::compare(b.kind, &b.version, &a.version)).then_with(|| a.home.cmp(&b.home)));
    v
}

/// 重新寻找本机全部 SDK。各语言并行，版本没有变化的不再启动程序询问。
pub async fn scan(eng: &Arc<Engine>) -> Result<Vec<Sdk>> {
    let st = eng.state.get::<State>();
    let _g = st.scanning.lock().await;
    let old = table(eng)?;
    let (found, environment) = tokio::task::spawn_blocking(move || {
        let env = detect::Env::current();
        let preferred: BTreeMap<Kind, PathBuf> = KINDS.iter().filter_map(|k| Some((*k, detect::preferred(*k, &env)?))).collect();
        let found = std::thread::scope(|s| {
            let jobs: Vec<_> = KINDS
                .iter()
                .map(|kind| {
                    let (old, env) = (&old, &env);
                    s.spawn(move || {
                        let mut homes: Vec<(PathBuf, &str)> = old.manual.iter().filter(|(k, p)| k == kind && detect::main_program(*k, p).is_some()).map(|(_, p)| (p.clone(), "manual")).collect();
                        for h in detect::all(*kind, env) {
                            if !old.hidden.contains(&h) && !homes.iter().any(|(x, _)| crate::modules::project::roots::same_path(x, &h)) {
                                homes.push((h, "detected"));
                            }
                        }
                        // 问版本要启动程序，逐个等太慢。
                        std::thread::scope(|s| {
                            let jobs: Vec<_> = homes
                                .into_iter()
                                .map(|(h, source)| {
                                    s.spawn(move || {
                                        let at = stamp(*kind, &h);
                                        let same = old.known.iter().find(|k| k.kind == *kind && k.home == h && at != 0 && old.stamps.get(&k.id) == Some(&at));
                                        let (version, vendor) = match same {
                                            Some(k) => (k.version.clone(), k.vendor.clone()),
                                            None => detect::describe(*kind, &h)?,
                                        };
                                        Some((detect::make(*kind, h, version, vendor, source), at))
                                    })
                                })
                                .collect();
                            jobs.into_iter().filter_map(|j| j.join().ok().flatten()).collect::<Vec<_>>()
                        })
                    })
                })
                .collect();
            jobs.into_iter().flat_map(|j| j.join().unwrap_or_default()).collect::<Vec<_>>()
        });
        (found, preferred)
    })
    .await
    .map_err(|e| RpcError::internal(e.to_string()))?;
    update(eng, |t| {
        t.stamps = found.iter().map(|(s, at)| (s.id.clone(), *at)).collect();
        t.known = sorted(found.into_iter().map(|f| f.0).collect());
        t.environment = environment;
        t.scanned = util::now_ms();
        t.known.clone()
    })
}

/// 已知的 SDK；从未扫描过时先扫描一次。
pub async fn known(eng: &Arc<Engine>) -> Result<Vec<Sdk>> {
    let t = table(eng)?;
    if t.scanned == 0 { scan(eng).await } else { Ok(t.known) }
}

pub(crate) fn identify(kind: Option<Kind>, path: &Path) -> Result<(Kind, PathBuf)> {
    // 用户可能选中可执行文件、bin 目录或 macOS 的包。
    let mut dirs = vec![path.to_path_buf()];
    let bin = path.file_name().is_some_and(|n| n.eq_ignore_ascii_case("bin") || n.eq_ignore_ascii_case("Scripts"));
    // 随便一个目录不能往上找：Linux 的 / 与 /usr 下也有 bin/java。
    dirs.extend(path.ancestors().skip(1).take(if path.is_file() { 2 } else { bin.into() }).map(Path::to_path_buf));
    dirs.push(path.join("Contents/Home"));
    // Windows 上 Python 就放在安装目录下，虚拟环境的 Scripts 看起来也像一个：先看它的上一级。
    let up = |d: &PathBuf| d.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Scripts") || n == "bin").then(|| d.parent().map(Path::to_path_buf)).flatten();
    let dirs: Vec<PathBuf> = dirs.into_iter().flat_map(|d| [up(&d), Some(d)]).flatten().collect();
    for d in dirs {
        for k in KINDS.iter().filter(|k| kind.is_none_or(|x| x == **k)) {
            if let Some(p) = detect::main_program(*k, &d) {
                return Ok((*k, detect::clean(&detect::real_home(*k, &d, &p))));
            }
        }
    }
    Err(RpcError::new("notSdk", format!("No SDK found in {}", path.display())).with(json!({"path": path})))
}

fn add(eng: &Engine, kind: Option<Kind>, path: &Path) -> Result<Sdk> {
    let (kind, home) = identify(kind, path)?;
    let (version, vendor) = detect::describe(kind, &home).ok_or_else(|| RpcError::new("notSdk", format!("Cannot determine the version of {}", home.display())).with(json!({"path": home})))?;
    let sdk = detect::make(kind, home.clone(), version, vendor, "manual");
    update(eng, |t| {
        t.hidden.retain(|h| *h != home);
        if !t.manual.contains(&(kind, home.clone())) {
            t.manual.push((kind, home.clone()));
        }
        t.stamps.insert(sdk.id.clone(), stamp(kind, &home));
        t.known.retain(|k| k.id != sdk.id);
        t.known.push(sdk.clone());
        t.known = sorted(std::mem::take(&mut t.known));
    })?;
    Ok(sdk)
}

/// 在项目目录里，可能是跟着仓库来的。
fn inside(p: &Project, home: &Path) -> bool {
    home.starts_with(&p.path) || p.roots.read().iter().any(|r| home.starts_with(r))
}

/// 从别处带来的选择。项目已经选过这一种就不动，返回 None；认识的直接用，不重复登记成手动添加的。
pub async fn adopt_for_project(eng: &Arc<Engine>, p: &Project, kind: Kind, home: &Path) -> Result<Option<Sdk>> {
    let mut choices = project_choices(p)?;
    if choices.contains_key(&kind) {
        return Ok(None);
    }
    let found = known(eng).await?.into_iter().find(|s| s.kind == kind && crate::modules::project::roots::same_path(&s.home, home));
    let sdk = match found {
        Some(s) => s,
        // 跟着项目来的：只记在这个项目里，也不为了问版本去运行它。
        None if inside(p, home) => {
            let Ok((kind, home)) = identify(Some(kind), home) else { return Ok(None) };
            let Some((version, vendor)) = detect::describe_quietly(kind, &home) else { return Ok(None) };
            detect::make(kind, home, version, vendor, "detected")
        }
        None => {
            // 问版本要启动程序。
            let (eng, home) = (eng.clone(), home.to_path_buf());
            match tokio::task::spawn_blocking(move || add(&eng, Some(kind), &home)).await.map_err(|e| RpcError::internal(e.to_string()))? {
                Ok(s) => s,
                Err(_) => return Ok(None),
            }
        }
    };
    choices.insert(kind, sdk.home.to_string_lossy().into_owned());
    util::write_atomic(&project_file(p), &serde_json::to_vec_pretty(&choices)?)?;
    Ok(Some(sdk))
}

fn project_file(p: &Project) -> PathBuf {
    p.data_dir.join("sdk.json")
}
fn project_choices(p: &Project) -> Result<BTreeMap<Kind, String>> {
    Ok(util::read_json(&project_file(p))?.unwrap_or_default())
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Resolved {
    pub kind: Kind,
    /// 选中的 SDK；为空表示没有满足要求的。
    pub sdk: Option<Sdk>,
    /// 要求的版本；没有要求时为空。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spec: Option<String>,
    /// 要求来自哪里："config" | "project" | 文件名 | "default" | "environment" | "newest"
    pub origin: String,
}

impl Resolved {
    pub fn require(self) -> Result<Sdk> {
        let (kind, spec, origin) = (self.kind, self.spec, self.origin);
        self.sdk.ok_or_else(|| {
            let name = serde_json::to_value(kind).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
            RpcError::new("sdkMissing", format!("No suitable {name} SDK{}", spec.as_deref().map(|s| format!(" for {s}")).unwrap_or_default())).with(json!({"kind": kind, "spec": spec, "origin": origin}))
        })
    }
}

/// 决定用哪份 SDK。次序：配置里指定的、项目里指定的、项目文件声明的、全局默认、环境变量指向的、最新的。
/// 指定了却找不到时如实返回空，不悄悄换成别的版本。
pub async fn resolve(eng: &Arc<Engine>, p: &Project, dir: &Path, kind: Kind, explicit: Option<&str>) -> Result<Resolved> {
    let list = known(eng).await?;
    let of = || list.iter().filter(|s| s.kind == kind);
    let describe = |home: &Path| if inside(p, home) { detect::describe_quietly(kind, home) } else { detect::describe(kind, home) };
    let by_spec = |spec: &str| -> Option<Sdk> {
        let path = Path::new(spec);
        if path.is_absolute() {
            let home = detect::clean(path);
            return of().find(|s| s.home == home).cloned().or_else(|| describe(&home).map(|(v, n)| detect::make(kind, home, v, n, "manual")));
        }
        of().find(|s| s.id == spec).or_else(|| version::choose(kind, spec, of())).cloned()
    };
    let hit = |spec: &str, origin: &str| Resolved { kind, sdk: by_spec(spec), spec: Some(spec.into()), origin: origin.into() };
    if let Some(s) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return Ok(hit(s, "config"));
    }
    if let Some(s) = project_choices(p)?.get(&kind) {
        return Ok(hit(s, "project"));
    }
    let up: Vec<&Path> = dir.ancestors().take_while(|d| d.starts_with(&p.path)).chain((!dir.starts_with(&p.path)).then_some(dir)).collect();
    if kind == Kind::Python {
        // 项目里的虚拟环境装着它的依赖，比版本要求更说明问题。
        for d in &up {
            for name in [".venv", "venv", "env"] {
                let home = d.join(name);
                if home.join("pyvenv.cfg").is_file() {
                    if let Some((v, n)) = describe(&home) {
                        return Ok(Resolved { kind, sdk: Some(detect::make(kind, home, v, n, "detected")), spec: None, origin: name.into() });
                    }
                }
            }
        }
    }
    if let Some((file, spec)) = up.iter().find_map(|d| version::declared(kind, d)) {
        // 项目文件里写的绝对路径只认已经登记过的：不能凭一个文件就去运行、去连别处的程序。
        if Path::new(&spec).is_absolute() {
            let home = detect::clean(Path::new(&spec));
            return Ok(Resolved { kind, sdk: of().find(|s| s.home == home).cloned(), spec: Some(spec), origin: file });
        }
        return Ok(hit(&spec, &file));
    }
    let t = table(eng)?;
    if let Some(s) = t.defaults.get(&kind).and_then(|id| of().find(|s| s.id == *id)) {
        return Ok(Resolved { kind, sdk: Some(s.clone()), spec: None, origin: "default".into() });
    }
    if let Some(s) = t.environment.get(&kind).and_then(|h| of().find(|s| s.home == *h)) {
        return Ok(Resolved { kind, sdk: Some(s.clone()), spec: None, origin: "environment".into() });
    }
    // 虚拟环境是某个项目专用的，不能当作全局的选择。
    let general = || of().filter(|s| s.vendor.as_deref() != Some("venv"));
    let newest = general().max_by(|a, b| version::compare(kind, &a.version, &b.version)).or_else(|| of().next()).cloned();
    Ok(Resolved { kind, sdk: newest, spec: None, origin: "newest".into() })
}

#[derive(Deserialize)]
struct AddArgs {
    path: PathBuf,
    kind: Option<Kind>,
}
#[derive(Deserialize)]
struct IdArgs {
    id: String,
}
#[derive(Deserialize)]
struct DefaultArgs {
    kind: Kind,
    id: Option<String>,
}
#[derive(Deserialize)]
struct ProjectArgs {
    project: String,
    root: Option<PathBuf>,
}
#[derive(Deserialize)]
struct ChooseArgs {
    project: String,
    kind: Kind,
    spec: Option<String>,
}

pub async fn dispatch(eng: &Arc<Engine>, cmd: &str, a: Value) -> RpcResult {
    let list = |v: Vec<Sdk>| -> RpcResult { Ok(json!({"sdks": v, "defaults": table(eng)?.defaults})) };
    match cmd {
        "sdk.list" => list(known(eng).await?),
        "sdk.scan" => list(scan(eng).await?),
        "sdk.add" => {
            let a: AddArgs = rpc::args(a)?;
            rpc::ok(add(eng, a.kind, &a.path)?)
        }
        "sdk.remove" => {
            let id = rpc::args::<IdArgs>(a)?.id;
            update(eng, |t| {
                if let Some(i) = t.known.iter().position(|s| s.id == id) {
                    let s = t.known.remove(i);
                    t.manual.retain(|m| m.1 != s.home);
                    // 手动添加的删掉后，自动扫描仍可能找到它，同样不再列出。
                    t.hidden.push(s.home);
                }
                t.defaults.retain(|_, v| *v != id);
            })?;
            Ok(Value::Null)
        }
        "sdk.setDefault" => {
            let a: DefaultArgs = rpc::args(a)?;
            update(eng, |t| match a.id {
                Some(id) => t.defaults.insert(a.kind, id),
                None => t.defaults.remove(&a.kind),
            })?;
            Ok(Value::Null)
        }
        "sdk.importIdea" => {
            let home = dirs::home_dir().unwrap_or_default();
            let mut n = 0;
            for f in detect::idea_tables() {
                for (kind, path) in detect::from_idea(&std::fs::read_to_string(f)?, &home) {
                    let known = table(eng)?.known.iter().any(|s| s.kind == kind && s.home == path);
                    if !known && add(eng, Some(kind), &path).is_ok() {
                        n += 1;
                    }
                }
            }
            Ok(json!({ "added": n }))
        }
        "sdk.project" => {
            let a: ProjectArgs = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            let dir = match &a.root {
                Some(r) => {
                    check_root(&p, r)?;
                    r.clone()
                }
                None => p.path.clone(),
            };
            let mut v = vec![];
            for k in KINDS {
                v.push(resolve(eng, &p, &dir, k, None).await?);
            }
            Ok(json!({"resolved": v, "choices": project_choices(&p)?}))
        }
        "sdk.setProject" => {
            let a: ChooseArgs = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            let mut c = project_choices(&p)?;
            match a.spec.filter(|s| !s.trim().is_empty()) {
                Some(s) => c.insert(a.kind, s),
                None => c.remove(&a.kind),
            };
            util::write_atomic(&project_file(&p), &serde_json::to_vec_pretty(&c)?)?;
            eng.emit("sdk.changed", json!({}));
            Ok(Value::Null)
        }
        _ => rpc::unknown(cmd),
    }
}
