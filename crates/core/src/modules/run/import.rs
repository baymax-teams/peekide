//! 读取 IDEA、Claude、VS Code 已有的运行配置。不支持的类型逐条列出，不静默丢弃。
use super::config::{strip_comments, Config};
use super::discover::make;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

#[derive(Debug, Serialize)]
pub struct Found {
    #[serde(flatten)]
    pub config: Config,
    /// "IntelliJ IDEA" | "Claude" | "VS Code"
    pub source: String,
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
        // 几处写着同一项时只取第一个。
        if self.items.iter().any(|i| i.config.name == name) {
            return;
        }
        match fields {
            Some(config) => self.items.push(Found { config, source: source.into() }),
            None => self.unsupported.push(Unsupported { name, kind: kind.into(), source: source.into() }),
        }
    }
}

pub fn scan(project: &Path) -> Import {
    let mut out = Import::default();
    idea(project, &mut out);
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

fn idea(project: &Path, out: &mut Import) {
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
            let c = idea_config(&n, name, kind, project).map(|mut c| {
                c.folder = n.attribute("folderName").map(str::to_string);
                c
            });
            out.add("IntelliJ IDEA", name.into(), kind, c);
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

fn idea_config(n: &roxmltree::Node, name: &str, kind: &str, project: &Path) -> Option<Config> {
    let option = |k: &str| n.descendants().find(|x| x.has_tag_name("option") && x.attribute("name") == Some(k)).and_then(|x| x.attribute("value")).map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
    let child = |k: &str| n.children().find(|x| x.has_tag_name(k)).and_then(|x| x.attribute("value")).map(str::to_string).filter(|v| !v.is_empty());
    // 列表的写法：<option name="goals"><list><option value="…"/></list></option>
    let list = |k: &str| -> Vec<String> { n.descendants().find(|x| x.has_tag_name("option") && x.attribute("name") == Some(k)).map(|x| x.descendants().filter(|y| *y != x && y.has_tag_name("option")).filter_map(|y| y.attribute("value")).map(str::to_string).collect()).unwrap_or_default() };
    let args = |k: &str| option(k).map(|v| split_args(&v).iter().map(|a| local_arg(a)).collect::<Vec<_>>()).unwrap_or_default();
    let dir = |v: Option<String>| v.map(|v| local(&v)).filter(|v| !v.is_empty() && v != "${workspaceFolder}");
    let module = || n.children().find(|x| x.has_tag_name("module")).and_then(|x| x.attribute("name")).and_then(|m| module_dir(project, m));
    let mut v = match kind {
        "Application" => json!({"mainClass": option("MAIN_CLASS_NAME")?, "module": module(), "vmArgs": args("VM_PARAMETERS"), "args": args("PROGRAM_PARAMETERS"), "cwd": dir(option("WORKING_DIRECTORY"))}),
        "SpringBootApplicationConfigurationType" => {
            let profiles: Vec<String> = option("ACTIVE_PROFILES").map(|p| p.split(',').map(|s| s.trim().to_string()).collect()).unwrap_or_default();
            json!({"mainClass": option("SPRING_BOOT_MAIN_CLASS")?, "module": module(), "vmArgs": args("VM_PARAMETERS"), "args": args("PROGRAM_PARAMETERS"), "cwd": dir(option("WORKING_DIRECTORY")), "profiles": profiles})
        }
        "JarApplication" => json!({"jar": local(&option("JAR_PATH")?), "vmArgs": args("VM_PARAMETERS"), "args": args("PROGRAM_PARAMETERS"), "cwd": dir(option("WORKING_DIRECTORY"))}),
        "MavenRunConfiguration" => {
            let profiles: Vec<String> = n.descendants().filter(|x| x.has_tag_name("entry") && x.attribute("value") == Some("true")).filter_map(|x| x.attribute("key")).map(str::to_string).collect();
            json!({"goals": list("goals"), "profiles": profiles, "cwd": dir(option("workingDirPath")), "skipTests": option("skipTests").as_deref() == Some("true")})
        }
        "GradleRunConfiguration" => json!({"tasks": list("taskNames"), "args": args("scriptParameters"), "cwd": dir(option("externalProjectPath"))}),
        "js.build_tools.npm" => {
            let package = child("package-json").map(|p| local(&p)).unwrap_or_default();
            let script = n.descendants().find(|x| x.has_tag_name("script")).and_then(|x| x.attribute("value")).map(str::to_string);
            let command = child("command").filter(|c| c != "run");
            json!({"command": command, "script": script, "args": child("arguments").map(|a| split_args(&a)), "cwd": package.strip_suffix("/package.json")})
        }
        "NodeJSConfigurationType" => json!({"program": local(n.attribute("path-to-js-file")?), "args": split_args(n.attribute("application-parameters").unwrap_or_default()), "runtimeArgs": split_args(n.attribute("node-parameters").unwrap_or_default()), "cwd": dir(n.attribute("working-dir").map(str::to_string))}),
        "PythonConfigurationType" => {
            let script = option("SCRIPT_NAME")?;
            let is_module = option("MODULE_MODE").as_deref() == Some("true");
            json!({"program": (!is_module).then(|| local(&script)), "module": is_module.then(|| script.clone()), "args": args("PARAMETERS"), "interpreterArgs": args("INTERPRETER_OPTIONS"), "cwd": dir(option("WORKING_DIRECTORY"))})
        }
        "ShConfigurationType" => {
            let command = if option("EXECUTE_SCRIPT_FILE").as_deref() == Some("false") { option("SCRIPT_TEXT")? } else { [Some(format!("\"{}\"", local(&option("SCRIPT_PATH")?))), option("SCRIPT_OPTIONS")].into_iter().flatten().collect::<Vec<_>>().join(" ") };
            json!({"command": command, "cwd": dir(option("SCRIPT_WORKING_DIRECTORY"))})
        }
        "CompoundRunConfigurationType" => json!({"configurations": n.children().filter(|x| x.has_tag_name("toRun")).filter_map(|x| x.attribute("name")).collect::<Vec<_>>()}),
        _ => return None,
    };
    let env: Map<String, Value> = n.descendants().filter(|x| x.has_tag_name("env")).filter_map(|x| Some((x.attribute("name")?.to_string(), local_arg(x.attribute("value")?).into()))).collect();
    if !env.is_empty() {
        v["env"] = env.into();
    }
    if v["cwd"].is_null() {
        v.as_object_mut()?.remove("cwd");
    }
    let ours = match kind {
        "Application" | "SpringBootApplicationConfigurationType" => "java",
        "JarApplication" => "jar",
        "MavenRunConfiguration" => "maven",
        "GradleRunConfiguration" => "gradle",
        "js.build_tools.npm" => "npm",
        "NodeJSConfigurationType" => "node",
        "PythonConfigurationType" => "python",
        "ShConfigurationType" => "shell",
        _ => "compound",
    };
    Some(make(name.into(), ours, v))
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
        let r = scan(d.path());
        let v: Vec<Value> = r.items.iter().map(|i| serde_json::to_value(&i.config).unwrap()).collect();
        assert_eq!(v[0], json!({"name": "后端", "folder": "服务", "type": "java", "mainClass": "demo.App", "module": "server", "vmArgs": ["-Xmx1g", "-Dx=a b"], "profiles": ["dev", "local"], "env": {"TZ": "${workspaceFolder}/x"}}));
        assert_eq!(v[1], json!({"name": "dev", "type": "npm", "script": "dev", "cwd": "web"}));
        assert_eq!(v[2], json!({"name": "打包", "type": "maven", "goals": ["clean", "package"], "profiles": ["prod"], "cwd": "server"}));
        assert_eq!(v[3], json!({"name": "job", "type": "python", "program": "py/job.py", "args": ["--a", "1"], "cwd": "py", "env": {"PYTHONUNBUFFERED": "1"}}));
        assert_eq!(v[4], json!({"name": "全部", "type": "compound", "configurations": ["后端", "dev"]}));
        assert_eq!(r.unsupported, [Unsupported { name: "Remote".into(), kind: "Remote".into(), source: "IntelliJ IDEA".into() }]);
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
        let r = scan(d.path());
        let v: Vec<Value> = r.items.iter().map(|i| serde_json::to_value(&i.config).unwrap()).collect();
        assert_eq!(v[0], json!({"name": "web", "type": "npm", "script": "dev", "args": ["--host"], "manager": "npm", "port": 5173, "autoPort": true}));
        assert_eq!(v[1], json!({"name": "api", "type": "shell", "command": "uv run \"a b.py\"", "cwd": "api", "port": 8000}));
        assert_eq!(v[2], json!({"name": "App", "type": "java", "mainClass": "a.App", "vmArgs": ["-Xmx1g", "-ea"], "envFile": ["${workspaceFolder}/.env"]}));
        assert_eq!(v[3], json!({"name": "py", "type": "python", "module": "pkg.main", "env": {"A": "1"}}));
        assert_eq!(v[4], json!({"name": "both", "type": "compound", "configurations": ["App", "py"], "stopAll": true}));
        assert_eq!(r.unsupported.iter().map(|u| u.name.as_str()).collect::<Vec<_>>(), ["attach", "browser"]);
    }
}
