//! 读取 IDEA、Claude、VS Code 已有的运行配置。不支持的类型逐条列出，不静默丢弃。
use super::config::{strip_comments, Config, Step};
use super::discover::make;
use super::tests_in::jvm_test;
use crate::modules::ide::Setup;
use crate::modules::sdk::Kind;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

#[derive(Debug, Serialize)]
pub struct Found {
    #[serde(flatten)]
    pub config: Config,
    /// ".idea" | "Claude" | "VS Code"
    pub source: String,
    /// 没能带过来的部分。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lost: Vec<Lost>,
}
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "what", content = "name", rename_all = "camelCase")]
pub enum Lost {
    /// 指定的 JDK、解释器在这台电脑上找不到，改用项目的。
    Sdk(String),
    /// 启动前任务。
    Before(String),
}
#[derive(Debug, Serialize, PartialEq)]
pub struct Unsupported {
    name: String,
    kind: String,
    source: String,
}
#[derive(Debug, Default, Serialize)]
pub struct Import {
    pub items: Vec<Found>,
    pub unsupported: Vec<Unsupported>,
}

impl Import {
    fn add(&mut self, source: &str, name: String, kind: &str, fields: Option<Config>) {
        self.add_with(source, name, kind, fields, vec![]);
    }
    fn add_with(&mut self, source: &str, name: String, kind: &str, fields: Option<Config>, lost: Vec<Lost>) {
        // 几处写着同一项时只取第一个。
        if self.items.iter().any(|i| i.config.name == name) {
            return;
        }
        match fields {
            Some(config) => self.items.push(Found { config, source: source.into(), lost }),
            None => self.unsupported.push(Unsupported { name, kind: kind.into(), source: source.into() }),
        }
    }
}

/// 只要其他 IDE 的。
pub fn from_ide(project: &Path, setup: &Setup) -> Import {
    let mut out = Import::default();
    idea(project, setup, &mut out);
    out
}

pub fn scan(project: &Path, setup: &Setup) -> Import {
    let mut out = from_ide(project, setup);
    let read = |p: &str| -> Option<Value> { serde_json::from_str(&strip_comments(&std::fs::read_to_string(p.split('/').fold(project.to_path_buf(), |d, s| d.join(s))).ok()?)).ok() };
    if let Some(v) = read(".claude/launch.json") {
        for c in v["configurations"].as_array().into_iter().flatten() {
            let name = text(&c["name"]).unwrap_or_else(|| "launch".into());
            out.add("Claude", name.clone(), "launch", claude(name, c));
        }
    }
    if let Some(v) = read(".vscode/launch.json") {
        for c in v["configurations"].as_array().into_iter().flatten() {
            let name = text(&c["name"]).unwrap_or_default();
            let kind = text(&c["type"]).unwrap_or_default();
            out.add("VS Code", name.clone(), &kind, if c["request"] == "attach" { None } else { vscode(name, &kind, c) });
        }
        for c in v["compounds"].as_array().into_iter().flatten() {
            let name = text(&c["name"]).unwrap_or_default();
            out.add("VS Code", name.clone(), "compound", Some(make(name, "compound", json!({"configurations": strings(&c["configurations"]), "stopAll": c["stopAll"] == true}))));
        }
    }
    out
}

fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string).filter(|s| !s.is_empty())
}
/// 数组原样，字符串按命令行规则拆开。
fn strings(v: &Value) -> Vec<String> {
    match v {
        Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
        Value::String(s) => split_args(s),
        _ => vec![],
    }
}

/// 按空白拆分，双引号内的空白保留。
pub fn split_args(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut quoted, mut any) = (vec![], String::new(), false, false);
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\\' if it.peek() == Some(&'"') => cur.push(it.next().unwrap()),
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                any = false;
            }
            c => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// 各家都有的公共字段。
fn common(c: &Value, m: &mut Map<String, Value>) {
    if let Some(d) = text(&c["cwd"]).filter(|d| d != "${workspaceFolder}") {
        m.insert("cwd".into(), d.into());
    }
    if let Some(e) = c["env"].as_object().filter(|e| !e.is_empty()) {
        let e: Map<String, Value> = e.iter().map(|(k, v)| (k.clone(), v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()).into())).collect();
        m.insert("env".into(), e.into());
    }
    if let Some(f) = text(&c["envFile"]) {
        m.insert("envFile".into(), json!([f]));
    }
}

fn config(name: String, kind: &str, c: &Value, fields: Value) -> Config {
    let mut m = Map::new();
    common(c, &mut m);
    if let Value::Object(f) = fields {
        m.extend(f);
    }
    make(name, kind, m.into())
}

const MANAGERS: [&str; 4] = ["npm", "yarn", "pnpm", "bun"];
/// `npm run dev -- --host` 之类；不是跑脚本时返回 None。
fn npm(exe: &str, args: &[String]) -> Option<Value> {
    if !MANAGERS.contains(&exe) {
        return None;
    }
    let rest = match args.first().map(String::as_str) {
        Some("run" | "run-script") => &args[1..],
        Some("start" | "test") => args,
        _ => return None,
    };
    let (script, more) = rest.split_first()?;
    let more: Vec<&String> = more.iter().skip_while(|a| *a == "--").collect();
    Some(json!({"script": script, "args": more, "manager": exe}))
}

fn claude(name: String, c: &Value) -> Option<Config> {
    let exe = text(&c["runtimeExecutable"]);
    let args = strings(&c["runtimeArgs"]);
    let program = text(&c["program"]);
    let own = strings(&c["args"]);
    let mut extra = json!({"port": c["port"].as_u64(), "url": text(&c["url"]), "autoPort": c["autoPort"] == true});
    let (kind, fields) = match (&exe, &program) {
        (Some(e), None) if npm(e, &args).is_some() => ("npm", npm(e, &args)?),
        (None, Some(p)) => ("node", json!({"program": p, "runtimeArgs": args, "args": own})),
        (Some(e), Some(p)) if e == "node" => ("node", json!({"program": p, "runtimeArgs": args, "args": own})),
        (Some(e), _) => {
            let all: Vec<String> = std::iter::once(e.clone()).chain(args).chain(program).chain(own).map(|a| super::build::quote(&a)).collect();
            ("shell", json!({"command": all.join(" ")}))
        }
        _ => return None,
    };
    if let (Some(a), Value::Object(b)) = (extra.as_object_mut(), fields) {
        a.extend(b);
        a.retain(|_, v| !v.is_null());
    }
    Some(config(name, kind, c, extra))
}

fn vscode(name: String, kind: &str, c: &Value) -> Option<Config> {
    let program = text(&c["program"]);
    let args = strings(&c["args"]);
    let fields = match kind {
        "java" => ("java", json!({"mainClass": text(&c["mainClass"])?, "vmArgs": strings(&c["vmArgs"]), "args": args})),
        "node" | "pwa-node" => {
            let exe = text(&c["runtimeExecutable"]);
            let runtime = strings(&c["runtimeArgs"]);
            match (exe.as_deref().and_then(|e| npm(e, &runtime)), program) {
                (Some(n), _) => ("npm", n),
                (None, Some(p)) => ("node", json!({"program": p, "runtimeArgs": runtime, "args": args})),
                _ => return None,
            }
        }
        "python" | "debugpy" => ("python", json!({"program": program, "module": text(&c["module"]), "args": args})),
        "go" if c["request"] != "attach" => ("go", json!({"command": (c["mode"] == "test").then_some("test"), "package": program?, "args": args, "buildArgs": strings(&c["buildFlags"])})),
        "lldb" | "cppvsdbg" if c["cargo"].is_object() => {
            let a = strings(&c["cargo"]["args"]);
            let value = |k: &str| a.iter().enumerate().find_map(|(i, x)| x.strip_prefix(&format!("{k}=")).map(str::to_string).or_else(|| (x == k).then(|| a.get(i + 1).cloned()).flatten()));
            ("cargo", json!({"package": value("--package").or_else(|| value("-p")), "bin": value("--bin"), "args": args}))
        }
        "node-terminal" => ("shell", json!({"command": text(&c["command"])?})),
        _ => return None,
    };
    Some(config(name, fields.0, c, fields.1))
}

// ── IDEA ──

fn idea(project: &Path, setup: &Setup, out: &mut Import) {
    let mut files: Vec<PathBuf> = vec![];
    for (dir, end) in [(".run", ".run.xml"), (".idea/runConfigurations", ".xml")] {
        let mut v: Vec<PathBuf> = std::fs::read_dir(dir.split('/').fold(project.to_path_buf(), |d, s| d.join(s))).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.to_string_lossy().ends_with(end)).collect();
        v.sort();
        files.extend(v);
    }
    files.push(project.join(".idea").join("workspace.xml"));
    for f in files {
        let Ok(t) = std::fs::read_to_string(&f) else { continue };
        let Ok(doc) = roxmltree::Document::parse(&t) else { continue };
        for n in doc.descendants().filter(|n| n.has_tag_name("configuration") && n.attribute("default") != Some("true")) {
            let (Some(name), Some(kind)) = (n.attribute("name"), n.attribute("type")) else { continue };
            let r = Reader { n, project, setup, lost: Default::default() };
            let c = r.config(name, kind).map(|mut c| {
                c.folder = n.attribute("folderName").map(str::to_string);
                c.temporary = n.attribute("temporary") == Some("true");
                c.allow_parallel = n.attribute("singleton") == Some("false");
                c.before = r.before();
                c
            });
            out.add_with(".idea", name.into(), kind, c, r.lost.into_inner());
        }
    }
}

/// `$PROJECT_DIR$` 换成我们的写法：项目内的用相对路径。
fn local(s: &str) -> String {
    let s = s.replace('\\', "/").replace("$PROJECT_DIR$", "${workspaceFolder}").replace("$USER_HOME$", "${userHome}").replace("$MODULE_WORKING_DIR$", "");
    match s.strip_prefix("${workspaceFolder}/") {
        Some(r) => r.to_string(),
        None => s,
    }
}

/// 一项配置的读法。
struct Reader<'a, 'i> {
    n: roxmltree::Node<'a, 'i>,
    project: &'a Path,
    setup: &'a Setup,
    lost: std::cell::RefCell<Vec<Lost>>,
}

impl Reader<'_, '_> {
    fn option(&self, k: &str) -> Option<String> {
        self.n.descendants().find(|x| x.has_tag_name("option") && x.attribute("name") == Some(k)).and_then(|x| x.attribute("value")).map(str::trim).filter(|v| !v.is_empty()).map(str::to_string)
    }
    fn is(&self, k: &str, v: &str) -> bool {
        self.option(k).as_deref() == Some(v)
    }
    /// 子元素的 value：`<package value="…" />`。
    fn child(&self, k: &str) -> Option<String> {
        self.n.children().find(|x| x.has_tag_name(k)).and_then(|x| x.attribute("value")).map(str::to_string).filter(|v| !v.is_empty())
    }
    /// 列表的写法：<option name="goals"><list><option value="…"/></list></option>
    fn list(&self, k: &str) -> Vec<String> {
        self.n.descendants().find(|x| x.has_tag_name("option") && x.attribute("name") == Some(k)).map(|x| x.descendants().filter(|y| *y != x && y.has_tag_name("option")).filter_map(|y| y.attribute("value")).map(str::to_string).collect()).unwrap_or_default()
    }
    fn args(&self, k: &str) -> Vec<String> {
        self.option(k).map(|v| arguments(&v)).unwrap_or_default()
    }
    fn dir(&self, v: Option<String>) -> Option<String> {
        v.map(|v| local(&v)).filter(|v| !v.is_empty() && v != "${workspaceFolder}")
    }
    fn module_name(&self) -> Option<&str> {
        self.n.children().find(|x| x.has_tag_name("module")).and_then(|x| x.attribute("name")).filter(|n| !n.is_empty())
    }
    fn module(&self) -> Option<String> {
        module_dir(self.project, self.module_name()?)
    }
    /// 这一项指定的 SDK：找到就记安装目录，与项目的相同则不记。
    fn sdk(&self, kind: Kind, text: Option<String>) -> Option<String> {
        let text = text?;
        match self.setup.locate(kind, &text) {
            Some(h) if self.setup.is_project(kind, &h) => None,
            Some(h) => Some(h.to_string_lossy().into_owned()),
            None => {
                self.lost.borrow_mut().push(Lost::Sdk(text));
                None
            }
        }
    }
    fn jdk(&self) -> Option<String> {
        self.sdk(Kind::Java, if self.is("ALTERNATIVE_JRE_PATH_ENABLED", "true") { self.option("ALTERNATIVE_JRE_PATH") } else { None })
    }

    /// 启动前任务。编译由各类型自己的“启动前编译”管；其余只有“先运行另一个配置”有对应的写法。
    fn before(&self) -> Vec<Step> {
        let tasks = self.n.children().filter(|x| x.has_tag_name("method")).flat_map(|m| m.children()).filter(|x| x.has_tag_name("option") && x.attribute("enabled") == Some("true"));
        let mut out = vec![];
        for t in tasks {
            match (t.attribute("name").unwrap_or_default(), t.attribute("run_configuration_name")) {
                (_, Some(c)) => out.push(Step::Config { config: c.into() }),
                ("Make" | "MakeProject" | "CARGO.BUILD_TASK_PROVIDER" | "", _) => {}
                (other, _) => self.lost.borrow_mut().push(Lost::Before(t.attribute("goal").unwrap_or(other).into())),
            }
        }
        out
    }
    /// 用户去掉了启动前的编译。
    fn no_build(&self) -> bool {
        self.n.children().any(|m| m.has_tag_name("method") && m.attribute("v") == Some("2") && !m.children().any(|x| matches!(x.attribute("name"), Some("Make" | "MakeProject")) && x.attribute("enabled") == Some("true")))
    }

    fn java(&self, main: &str) -> Option<Value> {
        let profiles: Vec<String> = self.option("ACTIVE_PROFILES").map(|p| p.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default();
        Some(json!({
            "mainClass": self.option(main)?, "module": self.module(), "sdk": self.jdk(), "vmArgs": self.args("VM_PARAMETERS"), "args": self.args("PROGRAM_PARAMETERS"), "cwd": self.dir(self.option("WORKING_DIRECTORY")),
            "profiles": profiles, "build": !self.no_build(), "includeProvided": self.is("INCLUDE_PROVIDED_SCOPE", "true"),
        }))
    }

    /// 各种 Python 配置共有的部分。
    fn python(&self, own: Value) -> Value {
        let text = if self.is("IS_MODULE_SDK", "true") {
            // 用模块自己的解释器；与项目的不同时才要写出来。
            self.module_name().and_then(|m| self.setup.of_module(m, Kind::Python)).map(|h| h.to_string_lossy().into_owned())
        } else {
            // 容器、远程机器上的解释器带不过来。
            self.option("SDK_HOME").or_else(|| self.option("SDK_NAME"))
        };
        let separator = if cfg!(windows) { ';' } else { ':' };
        let files: Vec<String> = self.option("ENV_FILES").map(|v| v.split(separator).map(local).filter(|f| !f.is_empty()).collect()).unwrap_or_default();
        let mut v = json!({
            "sdk": self.sdk(Kind::Python, text), "interpreterArgs": self.args("INTERPRETER_OPTIONS"), "cwd": self.dir(self.option("WORKING_DIRECTORY")), "envFile": files,
            "projectPath": !self.is("ADD_CONTENT_ROOTS", "false"), "terminal": self.is("EMULATE_TERMINAL", "true"),
        });
        v.as_object_mut().unwrap().extend(own.as_object().cloned().unwrap_or_default());
        v
    }
    /// pytest 与 unittest。目标的值外面还包着一层引号。
    fn python_test(&self) -> Option<Value> {
        let quoted = |k: &str| self.option(k).map(|v| serde_json::from_str::<String>(&v).unwrap_or(v)).filter(|v| !v.is_empty());
        let factory = self.n.attribute("factoryName").unwrap_or_default().to_lowercase();
        let unittest = factory.contains("unittest");
        if !unittest && !factory.contains("test") {
            return None;
        }
        let target = quoted("_new_target").unwrap_or_default();
        let mut args = vec![];
        match quoted("_new_targetType").as_deref() {
            Some("PATH") if unittest => args.extend(["discover".into(), "-s".into(), local_arg(&target)]),
            Some("PATH") => args.push(local_arg(&target)),
            Some("PYTHON") if unittest => args.push(target),
            // pytest 要的是文件，对方记的是点号隔开的名字。
            Some("PYTHON") => args.push(self.test_id(&target)?),
            _ => {}
        }
        if let Some(k) = quoted("_new_keywords").filter(|_| !unittest) {
            args.extend(["-k".into(), k]);
        }
        args.extend(quoted("_new_additionalArguments").map(|a| arguments(&a)).unwrap_or_default());
        Some(self.python(json!({"module": if unittest { "unittest" } else { "pytest" }, "args": args})))
    }
    /// `pkg.test_order.TestPay.test_ok` → `…/pkg/test_order.py::TestPay::test_ok`
    fn test_id(&self, dotted: &str) -> Option<String> {
        let parts: Vec<&str> = dotted.split('.').collect();
        let base = self.option("WORKING_DIRECTORY").map(|d| d.replace("$PROJECT_DIR$", &self.project.to_string_lossy()));
        for root in base.iter().map(Path::new).chain([self.project]) {
            for n in (1..=parts.len()).rev() {
                let file = format!("{}.py", parts[..n].join("/"));
                if root.join(&file).is_file() {
                    let full = root.join(&file).to_string_lossy().replace('\\', "/");
                    let base = self.project.to_string_lossy().replace('\\', "/");
                    let path = full.strip_prefix(&base).map(|r| format!("${{workspaceFolder}}{r}")).unwrap_or(full);
                    return Some(std::iter::once(path.as_str()).chain(parts[n..].iter().copied()).collect::<Vec<_>>().join("::"));
                }
            }
        }
        None
    }

    /// Go 按工作目录理解相对路径，所以路径写成绝对的。
    fn go(&self, test: bool) -> Option<Value> {
        let package = match self.child("kind").as_deref() {
            Some("FILE") => local_arg(&self.child("filePath")?),
            Some("DIRECTORY") => format!("{}{}", local_arg(self.child("directory")?.trim_end_matches('/')), if test { "/..." } else { "" }),
            _ => self.child("package")?,
        };
        let mut build = self.child("go_parameters").map(|a| arguments(&a)).unwrap_or_default();
        if test {
            build.push("-v".into());
            if let Some(p) = self.child("pattern") {
                build.extend(["-run".into(), p.replace("\\Q", "").replace("\\E", "")]);
            }
        }
        Some(json!({"command": test.then_some("test"), "package": package, "buildArgs": build, "args": self.child("parameters").map(|a| arguments(&a)).unwrap_or_default(), "cwd": self.dir(self.child("working_directory").map(|d| d.trim_end_matches('/').to_string()))}))
    }

    fn cargo(&self) -> Option<Value> {
        let all = arguments(&self.option("command")?);
        let (own, args) = match all.iter().position(|a| a == "--") {
            Some(i) => (all[..i].to_vec(), all[i + 1..].to_vec()),
            None => (all, vec![]),
        };
        let mut it = own.into_iter();
        let command = it.next()?;
        let (mut package, mut bin, mut release, mut features, mut rest) = (None, None, false, vec![], vec![]);
        while let Some(a) = it.next() {
            let (name, value) = a.split_once('=').map_or((a.as_str(), None), |(n, v)| (n, Some(v.to_string())));
            match name {
                "--package" | "-p" if package.is_none() => package = value.or_else(|| it.next()),
                "--bin" if bin.is_none() => bin = value.or_else(|| it.next()),
                "--release" | "-r" => release = true,
                "--features" | "-F" => features.extend(value.or_else(|| it.next()).unwrap_or_default().split([',', ' ']).filter(|f| !f.is_empty()).map(str::to_string)),
                _ => rest.push(a),
            }
        }
        if self.is("allFeatures", "true") {
            rest.push("--all-features".into());
        }
        let channel = self.option("channel").filter(|c| c != "DEFAULT").map(|c| c.to_lowercase());
        let dir = self.option("workingDirectory").map(|d| d.trim_start_matches("file://").to_string());
        Some(json!({"command": command, "package": package, "bin": bin, "release": release, "features": features, "cargoArgs": rest, "args": args, "sdk": channel, "cwd": self.dir(dir), "terminal": self.is("emulateTerminal", "true")}))
    }

    /// 项目里指定类的测试；整包、整个目录的没有对应写法。
    fn junit(&self) -> Option<Config> {
        let class = self.option("MAIN_CLASS_NAME")?;
        let method = match self.option("TEST_OBJECT").as_deref() {
            Some("class") => None,
            // 参数化测试的方法名后面带着参数类型。
            Some("method") => Some(self.option("METHOD_NAME")?.split('(').next()?.to_string()),
            _ => return None,
        };
        let dir = self.module().filter(|m| m != ".").map_or(self.project.to_path_buf(), |m| m.split('/').fold(self.project.to_path_buf(), |d, s| d.join(s)));
        jvm_test(&dir, self.project, &class, method.as_deref())
    }

    fn config(&self, name: &str, kind: &str) -> Option<Config> {
        if kind == "JUnit" {
            let mut c = self.junit()?;
            c.name = name.into();
            return Some(c);
        }
        let (ours, mut v) = match kind {
            "Application" | "JetRunConfigurationType" => ("java", self.java("MAIN_CLASS_NAME")?),
            "SpringBootApplicationConfigurationType" => ("java", self.java("SPRING_BOOT_MAIN_CLASS")?),
            "JarApplication" => ("jar", json!({"jar": local(&self.option("JAR_PATH")?), "sdk": self.jdk(), "vmArgs": self.args("VM_PARAMETERS"), "args": self.args("PROGRAM_PARAMETERS"), "cwd": self.dir(self.option("WORKING_DIRECTORY"))})),
            "MavenRunConfiguration" => {
                let profiles: Vec<String> = self.n.descendants().filter(|x| x.has_tag_name("entry") && x.attribute("value") == Some("true")).filter_map(|x| x.attribute("key")).map(str::to_string).collect();
                ("maven", json!({"goals": self.list("goals"), "profiles": profiles, "cwd": self.dir(self.option("workingDirPath")), "skipTests": self.is("skipTests", "true")}))
            }
            "GradleRunConfiguration" => ("gradle", json!({"tasks": self.list("taskNames"), "args": self.args("scriptParameters"), "cwd": self.dir(self.option("externalProjectPath"))})),
            "js.build_tools.npm" => {
                let package = self.child("package-json").map(|p| local(&p)).unwrap_or_default();
                let script = self.n.descendants().find(|x| x.has_tag_name("script")).and_then(|x| x.attribute("value")).map(str::to_string);
                let command = self.child("command").filter(|c| c != "run");
                ("npm", json!({"command": command, "script": script, "args": self.child("arguments").map(|a| split_args(&a)), "cwd": package.strip_suffix("/package.json"), "sdk": self.sdk(Kind::Node, self.child("node-interpreter").filter(|p| p.contains(['/', '\\']))), "nodeOptions": self.child("node-options")}))
            }
            "NodeJSConfigurationType" => {
                let of = |k: &str| split_args(self.n.attribute(k).unwrap_or_default());
                ("node", json!({"program": local(self.n.attribute("path-to-js-file")?), "args": of("application-parameters"), "runtimeArgs": of("node-parameters"), "cwd": self.dir(self.n.attribute("working-dir").map(str::to_string)), "sdk": self.sdk(Kind::Node, self.n.attribute("path-to-node").filter(|p| p.contains(['/', '\\'])).map(str::to_string))}))
            }
            "PythonConfigurationType" => {
                let script = self.option("SCRIPT_NAME")?;
                let is_module = self.is("MODULE_MODE", "true");
                ("python", self.python(json!({"program": (!is_module).then(|| local(&script)), "module": is_module.then(|| script.clone()), "args": self.args("PARAMETERS")})))
            }
            "tests" => ("python", self.python_test()?),
            "Python.DjangoServer" => {
                let base = self.option("WORKING_DIRECTORY").map(|d| local(&d)).filter(|d| !d.is_empty() && d != "${workspaceFolder}");
                let port = self.option("port").and_then(|p| p.parse::<u16>().ok()).unwrap_or(8000);
                let custom = self.option("customRunCommand").filter(|_| self.is("useCustomRunCommand", "true"));
                let mut a = vec![custom.unwrap_or_else(|| "runserver".into()), format!("{}:{port}", self.option("host").unwrap_or_else(|| "127.0.0.1".into()))];
                a.extend(self.is("runNoReload", "true").then(|| "--noreload".into()));
                a.extend(self.args("additionalOptions"));
                ("python", self.python(json!({"program": base.map_or("manage.py".into(), |d| format!("{d}/manage.py")), "args": a, "port": port})))
            }
            "Python.FlaskServer" => {
                let mut a: Vec<String> = self.option("target").map(|t| vec!["--app".into(), local_arg(&t)]).unwrap_or_default();
                a.push("run".into());
                a.extend(self.is("flaskDebug", "true").then(|| "--debug".into()));
                a.extend(self.args("additionalOptions"));
                let port = port_in(&a).unwrap_or(5000);
                ("python", self.python(json!({"module": "flask", "args": a, "port": port})))
            }
            "Python.FastAPI" => {
                // 对方按文件所在目录找模块，`main.py` 里的变量默认叫 app。
                let file = local_arg(&self.option("file")?);
                let (dir, name) = file.rsplit_once('/')?;
                let mut a = vec![format!("{}:{}", name.strip_suffix(".py")?, self.option("applicationName").unwrap_or_else(|| "app".into())), "--app-dir".into(), dir.into()];
                a.extend(self.args("additionalOptions"));
                let port = port_in(&a).unwrap_or(8000);
                ("python", self.python(json!({"module": "uvicorn", "args": a, "port": port})))
            }
            "GoApplicationRunConfiguration" => ("go", self.go(false)?),
            "GoTestRunConfiguration" => ("go", self.go(true)?),
            "CargoCommandRunConfiguration" => ("cargo", self.cargo()?),
            "ShConfigurationType" => {
                let command = if self.is("EXECUTE_SCRIPT_FILE", "false") { self.option("SCRIPT_TEXT")? } else { [Some(format!("\"{}\"", local(&self.option("SCRIPT_PATH")?))), self.option("SCRIPT_OPTIONS")].into_iter().flatten().collect::<Vec<_>>().join(" ") };
                ("shell", json!({"command": command, "cwd": self.dir(self.option("SCRIPT_WORKING_DIRECTORY"))}))
            }
            "CompoundRunConfigurationType" => ("compound", json!({"configurations": self.n.children().filter(|x| x.has_tag_name("toRun")).filter_map(|x| x.attribute("name")).collect::<Vec<_>>()})),
            _ => return None,
        };
        let env: Map<String, Value> = self.n.descendants().filter(|x| x.has_tag_name("env")).filter_map(|x| Some((x.attribute("name")?.to_string(), local_arg(x.attribute("value")?).into()))).collect();
        if !env.is_empty() {
            v["env"] = env.into();
        }
        if self.is("PARENT_ENVS", "false") {
            v["inheritEnv"] = false.into();
        }
        v.as_object_mut()?.retain(|_, x| !x.is_null());
        Some(make(name.into(), ours, v))
    }
}

/// 一整行参数，拆开并换掉路径里的宏。
fn arguments(s: &str) -> Vec<String> {
    split_args(s).iter().map(|a| local_arg(a)).collect()
}
/// `--port 80` 或 `--port=80`。
fn port_in(args: &[String]) -> Option<u16> {
    args.iter().enumerate().find_map(|(i, a)| match a.strip_prefix("--port").or_else(|| a.strip_prefix("-p"))? {
        "" => args.get(i + 1)?.parse().ok(),
        v => v.strip_prefix('=')?.parse().ok(),
    })
}

/// 参数里的路径保持绝对，因为程序的工作目录不一定是项目目录。
fn local_arg(s: &str) -> String {
    s.replace("$PROJECT_DIR$", "${workspaceFolder}").replace("$USER_HOME$", "${userHome}")
}

/// IDEA 记的是模块名，通常等于目录名或 artifactId。
fn module_dir(project: &Path, name: &str) -> Option<String> {
    let list = super::java_modules(project);
    let short = name.rsplit('.').next().unwrap_or(name);
    let hit = list.iter().find(|m| m.rsplit('/').next() == Some(name) || m.rsplit('/').next() == Some(short)).cloned();
    hit.or_else(|| {
        list.into_iter().find(|m| {
            let dir = if m == "." { project.to_path_buf() } else { m.split('/').fold(project.to_path_buf(), |d, s| d.join(s)) };
            let Ok(t) = std::fs::read_to_string(dir.join("pom.xml")) else { return false };
            // 父工程的 artifactId 写在 <parent> 里，要排除。
            let own = t.split_once("</parent>").map_or(t.as_str(), |x| x.1);
            own.split("<artifactId>").nth(1).and_then(|x| x.split('<').next()).is_some_and(|a| a.trim() == name)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(d: &Path, p: &str, t: &str) {
        let f = p.split('/').fold(d.to_path_buf(), |a, s| a.join(s));
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, t).unwrap();
    }

    #[test]
    fn arguments() {
        assert_eq!(split_args(r#"a "b c" --x="1 2" \"q\" """#), ["a", "b c", "--x=1 2", "\"q\"", ""]);
        assert!(split_args("  ").is_empty());
    }

    #[test]
    fn from_idea() {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "server/pom.xml", "<project><parent><artifactId>p</artifactId></parent><artifactId>shop-server</artifactId></project>");
        put(d.path(), ".run/Backend.run.xml", r#"<component name="ProjectRunConfigurationManager">
  <configuration default="false" name="后端" type="SpringBootApplicationConfigurationType" factoryName="Spring Boot" folderName="服务">
    <option name="ACTIVE_PROFILES" value="dev, local" /><envs><env name="TZ" value="$PROJECT_DIR$/x" /></envs><module name="shop-server" />
    <option name="SPRING_BOOT_MAIN_CLASS" value="demo.App" /><option name="VM_PARAMETERS" value="-Xmx1g -Dx=&quot;a b&quot;" /><option name="WORKING_DIRECTORY" value="$PROJECT_DIR$" />
    <method v="2"><option name="Make" enabled="true" /></method>
  </configuration></component>"#);
        put(d.path(), ".idea/workspace.xml", r#"<project version="4"><component name="RunManager" selected="npm.dev">
    <configuration default="true" type="Application" factoryName="Application"><option name="MAIN_CLASS_NAME" value="x" /></configuration>
    <configuration name="后端" type="Application"><option name="MAIN_CLASS_NAME" value="other" /></configuration>
    <configuration name="dev" type="js.build_tools.npm"><package-json value="$PROJECT_DIR$/web/package.json" /><command value="run" /><scripts><script value="dev" /></scripts><node-interpreter value="project" /><envs /></configuration>
    <configuration name="打包" type="MavenRunConfiguration"><MavenSettings><option name="myRunnerParameters"><MavenRunnerParameters><option name="goals"><list><option value="clean" /><option value="package" /></list></option><option name="profilesMap"><map><entry key="prod" value="true" /><entry key="x" value="false" /></map></option><option name="workingDirPath" value="$PROJECT_DIR$/server" /></MavenRunnerParameters></option></MavenSettings></configuration>
    <configuration name="job" type="PythonConfigurationType"><option name="WORKING_DIRECTORY" value="$PROJECT_DIR$/py" /><envs><env name="PYTHONUNBUFFERED" value="1" /></envs><option name="SCRIPT_NAME" value="$PROJECT_DIR$/py/job.py" /><option name="PARAMETERS" value="--a 1" /><option name="MODULE_MODE" value="false" /></configuration>
    <configuration name="全部" type="CompoundRunConfigurationType"><toRun name="后端" type="x" /><toRun name="dev" type="y" /></configuration>
    <configuration name="Remote" type="Remote" />
  </component></project>"#);
        let r = scan(d.path(), &Setup::empty(d.path()));
        let v: Vec<Value> = r.items.iter().map(|i| serde_json::to_value(&i.config).unwrap()).collect();
        assert_eq!(v[0], json!({"name": "后端", "folder": "服务", "type": "java", "mainClass": "demo.App", "module": "server", "vmArgs": ["-Xmx1g", "-Dx=a b"], "profiles": ["dev", "local"], "env": {"TZ": "${workspaceFolder}/x"}}));
        assert_eq!(v[1], json!({"name": "dev", "type": "npm", "script": "dev", "cwd": "web"}));
        assert_eq!(v[2], json!({"name": "打包", "type": "maven", "goals": ["clean", "package"], "profiles": ["prod"], "cwd": "server"}));
        assert_eq!(v[3], json!({"name": "job", "type": "python", "program": "py/job.py", "args": ["--a", "1"], "cwd": "py", "env": {"PYTHONUNBUFFERED": "1"}}));
        assert_eq!(v[4], json!({"name": "全部", "type": "compound", "configurations": ["后端", "dev"]}));
        assert_eq!(r.unsupported, [Unsupported { name: "Remote".into(), kind: "Remote".into(), source: ".idea".into() }]);
    }

    fn one(d: &Path, body: &str) -> (Value, Vec<Lost>) {
        put(d, ".run/x.run.xml", &format!("<component name=\"ProjectRunConfigurationManager\">{body}</component>"));
        let mut r = from_ide(d, &Setup::empty(d));
        assert!(r.unsupported.is_empty(), "{:?}", r.unsupported);
        let f = r.items.pop().unwrap();
        (serde_json::to_value(&f.config).unwrap(), f.lost)
    }

    /// 写法取自公开仓库里真实的 `.idea/runConfigurations`。
    #[test]
    fn go_cargo_and_python_servers() {
        let d = tempfile::tempdir().unwrap();
        let go = |kind: &str, more: &str, t: &str| format!(r#"<configuration default="false" name="v1" type="{t}" factoryName="x"><module name="p" /><working_directory value="$PROJECT_DIR$/" /><go_parameters value="-tags embed" />{more}<kind value="{kind}" /><package value="example.com/p/cmd" /><directory value="$PROJECT_DIR$/lib" /><filePath value="$PROJECT_DIR$/cmd/main.go" /><method v="2" /></configuration>"#);
        let run = |k: &str| one(d.path(), &go(k, r#"<parameters value="-path=a &quot;b c&quot;" />"#, "GoApplicationRunConfiguration")).0;
        assert_eq!(run("FILE"), json!({"name": "v1", "type": "go", "package": "${workspaceFolder}/cmd/main.go", "buildArgs": ["-tags", "embed"], "args": ["-path=a", "b c"]}));
        assert_eq!(run("PACKAGE")["package"], "example.com/p/cmd");
        assert_eq!(run("DIRECTORY")["package"], "${workspaceFolder}/lib");
        let test = one(d.path(), &go("PACKAGE", r#"<pattern value="^\QTestA\E$" />"#, "GoTestRunConfiguration")).0;
        assert_eq!((&test["command"], &test["buildArgs"]), (&json!("test"), &json!(["-tags", "embed", "-v", "-run", "^TestA$"])));

        let cargo = |c: &str| one(d.path(), &format!(r#"<configuration name="c" type="CargoCommandRunConfiguration" factoryName="Cargo Command"><option name="channel" value="NIGHTLY" /><option name="command" value="{c}" /><option name="allFeatures" value="false" /><option name="emulateTerminal" value="false" /><option name="workingDirectory" value="file://$PROJECT_DIR$/tools" /><envs><env name="A" value="1" /></envs><method v="2"><option name="CARGO.BUILD_TASK_PROVIDER" enabled="true" /></method></configuration>"#)).0;
        assert_eq!(cargo("run --package app --bin=cli --release --features a,b --target x -- --port 80"), json!({"name": "c", "type": "cargo", "command": "run", "package": "app", "bin": "cli", "release": true, "features": ["a", "b"], "cargoArgs": ["--target", "x"], "args": ["--port", "80"], "sdk": "nightly", "cwd": "tools", "env": {"A": "1"}}));
        assert_eq!(cargo("check --all")["cargoArgs"], json!(["--all"]));

        let py = |t: &str, more: &str| one(d.path(), &format!(r#"<configuration name="s" type="{t}"><option name="ENV_FILES" value="" /><option name="PARENT_ENVS" value="true" /><option name="SDK_HOME" value="" /><option name="IS_MODULE_SDK" value="true" /><option name="ADD_CONTENT_ROOTS" value="true" />{more}<method v="2" /></configuration>"#)).0;
        assert_eq!(py("Python.DjangoServer", r#"<option name="WORKING_DIRECTORY" value="" /><option name="port" value="8001" /><option name="host" value="" />"#), json!({"name": "s", "type": "python", "program": "manage.py", "args": ["runserver", "127.0.0.1:8001"], "port": 8001}));
        assert_eq!(py("Python.FlaskServer", r#"<option name="target" value="$PROJECT_DIR$/app.py" /><option name="targetType" value="PATH" /><option name="flaskDebug" value="true" /><option name="additionalOptions" value="--port=8000 --host=0.0.0.0" />"#), json!({"name": "s", "type": "python", "module": "flask", "args": ["--app", "${workspaceFolder}/app.py", "run", "--debug", "--port=8000", "--host=0.0.0.0"], "port": 8000}));
        assert_eq!(py("Python.FastAPI", r#"<option name="file" value="$PROJECT_DIR$/front/main.py" /><option name="additionalOptions" value="--reload --port 80" />"#), json!({"name": "s", "type": "python", "module": "uvicorn", "args": ["main:app", "--app-dir", "${workspaceFolder}/front", "--reload", "--port", "80"], "port": 80}));
    }

    #[test]
    fn tests_and_what_cannot_be_brought() {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "tests/test_order.py", "");
        put(d.path(), "pom.xml", "<project><artifactId>shop</artifactId></project>");
        let py = |factory: &str, target: &str, kind: &str| one(d.path(), &format!(r#"<configuration name="t" type="tests" factoryName="{factory}" temporary="true"><option name="SDK_HOME" value="docker://x/python" /><option name="IS_MODULE_SDK" value="false" /><option name="_new_keywords" value="&quot;&quot;" /><option name="_new_additionalArguments" value="&quot;-x -q&quot;" /><option name="_new_target" value="&quot;{target}&quot;" /><option name="_new_targetType" value="&quot;{kind}&quot;" /></configuration>"#));
        let (c, lost) = py("py.test", "$PROJECT_DIR$/tests", "PATH");
        assert_eq!(c, json!({"name": "t", "type": "python", "module": "pytest", "args": ["${workspaceFolder}/tests", "-x", "-q"], "temporary": true}));
        assert_eq!(lost, [Lost::Sdk("docker://x/python".into())], "容器里的解释器带不过来，要说明");
        assert_eq!(py("pytest", "tests.test_order.TestPay.test_ok", "PYTHON").0["args"][0], "${workspaceFolder}/tests/test_order.py::TestPay::test_ok");
        assert_eq!(py("Unittests", "tests.test_order.TestPay", "PYTHON").0["args"], json!(["tests.test_order.TestPay", "-x", "-q"]));

        let junit = |body: &str| format!(r#"<configuration name="u" type="JUnit" factoryName="JUnit"><option name="MAIN_CLASS_NAME" value="a.PayTest" />{body}<method v="2"><option name="Make" enabled="true" /></method></configuration>"#);
        let c = one(d.path(), &junit(r#"<option name="METHOD_NAME" value="works(int)" /><option name="TEST_OBJECT" value="method" />"#)).0;
        assert_eq!((&c["name"], &c["type"], &c["goals"][0]), (&json!("u"), &json!("maven"), &json!("-Dtest=a.PayTest#works")));
        // 整包的没有对应写法，列为不支持。
        put(d.path(), ".run/x.run.xml", &format!("<c>{}</c>", junit(r#"<option name="TEST_OBJECT" value="package" />"#)));
        assert_eq!(from_ide(d.path(), &Setup::empty(d.path())).unsupported.len(), 1);

        let java = |method: &str| one(d.path(), &format!(r#"<configuration name="a" type="Application" singleton="false"><option name="MAIN_CLASS_NAME" value="a.App" /><option name="ALTERNATIVE_JRE_PATH" value="corretto-8" /><option name="ALTERNATIVE_JRE_PATH_ENABLED" value="true" />{method}</configuration>"#));
        let (c, lost) = java(r#"<method v="2"><option name="Make" enabled="true" /><option name="RunConfigurationTask" enabled="true" run_configuration_name="前端" run_configuration_type="npm" /><option name="RunConfigurationTask" enabled="false" run_configuration_name="off" /><option name="Maven.BeforeRunTask" enabled="true" file="$PROJECT_DIR$/pom.xml" goal="clean install" /></method>"#);
        assert_eq!(c, json!({"name": "a", "type": "java", "mainClass": "a.App", "before": [{"config": "前端"}], "allowParallel": true}));
        assert_eq!(lost, [Lost::Sdk("corretto-8".into()), Lost::Before("clean install".into())]);
        assert_eq!(java(r#"<method v="2" />"#).0["build"], false, "用户去掉了启动前编译");
    }

    #[test]
    fn from_claude_and_vscode() {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), ".claude/launch.json", r#"{"version": "0.0.1", "configurations": [
          {"name": "web", "runtimeExecutable": "npm", "runtimeArgs": ["run", "dev", "--", "--host"], "port": 5173, "autoPort": true},
          {"name": "api", "runtimeExecutable": "uv", "runtimeArgs": ["run", "a b.py"], "cwd": "api", "port": 8000}]}"#);
        put(d.path(), ".vscode/launch.json", r#"{
          // 注释
          "configurations": [
            {"type": "java", "name": "App", "request": "launch", "mainClass": "a.App", "vmArgs": "-Xmx1g -ea", "envFile": "${workspaceFolder}/.env"},
            {"type": "debugpy", "name": "py", "request": "launch", "module": "pkg.main", "env": {"A": 1}},
            {"type": "node", "name": "attach", "request": "attach", "port": 9229},
            {"type": "chrome", "name": "browser", "request": "launch"},
          ],
          "compounds": [{"name": "both", "configurations": ["App", "py"], "stopAll": true}]
        }"#);
        let r = scan(d.path(), &Setup::empty(d.path()));
        let v: Vec<Value> = r.items.iter().map(|i| serde_json::to_value(&i.config).unwrap()).collect();
        assert_eq!(v[0], json!({"name": "web", "type": "npm", "script": "dev", "args": ["--host"], "manager": "npm", "port": 5173, "autoPort": true}));
        assert_eq!(v[1], json!({"name": "api", "type": "shell", "command": "uv run \"a b.py\"", "cwd": "api", "port": 8000}));
        assert_eq!(v[2], json!({"name": "App", "type": "java", "mainClass": "a.App", "vmArgs": ["-Xmx1g", "-ea"], "envFile": ["${workspaceFolder}/.env"]}));
        assert_eq!(v[3], json!({"name": "py", "type": "python", "module": "pkg.main", "env": {"A": "1"}}));
        assert_eq!(v[4], json!({"name": "both", "type": "compound", "configurations": ["App", "py"], "stopAll": true}));
        assert_eq!(r.unsupported.iter().map(|u| u.name.as_str()).collect::<Vec<_>>(), ["attach", "browser"]);
    }
}
