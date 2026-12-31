//! Maven 面板：工程里有哪些模块、Profile、插件，以及某个模块的依赖树。只读 pom.xml，不展开父 pom 与变量之外的写法。
use super::build::{maven_command, Context};
use super::config::Config;
use crate::engine::{Engine, Project};
use crate::error::{Result, RpcError, RpcResult};
use crate::modules::files::index;
use crate::proc::{self, Output};
use crate::{rpc, util};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
struct Module {
    /// 相对项目目录，`/` 分隔；项目目录自身为空串。
    dir: String,
    artifact_id: String,
    group_id: String,
    version: String,
    packaging: String,
    /// 把它列为 `<module>` 的上级；顶层工程为空。
    #[serde(skip_serializing_if = "Option::is_none")]
    parent: Option<String>,
    profiles: Vec<String>,
    /// pom 里写到的插件，去掉常见的前后缀。
    plugins: Vec<String>,
}
#[derive(Serialize)]
struct Overview {
    modules: Vec<Module>,
    /// 用户 settings.xml 里的 Profile。
    profiles: Vec<String>,
}

#[derive(Debug, Serialize, PartialEq)]
struct Dependency {
    group: String,
    artifact: String,
    version: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    scope: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    optional: bool,
    /// 没有生效的原因：`duplicate`、`conflict`、`cycle`。
    #[serde(skip_serializing_if = "Option::is_none")]
    omitted: Option<String>,
    /// 与哪个版本冲突，或被依赖管理改成了什么之前的版本。
    #[serde(skip_serializing_if = "Option::is_none")]
    other: Option<String>,
    children: Vec<Dependency>,
}

#[derive(Deserialize)]
struct ProjectArgs {
    project: String,
}
#[derive(Deserialize)]
struct TreeArgs {
    project: String,
    dir: String,
    #[serde(default)]
    profiles: Vec<String>,
    #[serde(default)]
    offline: bool,
}

/// 这个项目专用的 settings 文件与本地仓库；没写就按 Maven 自己的规矩。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Files {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settings: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_repository: Option<String>,
}
fn files_at(p: &Project) -> std::path::PathBuf {
    p.data_dir.join("maven.json")
}
pub fn files(p: &Project) -> Result<Files> {
    Ok(crate::util::read_json(&files_at(p))?.unwrap_or_default())
}
/// 从别处带来的；已经设过的那一项不动。返回这次真正带来的。
pub fn adopt(p: &Project, new: &Files) -> Result<Files> {
    let mut f = files(p)?;
    let mut took = Files::default();
    for (own, new, took) in [(&mut f.settings, &new.settings, &mut took.settings), (&mut f.local_repository, &new.local_repository, &mut took.local_repository)] {
        if own.is_none() && new.is_some() {
            *own = new.clone();
            *took = new.clone();
        }
    }
    if took != Files::default() {
        crate::util::write_atomic(&files_at(p), &serde_json::to_vec_pretty(&f)?)?;
    }
    Ok(took)
}
/// 命令里没有另外指定时补上。
pub fn with_files(p: &Project, args: &mut Vec<OsString>) -> Result<()> {
    let own = more(&files(p)?, args);
    args.splice(0..0, own);
    Ok(())
}
fn more(f: &Files, args: &[OsString]) -> Vec<OsString> {
    let given = |f: fn(&str) -> bool| args.iter().any(|a| f(&a.to_string_lossy()));
    let mut out: Vec<OsString> = vec![];
    if let Some(s) = f.settings.as_ref().filter(|_| !given(|a| a == "-s" || a.starts_with("--settings"))) {
        out.extend(["-s".into(), s.into()]);
    }
    if let Some(r) = f.local_repository.as_ref().filter(|_| !given(|a| a.starts_with("-Dmaven.repo.local="))) {
        out.push(format!("-Dmaven.repo.local={r}").into());
    }
    out
}

/// “Maven”窗口里的选项。Profile 与离线不只用于从窗口里运行的目标，启动 Java 程序之前的编译、自己没写 Profile 的配置也跟着它。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Options {
    pub profiles: Vec<String>,
    pub skip_tests: bool,
    pub offline: bool,
    pub also_make: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self { profiles: vec![], skip_tests: false, offline: false, also_make: true }
    }
}
fn options_at(p: &Project) -> std::path::PathBuf {
    p.data_dir.join("maven-options.json")
}
/// 没有选过时为 None。
fn chosen(p: &Project) -> Result<Option<Options>> {
    crate::util::read_json(&options_at(p))
}
pub fn options(p: &Project) -> Result<Options> {
    Ok(chosen(p)?.unwrap_or_default())
}

pub async fn dispatch(eng: &Arc<Engine>, cmd: &str, a: Value) -> RpcResult {
    match cmd {
        "maven.options" => rpc::ok(chosen(&*eng.project(&rpc::args::<ProjectArgs>(a)?.project)?)?),
        "maven.setOptions" => {
            #[derive(Deserialize)]
            struct A {
                project: String,
                options: Options,
            }
            let a: A = rpc::args(a)?;
            util::write_atomic(&options_at(&*eng.project(&a.project)?), &serde_json::to_vec_pretty(&a.options)?)?;
            Ok(Value::Null)
        }
        "maven.files" => rpc::ok(files(&*eng.project(&rpc::args::<ProjectArgs>(a)?.project)?)?),
        "maven.setFiles" => {
            #[derive(Deserialize)]
            struct A {
                project: String,
                files: Files,
            }
            let a: A = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            let keep = |v: Option<String>| v.map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
            util::write_atomic(&files_at(&p), &serde_json::to_vec_pretty(&Files { settings: keep(a.files.settings), local_repository: keep(a.files.local_repository) })?)?;
            Ok(Value::Null)
        }
        "maven.projects" => {
            let p = eng.project(&rpc::args::<ProjectArgs>(a)?.project)?;
            rpc::ok(tokio::task::spawn_blocking(move || overview(&p)).await.map_err(|e| RpcError::internal(e.to_string()))?)
        }
        "maven.dependencies" => {
            let a: TreeArgs = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            rpc::ok(dependencies(eng, &p, a).await?)
        }
        _ => rpc::unknown(cmd),
    }
}

/// `spring-boot-maven-plugin` → `spring-boot`，与命令行里的前缀一致。
fn prefix(artifact: &str) -> String {
    artifact.strip_suffix("-maven-plugin").or_else(|| artifact.strip_prefix("maven-").and_then(|a| a.strip_suffix("-plugin"))).unwrap_or(artifact).to_string()
}

struct Pom {
    module: Module,
    children: Vec<String>,
}

fn parse(text: &str) -> Option<Pom> {
    let doc = roxmltree::Document::parse(text.trim_start_matches('\u{feff}')).ok()?;
    let root = doc.root_element();
    if root.tag_name().name() != "project" {
        return None;
    }
    let child = |n: roxmltree::Node, k: &str| n.children().find(|c| c.tag_name().name() == k).and_then(|c| c.text()).map(|t| t.trim().to_string());
    let parent = root.children().find(|c| c.tag_name().name() == "parent");
    let of = |k: &str| child(root, k).or_else(|| parent.and_then(|p| child(p, k))).unwrap_or_default();
    // `${revision}` 之类先在本 pom 的 properties 里找。
    let props: BTreeMap<String, String> = root.children().filter(|c| c.tag_name().name() == "properties").flat_map(|p| p.children()).filter(|c| c.is_element()).map(|c| (c.tag_name().name().to_string(), c.text().unwrap_or_default().trim().to_string())).collect();
    let resolve = |v: String| v.strip_prefix("${").and_then(|k| k.strip_suffix('}')).and_then(|k| props.get(k).cloned()).unwrap_or(v);
    let named = |tag: &str| root.descendants().filter(|n| n.tag_name().name() == tag).collect::<Vec<_>>();
    let profiles = named("profile").into_iter().filter_map(|n| child(n, "id")).collect::<BTreeSet<_>>();
    let plugins = named("plugin").into_iter().filter_map(|n| child(n, "artifactId")).map(|a| prefix(&a)).collect::<BTreeSet<_>>();
    let children = named("module").into_iter().filter_map(|n| n.text()).map(|t| t.trim().trim_end_matches('/').to_string()).filter(|t| !t.is_empty()).collect();
    Some(Pom {
        module: Module {
            dir: String::new(),
            artifact_id: child(root, "artifactId").unwrap_or_default(),
            group_id: resolve(of("groupId")),
            version: resolve(of("version")),
            packaging: child(root, "packaging").unwrap_or_else(|| "jar".into()),
            parent: None,
            profiles: profiles.into_iter().collect(),
            plugins: plugins.into_iter().collect(),
        },
        children,
    })
}

/// 去掉 `.`、`..`，`/` 分隔。
fn tidy(base: &str, rel: &str) -> String {
    let mut out: Vec<&str> = base.split('/').filter(|s| !s.is_empty()).collect();
    for s in rel.split(['/', '\\']) {
        match s {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            s => out.push(s),
        }
    }
    out.join("/")
}

fn overview(p: &Project) -> Overview {
    // 比界面收到变化后的等待短，新加的 pom.xml 才能马上看到。
    let i = index::files(p, Duration::from_secs(1));
    let mut found: BTreeMap<String, Pom> = BTreeMap::new();
    for f in i.named("pom.xml").filter(|f| f.starts_with(&p.path)) {
        let dir = f.parent().and_then(|d| d.strip_prefix(&p.path).ok()).map(|d| d.to_string_lossy().replace('\\', "/")).unwrap_or_default();
        if let Some(pom) = std::fs::read(f).ok().and_then(|b| parse(&util::decode_text(&b).text)) {
            found.insert(dir, pom);
        }
    }
    let mut parents: BTreeMap<String, String> = BTreeMap::new();
    for (dir, pom) in &found {
        for c in &pom.children {
            // `<module>` 也可以直接写到 pom 文件。
            let at = tidy(dir, c.strip_suffix("pom.xml").unwrap_or(c));
            if at != *dir && found.contains_key(&at) {
                parents.entry(at).or_insert_with(|| dir.clone());
            }
        }
    }
    let modules = found.into_iter().map(|(dir, pom)| Module { parent: parents.get(&dir).cloned(), dir, ..pom.module }).collect();
    let own = files(p).ok().and_then(|f| f.settings).map(std::path::PathBuf::from);
    let settings = own.or_else(|| Some(dirs::home_dir()?.join(".m2").join("settings.xml"))).and_then(|f| std::fs::read_to_string(f).ok());
    let profiles = settings.as_deref().and_then(|t| roxmltree::Document::parse(t).ok()).map(|d| {
        d.root_element().children().filter(|c| c.tag_name().name() == "profiles").flat_map(|c| c.children()).filter_map(|c| c.children().find(|x| x.tag_name().name() == "id")?.text().map(|t| t.trim().to_string())).collect()
    });
    Overview { modules, profiles: profiles.unwrap_or_default() }
}

/// 模块所属的最上层工程目录。
fn root_of<'a>(modules: &'a [Module], dir: &'a str) -> &'a str {
    let mut at = dir;
    // 互相引用的写法不合法，但不能因此转个不停。
    for _ in 0..modules.len() {
        match modules.iter().find(|m| m.dir == at).and_then(|m| m.parent.as_deref()) {
            Some(p) => at = p,
            None => break,
        }
    }
    at
}

async fn dependencies(eng: &Arc<Engine>, p: &Arc<Project>, a: TreeArgs) -> Result<Vec<Dependency>> {
    let cancel = crate::task::current().cancel;
    let q = p.clone();
    let all = tokio::task::spawn_blocking(move || overview(&q)).await.map_err(|e| RpcError::internal(e.to_string()))?.modules;
    let me = all.iter().find(|m| m.dir == a.dir).ok_or_else(|| RpcError::not_found("No such Maven module"))?;
    let root = root_of(&all, &a.dir).to_string();
    let base = p.path.join(&root);
    let rel = if root.is_empty() { a.dir.clone() } else { a.dir.strip_prefix(&root).unwrap_or_default().trim_start_matches('/').to_string() };
    let config: Config = serde_json::from_value(json!({"name": "dependencies", "type": "maven", "goals": ["dependency:tree"], "cwd": base}))?;
    let mut ctx = Context::new(eng, p, &config, None, None)?;
    let file = ctx.tmp_file(&format!("tree-{}.txt", util::random_id()))?;
    let mut args: Vec<OsString> = vec!["-B".into()];
    if a.offline {
        args.push("-o".into());
    }
    if !a.profiles.is_empty() {
        args.extend(["-P".into(), a.profiles.join(",").into()]);
    }
    if !rel.is_empty() {
        args.extend(["-pl".into(), rel.into()]);
        // 同一工程里的其他模块可能没有安装过，要一起编译才找得到。
        if all.iter().any(|m| m.parent.is_some()) {
            args.push("-am".into());
        }
    }
    args.extend(["compile".into(), "dependency:tree".into(), "-Dverbose".into(), "-DoutputType=text".into(), "-DappendOutput=true".into(), format!("-DoutputFile={}", file.display()).into()]);
    let cmd = maven_command(&mut ctx, &None, &None, &[], args).await?;
    let out = Arc::new(Output::default());
    let run = proc::spawn(cmd.spec(), out.clone(), &eng.helper.exe)?;
    let exit = tokio::select! {
        e = run.wait() => e,
        _ = cancel.cancelled() => {
            run.kill();
            run.wait().await;
            let _ = std::fs::remove_file(&file);
            return Err(RpcError::canceled());
        }
    };
    let bytes = std::fs::read(&file).unwrap_or_default();
    let _ = std::fs::remove_file(&file);
    let text = util::decode_text(&bytes).text;
    let trees = parse_tree(&text);
    // 各模块依次写进同一个文件，挑出要看的那个。
    match trees.into_iter().find(|t| t.artifact == me.artifact_id) {
        Some(t) if exit.code == Some(0) => Ok(t.children),
        _ => Err(RpcError::new("mavenFailed", errors(&out.text()))),
    }
}

/// Maven 输出里真正说明原因的几行。
fn errors(text: &str) -> String {
    let plain = strip_ansi(text);
    let lines: Vec<&str> = plain.lines().filter_map(|l| l.trim().strip_prefix("[ERROR]")).map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("->") && !l.starts_with("To see the full") && !l.starts_with("Re-run") && !l.starts_with("For more information")).take(6).collect();
    if lines.is_empty() { plain.lines().rev().filter(|l| !l.trim().is_empty()).take(6).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n") } else { lines.join("\n") }
}

pub(super) fn strip_ansi(s: &str) -> String {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\x1b\[[0-9;]*[A-Za-z]").unwrap());
    RE.replace_all(s, "").into_owned()
}

/// `dependency:tree` 的文字输出。每一层缩进三个字符：`+- `、`\- `、`|  `。
fn parse_tree(text: &str) -> Vec<Dependency> {
    let mut flat: Vec<(usize, Dependency)> = vec![];
    for line in text.lines() {
        let depth = line.chars().take_while(|c| "+-\\| ".contains(*c)).count();
        if let Some(d) = parse_line(line[depth..].trim()) {
            flat.push((depth / 3, d));
        }
    }
    // 从后往前收拢：每一项的子项都已经完整。
    let mut stack: Vec<(usize, Vec<Dependency>)> = vec![];
    for (depth, mut d) in flat.into_iter().rev() {
        while stack.last().is_some_and(|s| s.0 > depth) {
            let mut c = stack.pop().unwrap().1;
            c.reverse();
            d.children.extend(c);
        }
        match stack.last_mut() {
            Some(s) if s.0 == depth => s.1.push(d),
            _ => stack.push((depth, vec![d])),
        }
    }
    let mut out = stack.pop().map(|s| s.1).unwrap_or_default();
    out.reverse();
    out
}

/// `g:a:jar[:classifier]:v[:scope]`，未生效的写在括号里并带原因。
fn parse_line(line: &str) -> Option<Dependency> {
    let mut omitted = None;
    let mut other = None;
    let mut s = line.to_string();
    if let Some(inner) = line.strip_prefix('(').and_then(|l| l.strip_suffix(')')) {
        let (head, why) = inner.split_once(" - ").unwrap_or((inner, ""));
        omitted = ["duplicate", "conflict", "cycle"].into_iter().find(|k| why.contains(k)).map(str::to_string);
        other = why.split_once("conflict with ").map(|(_, v)| v.split([';', ' ', ')']).next().unwrap_or(v).to_string());
        s = head.to_string();
    }
    let optional = s.contains("(optional");
    if let Some((_, v)) = s.split_once("version managed from ") {
        other = other.or_else(|| Some(v.split([';', ')']).next().unwrap_or(v).trim().to_string()));
    }
    let coords = s.split([' ', '(']).next().unwrap_or(&s);
    let p: Vec<&str> = coords.split(':').collect();
    let (version, scope) = match p.len() {
        4 => (p[3], ""),
        5 => (p[3], p[4]),
        6 => (p[4], p[5]),
        _ => return None,
    };
    Some(Dependency { group: p[0].into(), artifact: p[1].into(), kind: p[2].into(), version: version.into(), scope: scope.into(), optional, omitted, other, children: vec![] })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_poms() {
        let p = parse("\u{feff}<project xmlns=\"http://maven.apache.org/POM/4.0.0\"><parent><groupId>com.shop</groupId><version>1.2</version></parent><artifactId>api</artifactId><properties><revision>9</revision></properties><modules><module> core/ </module></modules><build><plugins><plugin><artifactId>spring-boot-maven-plugin</artifactId></plugin><plugin><artifactId>maven-surefire-plugin</artifactId></plugin></plugins></build><profiles><profile><id>dev</id></profile></profiles></project>").unwrap();
        let m = &p.module;
        assert_eq!((&*m.artifact_id, &*m.group_id, &*m.version, &*m.packaging), ("api", "com.shop", "1.2", "jar"));
        assert_eq!((&m.profiles, &m.plugins, &p.children), (&vec!["dev".to_string()], &vec!["spring-boot".to_string(), "surefire".to_string()], &vec!["core".to_string()]));
        assert_eq!(parse("<project><version>${revision}</version><properties><revision>9</revision></properties></project>").unwrap().module.version, "9");
        assert!(parse("<x/>").is_none() && parse("<project>").is_none());
        assert_eq!(tidy("a/b", "../c/./d"), "a/c/d");
    }

    #[test]
    fn reads_dependency_trees() {
        let t = "com.shop:api:jar:1.0\n+- org.a:x:jar:1.0:compile\n|  +- org.b:y:jar:linux:2.0:runtime (optional)\n|  \\- (org.c:z:jar:3.0:compile - omitted for conflict with 3.1)\n\\- org.c:z:jar:3.1:compile (version managed from 3.0)\n   \\- org.d:w:jar:1:test\ncom.shop:web:war:1.0\n";
        let v = parse_tree(t);
        assert_eq!(v.iter().map(|d| &*d.artifact).collect::<Vec<_>>(), ["api", "web"]);
        let api = &v[0].children;
        assert_eq!(api.iter().map(|d| &*d.artifact).collect::<Vec<_>>(), ["x", "z"]);
        assert_eq!(api[0].children.iter().map(|d| (&*d.artifact, &*d.version, &*d.scope, d.optional)).collect::<Vec<_>>(), [("y", "2.0", "runtime", true), ("z", "3.0", "compile", false)]);
        assert_eq!((api[0].children[1].omitted.as_deref(), api[0].children[1].other.as_deref()), (Some("conflict"), Some("3.1")));
        assert_eq!((api[1].other.as_deref(), &*api[1].children[0].scope), (Some("3.0"), "test"));
    }

    #[test]
    fn project_files_give_way_to_explicit_ones() {
        let f = Files { settings: Some("/s.xml".into()), local_repository: Some("/repo".into()) };
        let run = |a: &[&str]| more(&f, &a.iter().map(OsString::from).collect::<Vec<_>>()).into_iter().map(|x| x.into_string().unwrap()).collect::<Vec<_>>();
        assert_eq!(run(&["-DskipTests", "package"]), ["-s", "/s.xml", "-Dmaven.repo.local=/repo"]);
        assert_eq!(run(&["-s", "x.xml", "-Dmaven.repo.local=y"]), Vec::<String>::new());
        assert!(more(&Files::default(), &[]).is_empty());
    }

    #[test]
    fn picks_error_lines() {
        assert_eq!(errors("[INFO] x\n\u{1b}[1;31m[ERROR]\u{1b}[m boom\n[ERROR] \n[ERROR] Re-run Maven\n"), "boom");
        assert_eq!(errors("a\n\nb\n"), "a\nb");
    }
}
