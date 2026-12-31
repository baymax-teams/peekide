//! 把一项配置变成可以启动的命令。只拼装，不启动。
use super::config::{Config, Target};
use super::vars::{read_env_file, Vars};
use crate::engine::{Engine, Project};
use crate::error::{Result, RpcError};
use crate::modules::debug::Launch;
use crate::modules::sdk::{self, Kind, Sdk};
use crate::proc::{environment, find_program, get_env, set_env};
use serde_json::json;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub struct Command {
    pub program: OsString,
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
    pub env: Vec<(OsString, OsString)>,
    pub encoding: Option<&'static encoding_rs::Encoding>,
    pub terminal: bool,
    /// 给人看的命令行；脚本类配置显示用户写的内容而不是临时文件。
    pub display: String,
    /// 见 [`crate::proc::Spec::deep`]。
    pub deep: bool,
}

pub fn quote(s: &str) -> String {
    if s.is_empty() || s.contains(|c: char| c.is_whitespace() || "\"'&|<>^();$`*?#~".contains(c)) { format!("\"{}\"", s.replace('"', "\\\"")) } else { s.to_string() }
}

impl Command {
    pub fn new(program: impl Into<OsString>, args: Vec<OsString>, c: &Context) -> Self {
        let program = program.into();
        let display = std::iter::once(&program).chain(&args).map(|a| quote(&a.to_string_lossy())).collect::<Vec<_>>().join(" ");
        Self { program, args, cwd: c.cwd.clone(), env: c.env.clone(), encoding: c.encoding, terminal: c.terminal, display, deep: false }
    }
    /// 绕开 `npm.cmd`，做它做的事：找到该用的 npm 再交给 node。
    /// 经过批处理时，启动瞬间按下的 Ctrl+C 只会结束批处理里的某一步，后面照样把程序启动起来；参数里的 `%` 也会被改写。
    #[cfg(windows)]
    pub async fn without_batch(mut self) -> Self {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let direct = async {
            let shim = find_program(&self.program, &self.cwd, &self.env).filter(|_| self.program == "npm")?;
            let dir = shim.parent()?;
            let bin = dir.join("node_modules/npm/bin");
            let own = dir.join("node.exe");
            let node = if own.is_file() { own } else { find_program(OsStr::new("node"), &self.cwd, &self.env)? };
            let prefix = bin.join("npm-prefix.js");
            if !prefix.is_file() {
                return None;
            }
            let mut c = tokio::process::Command::new(&node);
            c.arg(prefix).current_dir(&self.cwd).env_clear().envs(self.env.iter().map(|(k, v)| (k, v))).creation_flags(CREATE_NO_WINDOW).kill_on_drop(true).stdin(std::process::Stdio::null());
            let out = tokio::time::timeout(std::time::Duration::from_secs(10), c.output()).await.ok()?.ok()?;
            let global = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()).join("node_modules/npm/bin/npm-cli.js");
            let cli = if global.is_absolute() && global.is_file() { global } else { bin.join("npm-cli.js") };
            cli.is_file().then_some((node, cli))
        };
        if let Some((node, cli)) = direct.await {
            self.program = node.into();
            self.args.insert(0, cli.into());
        }
        self
    }
    #[cfg(not(windows))]
    pub async fn without_batch(self) -> Self {
        self
    }
    pub fn spec(self) -> crate::proc::Spec {
        crate::proc::Spec { program: self.program, args: self.args, cwd: self.cwd, env: self.env, encoding: self.encoding, pty: self.terminal.then_some((160, 40)), deep: self.deep }
    }
}

/// 启动一项配置所需的环境：工作目录、环境变量、端口。
pub struct Context<'a> {
    pub eng: &'a Arc<Engine>,
    pub project: &'a Arc<Project>,
    pub cwd: PathBuf,
    pub env: Vec<(OsString, OsString)>,
    pub port: Option<u16>,
    pub encoding: Option<&'static encoding_rs::Encoding>,
    pub terminal: bool,
    /// 以调试方式启动。
    pub debug: Option<Arc<Launch>>,
    /// 选用过的 SDK，由会话取走展示。
    pub used: Vec<sdk::Resolved>,
    /// 用户临时选的，例如哪台设备，同样由会话展示。
    pub chosen: Vec<super::declared::Chosen>,
    /// 由清单说明的 SDK 装在哪里。
    pub sdk_home: Option<PathBuf>,
}

impl<'a> Context<'a> {
    pub fn new(eng: &'a Arc<Engine>, project: &'a Arc<Project>, c: &Config, port: Option<u16>, debug: Option<Arc<Launch>>) -> Result<Self> {
        let base = environment(c.inherit_env, []);
        let mut env = base.clone();
        let vars = |env: &[(OsString, OsString)], s: &str| Vars { project: &project.path, port, env }.expand(s);
        if let Some(p) = port {
            set_env(&mut env, OsStr::new("PORT"), p.to_string().into());
        }
        for f in &c.env_file {
            let path = Vars { project: &project.path, port, env: &env }.path(f);
            for (k, v) in read_env_file(&path)? {
                let v = vars(&env, &v);
                set_env(&mut env, OsStr::new(&k), v.into());
            }
        }
        for (k, v) in &c.env {
            let v = vars(&env, v);
            set_env(&mut env, OsStr::new(k), v.into());
        }
        let encoding = match c.encoding.as_deref().map(str::trim).filter(|e| !e.is_empty()) {
            Some(e) => Some(encoding_rs::Encoding::for_label(e.as_bytes()).ok_or_else(|| RpcError::invalid(format!("Unknown encoding {e}")))?),
            None => None,
        };
        let cwd = c.cwd.as_deref().filter(|d| !d.trim().is_empty()).map(|d| Vars { project: &project.path, port, env: &env }.path(d)).unwrap_or_else(|| project.path.clone());
        Ok(Self { eng, project, cwd, env, port, encoding, terminal: c.terminal, debug, used: vec![], chosen: vec![], sdk_home: None })
    }

    /// JVM 的调试端口。
    pub fn jvm_debug(&self) -> Option<u16> {
        self.debug.as_ref().and_then(|d| d.jvm())
    }
    /// 让 Node 进程启动时带上引导脚本；用户自己设的选项保留。
    fn node_debug(&mut self) {
        let Some(Launch::Node { options, .. }) = self.debug.as_deref() else { return };
        let mut v = get_env(&self.env, "NODE_OPTIONS").map(OsStr::to_os_string).unwrap_or_default();
        if !v.is_empty() {
            v.push(" ");
        }
        v.push(options);
        if let Some(Launch::Node { dir, .. }) = self.debug.clone().as_deref() {
            set_env(&mut self.env, OsStr::new("PEEKIDE_DEBUG_DIR"), dir.into());
        }
        set_env(&mut self.env, OsStr::new("NODE_OPTIONS"), v);
    }

    pub fn vars(&self) -> Vars<'_> {
        Vars { project: &self.project.path, port: self.port, env: &self.env }
    }

    /// 选定 SDK 并让环境变量指向它。
    pub async fn sdk(&mut self, kind: Kind, spec: &Option<String>, dir: &Path) -> Result<Sdk> {
        let r = sdk::resolve(self.eng, self.project, dir, kind, spec.as_deref()).await?;
        let s = r.clone().require()?;
        s.apply(&mut self.env);
        self.used.push(r);
        Ok(s)
    }

    /// 用户没有自己设置时才补上。
    pub fn default_env(&mut self, name: &str, value: &str) {
        if get_env(&self.env, name).is_none() {
            set_env(&mut self.env, OsStr::new(name), value.into());
        }
    }

    /// 输出经过管道时程序会自行关掉颜色；控制台认识颜色，请它们照常输出。
    fn colors(&mut self) {
        if get_env(&self.env, "NO_COLOR").is_none() {
            self.default_env("FORCE_COLOR", "1");
        }
    }

    pub fn tmp_file(&self, name: &str) -> Result<PathBuf> {
        let dir = self.eng.data_dir.join("tmp").join("run");
        std::fs::create_dir_all(&dir)?;
        Ok(dir.join(name))
    }
}

pub fn missing(what: &str) -> RpcError {
    RpcError::new("incomplete", format!("{what} is not specified")).with(json!({"field": what}))
}

/// 从 `dir` 往上到项目目录，找到含有某个文件的目录。
pub fn upward<'a>(dir: &'a Path, project: &Path, names: &[&str]) -> Option<(&'a Path, PathBuf)> {
    dir.ancestors().take_while(|d| d.starts_with(project)).find_map(|d| names.iter().map(|n| d.join(n)).find(|p| p.is_file()).map(|p| (d, p)))
}

/// npm / yarn / pnpm / bun：看 `packageManager` 字段，再看锁文件。
pub fn package_manager(dir: &Path, project: &Path) -> &'static str {
    const LOCKS: [(&str, &str); 6] = [("pnpm-lock.yaml", "pnpm"), ("yarn.lock", "yarn"), ("bun.lock", "bun"), ("bun.lockb", "bun"), ("package-lock.json", "npm"), ("npm-shrinkwrap.json", "npm")];
    for d in dir.ancestors().take_while(|d| d.starts_with(project)) {
        if let Some(v) = std::fs::read_to_string(d.join("package.json")).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) {
            if let Some(m) = v["packageManager"].as_str().and_then(|m| ["pnpm", "yarn", "bun", "npm"].into_iter().find(|n| m.starts_with(n))) {
                return m;
            }
        }
        if let Some((_, m)) = LOCKS.iter().find(|(f, _)| d.join(f).is_file()) {
            return m;
        }
    }
    "npm"
}

/// Java 与 Compound 需要先做别的事，由调用方处理。
pub async fn command(ctx: &mut Context<'_>, c: &Config) -> Result<Command> {
    let cwd = ctx.cwd.clone();
    match &c.target {
        Target::Java { .. } | Target::Compound { .. } | Target::Declared { .. } => Err(RpcError::internal("Not a plain command")),
        Target::Jar { jar, sdk, vm_args, args, utf8 } => {
            if jar.trim().is_empty() {
                return Err(missing("jar"));
            }
            let java = ctx.sdk(Kind::Java, sdk, &cwd).await?;
            let path = ctx.vars().path(jar);
            let mut a = super::java::jvm_args(ctx, *utf8, vm_args);
            a.push("-jar".into());
            a.push(path.into());
            a.extend(ctx.vars().list(args));
            Ok(Command::new(java.program().unwrap_or("java".into()), a, ctx))
        }
        Target::Maven { goals, sdk, maven, profiles, skip_tests, modules, also_make, offline, update_snapshots, threads, settings, local_repository, vm_args, args } => {
            if goals.is_empty() {
                return Err(missing("goals"));
            }
            // 自己没写 Profile 的，跟着“Maven”窗口里勾选的。
            let window = super::maven::options(ctx.project)?;
            let profiles = if profiles.is_empty() { &window.profiles } else { profiles };
            let mut a: Vec<OsString> = vec![];
            let mut flag = |on: bool, s: &str| on.then(|| a.push(s.into()));
            flag(*offline || window.offline, "-o");
            flag(*update_snapshots, "-U");
            flag(*skip_tests, "-DskipTests");
            flag(*also_make && !modules.is_empty(), "-am");
            let mut value = |k: &str, v: String| {
                a.push(k.into());
                a.push(v.into());
            };
            if !profiles.is_empty() {
                value("-P", profiles.join(","));
            }
            if !modules.is_empty() {
                value("-pl", modules.join(","));
            }
            if let Some(t) = threads.as_deref().filter(|t| !t.trim().is_empty()) {
                value("-T", t.trim().into());
            }
            if let Some(s) = settings.as_deref().filter(|s| !s.trim().is_empty()) {
                value("-s", ctx.vars().path(s).to_string_lossy().into_owned());
            }
            if let Some(r) = local_repository.as_deref().filter(|s| !s.trim().is_empty()) {
                a.push(format!("-Dmaven.repo.local={}", ctx.vars().path(r).display()).into());
            }
            // 要调试的是插件另外启动的那个 JVM，不是 Maven 自己。
            if let Some(p) = ctx.jvm_debug() {
                let agent = super::java::agent(p);
                a.push(format!("-Dmaven.surefire.debug={agent}").into());
                a.push(format!("-Dspring-boot.run.jvmArguments={agent}").into());
            }
            a.extend(ctx.vars().list(goals));
            a.extend(ctx.vars().list(args));
            maven_command(ctx, sdk, maven, vm_args, a).await
        }
        Target::Gradle { tasks, sdk, gradle, offline, args } => {
            if tasks.is_empty() {
                return Err(missing("tasks"));
            }
            ctx.sdk(Kind::Java, sdk, &cwd).await?;
            let mut a: Vec<OsString> = vec!["--console=plain".into()];
            a.extend(offline.then(|| "--offline".into()));
            a.extend(ctx.vars().list(tasks));
            // 只能用 5005 端口，见 `session::debug_port`。
            a.extend(ctx.jvm_debug().map(|_| "--debug-jvm".into()));
            a.extend(ctx.vars().list(args));
            gradle_command(ctx, gradle, a).await
        }
        Target::Npm { command, script, args, sdk, node_options, manager } => {
            let command = command.as_deref().filter(|c| !c.trim().is_empty()).unwrap_or("run");
            let script = script.as_deref().filter(|s| !s.trim().is_empty());
            if command == "run" && script.is_none() {
                return Err(missing("script"));
            }
            // 指定了工作目录就用它，否则找最近的 package.json。
            if c.cwd.is_none() && !cwd.join("package.json").is_file() {
                return Err(RpcError::new("noPackageJson", format!("package.json not found in {}", cwd.display())).with(json!({"path": cwd})));
            }
            ctx.sdk(Kind::Node, sdk, &cwd).await?;
            if let Some(o) = node_options.as_deref().filter(|o| !o.trim().is_empty()) {
                let o = ctx.vars().expand(o);
                set_env(&mut ctx.env, OsStr::new("NODE_OPTIONS"), o.into());
            }
            ctx.node_debug();
            ctx.colors();
            let manager = manager.as_deref().filter(|m| !m.trim().is_empty()).unwrap_or_else(|| package_manager(&cwd, &ctx.project.path));
            let mut a: Vec<OsString> = vec![command.into()];
            a.extend(script.filter(|_| command == "run").map(OsString::from));
            let extra = ctx.vars().list(args);
            // 只有 npm 需要 `--` 才会把参数交给脚本。
            if manager == "npm" && command == "run" && !extra.is_empty() {
                a.push("--".into());
            }
            a.extend(extra);
            Ok(Command::new(manager, a, ctx))
        }
        Target::Node { program, runtime_args, args, sdk } => {
            if program.trim().is_empty() {
                return Err(missing("program"));
            }
            let node = ctx.sdk(Kind::Node, sdk, &cwd).await?;
            ctx.node_debug();
            ctx.colors();
            let file = ctx.vars().path(program);
            let mut a = ctx.vars().list(runtime_args);
            let ts = file.extension().is_some_and(|e| ["ts", "mts", "cts", "tsx"].iter().any(|t| e.eq_ignore_ascii_case(t)));
            // 项目装了 tsx 就用它；否则交给 Node 自己（22.18 起能直接运行 TypeScript）。
            if ts && runtime_args.is_empty() && upward(&cwd, &ctx.project.path, &["node_modules/tsx/package.json"]).is_some() {
                a.extend(["--import".into(), "tsx".into()]);
            }
            a.push(file.into());
            a.extend(ctx.vars().list(args));
            Ok(Command::new(node.program().unwrap_or("node".into()), a, ctx))
        }
        Target::Python { program, module, args, sdk, interpreter_args, project_path } => {
            let py = ctx.sdk(Kind::Python, sdk, &cwd).await?;
            // 不接终端时 Python 会攒满一整块才输出，看起来像卡住。
            ctx.default_env("PYTHONUNBUFFERED", "1");
            ctx.default_env("PYTHONIOENCODING", "utf-8");
            if *project_path {
                let old = get_env(&ctx.env, "PYTHONPATH").map(OsStr::to_os_string).unwrap_or_default();
                let all = std::iter::once(ctx.project.path.clone()).chain(std::env::split_paths(&old).filter(|p| !p.as_os_str().is_empty()));
                if let Ok(v) = std::env::join_paths(all) {
                    set_env(&mut ctx.env, OsStr::new("PYTHONPATH"), v);
                }
            }
            let mut a = ctx.vars().list(interpreter_args);
            if let Some(Launch::Python { port, debugpy }) = ctx.debug.clone().as_deref() {
                a.extend(["-Xfrozen_modules=off".into(), debugpy.into(), "--listen".into(), format!("127.0.0.1:{port}").into(), "--wait-for-client".into()]);
                // 子进程没有上面的参数，调试器会为此打印几行提醒。
                ctx.default_env("PYDEVD_DISABLE_FILE_VALIDATION", "1");
            }
            match (module.as_deref().filter(|m| !m.trim().is_empty()), program.as_deref().filter(|p| !p.trim().is_empty())) {
                (Some(m), _) => a.extend(["-m".into(), ctx.vars().expand(m).into()]),
                (None, Some(p)) => a.push(ctx.vars().path(p).into()),
                _ => return Err(missing("program")),
            }
            a.extend(ctx.vars().list(args));
            Ok(Command::new(py.program().unwrap_or("python".into()), a, ctx))
        }
        Target::Go { command, package, build_args, args, sdk } => {
            let go = ctx.sdk(Kind::Go, sdk, &cwd).await?;
            let test = super::golang::is_test(command);
            let mut a: Vec<OsString> = vec![if test { "test".into() } else { "run".into() }];
            a.extend(ctx.vars().list(build_args));
            a.push(super::golang::package(ctx, package));
            let extra = ctx.vars().list(args);
            a.extend((test && !extra.is_empty()).then(|| "-args".into()));
            a.extend(extra);
            Ok(Command::new(go.program().unwrap_or("go".into()), a, ctx))
        }
        Target::Cargo { command, args, sdk, .. } => {
            super::cargo::toolchain(ctx, sdk).await?;
            let mut a: Vec<OsString> = vec![command.as_deref().filter(|c| !c.trim().is_empty()).unwrap_or("run").into()];
            a.extend(super::cargo::flags(ctx, &c.target));
            let extra = ctx.vars().list(args);
            if !extra.is_empty() {
                a.push("--".into());
                a.extend(extra);
            }
            Ok(Command::new("cargo", a, ctx))
        }
        Target::Shell { command, shell } => {
            if command.trim().is_empty() {
                return Err(missing("command"));
            }
            shell_command(ctx, command, shell.as_deref())
        }
    }
}

/// 项目自带的 `mvnw` 优先，除非明确指定了 Maven。
pub async fn maven_command(ctx: &mut Context<'_>, java: &Option<String>, maven: &Option<String>, vm_args: &[String], mut args: Vec<OsString>) -> Result<Command> {
    let cwd = ctx.cwd.clone();
    ctx.sdk(Kind::Java, java, &cwd).await?;
    super::maven::with_files(ctx.project, &mut args)?;
    if !vm_args.is_empty() {
        let v = vm_args.iter().map(|a| ctx.vars().expand(a)).collect::<Vec<_>>().join(" ");
        set_env(&mut ctx.env, OsStr::new("MAVEN_OPTS"), v.into());
    }
    let explicit = maven.as_deref().is_some_and(|m| !m.trim().is_empty());
    let wrapper = upward(&cwd, &ctx.project.path, &[if cfg!(windows) { "mvnw.cmd" } else { "mvnw" }]).map(|x| x.1).filter(|_| !explicit);
    let program: OsString = match wrapper {
        Some(w) => w.into(),
        None => ctx.sdk(Kind::Maven, maven, &cwd).await?.program().unwrap_or("mvn".into()).into(),
    };
    let mut c = Command::new(program, args, ctx);
    c.args.insert(0, "-Dstyle.color=always".into());
    Ok(c)
}

pub async fn gradle_command(ctx: &mut Context<'_>, gradle: &Option<String>, args: Vec<OsString>) -> Result<Command> {
    let cwd = ctx.cwd.clone();
    let explicit = gradle.as_deref().is_some_and(|m| !m.trim().is_empty());
    let wrapper = upward(&cwd, &ctx.project.path, &[if cfg!(windows) { "gradlew.bat" } else { "gradlew" }]).map(|x| x.1).filter(|_| !explicit);
    let program: OsString = match wrapper {
        Some(w) => w.into(),
        None => ctx.sdk(Kind::Gradle, gradle, &cwd).await?.program().unwrap_or("gradle".into()).into(),
    };
    Ok(Command::new(program, args, ctx))
}

pub const SHELLS: [&str; 4] = ["cmd", "powershell", "bash", "sh"];

/// 命令写成临时脚本再执行：引号、换行、管道都按用户写的来，不必猜各种外壳的转义规则。
pub fn shell_command(ctx: &Context<'_>, text: &str, shell: Option<&str>) -> Result<Command> {
    let shell = shell.filter(|s| !s.trim().is_empty()).unwrap_or(if cfg!(windows) { "cmd" } else { "sh" });
    if !SHELLS.contains(&shell) {
        return Err(RpcError::invalid(format!("Unknown shell {shell}")));
    }
    let text = ctx.vars().expand(text);
    let id = &crate::util::sha1_hex(format!("{shell}\n{text}").as_bytes())[..16];
    let crlf = |s: &str| crate::util::to_lf(s).replace('\n', "\r\n");
    let (file, body): (String, Vec<u8>) = match shell {
        // 控制台切到 UTF-8，中文与其他程序的输出才一致。
        "cmd" => (format!("{id}.cmd"), format!("@echo off\r\nchcp 65001>nul\r\n{}\r\n", crlf(&text)).into_bytes()),
        // 没有 BOM 时 Windows PowerShell 会按旧编码读脚本。
        "powershell" => (format!("{id}.ps1"), format!("\u{feff}[Console]::OutputEncoding = [Text.Encoding]::UTF8\r\n{}\r\n", crlf(&text)).into_bytes()),
        _ => (format!("{id}.sh"), format!("{}\n", crate::util::to_lf(&text)).into_bytes()),
    };
    let path = ctx.tmp_file(&file)?;
    std::fs::write(&path, body)?;
    let (program, mut args): (OsString, Vec<OsString>) = match shell {
        "cmd" => (path.clone().into(), vec![]),
        "powershell" => {
            let exe = if find_program(OsStr::new("pwsh"), &ctx.cwd, &ctx.env).is_some() { "pwsh" } else { "powershell" };
            (exe.into(), ["-NoLogo", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File"].map(OsString::from).to_vec())
        }
        // Windows 自带的 bash.exe 是 WSL 的入口，路径与环境都不同；用 Git 附带的。
        "bash" if cfg!(windows) => (git_bash(ctx.eng).ok_or_else(|| RpcError::new("programNotFound", "Git Bash not found").with(json!({"program": "bash"})))?.into(), vec![]),
        s => (s.into(), vec![]),
    };
    if shell != "cmd" {
        args.push(path.into());
    }
    let mut c = Command::new(program, args, ctx);
    c.display = text.trim().to_string();
    Ok(c)
}

fn git_bash(eng: &Engine) -> Option<PathBuf> {
    let git = eng.git_executable();
    git.ancestors().skip(1).take(3).map(|d| d.join("bin").join("bash.exe")).find(|p| p.is_file())
}
