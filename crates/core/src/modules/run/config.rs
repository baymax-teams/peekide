//! 运行配置的数据结构与存储。
//!
//! 个人配置存在应用数据目录，只有自己看得到；勾选“存到项目”的写进 `.peekide/launch.json`，
//! 是否提交由用户决定。两处同名时以个人的为准，这样可以只改自己的端口或参数而不动团队那份。
use crate::engine::Project;
use crate::error::{Result, RpcError};
use crate::util;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;

pub const SHARED_FILE: &str = ".peekide/launch.json";
const SHARED_ID: &str = "shared:";

fn yes() -> bool {
    true
}
fn is_true(b: &bool) -> bool {
    *b
}
fn is_false(b: &bool) -> bool {
    !*b
}
fn blank(s: &Option<String>) -> bool {
    s.as_deref().is_none_or(|s| s.trim().is_empty())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "blank")]
    pub folder: Option<String>,
    #[serde(flatten)]
    pub target: Target,
    /// 相对项目目录；缺省为项目目录。
    #[serde(default, skip_serializing_if = "blank")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env_file: Vec<String>,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub inherit_env: bool,
    /// 程序监听的端口；能连上时状态变为“就绪”。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// 端口被占用时换一个空闲的，通过 `${port}` 与环境变量 PORT 告诉程序。
    #[serde(default, skip_serializing_if = "is_false")]
    pub auto_port: bool,
    #[serde(default, skip_serializing_if = "blank")]
    pub url: Option<String>,
    /// 就绪后用浏览器打开 url。
    #[serde(default, skip_serializing_if = "is_false")]
    pub open_url: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub before: Vec<Step>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub allow_parallel: bool,
    /// 在伪终端里运行：程序会显示颜色与进度条，也能接受交互输入。
    #[serde(default, skip_serializing_if = "is_false")]
    pub terminal: bool,
    /// 停止时给程序自行退出的秒数。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_timeout: Option<u32>,
    #[serde(default, skip_serializing_if = "blank")]
    pub encoding: Option<String>,
    /// 从文件里直接运行时自动留下的，数量有限，旧的会让位。
    #[serde(default, skip_serializing_if = "is_false")]
    pub temporary: bool,
}

/// 启动前任务。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Step {
    Config { config: String },
    Command { command: String },
}

/// 主程序自己会做的类型。
pub const BUILT_IN: [&str; 11] = ["java", "jar", "maven", "gradle", "npm", "node", "python", "go", "cargo", "shell", "compound"];

/// 读写都经过下面手写的 `Serialize`、`Deserialize`：派生的那份只认内置的类型。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self", tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Target {
    /// 其余类型由扩展的清单说明。没有对应的扩展时也原样留着，不能丢内容，也不能被同名的盖掉。
    #[serde(skip)]
    Declared { kind: String, fields: Map<String, Value> },
    Java {
        /// 完整类名；以 `.java` 结尾时按单个源文件运行（JDK 11 起）。
        #[serde(default)]
        main_class: String,
        /// 所在模块的目录，相对项目目录。
        #[serde(default, skip_serializing_if = "blank")]
        module: Option<String>,
        #[serde(default, skip_serializing_if = "blank")]
        sdk: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        vm_args: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        args: Vec<String>,
        /// Spring 的激活 profile。
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        profiles: Vec<String>,
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        utf8: bool,
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        build: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        include_provided: bool,
    },
    Jar {
        #[serde(default)]
        jar: String,
        #[serde(default, skip_serializing_if = "blank")]
        sdk: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        vm_args: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        args: Vec<String>,
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        utf8: bool,
    },
    Maven {
        #[serde(default)]
        goals: Vec<String>,
        #[serde(default, skip_serializing_if = "blank")]
        sdk: Option<String>,
        #[serde(default, skip_serializing_if = "blank")]
        maven: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        profiles: Vec<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        skip_tests: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        modules: Vec<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        also_make: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        offline: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        update_snapshots: bool,
        #[serde(default, skip_serializing_if = "blank")]
        threads: Option<String>,
        #[serde(default, skip_serializing_if = "blank")]
        settings: Option<String>,
        #[serde(default, skip_serializing_if = "blank")]
        local_repository: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        vm_args: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        args: Vec<String>,
    },
    Gradle {
        #[serde(default)]
        tasks: Vec<String>,
        #[serde(default, skip_serializing_if = "blank")]
        sdk: Option<String>,
        #[serde(default, skip_serializing_if = "blank")]
        gradle: Option<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        offline: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        args: Vec<String>,
    },
    Npm {
        /// run、install、ci……；缺省为 run。
        #[serde(default, skip_serializing_if = "blank")]
        command: Option<String>,
        #[serde(default, skip_serializing_if = "blank")]
        script: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        args: Vec<String>,
        #[serde(default, skip_serializing_if = "blank")]
        sdk: Option<String>,
        #[serde(default, skip_serializing_if = "blank")]
        node_options: Option<String>,
        /// npm / yarn / pnpm / bun；缺省按锁文件判断。
        #[serde(default, skip_serializing_if = "blank")]
        manager: Option<String>,
    },
    Node {
        #[serde(default)]
        program: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        runtime_args: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        args: Vec<String>,
        #[serde(default, skip_serializing_if = "blank")]
        sdk: Option<String>,
    },
    Python {
        #[serde(default, skip_serializing_if = "blank")]
        program: Option<String>,
        #[serde(default, skip_serializing_if = "blank")]
        module: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        args: Vec<String>,
        #[serde(default, skip_serializing_if = "blank")]
        sdk: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        interpreter_args: Vec<String>,
        /// 把项目目录加进 PYTHONPATH。
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        project_path: bool,
    },
    Go {
        /// `test`，或者空着表示运行。
        #[serde(default, skip_serializing_if = "blank")]
        command: Option<String>,
        /// 包、目录或文件，例如 `./cmd/app`。
        #[serde(default)]
        package: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        build_args: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        args: Vec<String>,
        #[serde(default, skip_serializing_if = "blank")]
        sdk: Option<String>,
    },
    Cargo {
        #[serde(default, skip_serializing_if = "blank")]
        command: Option<String>,
        #[serde(default, skip_serializing_if = "blank")]
        package: Option<String>,
        #[serde(default, skip_serializing_if = "blank")]
        bin: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        features: Vec<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        release: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        cargo_args: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        args: Vec<String>,
        #[serde(default, skip_serializing_if = "blank")]
        sdk: Option<String>,
    },
    Shell {
        #[serde(default)]
        command: String,
        /// cmd / powershell / bash / sh；缺省为系统默认。
        #[serde(default, skip_serializing_if = "blank")]
        shell: Option<String>,
    },
    Compound {
        #[serde(default)]
        configurations: Vec<String>,
        /// 停掉其中一个时全部停止。
        #[serde(default, skip_serializing_if = "is_false")]
        stop_all: bool,
    },
}

impl Serialize for Target {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        let Self::Declared { kind, fields } = self else { return Self::serialize(self, s) };
        use serde::ser::SerializeMap;
        let mut m = s.serialize_map(Some(fields.len() + 1))?;
        m.serialize_entry("type", kind)?;
        for (k, v) in fields {
            m.serialize_entry(k, v)?;
        }
        m.end()
    }
}
impl<'de> Deserialize<'de> for Target {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        use serde::de::Error;
        let mut m = Map::deserialize(d)?;
        match m.get("type") {
            Some(Value::String(t)) if !BUILT_IN.contains(&t.as_str()) => {
                let kind = t.clone();
                m.remove("type");
                Ok(Self::Declared { kind, fields: m })
            }
            _ => Self::deserialize(Value::Object(m)).map_err(D::Error::custom),
        }
    }
}

/// 一项配置以及它存在哪里。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    #[serde(flatten)]
    pub config: Config,
    pub shared: bool,
}

#[derive(Debug, Default)]
pub struct Loaded {
    pub items: Vec<Item>,
    /// 读不懂的条目，逐条说明；不能静默丢掉。
    pub problems: Vec<String>,
}

pub fn personal_file(p: &Project) -> PathBuf {
    p.data_dir.join("run.json")
}
pub fn shared_file(p: &Project) -> PathBuf {
    SHARED_FILE.split('/').fold(p.path.clone(), |d, s| d.join(s))
}

/// 手写的文件里常有注释和多余的逗号；换成空白以保持出错时报告的行列号。
pub fn strip_comments(text: &str) -> String {
    let b: Vec<char> = text.trim_start_matches('\u{feff}').chars().collect();
    let mut out = String::with_capacity(text.len());
    let (mut i, mut quoted) = (0, false);
    while i < b.len() {
        let c = b[i];
        if quoted {
            out.push(c);
            if c == '\\' && i + 1 < b.len() {
                i += 1;
                out.push(b[i]);
            } else if c == '"' {
                quoted = false;
            }
        } else if c == '/' && b.get(i + 1) == Some(&'/') {
            while i < b.len() && b[i] != '\n' {
                i += 1;
            }
            continue;
        } else if c == '/' && b.get(i + 1) == Some(&'*') {
            while i < b.len() && !(b[i] == '*' && b.get(i + 1) == Some(&'/')) {
                if b[i] == '\n' {
                    out.push('\n');
                }
                i += 1;
            }
            i += 2;
            continue;
        } else if c == ',' {
            let next = b[i + 1..].iter().position(|x| !x.is_whitespace()).map(|n| b[i + 1 + n]);
            out.push(if matches!(next, Some('}' | ']')) { ' ' } else { c });
        } else {
            quoted = c == '"';
            out.push(c);
        }
        i += 1;
    }
    out
}

fn read_value(path: &std::path::Path) -> Result<Option<Value>> {
    match std::fs::read_to_string(path) {
        Ok(t) => serde_json::from_str(&strip_comments(&t)).map(Some).map_err(|e| RpcError::new("invalidConfigFile", format!("{}: {e}", path.display())).with(json!({"path": path}))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn parse(v: Option<Value>, file: &str, shared: bool, out: &mut Loaded) {
    let list = v.and_then(|mut v| v.get_mut("configurations").map(Value::take)).and_then(|v| if let Value::Array(a) = v { Some(a) } else { None });
    for (i, v) in list.unwrap_or_default().into_iter().enumerate() {
        let name = v["name"].as_str().map(str::to_string).unwrap_or_else(|| format!("#{}", i + 1));
        match serde_json::from_value::<Config>(v) {
            Ok(mut c) => {
                if shared {
                    c.id = format!("{SHARED_ID}{}", c.name);
                } else if c.id.is_empty() {
                    c.id = util::random_id();
                }
                out.items.push(Item { config: c, shared });
            }
            Err(e) => out.problems.push(format!("{file}: {name}: {e}")),
        }
    }
}

pub fn load(p: &Project) -> Loaded {
    let mut out = Loaded::default();
    for (path, shared) in [(personal_file(p), false), (shared_file(p), true)] {
        let name = if shared { SHARED_FILE.to_string() } else { "run.json".into() };
        match read_value(&path) {
            Ok(v) => parse(v, &name, shared, &mut out),
            Err(e) => out.problems.push(e.message),
        }
    }
    let mine: Vec<String> = out.items.iter().filter(|i| !i.shared).map(|i| i.config.name.clone()).collect();
    out.items.retain(|i| !i.shared || !mine.contains(&i.config.name));
    out
}

pub fn find(p: &Project, id: &str) -> Result<Item> {
    load(p).items.into_iter().find(|i| i.config.id == id).ok_or_else(|| RpcError::not_found(format!("Unknown run configuration {id}")))
}
pub fn by_name(p: &Project, name: &str) -> Result<Item> {
    load(p).items.into_iter().find(|i| i.config.name == name).ok_or_else(|| RpcError::new("noConfig", format!("Run configuration “{name}” not found")).with(json!({"name": name})))
}

/// 改写某个文件里的配置列表，其余内容（以及读不懂的条目）原样保留。
fn rewrite(p: &Project, shared: bool, f: impl FnOnce(&mut Vec<Value>)) -> Result<()> {
    let path = if shared { shared_file(p) } else { personal_file(p) };
    let mut v = read_value(&path)?.filter(Value::is_object).unwrap_or_else(|| json!({"version": 1}));
    let mut list = match v.get_mut("configurations").map(Value::take) {
        Some(Value::Array(a)) => a,
        _ => vec![],
    };
    f(&mut list);
    v["configurations"] = Value::Array(list);
    let mut text = serde_json::to_string_pretty(&v)?;
    text.push('\n');
    util::write_atomic(&path, text.as_bytes())
}

fn is_entry(v: &Value, c: &Config, shared: bool) -> bool {
    if shared { v["name"] == c.name.as_str() } else { v["id"] == c.id.as_str() }
}

/// 新建或修改。`c.id` 为空表示新建；从个人改为共享（或相反）时从原处移走。
pub fn save(p: &Project, mut c: Config, shared: bool) -> Result<Item> {
    c.name = c.name.trim().to_string();
    if c.name.is_empty() {
        return Err(RpcError::invalid("Name is required"));
    }
    let all = load(p).items;
    if all.iter().any(|i| i.config.name == c.name && i.config.id != c.id) {
        return Err(RpcError::new("nameExists", format!("“{}” already exists", c.name)).with(json!({"name": c.name})));
    }
    let old = all.into_iter().find(|i| !c.id.is_empty() && i.config.id == c.id);
    if let Some(o) = old.as_ref().filter(|o| o.shared != shared) {
        rewrite(p, o.shared, |l| l.retain(|v| !is_entry(v, &o.config, o.shared)))?;
    }
    if shared {
        c.id = String::new();
    } else if c.id.is_empty() || c.id.starts_with(SHARED_ID) {
        c.id = util::random_id();
    }
    let v = serde_json::to_value(&c)?;
    rewrite(p, shared, |l| {
        let at = old.as_ref().filter(|o| o.shared == shared).and_then(|o| l.iter().position(|x| is_entry(x, &o.config, shared)));
        match at {
            Some(i) => l[i] = v,
            None => l.push(v),
        }
    })?;
    if shared {
        c.id = format!("{SHARED_ID}{}", c.name);
    }
    Ok(Item { config: c, shared })
}

/// 自动留下的配置最多这么多份。
const TEMPORARY: usize = 5;

/// 给直接运行的内容找一个归属：已有内容相同的就用它，否则起一个不重名的临时配置，等真正启动了再 [`keep`]。
pub fn adopt(p: &Project, mut c: Config) -> Item {
    let bare = |c: &Config| Config { id: String::new(), name: String::new(), folder: None, temporary: false, ..c.clone() };
    let all = load(p).items;
    let same = || all.iter().filter(|i| bare(&i.config) == bare(&c));
    if let Some(i) = same().find(|i| i.config.name == c.name).or_else(|| same().next()) {
        return i.clone();
    }
    let name = c.name.trim().to_string();
    c.name = (1..).map(|n| if n == 1 { name.clone() } else { format!("{name} ({n})") }).find(|n| all.iter().all(|i| i.config.name != *n)).unwrap_or(name);
    c.id = util::random_id();
    c.temporary = true;
    Item { config: c, shared: false }
}

/// 保存 [`adopt`] 起的临时配置。超出数量时去掉最早的，`live` 里的正在运行，不动。
pub fn keep(p: &Project, item: &Item, live: &[String]) -> Result<()> {
    let all = load(p).items;
    if !item.config.temporary || all.iter().any(|i| i.config.id == item.config.id) {
        return Ok(());
    }
    let old: Vec<&Config> = all.iter().filter(|i| i.config.temporary && !i.shared).map(|i| &i.config).collect();
    let drop: Vec<&str> = old.iter().filter(|c| !live.contains(&c.id)).map(|c| c.id.as_str()).take((old.len() + 1).saturating_sub(TEMPORARY)).collect();
    let v = serde_json::to_value(&item.config)?;
    rewrite(p, false, |l| {
        l.retain(|x| !x["id"].as_str().is_some_and(|id| drop.contains(&id)));
        l.push(v);
    })
}

pub fn delete(p: &Project, id: &str) -> Result<()> {
    let i = find(p, id)?;
    rewrite(p, i.shared, |l| l.retain(|v| !is_entry(v, &i.config, i.shared)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_and_commas() {
        let t = "{\n  // 注释\n  \"a\": \"http://x // no\", /* b\n */ \"c\": [1, 2,],\n}";
        assert_eq!(serde_json::from_str::<Value>(&strip_comments(t)).unwrap(), json!({"a": "http://x // no", "c": [1, 2]}));
        assert_eq!(serde_json::from_str::<Value>(&strip_comments("{\"a\": \"\\\"//\"}")).unwrap(), json!({"a": "\"//"}));
    }

    /// 缺省值不写进文件，手写的精简写法也能读。
    #[test]
    fn compact_form() {
        let v = json!({"name": "后端", "type": "java", "mainClass": "a.B", "port": 8080, "before": [{"config": "db"}, {"command": "x"}]});
        let c: Config = serde_json::from_value(v.clone()).unwrap();
        assert!(c.inherit_env && matches!(&c.target, Target::Java { utf8: true, build: true, .. }));
        assert_eq!(c.before, [Step::Config { config: "db".into() }, Step::Command { command: "x".into() }]);
        assert_eq!(serde_json::to_value(&c).unwrap(), v);
        for bad in [json!({"name": "x"}), json!({"name": "x", "type": 1}), json!({"name": "x", "type": "maven", "goals": 1})] {
            assert!(serde_json::from_value::<Config>(bad).is_err());
        }
    }

    /// 别的版本或扩展的类型：内容一个字不动。
    #[test]
    fn unknown_types_keep_their_fields() {
        let v = json!({"name": "x", "type": "someone.zig/run", "cwd": "a", "target": "src/main.zig", "deep": {"a": [1, null]}, "port": 80});
        let c: Config = serde_json::from_value(v.clone()).unwrap();
        let Target::Declared { kind, fields } = &c.target else { panic!() };
        assert_eq!((kind.as_str(), fields.len(), c.port), ("someone.zig/run", 2, Some(80)));
        assert_eq!(serde_json::to_value(&c).unwrap(), v);
        // 常量和派生的写法要一致，否则内置的会被当成不认识的。
        for t in BUILT_IN {
            let t = serde_json::from_value::<Config>(json!({"name": "x", "type": t})).unwrap().target;
            assert!(!matches!(t, Target::Declared { .. }));
        }
    }
}
