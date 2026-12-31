//! 以调试方式启动时要多做的事：找到或安装调试器，选定端口，准备命令。
use super::build::{Command, Context};
use super::config::{Config, Target};
use super::session::{step, Session};
use crate::engine::{Engine, Project};
use crate::error::{Result, RpcError};
use crate::helper::RELAY_FLAG;
use crate::modules::debug::{self, go, python, rust, Launch};
use crate::modules::ext;
use crate::modules::sdk::Kind;
use crate::ports;
use serde_json::json;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// 能不能断点调试。Maven、Gradle 只有会另外启动 JVM 的目标才行。
pub fn debuggable(t: &Target) -> bool {
    let any = |l: &[String], f: &dyn Fn(&str) -> bool| l.iter().any(|g| f(g));
    match t {
        Target::Java { .. } | Target::Jar { .. } | Target::Node { .. } | Target::Python { .. } | Target::Go { .. } => true,
        Target::Npm { command, .. } => command.as_deref().is_none_or(|c| matches!(c.trim(), "" | "run" | "test" | "start" | "exec")),
        Target::Cargo { command, .. } => command.as_deref().is_none_or(|c| matches!(c.trim(), "" | "run" | "r" | "test" | "t")),
        Target::Maven { goals, .. } => any(goals, &|g| matches!(g, "test" | "package" | "verify" | "install" | "integration-test" | "surefire:test") || g.ends_with("spring-boot:run")),
        Target::Gradle { tasks, .. } => any(tasks, &|t| matches!(t.rsplit(':').next(), Some("test" | "run" | "bootRun"))),
        Target::Declared { kind, fields } => ext::run_kind(kind).is_some_and(|(_, r)| r.debug.as_ref().is_some_and(|d| d.field.as_ref().is_none_or(|f| r.holds(f, &d.is, fields)))),
        _ => false,
    }
}

/// 不随语言自带、要另外安装的调试器。
enum Tool {
    Debugpy(python::setup::Python),
    Delve(go::setup::Toolchain),
    CodeLldb,
}

impl Tool {
    /// 这项配置要用的；不需要时返回 None。
    async fn of(eng: &Arc<Engine>, p: &Arc<Project>, c: &Config) -> Result<Option<Self>> {
        let mut ctx = Context::new(eng, p, c, None, None)?;
        let cwd = ctx.cwd.clone();
        Ok(match &c.target {
            Target::Python { sdk, .. } => {
                let program = ctx.sdk(Kind::Python, sdk, &cwd).await?.program().unwrap_or("python".into());
                Some(Self::Debugpy(python::setup::probe(&program).await?))
            }
            Target::Go { sdk, .. } => {
                let sdk = ctx.sdk(Kind::Go, sdk, &cwd).await?;
                Some(Self::Delve(go::setup::Toolchain::new(eng, &sdk, &cwd).await))
            }
            Target::Cargo { .. } if debuggable(&c.target) => {
                // 没有适合这台电脑的版本时，在询问之前就说明。
                rust::setup::package()?;
                Some(Self::CodeLldb)
            }
            _ => None,
        })
    }
    fn ready(&self, eng: &Engine) -> Option<PathBuf> {
        match self {
            Self::Debugpy(py) => py.debugpy(eng),
            Self::Delve(t) => t.ready().map(Path::to_path_buf),
            Self::CodeLldb => rust::setup::find(eng),
        }
    }
    /// (代号, 名称)
    fn name(&self) -> (&'static str, &'static str) {
        match self {
            Self::Debugpy(_) => ("debugpy", "debugpy"),
            Self::Delve(_) => ("delve", "Delve"),
            Self::CodeLldb => ("codelldb", "CodeLLDB"),
        }
    }
    async fn install(&self, eng: &Arc<Engine>, p: &Arc<Project>, s: &Arc<Session>) -> Result<PathBuf> {
        let mut ctx = Context::new(eng, p, &s.config, None, None)?;
        ctx.terminal = false;
        match self {
            Self::Debugpy(py) => {
                let (program, args, to) = py.install(eng)?;
                step(eng, s, Command::new(program, args, &ctx)).await?;
                py.installed(eng, &to)
            }
            Self::Delve(t) => {
                let (program, args, env, to) = t.install(eng)?;
                (ctx.env, ctx.cwd) = (env, to.clone());
                step(eng, s, Command::new(program, args, &ctx)).await?;
                t.installed(eng, &to)
            }
            Self::CodeLldb => {
                let file = eng.data_dir.join("tools").join("codelldb").join("download.vsix");
                std::fs::create_dir_all(file.parent().unwrap())?;
                let (url, _) = rust::setup::package()?;
                // 上次下载完了，却没来得及解开。
                if file.is_file() {
                    if let Ok(p) = rust::setup::install(eng, file.clone()).await {
                        return Ok(p);
                    }
                }
                // 断了可以接着下；内容对不对由校验和把关。
                let args = ["-fL", "--retry", "3", "-C", "-", "--progress-bar", "-o"].map(OsString::from).into_iter().chain([file.clone().into(), url.into()]).collect();
                step(eng, s, Command::new("curl", args, &ctx)).await?;
                let r = rust::setup::install(eng, file.clone()).await;
                if r.is_err() {
                    let _ = std::fs::remove_file(file);
                }
                r
            }
        }
    }
}

/// 缺调试器时先问过用户再下载。
pub async fn check(eng: &Arc<Engine>, p: &Arc<Project>, c: &Config) -> Result<()> {
    match Tool::of(eng, p, c).await? {
        Some(t) if t.ready(eng).is_none() => {
            let (kind, name) = t.name();
            Err(RpcError::new("debuggerMissing", format!("{name} is not installed")).with(json!({"kind": kind, "name": c.name, "path": eng.data_dir.join("tools")})))
        }
        _ => Ok(()),
    }
}
/// 找到调试器，没有就安装。
pub async fn provide(eng: &Arc<Engine>, p: &Arc<Project>, s: &Arc<Session>) -> Result<Option<PathBuf>> {
    let Some(t) = Tool::of(eng, p, &s.config).await? else { return Ok(None) };
    match t.ready(eng) {
        Some(f) => Ok(Some(f)),
        None => t.install(eng, p, s).await.map(Some),
    }
}

/// 怎样以调试方式启动，以及要一直占到程序监听为止的端口。
pub fn launch(eng: &Engine, c: &Config, tool: Option<PathBuf>) -> Result<(Launch, Option<ports::Held>)> {
    if let Some(tool) = tool {
        // 不从各调试器常用的端口开始：用户自己的程序或别的编辑器可能正要用它。
        let held = ports::hold_from(rand::random_range(20_000..40_000)).ok_or_else(|| RpcError::new("debugPortBusy", "No free port for debugging"))?;
        let port = held.port();
        let how = match c.target {
            Target::Go { .. } => Launch::Go { port, dlv: tool },
            Target::Cargo { .. } => Launch::Rust { port, adapter: tool, open: Default::default() },
            _ => Launch::Python { port, debugpy: tool },
        };
        return Ok((how, Some(held)));
    }
    if matches!(c.target, Target::Declared { .. }) {
        return Ok((Launch::Declared(Default::default()), None));
    }
    if matches!(c.target, Target::Node { .. } | Target::Npm { .. }) {
        return Ok((debug::Launch::node(eng)?, None));
    }
    let held = jvm_port(c)?;
    Ok((Launch::Jvm(held.port()), Some(held)))
}

/// Gradle 的 `--debug-jvm` 端口写死在 5005；其余的找一个空闲的。
fn jvm_port(c: &Config) -> Result<ports::Held> {
    if matches!(c.target, Target::Gradle { .. }) {
        return ports::hold(5005).ok_or_else(|| RpcError::new("debugPortBusy", "Gradle always debugs on port 5005, which is in use").with(json!({"port": 5005})));
    }
    ports::hold_from(5005).ok_or_else(|| RpcError::new("debugPortBusy", "No free port for debugging"))
}

/// 由调试器启动程序的命令。macOS 与 Linux 上隔着一个转发进程：停止信号要发给程序，而不是调试器。
/// `pipes`：调试器不会把自己的输入输出交给程序时，经由这个目录里的管道转接。
pub fn hosted(ctx: &Context<'_>, debugger: &Path, args: Vec<OsString>, pipes: Option<&Path>) -> Command {
    if cfg!(windows) {
        return Command::new(debugger, args, ctx);
    }
    let mut a: Vec<OsString> = vec![RELAY_FLAG.into(), pipes.map(OsString::from).unwrap_or_default(), debugger.into()];
    a.extend(args);
    Command { deep: true, ..Command::new(&ctx.eng.helper.exe, a, ctx) }
}

/// 放编译出来的程序的目录，用完删掉。顺便清掉以前没删成的。
pub fn scratch(eng: &Engine, id: &str) -> Result<PathBuf> {
    let base = eng.data_dir.join("tmp").join("debug-build");
    for e in std::fs::read_dir(&base).into_iter().flatten().flatten() {
        let old = e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|d| d > Duration::from_secs(24 * 3600)));
        if old {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    let dir = base.join(id);
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}
