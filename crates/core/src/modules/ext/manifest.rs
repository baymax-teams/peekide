//! 扩展清单：一份 JSON，只写声明，没有代码。格式与理由见设计文档 31 第九节。
//!
//! 每一块能力各有版本。主程序不认识的那一块跳过并说明，其余照常；列在 `needs` 里的不认识才整个不用。
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

pub const FORMAT: u32 = 1;
const SYSTEM: &str = if cfg!(windows) { "windows" } else if cfg!(target_os = "macos") { "macos" } else { "linux" };
/// 认得的能力与版本。
const PARTS: [(&str, u32); 8] = [("files", 1), ("projects", 1), ("sdks", 1), ("programs", 1), ("runs", 1), ("tests", 1), ("debuggers", 1), ("servers", 1)];
/// 配置里公共的、以及由主程序给出的名字，扩展的字段不能重名：否则能借“启动前任务”之类塞进别的命令。
const RESERVED: [&str; 23] = [
    "id", "name", "type", "folder", "cwd", "env", "envFile", "inheritEnv", "port", "autoPort", "url", "openUrl", "before", "allowParallel", "terminal", "stopTimeout", "encoding", "temporary", "shell",
    "file", "project", "sdkHome", "out",
];
/// 参数里能用的、不是字段的变量。
const GIVEN: [&str; 4] = ["sdkHome", "cwd", "out", "app"];

/// 给人看的文字：一句话，或按语言分开。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Text {
    Same(String),
    By(BTreeMap<String, String>),
}

/// 各系统可以不同的相对路径。
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum BySystem {
    Same(String),
    By(BTreeMap<String, String>),
}
impl BySystem {
    pub fn here(&self) -> &str {
        match self {
            Self::Same(s) => s,
            Self::By(m) => m.get(SYSTEM).or_else(|| m.get("default")).map_or("", String::as_str),
        }
    }
    fn all(&self) -> Vec<&str> {
        match self {
            Self::Same(s) => vec![s],
            Self::By(m) => m.values().map(String::as_str).collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileKind {
    pub id: String,
    pub name: String,
    #[serde(rename = "match")]
    pub globs: Vec<String>,
    #[serde(default)]
    pub icon: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ProjectKind {
    pub id: String,
    pub name: Text,
    #[serde(default)]
    pub icon: Option<String>,
    /// 说明一个目录是这种项目的文件名。
    pub file: String,
    #[serde(default)]
    pub contains: Option<String>,
    /// 第 1 组是项目名。
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct VersionFrom {
    pub file: String,
    #[serde(default)]
    pub json: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Find {
    pub on_path: Vec<String>,
    pub env: Vec<String>,
    pub dirs: Vec<String>,
    /// 项目里指向 SDK 的位置，相对运行目录。
    pub project: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SdkKind {
    pub id: String,
    pub name: Text,
    #[serde(default)]
    pub icon: Option<String>,
    /// 都存在才算。
    pub proof: Vec<BySystem>,
    #[serde(default)]
    pub version: Vec<VersionFrom>,
    #[serde(default)]
    pub note: Option<VersionFrom>,
    #[serde(default)]
    pub path: Vec<String>,
    #[serde(default)]
    pub find: Find,
    /// 项目文件里写着要用哪个版本。
    #[serde(default)]
    pub declares: Vec<VersionFrom>,
}
impl VersionFrom {
    /// 从 `dir` 下的文件里读出来；`json` 是最外层的一个键。
    pub fn read(&self, dir: &std::path::Path) -> Option<String> {
        let t = std::fs::read_to_string(dir.join(&self.file)).ok()?;
        let v = match &self.json {
            Some(k) => serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok()?[k].as_str()?.to_string(),
            None => t.lines().next()?.to_string(),
        };
        Some(v.trim().to_string()).filter(|v| !v.is_empty())
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Program {
    /// 用哪种 SDK 里的。现在只有这一种来源。
    pub sdk: String,
    pub file: BySystem,
    #[serde(rename = "for")]
    pub purpose: Text,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FieldKind {
    Text,
    File,
    Args,
    Select,
    /// 选项要运行一条命令才知道。
    Choice,
    Sdk,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Field {
    pub key: String,
    pub kind: FieldKind,
    pub label: Text,
    /// 请用户选的时候怎么称呼它；没写就用 `label`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<Text>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    /// 收在“更多选项”里。
    #[serde(default)]
    pub more: bool,
    /// 没填也能存，但运行前要有值：先用上次选的，没有就问。
    #[serde(default)]
    pub ask: bool,
    /// 第一项是默认。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    #[serde(default, skip_serializing)]
    pub from: Option<ChoicesFrom>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sdk: Option<String>,
}

/// 运行一条命令，从它打印的 JSON 数组里取选项。
#[derive(Debug, Clone, Deserialize)]
pub struct ChoicesFrom {
    pub program: String,
    pub args: Vec<String>,
    pub value: String,
    pub text: String,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default = "minute")]
    pub timeout: u64,
}
fn minute() -> u64 {
    60
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum Arg {
    Plain(String),
    /// 这一栏填了（或者是其中之一）才加。
    If {
        #[serde(rename = "if")]
        field: String,
        #[serde(default)]
        is: Vec<String>,
        /// 只在这个系统上：windows、macos、linux。
        #[serde(default)]
        system: Option<String>,
        add: Vec<String>,
    },
    /// 展开一栏参数。
    All { all: String },
    /// 展开 `sets` 里的一段。
    Set { set: String },
}

#[derive(Debug, Clone, Deserialize)]
pub struct Prepare {
    pub file: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Stop {
    /// 先往输入写这个，请它自己退出。
    #[serde(default)]
    pub send: Option<String>,
    /// 它自己退出最多要几秒；没写就按平常的宽限时间。
    #[serde(default)]
    pub within: Option<u32>,
}

/// 运行中的按钮：点了就往程序的输入写一段。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Control {
    pub id: String,
    pub name: Text,
    pub icon: String,
    #[serde(rename = "if", default, skip_serializing)]
    pub field: Option<String>,
    #[serde(default, skip_serializing)]
    pub is: Vec<String>,
    #[serde(skip_serializing)]
    pub send: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Suggest {
    /// 相对项目所在目录；存在才给建议。
    pub file: String,
    pub name: String,
    #[serde(default)]
    pub fields: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Gutter {
    pub files: Vec<String>,
    #[serde(default)]
    pub not: Vec<String>,
    #[serde(skip_serializing)]
    pub line: String,
    #[serde(skip_serializing)]
    pub fields: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Results {
    pub format: String,
    #[serde(skip_serializing)]
    pub file: String,
    /// 重跑其中几个时，名字拼成正则写进哪一栏。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub again: Option<String>,
}

/// 附加到运行中的程序上的调试器：说调试适配器协议（DAP），走标准输入输出。
#[derive(Debug, Clone, Deserialize)]
pub struct Debugger {
    pub id: String,
    pub name: String,
    /// 能在哪些文件里打断点。
    pub files: Vec<String>,
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// 附加时给它的参数。里面的文字可以用 `${address}`、`${cwd}`。
    pub attach: Map<String, Value>,
    #[serde(default)]
    pub exceptions: Exceptions,
}
/// “捕获的”“未捕获的”异常各对应它的哪几个筛选项。
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Exceptions {
    #[serde(default)]
    pub caught: Vec<String>,
    #[serde(default)]
    pub uncaught: Vec<String>,
}

/// 语言服务器：随 SDK 自带，说语言服务器协议（LSP），走标准输入输出。
#[derive(Debug, Clone, Deserialize)]
pub struct LanguageServer {
    pub id: String,
    /// 语言的名字。
    pub name: String,
    /// 程序的名字。
    pub title: String,
    pub files: Vec<String>,
    /// 说明工程结构的文件，变了也要告诉它。
    #[serde(default)]
    pub watch: Vec<String>,
    /// 协议里的 `languageId`。
    pub language: String,
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub options: Value,
    #[serde(default)]
    pub config: Value,
    /// 一句话说明，占多少内存之类。
    pub about: Text,
}

/// 这种运行类型怎样调试：照常启动，多带几个参数让它先停着，再把调试器附加上去。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Debug {
    /// `debuggers` 里的编号。
    #[serde(skip_serializing)]
    pub with: String,
    /// 加在最后的参数。
    #[serde(default, skip_serializing)]
    pub args: Vec<String>,
    /// 从输出里认出地址，第 1 组。
    #[serde(skip_serializing)]
    pub address: String,
    /// 这一栏是这些值时才能调试。
    #[serde(rename = "if", default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    #[serde(default)]
    pub is: Vec<String>,
}

/// 写出去的是界面要用的部分。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunKind {
    #[serde(rename = "type")]
    pub kind: String,
    pub name: Text,
    #[serde(default)]
    pub icon: Option<String>,
    /// 只在这种项目里露面。
    #[serde(default)]
    pub project: Option<String>,
    pub fields: Vec<Field>,
    #[serde(default, skip_serializing)]
    pub sets: BTreeMap<String, Vec<Arg>>,
    #[serde(skip_serializing)]
    pub program: String,
    #[serde(skip_serializing)]
    pub args: Vec<Arg>,
    /// 启动前写好的文件，只能在 `${out}` 里。
    #[serde(default, skip_serializing)]
    pub prepare: Vec<Prepare>,
    #[serde(default)]
    pub summary: Option<String>,
    /// 输出里出现这句话就算就绪，按钮从这时起能点。
    #[serde(default)]
    pub ready: Option<String>,
    #[serde(default, skip_serializing)]
    pub stop: Stop,
    #[serde(default)]
    pub controls: Vec<Control>,
    #[serde(default, skip_serializing)]
    pub suggest: Vec<Suggest>,
    #[serde(default)]
    pub gutter: Vec<Gutter>,
    #[serde(default)]
    pub results: Option<Results>,
    #[serde(default)]
    pub debug: Option<Debug>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TestRule {
    pub files: Vec<String>,
    #[serde(default)]
    pub project: Option<String>,
    /// 用哪一种运行类型。
    pub run: String,
    /// 名字要按正则写进去：字母、数字、空格以外的换成 `.`，也就不用管命令行怎么转义。
    #[serde(default)]
    pub escape: Option<String>,
    /// 整个文件。
    pub whole: Line,
    /// 单独一个测试或一组测试，第 1 组是名字。
    #[serde(default)]
    pub one: Vec<Line>,
}
/// 匹配这一行时，配置里填什么。
#[derive(Debug, Clone, Deserialize)]
pub struct Line {
    pub line: String,
    pub fields: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct Manifest {
    pub id: String,
    pub version: String,
    pub name: String,
    pub description: Text,
    pub files: Vec<FileKind>,
    pub projects: Vec<ProjectKind>,
    pub sdks: Vec<SdkKind>,
    pub programs: BTreeMap<String, Program>,
    pub runs: Vec<RunKind>,
    pub tests: Vec<TestRule>,
    pub debuggers: Vec<Debugger>,
    pub servers: Vec<LanguageServer>,
    /// 这个主程序用不了的部分。
    pub skipped: Vec<String>,
}

#[derive(Deserialize)]
struct Head {
    format: u32,
    id: String,
    version: String,
    name: String,
    description: Text,
    parts: BTreeMap<String, u32>,
    #[serde(default)]
    needs: Vec<String>,
}

pub fn parse(text: &str) -> Result<Manifest, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let h: Head = serde_json::from_value(v.clone()).map_err(|e| e.to_string())?;
    if h.format != FORMAT {
        return Err(format!("format {} is not supported", h.format));
    }
    let known = |p: &str| h.parts.get(p).is_some_and(|n| PARTS.contains(&(p, *n)));
    let skipped: Vec<String> = h.parts.keys().filter(|p| !known(p)).cloned().collect();
    if let Some(p) = h.needs.iter().find(|p| !known(p)) {
        return Err(format!("needs “{p}”, which this version of PeekIDE does not have"));
    }
    let m = Manifest {
        files: part(&v, "files", known("files"))?,
        projects: part(&v, "projects", known("projects"))?,
        sdks: part(&v, "sdks", known("sdks"))?,
        programs: part(&v, "programs", known("programs"))?,
        runs: part(&v, "runs", known("runs"))?,
        tests: part(&v, "tests", known("tests"))?,
        debuggers: part(&v, "debuggers", known("debuggers"))?,
        servers: part(&v, "servers", known("servers"))?,
        id: h.id,
        version: h.version,
        name: h.name,
        description: h.description,
        skipped,
    };
    check(&m)?;
    Ok(m)
}

fn part<T: DeserializeOwned + Default>(v: &Value, name: &str, known: bool) -> Result<T, String> {
    match v.get(name) {
        Some(x) if known => serde_json::from_value(x.clone()).map_err(|e| format!("{name}: {e}")),
        _ => Ok(T::default()),
    }
}

/// 扩展包里和 SDK 里的位置：只能是往下的相对路径。
fn inside(path: &str) -> bool {
    !path.is_empty() && !path.starts_with(['/', '\\', '~']) && !path.contains(':') && !path.contains("${") && path.split(['/', '\\']).all(|s| s != "..")
}

/// 只认 `*`。
pub fn matches(pattern: &str, name: &str) -> bool {
    let mut parts = pattern.split('*');
    let Some(mut rest) = name.strip_prefix(parts.next().unwrap_or_default()) else { return false };
    let mut parts = parts.peekable();
    if parts.peek().is_none() {
        return rest.is_empty();
    }
    while let Some(x) = parts.next() {
        if parts.peek().is_none() {
            return rest.ends_with(x);
        }
        let Some(i) = rest.find(x) else { return false };
        rest = &rest[i + x.len()..];
    }
    true
}

/// 文字里用到的变量名，`${x:默认}` 只取 x。
pub fn variables(s: &str) -> Vec<String> {
    s.split("${").skip(1).filter_map(|r| r.split_once('}')).map(|(n, _)| n.split(':').next().unwrap_or_default().to_string()).collect()
}

fn check(m: &Manifest) -> Result<(), String> {
    let name = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-/".contains(c));
    let regex = |what: &str, s: &str| regex::Regex::new(s).map(drop).map_err(|e| format!("{what}: {e}"));
    let icon = |i: &Option<String>| i.as_deref().is_none_or(inside).then_some(()).ok_or_else(|| "icon must be a path inside the extension".to_string());
    if !name(&m.id) {
        return Err(format!("bad id “{}”", m.id));
    }
    for f in &m.files {
        icon(&f.icon)?;
    }
    for p in &m.projects {
        icon(&p.icon)?;
        if p.file.contains(['/', '\\']) {
            return Err(format!("project {}: file must be a plain name", p.id));
        }
        for r in p.contains.iter().chain(&p.title) {
            regex(&format!("project {}", p.id), r)?;
        }
    }
    for s in &m.sdks {
        icon(&s.icon)?;
        let files = s.proof.iter().flat_map(BySystem::all).chain(s.version.iter().chain(&s.note).chain(&s.declares).map(|v| v.file.as_str())).chain(s.path.iter().map(String::as_str)).chain(s.find.project.iter().map(String::as_str));
        if let Some(f) = files.into_iter().find(|f| !inside(f)) {
            return Err(format!("sdk {}: “{f}” must be a relative path", s.id));
        }
        if s.proof.is_empty() {
            return Err(format!("sdk {}: proof is empty", s.id));
        }
        if let Some(d) = s.find.dirs.iter().find(|d| !(d.starts_with("~/") || d.starts_with("${env:")) || d.contains("..")) {
            return Err(format!("sdk {}: “{d}” must start with ~/ or an environment variable", s.id));
        }
    }
    for (n, p) in &m.programs {
        if !m.sdks.iter().any(|s| s.id == p.sdk) {
            return Err(format!("program {n}: no sdk “{}”", p.sdk));
        }
        if let Some(f) = p.file.all().into_iter().find(|f| !inside(f)) {
            return Err(format!("program {n}: “{f}” must be a relative path"));
        }
    }
    for s in &m.servers {
        if !name(&s.id) || crate::modules::lang::servers::OWN.iter().any(|o| o.id() == s.id) || !m.programs.contains_key(&s.program) || s.args.iter().any(|a| a.contains("${")) {
            return Err(format!("server “{}”: the name is taken, or bad program or args", s.id));
        }
    }
    for d in &m.debuggers {
        if !name(&d.id) || !m.programs.contains_key(&d.program) || d.args.iter().any(|a| a.contains("${")) {
            return Err(format!("debugger “{}”: bad id, program or args", d.id));
        }
        let texts = d.attach.values().filter_map(Value::as_str);
        if let Some(v) = texts.flat_map(variables).find(|v| !["address", "cwd"].contains(&v.as_str())) {
            return Err(format!("debugger {}: unknown variable “{v}”", d.id));
        }
    }
    let mut kinds = BTreeSet::new();
    for r in &m.runs {
        if !name(&r.kind) || !kinds.insert(&r.kind) || crate::modules::run::config::BUILT_IN.contains(&r.kind.as_str()) {
            return Err(format!("run “{}”: the name is taken or not allowed", r.kind));
        }
        icon(&r.icon)?;
        check_run(m, r).map_err(|e| format!("run {}: {e}", r.kind))?;
        for g in &r.gutter {
            regex(&format!("run {}", r.kind), &g.line)?;
        }
    }
    for t in &m.tests {
        let r = m.runs.iter().find(|r| r.kind == t.run).ok_or_else(|| format!("tests: no run “{}”", t.run))?;
        for l in std::iter::once(&t.whole).chain(&t.one) {
            regex("tests", &l.line)?;
            l.fields.iter().try_for_each(|(f, v)| own(r, f, v, &["file", "1"])).map_err(|e| format!("tests: {e}"))?;
        }
        if t.escape.as_deref().is_some_and(|e| e != "regex") {
            return Err("tests: unknown escape".into());
        }
    }
    Ok(())
}

/// 由规则填进配置的内容：只许是这个类型自己声明过的字段。
fn own(r: &RunKind, field: &str, value: &str, given: &[&str]) -> Result<(), String> {
    if !r.fields.iter().any(|f| f.key == field) {
        return Err(format!("“{field}” is not a field of {}", r.kind));
    }
    match variables(value).into_iter().find(|v| !given.contains(&v.as_str())) {
        Some(v) => Err(format!("unknown variable “{v}”")),
        None => Ok(()),
    }
}

fn check_run(m: &Manifest, r: &RunKind) -> Result<(), String> {
    let mut keys = BTreeSet::new();
    for f in &r.fields {
        if RESERVED.contains(&f.key.as_str()) || !f.key.chars().all(|c| c.is_ascii_alphanumeric()) || !keys.insert(f.key.as_str()) {
            return Err(format!("field “{}” is taken or not allowed", f.key));
        }
        match f.kind {
            FieldKind::Select if f.options.is_empty() => return Err(format!("field {}: no options", f.key)),
            FieldKind::Choice => {
                let c = f.from.as_ref().ok_or_else(|| format!("field {}: from is missing", f.key))?;
                if !m.programs.contains_key(&c.program) || c.args.iter().any(|a| a.contains("${")) {
                    return Err(format!("field {}: bad from", f.key));
                }
            }
            FieldKind::Sdk if !m.sdks.iter().any(|s| Some(&s.id) == f.sdk.as_ref()) => return Err(format!("field {}: no such sdk", f.key)),
            _ => {}
        }
    }
    let program = m.programs.get(&r.program).ok_or_else(|| format!("no program “{}”", r.program))?;
    // 用哪一份 SDK 要能选。
    if !r.fields.iter().any(|f| f.kind == FieldKind::Sdk && f.sdk.as_ref() == Some(&program.sdk)) {
        return Err(format!("a field for the sdk “{}” is missing", program.sdk));
    }
    let field = |k: &str| if keys.contains(k) { Ok(()) } else { Err(format!("“{k}” is not a field")) };
    let text = |s: &str| match variables(s).into_iter().find(|v| !keys.contains(v.as_str()) && !GIVEN.contains(&v.as_str())) {
        Some(v) => Err(format!("unknown variable “{v}”")),
        None => Ok(()),
    };
    for (i, a) in r.sets.values().map(|v| (true, v)).chain([(false, &r.args)]).flat_map(|(i, v)| v.iter().map(move |a| (i, a))) {
        match a {
            Arg::Plain(s) => text(s)?,
            Arg::If { field: f, system, add, .. } => {
                field(f)?;
                if system.as_deref().is_some_and(|s| !["windows", "macos", "linux"].contains(&s)) {
                    return Err("unknown system".into());
                }
                add.iter().try_for_each(|s| text(s))?;
            }
            Arg::All { all } => field(all)?,
            Arg::Set { set } if i || !r.sets.contains_key(set) => return Err(format!("no set “{set}”")),
            Arg::Set { .. } => {}
        }
    }
    for s in r.summary.iter().chain(r.results.iter().map(|x| &x.file)) {
        text(s)?;
    }
    if let Some(p) = r.prepare.iter().find(|p| !p.file.strip_prefix("${out}/").is_some_and(inside)) {
        return Err(format!("prepare: “{}” is not in ${{out}}", p.file));
    }
    if r.results.as_ref().is_some_and(|x| x.format != "dart-json" || !x.file.starts_with("${out}/")) {
        return Err("results: unknown format, or the file is not in ${out}".into());
    }
    if let Some(f) = r.results.as_ref().and_then(|x| x.again.as_ref()) {
        field(f)?;
    }
    for c in &r.controls {
        if let Some(f) = &c.field {
            field(f)?;
        }
    }
    if let Some(d) = &r.debug {
        if !m.debuggers.iter().any(|x| x.id == d.with) || d.args.iter().any(|a| a.contains("${")) {
            return Err(format!("debug: no debugger “{}”, or bad args", d.with));
        }
        d.field.iter().try_for_each(|f| field(f))?;
        if regex::Regex::new(&d.address).map_err(|e| format!("debug: {e}"))?.captures_len() < 2 {
            return Err("debug: address needs a group".into());
        }
    }
    for s in &r.suggest {
        if !inside(&s.file) || variables(&s.name).iter().any(|v| v != "project") {
            return Err(format!("suggest: bad file or name “{}”", s.file));
        }
        s.fields.iter().try_for_each(|(f, v)| own(r, f, v, &[]))?;
    }
    for g in &r.gutter {
        g.fields.iter().try_for_each(|(f, v)| own(r, f, v, &["file"]))?;
    }
    Ok(())
}

impl RunKind {
    /// 一栏的值；`select` 没填时是第一项。
    pub fn value<'a>(&'a self, fields: &'a Map<String, Value>, key: &str) -> &'a str {
        let given = fields.get(key).and_then(Value::as_str).map(str::trim).unwrap_or_default();
        if !given.is_empty() {
            return given;
        }
        self.fields.iter().find(|f| f.key == key).and_then(|f| f.options.first()).map_or("", String::as_str)
    }

    /// 按清单拼出参数。每一项都是单独的参数，不经过命令行解释。
    pub fn arguments(&self, fields: &Map<String, Value>, given: &BTreeMap<&str, String>) -> Vec<String> {
        let mut out = vec![];
        self.expand(&self.args, fields, given, &mut out);
        out
    }

    fn expand(&self, args: &[Arg], fields: &Map<String, Value>, given: &BTreeMap<&str, String>, out: &mut Vec<String>) {
        for a in args {
            match a {
                Arg::Plain(s) => out.push(self.fill(s, fields, given)),
                Arg::If { field, is, system, add } => {
                    if system.as_deref().is_none_or(|s| s == SYSTEM) && self.holds(field, is, fields) {
                        out.extend(add.iter().map(|s| self.fill(s, fields, given)));
                    }
                }
                Arg::All { all } => out.extend(fields.get(all).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string)),
                Arg::Set { set } => self.expand(self.sets.get(set).map_or(&[][..], Vec::as_slice), fields, given, out),
            }
        }
    }

    pub fn holds(&self, field: &str, is: &[String], fields: &Map<String, Value>) -> bool {
        let v = self.value(fields, field);
        if is.is_empty() { !v.is_empty() } else { is.iter().any(|x| x == v) }
    }

    /// 填上变量；换进去的内容不会再展开一遍。
    pub fn fill(&self, s: &str, fields: &Map<String, Value>, given: &BTreeMap<&str, String>) -> String {
        fill(s, |n| given.get(n).cloned().or_else(|| Some(self.value(fields, n).to_string())))
    }
}

/// `${名字}`、`${名字:默认}`。`get` 给出空串时用默认；不认得的原样留着。
pub fn fill(s: &str, get: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some((before, after)) = rest.split_once("${") {
        out.push_str(before);
        let Some((name, tail)) = after.split_once('}') else {
            out.push_str("${");
            rest = after;
            continue;
        };
        let (n, default) = name.split_once(':').unwrap_or((name, ""));
        match get(n) {
            Some(v) => out.push_str(if v.is_empty() { default } else { &v }),
            None => out.push_str(&format!("${{{name}}}")),
        }
        rest = tail;
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn with(change: impl FnOnce(&mut Value)) -> Result<Manifest, String> {
        let mut v = json!({
            "format": 1, "id": "someone.zig", "version": "1", "name": "Zig", "description": "x",
            "parts": {"projects": 1, "sdks": 1, "programs": 1, "runs": 1, "tests": 1}, "needs": ["runs"],
            "projects": [{"id": "zig", "name": "Zig", "file": "build.zig"}],
            "sdks": [{"id": "zig", "name": "Zig", "proof": ["zig"]}],
            "programs": {"zig": {"sdk": "zig", "file": "zig", "for": "x"}},
            "runs": [{"type": "someone.zig/run", "name": "Zig", "program": "zig", "fields": [
                {"key": "target", "kind": "text", "label": "x"}, {"key": "mode", "kind": "select", "label": "x", "options": ["debug", "fast"]},
                {"key": "more", "kind": "args", "label": "x"}, {"key": "sdk", "kind": "sdk", "sdk": "zig", "label": "x"}],
                "sets": {"s": [{"if": "mode", "is": ["fast"], "add": ["-O", "${mode}"]}, {"all": "more"}]},
                "args": ["build", {"set": "s"}, {"if": "target", "add": ["${target}", "${out}/x"]}]}],
            "tests": [{"files": ["*.zig"], "run": "someone.zig/run", "whole": {"line": "x", "fields": {"target": "${file}"}}}]
        });
        change(&mut v);
        parse(&v.to_string())
    }

    #[test]
    fn arguments_follow_the_form() {
        let m = with(|_| {}).unwrap();
        let given = BTreeMap::from([("out", "/tmp/o".to_string())]);
        let args = |v: Value| m.runs[0].arguments(v.as_object().unwrap(), &given);
        assert_eq!(args(json!({})), ["build"]);
        // 换进去的内容仍是一个参数，也不会再展开一遍。
        assert_eq!(args(json!({"target": "a b ${mode}", "mode": "fast", "more": ["--x=1 2", ""]})), ["build", "-O", "fast", "--x=1 2", "a b ${mode}", "/tmp/o/x"]);
        assert_eq!(fill("${a:none} ${b} ${c", |n| (n == "a").then(String::new)), "none ${b} ${c");
    }

    #[test]
    fn a_part_this_version_does_not_know_is_only_left_out() {
        let m = with(|v| v["parts"]["tests"] = 9.into()).unwrap();
        assert_eq!((m.skipped, m.tests.len(), m.runs.len()), (vec!["tests".to_string()], 0, 1));
        assert!(with(|v| v["parts"]["runs"] = 9.into()).unwrap_err().contains("runs"));
        assert!(with(|v| v["format"] = 2.into()).unwrap_err().contains("format"));
    }

    #[test]
    fn a_manifest_cannot_reach_beyond_what_it_declares() {
        type Change = Box<dyn FnOnce(&mut Value)>;
        let bad: [(&str, Change); 14] = [
            ("not in", Box::new(|v| v["runs"][0]["prepare"] = json!([{"file": "/etc/x", "text": ""}]))),
            ("not in", Box::new(|v| v["runs"][0]["prepare"] = json!([{"file": "${out}/../x", "text": ""}]))),
            ("not a field", Box::new(|v| v["tests"][0]["whole"]["fields"] = json!({"before": "x"}))),
            ("not a field", Box::new(|v| v["runs"][0]["gutter"] = json!([{"files": ["*"], "line": "x", "fields": {"env": "${file}"}}]))),
            ("taken", Box::new(|v| v["runs"][0]["fields"][0]["key"] = "before".into())),
            ("taken", Box::new(|v| v["runs"][0]["type"] = "shell".into())),
            ("unknown variable", Box::new(|v| v["runs"][0]["args"][0] = "${env:SECRET}".into())),
            ("unknown variable", Box::new(|v| v["runs"][0]["args"][0] = "${userHome}".into())),
            ("relative path", Box::new(|v| v["programs"]["zig"]["file"] = "../../evil".into())),
            ("relative path", Box::new(|v| v["programs"]["zig"]["file"] = "C:/evil".into())),
            ("no sdk", Box::new(|v| v["programs"]["zig"]["sdk"] = "other".into())),
            ("must start with", Box::new(|v| v["sdks"][0]["find"] = json!({"dirs": ["/opt/*"]}))),
            ("sdk", Box::new(|v| drop(v["runs"][0]["fields"].as_array_mut().unwrap().pop()))),
            ("regex", Box::new(|v| v["tests"][0]["whole"]["line"] = "(a)\\1".into())),
        ];
        for (what, change) in bad {
            let e = with(change).unwrap_err();
            assert!(e.contains(what), "{what}: {e}");
        }
    }
}
