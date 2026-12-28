//! Rust：调试之前先用 cargo 编译，再从它的输出里找到要启动的程序。
use super::build::{quote, Command, Context};
use super::config::{Config, Target};
use super::session::{step, Session};
use crate::engine::Engine;
use crate::error::{Result, RpcError};
use crate::modules::debug::dap::Opening;
use crate::modules::debug::rust::{opening, Program};
use crate::modules::sdk::{self, Kind};
use crate::proc::{ask, get_env, set_env};
use parking_lot::Mutex;
use serde_json::Value as Json;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub fn is_test(command: &Option<String>) -> bool {
    matches!(command.as_deref().map(str::trim), Some("test" | "t"))
}

/// 选定工具链。没装 rustup 也可能有 cargo；只有明确指定时才必须找到它。
pub async fn toolchain(ctx: &mut Context<'_>, sdk: &Option<String>) -> Result<()> {
    let r = sdk::resolve(ctx.eng, ctx.project, &ctx.cwd, Kind::Rust, sdk.as_deref()).await?;
    if r.sdk.is_some() || r.spec.is_some() {
        r.clone().require()?.apply(&mut ctx.env);
        ctx.used.push(r);
    }
    ctx.default_env("CARGO_TERM_COLOR", "always");
    Ok(())
}
/// 子命令后面、`--` 前面的部分。
pub fn flags(ctx: &Context<'_>, t: &Target) -> Vec<OsString> {
    let Target::Cargo { package, bin, features, release, cargo_args, .. } = t else { return vec![] };
    let mut a: Vec<OsString> = vec![];
    for (k, v) in [("-p", package), ("--bin", bin)] {
        if let Some(v) = v.as_deref().filter(|v| !v.trim().is_empty()) {
            a.extend([k.into(), v.into()]);
        }
    }
    if !features.is_empty() {
        a.extend(["--features".into(), features.join(",").into()]);
    }
    a.extend(release.then(|| "--release".into()));
    a.extend(ctx.vars().list(cargo_args));
    a
}

/// 后面要跟一个值的选项。
const VALUED: [&str; 19] = [
    "-p", "--package", "--exclude", "--bin", "--example", "--test", "--bench", "-F", "--features", "-j", "--jobs", "--profile", "--target", "--target-dir", "--manifest-path", "--color", "--config", "-Z", "--message-format",
];
/// `cargo test` 里测试的名字：不是选项，也不是选项的值。
fn test_name(flags: &[OsString]) -> Option<String> {
    let mut rest = flags.iter().map(|f| f.to_string_lossy());
    while let Some(f) = rest.next() {
        if VALUED.contains(&&*f) {
            rest.next();
        } else if !f.starts_with('-') {
            return Some(f.into_owned());
        }
    }
    None
}

/// 项目自己有没有调低调试信息。那样停下来看不到变量，调试时要补全，也就要另外编译一遍。
fn trimmed(manifest: &str, release: bool) -> bool {
    let want = if release { "[profile.release]" } else { "[profile.dev]" };
    let mut inside = false;
    for l in manifest.lines().map(str::trim) {
        if l.starts_with('[') {
            inside = l == want;
        } else if let Some(v) = l.strip_prefix("debug").and_then(|r| r.trim_start().strip_prefix('=')).filter(|_| inside) {
            let v = v.split('#').next().unwrap_or_default().trim().trim_matches(['"', '\'']);
            return !matches!(v, "2" | "true" | "full");
        }
    }
    release
}

/// 编译出来的一个程序。
struct Built {
    name: String,
    exe: PathBuf,
    test: bool,
    manifest: PathBuf,
    package: String,
}
fn built(lines: &[Json]) -> Vec<Built> {
    let one = |v: &Json| {
        let text = |v: &Json| v.as_str().map(String::from);
        Some(Built { name: text(&v["target"]["name"])?, exe: text(&v["executable"])?.into(), test: v["profile"]["test"] == true, manifest: text(&v["manifest_path"])?.into(), package: text(&v["package_id"])? })
    };
    lines.iter().filter(|v| v["reason"] == "compiler-artifact").filter_map(one).collect()
}

/// 有几个可以运行的程序时，按包里写的 `default-run` 选。
fn pick(mut all: Vec<Built>) -> Result<Built> {
    if all.len() > 1 {
        let default = std::fs::read_to_string(&all[0].manifest).ok().and_then(|t| t.lines().find_map(|l| Some(l.trim().strip_prefix("default-run")?.trim_start().strip_prefix('=')?.trim().trim_matches(['"', '\'']).to_string())));
        match all.iter().position(|b| Some(&b.name) == default.as_ref()) {
            Some(i) => return Ok(all.swap_remove(i)),
            None => return Err(RpcError::new("severalPrograms", format!("There are several programs; choose one of them: {}", all.iter().map(|b| b.name.as_str()).collect::<Vec<_>>().join(", ")))),
        }
    }
    all.pop().ok_or_else(|| RpcError::new("noProgram", "Cargo did not build any program"))
}

/// 编译，并备好交给 CodeLLDB 的内容；返回启动 CodeLLDB 的命令。
pub async fn debug(eng: &Arc<Engine>, s: &Arc<Session>, ctx: &mut Context<'_>, c: &Config, adapter: &Path, port: u16, open: &Mutex<Option<Opening>>, dir: &Path) -> Result<Command> {
    let Target::Cargo { command, args, sdk, .. } = &c.target else { return Err(RpcError::internal("Not a Cargo configuration")) };
    let test = is_test(command);
    toolchain(ctx, sdk).await?;
    let program_env = ctx.env.clone();
    // 发布模式默认不带调试信息，有的项目还会在开发模式里去掉一部分。
    for k in ["CARGO_PROFILE_DEV_DEBUG", "CARGO_PROFILE_RELEASE_DEBUG"] {
        ctx.default_env(k, "2");
    }
    ctx.default_env("CARGO_PROFILE_RELEASE_STRIP", "none");

    let flags = flags(ctx, &c.target);
    let mut a: Vec<OsString> = if test { vec!["test".into(), "--no-run".into()] } else { vec!["build".into()] };
    a.extend(flags.iter().cloned());
    let terminal = std::mem::replace(&mut ctx.terminal, false);
    let root = ask(Path::new("cargo"), &["locate-project", "--workspace", "--message-format", "plain"], Some(&ctx.env), Some(&ctx.cwd)).await;
    let release = flags.iter().any(|f| f == "--release" || f == "-r");
    if root.and_then(|r| std::fs::read_to_string(r).ok()).is_some_and(|t| trimmed(&t, release)) {
        s.out.push(crate::proc::Stream::Info, "Full debug information is turned on so that variables can be shown; the first build takes longer\n");
    }
    step(eng, s, Command::new("cargo", a.clone(), ctx)).await?;
    // 已经编译好了，这一遍只为拿到程序的位置。
    a.insert(1, "--message-format=json".into());
    let mut p = tokio::process::Command::new(crate::proc::find_program(OsStr::new("cargo"), &ctx.cwd, &ctx.env).unwrap_or("cargo".into()));
    p.args(&a).current_dir(&ctx.cwd).env_clear().envs(ctx.env.iter().map(|(k, v)| (k, v))).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).kill_on_drop(true);
    crate::platform::hide_console(&mut p);
    let out = p.output().await?.stdout;
    let lines: Vec<Json> = out.split(|b| *b == b'\n').filter(|l| l.starts_with(b"{")).filter_map(|l| serde_json::from_slice(l).ok()).collect();
    ctx.terminal = terminal;

    let all: Vec<Built> = built(&lines).into_iter().filter(|b| b.test == test).collect();
    let sysroot = ask(Path::new("rustc"), &["--print", "sysroot"], Some(&ctx.env), Some(&ctx.cwd)).await;
    let env = |b: &Built| {
        // cargo 自己启动程序时会设这些。
        let mut env = program_env.clone();
        let home = b.manifest.parent().unwrap_or(&ctx.cwd);
        set_env(&mut env, OsStr::new("CARGO_MANIFEST_DIR"), home.into());
        if let Some(d) = lines.iter().find(|v| v["reason"] == "build-script-executed" && v["package_id"] == b.package.as_str()).and_then(|v| v["out_dir"].as_str()) {
            set_env(&mut env, OsStr::new("OUT_DIR"), d.into());
        }
        let name = if cfg!(windows) { "PATH" } else if cfg!(target_os = "macos") { "DYLD_FALLBACK_LIBRARY_PATH" } else { "LD_LIBRARY_PATH" };
        let near = b.exe.parent().unwrap_or(home);
        let mut dirs = vec![near.to_path_buf(), near.join("deps")];
        dirs.extend(sysroot.iter().map(|r| Path::new(r).join(if cfg!(windows) { "bin" } else { "lib" })));
        let old = get_env(&env, name).map(OsStr::to_os_string).unwrap_or_default();
        dirs.extend(std::env::split_paths(&old).filter(|d| !d.as_os_str().is_empty()));
        if let Ok(v) = std::env::join_paths(dirs) {
            set_env(&mut env, OsStr::new(name), v);
        }
        env
    };

    let mut run = vec![];
    let program = if test {
        let name = test_name(&flags);
        run.extend(name.iter().map(OsString::from));
        // 库、每个程序、tests 目录下的每个文件各是一个测试程序，找到真正有这个测试的。
        let mut found = vec![];
        for b in all {
            let mut a: Vec<&str> = name.iter().map(String::as_str).collect();
            a.extend(["--list", "--format", "terse"]);
            let list = ask(&b.exe, &a, Some(&env(&b)), b.manifest.parent()).await.unwrap_or_default();
            let exact = name.as_ref().is_some_and(|n| list.lines().any(|l| l.strip_suffix(": test").is_some_and(|t| t == n || t.ends_with(&format!("::{n}")))));
            if list.lines().any(|l| l.ends_with(": test")) {
                found.push((!exact, b));
            }
        }
        found.sort_by_key(|f| f.0);
        let others: Vec<String> = found.iter().skip(1).map(|f| f.1.name.clone()).collect();
        if !others.is_empty() {
            s.out.push(crate::proc::Stream::Info, &format!("Only one test program is debugged; not run: {}\n", others.join(", ")));
        }
        found.into_iter().next().map(|f| f.1).ok_or_else(|| RpcError::new("noTests", "No test matches"))?
    } else {
        pick(all)?
    };
    let env = env(&program);
    run.extend(ctx.vars().list(args));
    let cwd = if test { program.manifest.parent().map(Path::to_path_buf).unwrap_or(ctx.cwd.clone()) } else { ctx.cwd.clone() };
    let display = std::iter::once(program.exe.as_os_str()).chain(run.iter().map(|a| a.as_os_str())).map(|a| quote(&a.to_string_lossy())).collect::<Vec<_>>().join(" ");
    let pipes = cfg!(unix).then_some(dir);
    *open.lock() = Some(opening(eng, &Program { exe: program.exe, args: run, cwd, env }, pipes)?);

    // 从这里起是适配器自己的环境：它靠 rustc 找到显示标准库类型用的脚本。
    set_env(&mut ctx.env, OsStr::new("RUST_LOG"), "off".into());
    set_env(&mut ctx.env, OsStr::new("LLDB_LAUNCH_INFERIORS_WITHOUT_CONSOLE"), "1".into());
    ctx.env.retain(|(k, _)| !["PYTHONHOME", "PYTHONPATH", "PYTHONSTARTUP"].iter().any(|n| k.eq_ignore_ascii_case(n)));
    let mut cmd = super::debugger::hosted(ctx, adapter, vec!["--port".into(), port.to_string().into()], pipes);
    cmd.display = display;
    Ok(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_names_are_found_between_options() {
        let v = |l: &[&str]| test_name(&l.iter().map(OsString::from).collect::<Vec<_>>());
        assert_eq!(v(&["-p", "core", "--features", "a", "adds"]), Some("adds".into()));
        assert_eq!(v(&["--lib", "--profile", "dev"]), None);
    }

    #[test]
    fn trimmed_debug_information_is_noticed() {
        assert!(trimmed("[profile.dev]\ndebug = 1 # small\n", false) && trimmed("[profile.dev]\ndebug = \"line-tables-only\"\n", false));
        assert!(!trimmed("[profile.dev]\ndebug = \"full\"\n", false) && !trimmed("[package]\n[profile.dev.package.\"*\"]\ndebug = false\n", false));
        assert!(trimmed("", true) && !trimmed("[profile.release]\ndebug = true\n", true));
    }

    #[test]
    fn programs_are_picked() {
        let d = tempfile::tempdir().unwrap();
        let m = d.path().join("Cargo.toml");
        let lines = |names: &[&str]| names.iter().map(|n| json!({"reason": "compiler-artifact", "target": {"name": n}, "executable": n, "profile": {"test": false}, "manifest_path": m, "package_id": "x"})).collect::<Vec<_>>();
        std::fs::write(&m, "[package]\nname = \"x\"\n").unwrap();
        assert_eq!(pick(built(&lines(&["a"]))).unwrap().name, "a");
        assert!(pick(built(&lines(&["a", "b"]))).err().unwrap().message.ends_with("a, b"));
        std::fs::write(&m, "[package]\ndefault-run = \"b\"\n").unwrap();
        assert_eq!(pick(built(&lines(&["a", "b"]))).unwrap().name, "b");
        assert_eq!(pick(vec![]).err().unwrap().code, "noProgram");
    }
}
