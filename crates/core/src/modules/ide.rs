//! 从其他 IDE 导入：它们打开过哪些项目，以及某个项目在那边配好的 SDK、Maven 设置与运行配置。
//!
//! 只读三样：最近项目列表、SDK 表、项目自己的 `.idea`。配置目录里还有许可证、密码库之类，一概不碰；
//! 也只在用户要导入时才读。写进去的都在我们自己的数据目录里，不改对方任何文件。
use crate::engine::{Engine, Project};
use crate::error::{Result, RpcError, RpcResult};
use crate::modules::project::roots::same_path;
use crate::modules::run::{config, import, maven};
use crate::modules::sdk::{self, Kind};
use crate::rpc;
use parking_lot::RwLock;
use roxmltree::{Document, Node};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

/// 测试里换成自己造的目录，不去读这台电脑上真正的配置。
#[derive(Default)]
pub struct Override(pub RwLock<Option<PathBuf>>);

/// 配置目录的名字 → 显示给用户的名字。
const NAMES: [(&str, &str); 17] = [
    ("IntelliJIdea", "IDEA"),
    ("IdeaIC", "IDEA CE"),
    ("PyCharm", "PyCharm"),
    ("PyCharmCE", "PyCharm CE"),
    ("GoLand", "GoLand"),
    ("WebStorm", "WebStorm"),
    ("PhpStorm", "PhpStorm"),
    ("RustRover", "RustRover"),
    ("CLion", "CLion"),
    ("Rider", "Rider"),
    ("RubyMine", "RubyMine"),
    ("DataGrip", "DataGrip"),
    ("DataSpell", "DataSpell"),
    ("Aqua", "Aqua"),
    ("AndroidStudio", "Android Studio"),
    ("AndroidStudioPreview", "Android Studio Preview"),
    ("IdeaIE", "IDEA Edu"),
];

struct Ide {
    /// 例如 “IDEA 2026.1”。
    title: String,
    options: PathBuf,
}

fn children(d: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).collect()
}
fn xml<R>(file: &Path, f: impl FnOnce(&Document) -> R) -> Option<R> {
    let text = std::fs::read_to_string(file).ok()?;
    Document::parse(text.trim_start_matches('\u{feff}')).ok().map(|d| f(&d))
}

/// `IntelliJIdea2026.1`、`.PyCharm2019.3` → 名字与版本。不认识的目录不看。
fn product(dir: &str) -> Option<(&'static str, Vec<u32>)> {
    let dir = dir.trim_start_matches('.');
    let (name, version) = dir.split_at(dir.find(|c: char| c.is_ascii_digit())?);
    let shown = NAMES.iter().find(|n| n.0 == name)?.1;
    Some((shown, version.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?))
}

/// 本机装过的各个版本，新的在前。
fn ides(eng: &Engine) -> Vec<Ide> {
    let own = eng.state.get::<Override>().0.read().clone();
    let places: Vec<PathBuf> = match own {
        Some(d) => vec![d],
        None => {
            let home = dirs::home_dir().unwrap_or_default();
            let base = if cfg!(target_os = "macos") { home.join("Library/Application Support") } else { dirs::config_dir().unwrap_or_default() };
            // 2019 年及更早的版本放在家目录里，macOS 在 Library/Preferences。
            vec![base.join("JetBrains"), base.join("Google"), home.join("Library/Preferences"), home]
        }
    };
    let mut v: Vec<(Vec<u32>, Ide)> = places
        .iter()
        .flat_map(|p| children(p))
        .filter_map(|d| {
            let (name, version) = product(d.file_name()?.to_str()?)?;
            let options = [d.join("options"), d.join("config").join("options")].into_iter().find(|o| o.is_dir())?;
            let title = format!("{name} {}", version.iter().map(u32::to_string).collect::<Vec<_>>().join("."));
            Some((version, Ide { title, options }))
        })
        .collect();
    v.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.title.cmp(&b.1.title)));
    v.into_iter().map(|x| x.1).collect()
}

fn option<'a>(n: &Node<'a, '_>, name: &str) -> Option<&'a str> {
    n.descendants().find(|x| x.has_tag_name("option") && x.attribute("name") == Some(name)).and_then(|x| x.attribute("value")).map(str::trim).filter(|v| !v.is_empty())
}
/// 展开路径里的宏；有不认识的就不要了。
fn expand(s: &str, project: Option<&Path>) -> Option<PathBuf> {
    let mut s = s.replace("$USER_HOME$", &dirs::home_dir()?.to_string_lossy());
    if let Some(p) = project {
        s = s.replace("$PROJECT_DIR$", &p.to_string_lossy());
    }
    (!s.trim().is_empty() && !s.contains("$")).then(|| tidy(Path::new(s.trim())))
}
/// 收掉 `a/../b`。对方常把项目外的位置写成从项目目录往上走好几级。
fn tidy(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir if matches!(out.components().next_back(), Some(Component::Normal(_))) => drop(out.pop()),
            c => out.push(c),
        }
    }
    out
}

// ── 打开过的项目 ──

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Recent {
    pub path: PathBuf,
    pub name: String,
    /// 最近一次是用哪个打开的。
    pub ide: String,
    /// 毫秒；旧版本没有记时间，为 0。
    pub opened: i64,
    pub exists: bool,
}

fn recent(options: &Path) -> Vec<(PathBuf, i64)> {
    let mut out: Vec<(PathBuf, i64)> = vec![];
    for f in ["recentProjects.xml", "recentSolutions.xml", "recentProjectDirectories.xml"] {
        let found = xml(&options.join(f), |d| {
            let mut v = vec![];
            for e in d.descendants().filter(|n| n.has_tag_name("entry") && n.descendants().any(|x| x.has_tag_name("RecentProjectMetaInfo"))) {
                let at = ["activationTimestamp", "projectOpenTimestamp"].iter().filter_map(|k| option(&e, k)?.parse::<i64>().ok()).max().unwrap_or(0);
                v.extend(e.attribute("key").and_then(|k| expand(k, None)).map(|p| (p, at)));
            }
            // 旧版本只有一份按先后排好的路径。
            for l in d.descendants().filter(|n| n.has_tag_name("option") && n.attribute("name") == Some("recentPaths")) {
                v.extend(l.descendants().filter(|x| *x != l && x.has_tag_name("option")).filter_map(|x| expand(x.attribute("value")?, None)).map(|p| (p, 0)));
            }
            v
        });
        for (p, at) in found.unwrap_or_default() {
            // 解决方案记的是文件，打开的是它所在的目录。
            let p = match p.extension().and_then(|e| e.to_str()) {
                Some("sln" | "slnx" | "slnf") => p.parent().map(Path::to_path_buf).unwrap_or(p),
                _ => p,
            };
            match out.iter_mut().find(|x| same_path(&x.0, &p)) {
                Some(x) => x.1 = x.1.max(at),
                None => out.push((p, at)),
            }
        }
    }
    out
}

fn projects(ides: &[Ide]) -> Vec<Recent> {
    let mut out: Vec<Recent> = vec![];
    for i in ides {
        for (path, opened) in recent(&i.options) {
            match out.iter_mut().find(|r| same_path(&r.path, &path)) {
                Some(r) if r.opened >= opened => {}
                Some(r) => (r.opened, r.ide) = (opened, i.title.clone()),
                None => {
                    // 连不上的网络位置，光是问一下在不在就要等很久。
                    let remote = path.to_string_lossy().starts_with(r"\\") || path.to_string_lossy().starts_with("//");
                    let exists = remote || path.is_dir();
                    let named = (!remote).then(|| std::fs::read_to_string(path.join(".idea").join(".name")).ok()).flatten().map(|n| n.trim().to_string()).filter(|n| !n.is_empty() && n.len() < 200);
                    let name = named.unwrap_or_else(|| path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned());
                    out.push(Recent { path, name, ide: i.title.clone(), opened, exists });
                }
            }
        }
    }
    // 没有时间的保持原来的先后，排在最后。
    out.sort_by_key(|r| Reverse(r.opened));
    out
}

// ── 某个项目的设置 ──

/// SDK 表里的一项。
struct Jdk {
    kind: Kind,
    name: String,
    path: PathBuf,
}
fn kind_of(t: &str) -> Option<Kind> {
    match t {
        "JavaSDK" => Some(Kind::Java),
        "Python SDK" => Some(Kind::Python),
        "Go SDK" => Some(Kind::Go),
        _ => None,
    }
}
fn table(ides: &[Ide]) -> Vec<Jdk> {
    let read = |i: &Ide| {
        xml(&i.options.join("jdk.table.xml"), |d| {
            d.descendants()
                .filter(|n| n.has_tag_name("jdk"))
                .filter_map(|j| {
                    let v = |t: &str| j.children().find(|x| x.has_tag_name(t))?.attribute("value");
                    Some(Jdk { kind: kind_of(v("type")?)?, name: v("name")?.to_string(), path: expand(v("homePath")?, None)? })
                })
                .collect::<Vec<_>>()
        })
    };
    ides.iter().filter_map(read).flatten().collect()
}

/// 项目用的一份 SDK。`home` 为空表示在那边有名字，这台电脑上却找不到。
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Chosen {
    pub kind: Kind,
    pub name: String,
    pub home: Option<PathBuf>,
}

/// 项目在其他 IDE 里的设置。
pub struct Setup {
    project: PathBuf,
    table: Vec<Jdk>,
    /// 模块名 → 它自己指定的 SDK。
    modules: BTreeMap<String, Vec<(Kind, String)>>,
    pub sdks: Vec<Chosen>,
    pub maven: maven::Files,
    /// 当时选中的运行配置，写作 “类型名.配置名”。
    pub selected: Option<String>,
}

/// 安装目录。对方可能记的是可执行文件，我们一律按目录算；目录里没有对应的程序就当作找不到。
fn home(kind: Kind, p: &Path) -> Option<PathBuf> {
    sdk::identify(Some(kind), p).ok().map(|x| x.1)
}

impl Setup {
    /// 按名字找；几个版本的表里都有时，用第一个还在的。
    pub fn by_name(&self, kind: Kind, name: &str) -> Option<PathBuf> {
        self.table.iter().filter(|j| j.kind == kind && j.name == name).find_map(|j| home(kind, &j.path))
    }
    pub fn of_module(&self, module: &str, kind: Kind) -> Option<PathBuf> {
        self.by_name(kind, &self.modules.get(module)?.iter().find(|x| x.0 == kind)?.1)
    }
    /// 运行配置里写的可能是名字，也可能是路径。
    pub fn locate(&self, kind: Kind, text: &str) -> Option<PathBuf> {
        self.by_name(kind, text).or_else(|| home(kind, &expand(text, Some(&self.project)).filter(|p| p.is_absolute())?))
    }
    /// 与项目用的是同一份就不必再写进配置。
    pub fn is_project(&self, kind: Kind, home: &Path) -> bool {
        self.sdks.iter().any(|c| c.kind == kind && c.home.as_deref().is_some_and(|h| same_path(h, home)))
    }

    #[cfg(test)]
    pub fn empty(project: &Path) -> Setup {
        Setup::read(project, vec![])
    }

    fn choose(&mut self, kind: Kind, name: &str, path: Option<PathBuf>) {
        if !self.sdks.iter().any(|c| c.kind == kind) {
            self.sdks.push(Chosen { kind, name: name.into(), home: path });
        }
    }

    fn read(project: &Path, table: Vec<Jdk>) -> Setup {
        let mut s = Setup { project: project.into(), table, modules: BTreeMap::new(), sdks: vec![], maven: Default::default(), selected: None };
        let idea = project.join(".idea");
        let main = xml(&idea.join("misc.xml"), |d| d.descendants().find(|n| n.has_tag_name("component") && n.attribute("name") == Some("ProjectRootManager")).and_then(|n| Some((kind_of(n.attribute("project-jdk-type")?)?, n.attribute("project-jdk-name")?.to_string())))).flatten();
        if let Some((kind, name)) = &main {
            let p = s.by_name(*kind, name);
            s.choose(*kind, name, p);
        }
        // 各模块自己指定的：多语言的项目里，Python 解释器通常只写在这里。
        let files = xml(&idea.join("modules.xml"), |d| d.descendants().filter(|n| n.has_tag_name("module")).filter_map(|n| expand(n.attribute("filepath")?, Some(project))).collect::<Vec<_>>()).unwrap_or_default();
        for f in files {
            let own = xml(&f, |d| {
                let entry = d.descendants().filter(|n| n.has_tag_name("orderEntry") && n.attribute("type") == Some("jdk")).filter_map(|n| Some((kind_of(n.attribute("jdkType")?)?, n.attribute("jdkName")?.to_string())));
                // Java 模块里带的 Python 支持。
                let facet = d.descendants().filter(|n| n.has_tag_name("facet") && n.attribute("type") == Some("Python")).filter_map(|n| Some((Kind::Python, n.children().find(|x| x.has_tag_name("configuration"))?.attribute("sdkName")?.to_string())));
                entry.chain(facet).collect::<Vec<_>>()
            });
            if let (Some(own), Some(name)) = (own.filter(|o| !o.is_empty()), f.file_stem()) {
                for (kind, n) in &own {
                    let p = s.by_name(*kind, n);
                    s.choose(*kind, n, p);
                }
                s.modules.insert(name.to_string_lossy().into_owned(), own);
            }
        }
        s.workspace(&idea.join("workspace.xml"));
        let gradle = xml(&idea.join("gradle.xml"), |d| (option(&d.root(), "distributionType") == Some("LOCAL")).then(|| option(&d.root(), "gradleHome").map(str::to_string)).flatten()).flatten();
        s.program(Kind::Gradle, gradle);
        s
    }

    /// 直接写着安装位置的。
    fn program(&mut self, kind: Kind, text: Option<String>) {
        let Some(p) = text.and_then(|t| expand(&t, Some(&self.project))).filter(|p| p.is_absolute()) else { return };
        self.choose(kind, &p.to_string_lossy(), home(kind, &p));
    }

    fn workspace(&mut self, file: &Path) {
        struct Found {
            go: Option<String>,
            node: Option<String>,
            maven: Option<String>,
            settings: Option<String>,
            repository: Option<String>,
            selected: Option<String>,
        }
        let found = xml(file, |d| {
            let component = |name: &str| d.descendants().find(|n| n.has_tag_name("component") && n.attribute("name") == Some(name));
            let properties: Value = component("PropertiesComponent").and_then(|n| n.text()).and_then(|t| serde_json::from_str(t).ok()).unwrap_or_default();
            let general = d.descendants().find(|n| n.has_tag_name("MavenGeneralSettings"));
            let of = |k: &str| general.as_ref().and_then(|g| option(g, k)).map(str::to_string);
            Found {
                go: component("GOROOT").and_then(|n| n.attribute("url")).and_then(|u| u.strip_prefix("file://")).map(|p| if cfg!(windows) { p.trim_start_matches('/') } else { p }.to_string()),
                node: properties["keyToString"]["nodejs_interpreter_path"].as_str().map(str::to_string),
                // 旧版本写在 mavenHome 里，而且可能是 “Bundled” 之类的说明。
                maven: if of("mavenHomeTypeForPersistence").is_none_or(|t| t == "CUSTOM") { of("customMavenHome").or_else(|| of("mavenHome")) } else { None },
                settings: of("userSettingsFile"),
                repository: of("localRepository"),
                selected: component("RunManager").and_then(|n| n.attribute("selected")).map(str::to_string),
            }
        });
        let Some(f) = found else { return };
        self.program(Kind::Go, f.go);
        self.program(Kind::Node, f.node);
        self.program(Kind::Maven, f.maven);
        self.selected = f.selected;
        let usual = dirs::home_dir().map(|h| h.join(".m2"));
        // 与默认位置相同的不用记；已经不在了的带过来只会报错。
        let keep = |v: Option<String>, name: &str, there: fn(&Path) -> bool| v.and_then(|v| expand(&v, Some(&self.project))).filter(|p| p.is_absolute() && there(p) && !usual.as_ref().is_some_and(|u| same_path(&u.join(name), p))).map(|p| p.to_string_lossy().into_owned());
        self.maven = maven::Files { settings: keep(f.settings, "settings.xml", Path::is_file), local_repository: keep(f.repository, "repository", Path::is_dir) };
    }
}

/// 项目在其他 IDE 里的设置；没有 `.idea` 时各项都是空的。
pub fn setup(eng: &Engine, project: &Path) -> Setup {
    let table = if project.join(".idea").is_dir() || project.join(".run").is_dir() { table(&ides(eng)) } else { vec![] };
    Setup::read(project, table)
}

// ── 命令 ──

#[derive(Deserialize)]
struct ProjectArgs {
    project: String,
}
#[derive(Deserialize)]
struct ImportArgs {
    project: String,
    /// 要哪些运行配置；不给就是全部不带“临时”标记的。
    names: Option<Vec<String>>,
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| RpcError::internal(e.to_string()))
}

async fn load(eng: &Arc<Engine>, p: &Arc<Project>) -> Result<(Setup, import::Import)> {
    let (eng, dir) = (eng.clone(), p.path.clone());
    blocking(move || {
        let s = setup(&eng, &dir);
        let found = import::from_ide(&dir, &s);
        (s, found)
    })
    .await
}

pub async fn dispatch(eng: &Arc<Engine>, cmd: &str, a: Value) -> RpcResult {
    match cmd {
        "ide.projects" => {
            let eng = eng.clone();
            rpc::ok(blocking(move || projects(&ides(&eng))).await?)
        }
        // 只看不动：界面据此说明会带来什么。
        "ide.setup" => {
            let p = eng.project(&rpc::args::<ProjectArgs>(a)?.project)?;
            let (s, found) = load(eng, &p).await?;
            Ok(json!({"sdks": s.sdks, "maven": s.maven, "items": found.items, "unsupported": found.unsupported}))
        }
        "ide.import" => {
            let a: ImportArgs = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            let (s, found) = load(eng, &p).await?;
            // 已经在这里选过的不覆盖。
            let mut sdks = vec![];
            for c in &s.sdks {
                let Some(h) = &c.home else { continue };
                if let Some(x) = sdk::adopt_for_project(eng, &p, c.kind, h).await? {
                    sdks.push(json!({"kind": x.kind, "version": x.version, "home": x.home}));
                }
            }
            let missing: Vec<&Chosen> = s.sdks.iter().filter(|c| c.home.is_none()).collect();
            let maven = maven::adopt(&p, &s.maven)?;
            let mut added = vec![];
            let mut lost = vec![];
            for mut f in found.items {
                let want = match &a.names {
                    Some(n) => n.contains(&f.config.name),
                    None => !f.config.temporary,
                };
                if !want {
                    continue;
                }
                // 用户点名要的就当作正式的；临时的数量有限，旧的会被挤掉。
                f.config.temporary = false;
                let name = f.config.name.clone();
                match config::save(&p, f.config, false) {
                    Ok(_) => {
                        if !f.lost.is_empty() {
                            lost.push(json!({"name": name, "lost": f.lost}));
                        }
                        added.push(name);
                    }
                    // 已有同名的保持不动。
                    Err(e) if e.code == "nameExists" => {}
                    Err(e) => return Err(e),
                }
            }
            eng.emit("sdk.changed", json!({}));
            eng.emit("run.changed", json!({"project": p.id}));
            // 类型名里也会有点号（Node.js），只能从末尾对。
            let selected = s.selected.and_then(|t| added.iter().filter(|n| t.strip_suffix(n.as_str()).is_some_and(|r| r.ends_with('.'))).max_by_key(|n| n.len()).cloned());
            Ok(json!({"sdks": sdks, "missing": missing, "maven": maven, "configs": added.len(), "lost": lost, "selected": selected, "unsupported": found.unsupported}))
        }
        _ => rpc::unknown(cmd),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(d: &Path, p: &str, t: &str) {
        let f = p.split('/').fold(d.to_path_buf(), |a, s| a.join(s));
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, t).unwrap();
    }
    fn exe(name: &str) -> String {
        format!("{name}{}", std::env::consts::EXE_SUFFIX)
    }
    fn all(dir: &Path) -> Vec<Ide> {
        let mut v: Vec<(Vec<u32>, Ide)> = children(dir)
            .into_iter()
            .filter_map(|d| {
                let (n, v) = product(d.file_name()?.to_str()?)?;
                Some((v, Ide { title: n.into(), options: d.join("options") }))
            })
            .collect();
        v.sort_by(|a, b| b.0.cmp(&a.0));
        v.into_iter().map(|x| x.1).collect()
    }

    #[test]
    fn names_of_configuration_folders() {
        assert_eq!(product("IntelliJIdea2026.1"), Some(("IDEA", vec![2026, 1])));
        assert_eq!(product(".PyCharmCE2019.3"), Some(("PyCharm CE", vec![2019, 3])));
        for d in ["acp-agents", "consentOptions", "Daemon", "Toolbox2", "IntelliJIdea2024.3-backup", ".cargo"] {
            assert_eq!(product(d), None, "{d}");
        }
    }

    #[test]
    fn paths_are_tidied() {
        assert_eq!(expand("$PROJECT_DIR$/../../tools/./maven", Some(Path::new("/w/a/shop"))), Some(PathBuf::from("/w/tools/maven")));
        assert_eq!(expand("../x", None), Some(PathBuf::from("../x")));
        assert_eq!((expand("$MAVEN_REPOSITORY$/x", None), expand(" ", None)), (None, None));
    }

    #[test]
    fn projects_of_every_version_once_each() {
        let d = tempfile::tempdir().unwrap();
        let at = |n: &str| d.path().join("work").join(n).to_string_lossy().replace('\\', "/");
        for n in ["shop", "tool", "net"] {
            std::fs::create_dir_all(at(n)).unwrap();
        }
        put(d.path(), "work/shop/.idea/.name", "商城\n");
        let entry = |p: &str, t: &str| format!(r#"<entry key="{p}"><value><RecentProjectMetaInfo frameTitle="x"><option name="activationTimestamp" value="{t}" /><option name="projectOpenTimestamp" value="5" /></RecentProjectMetaInfo></value></entry>"#);
        let file = |body: String| format!(r#"<application><component name="RecentProjectsManager"><option name="additionalInfo"><map>{body}</map></option></component></application>"#);
        put(d.path(), "ide/IntelliJIdea2024.3/options/recentProjects.xml", &file(entry(&at("shop"), "300") + &entry(&at("gone"), "100")));
        put(d.path(), "ide/PyCharm2026.1/options/recentProjects.xml", &file(entry(&at("shop"), "200") + &entry(&at("tool"), "400") + &entry("$UNKNOWN$/x", "900")));
        put(d.path(), "ide/Rider2025.2/options/recentSolutions.xml", &file(entry(&format!("{}/net.sln", at("net")), "50")));
        put(d.path(), "ide/WebStorm2019.3/options/recentProjects.xml", &format!(r#"<application><component name="RecentProjectsManager"><option name="recentPaths"><list><option value="{}" /><option value="{}" /></list></option></component></application>"#, at("web"), at("tool")));
        put(d.path(), "ide/GoLand2025.1/options/recentProjects.xml", "<broken");
        let v = projects(&all(&d.path().join("ide")));
        let short: Vec<_> = v.iter().map(|r| (r.name.as_str(), r.ide.as_str(), r.opened, r.exists)).collect();
        assert_eq!(short, [("tool", "PyCharm", 400, true), ("商城", "IDEA", 300, true), ("gone", "IDEA", 100, false), ("net", "Rider", 50, true), ("web", "WebStorm", 0, false)]);
    }

    /// 造一个样子足够像的 Python：版本由目录里的 pyvenv.cfg 给出。
    fn python(d: &Path, name: &str) -> PathBuf {
        let bin = if cfg!(windows) { "Scripts" } else { "bin" };
        put(d, &format!("{name}/{bin}/{}", exe("python")), "");
        put(d, &format!("{name}/pyvenv.cfg"), "version = 3.11.4\n");
        d.join(name).join(bin).join(exe("python"))
    }

    #[test]
    fn settings_of_a_project() {
        let tmp = tempfile::tempdir().unwrap();
        // macOS 的临时目录本身是个链接，程序给出的是真实位置。
        let real = crate::modules::project::roots::real_path(tmp.path());
        let d = real.as_path();
        let p = d.join("shop");
        let slash = |p: &Path| p.to_string_lossy().replace('\\', "/");
        put(d, &format!("jdk17/bin/{}", exe("java")), "");
        put(d, &format!("jdk17/bin/{}", exe("javac")), "");
        let (py, other) = (python(d, "env-a"), python(d, "env-b"));
        put(d, "ide/IntelliJIdea2026.1/options/jdk.table.xml", &format!(
            r#"<application><component name="ProjectJdkTable">
              <jdk version="2"><name value="17" /><type value="JavaSDK" /><homePath value="{}" /></jdk>
              <jdk version="2"><name value="21" /><type value="JavaSDK" /><homePath value="/nowhere/jdk21" /></jdk>
              <jdk version="2"><name value="Python A" /><type value="Python SDK" /><homePath value="{}" /></jdk>
              <jdk version="2"><name value="Python B" /><type value="Python SDK" /><homePath value="{}" /></jdk>
              <jdk version="2"><name value="k" /><type value="KotlinSDK" /><homePath value="" /></jdk></component></application>"#,
            slash(&d.join("jdk17")), slash(&py), slash(&other)));
        put(&p, ".idea/misc.xml", r#"<project><component name="ProjectRootManager" version="2" languageLevel="JDK_17" project-jdk-name="17" project-jdk-type="JavaSDK" /></project>"#);
        put(&p, ".idea/modules.xml", r#"<project><component name="ProjectModuleManager"><modules><module fileurl="x" filepath="$PROJECT_DIR$/a/a.iml" /><module filepath="$PROJECT_DIR$/b/b.iml" /></modules></component></project>"#);
        put(&p, "a/a.iml", r#"<module><component name="NewModuleRootManager"><orderEntry type="jdk" jdkName="Python A" jdkType="Python SDK" /></component></module>"#);
        put(&p, "b/b.iml", r#"<module><component name="FacetManager"><facet type="Python" name="Python"><configuration sdkName="Python B" /></facet></component><component name="NewModuleRootManager"><orderEntry type="inheritedJdk" /></component></module>"#);
        put(d, "conf/settings.xml", "<settings/>");
        std::fs::create_dir_all(d.join("repo")).unwrap();
        put(&p, ".idea/workspace.xml", &format!(
            r#"<project version="4"><component name="MavenImportPreferences"><option name="generalSettings"><MavenGeneralSettings>
              <option name="customMavenHome" value="{0}/nowhere/maven" /><option name="mavenHomeTypeForPersistence" value="CUSTOM" />
              <option name="localRepository" value="{0}/repo" /><option name="userSettingsFile" value="{0}/conf/settings.xml" /></MavenGeneralSettings></option></component>
              <component name="PropertiesComponent"><![CDATA[{{"keyToString": {{"nodejs_interpreter_path": "node"}}}}]]></component>
              <component name="RunManager" selected="Spring Boot.后端.v2"></component></project>"#,
            slash(d)));
        let s = Setup::read(&p, table(&all(&d.join("ide"))));
        let clean = |x: &str| Some(sdk::detect::clean(&d.join(x)));
        assert_eq!(s.sdks.iter().map(|c| (c.kind, c.name.as_str(), c.home.clone())).collect::<Vec<_>>()[..2], [(Kind::Java, "17", clean("jdk17")), (Kind::Python, "Python A", clean("env-a"))]);
        // 指定了位置却不在的，如实说找不到；写着 “node” 这类代号的不算指定。
        assert_eq!(s.sdks[2..].iter().map(|c| (c.kind, c.home.is_none())).collect::<Vec<_>>(), [(Kind::Maven, true)]);
        assert_eq!(s.of_module("b", Kind::Python), clean("env-b"));
        assert_eq!(s.by_name(Kind::Java, "21"), None);
        assert_eq!(s.locate(Kind::Python, &slash(&other)), clean("env-b"));
        assert!(s.is_project(Kind::Java, &d.join("jdk17")) && !s.is_project(Kind::Python, &d.join("env-b")));
        assert_eq!((s.maven.settings.is_some(), s.maven.local_repository.is_some()), (true, true));
        assert_eq!(s.selected.as_deref(), Some("Spring Boot.后端.v2"));
        // 什么都没有的目录。
        let none = Setup::read(&d.join("repo"), vec![]);
        assert!(none.sdks.is_empty() && none.maven == Default::default() && none.selected.is_none());
    }
}
