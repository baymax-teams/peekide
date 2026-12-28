//! Go：调试之前先自己编译。`go run` 与 `go test` 会去掉调试信息，也不关优化。
use super::build::{quote, Command, Context};
use super::config::{Config, Target};
use super::session::{step, Session};
use crate::engine::Engine;
use crate::error::{Result, RpcError};
use crate::modules::sdk::Kind;
use crate::proc::ask;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub fn is_test(command: &Option<String>) -> bool {
    command.as_deref().map(str::trim) == Some("test")
}
/// 要运行的包，没填时为当前目录。
pub fn package(ctx: &Context<'_>, package: &str) -> OsString {
    if package.trim().is_empty() { ".".into() } else { ctx.vars().expand(package.trim()).into() }
}

/// 要带一个值的测试选项。
const VALUED: [&str; 24] = [
    "run", "bench", "count", "timeout", "cpu", "parallel", "benchtime", "skip", "list", "fuzz", "fuzztime", "fuzzminimizetime", "shuffle", "cpuprofile", "memprofile", "memprofilerate", "blockprofile",
    "blockprofilerate", "mutexprofile", "mutexprofilefraction", "trace", "outputdir", "fuzzcachedir", "testlogfile",
];
const SWITCHES: [&str; 5] = ["v", "short", "failfast", "benchmem", "fullpath"];

/// `go test` 的选项分成两份：编译用的，和交给测试程序的（名字前要加上 `test.`）。
fn split(args: &[OsString]) -> (Vec<OsString>, Vec<OsString>) {
    let (mut build, mut run) = (vec![], vec![]);
    let mut rest = args.iter();
    while let Some(a) = rest.next() {
        let text = a.to_string_lossy();
        let Some(flag) = text.strip_prefix('-').map(|f| f.strip_prefix('-').unwrap_or(f)) else {
            build.push(a.clone());
            continue;
        };
        let (name, value) = flag.split_once('=').map_or((flag, None), |(n, v)| (n, Some(v.to_string())));
        let name = name.strip_prefix("test.").unwrap_or(name);
        if name == "args" {
            run.extend(rest.by_ref().cloned());
        } else if VALUED.contains(&name) {
            let value = value.unwrap_or_else(|| rest.next().map(|v| v.to_string_lossy().into_owned()).unwrap_or_default());
            run.push(format!("-test.{name}={value}").into());
        } else if SWITCHES.contains(&name) {
            run.push(format!("-test.{name}={}", value.as_deref().unwrap_or("true")).into());
        } else if name != "json" {
            build.push(a.clone());
        }
    }
    (build, run)
}

/// 编译出带调试信息的程序，返回由 Delve 启动它的命令。
pub async fn debug(eng: &Arc<Engine>, s: &Arc<Session>, ctx: &mut Context<'_>, c: &Config, dlv: &Path, port: u16, dir: &Path) -> Result<Command> {
    let Target::Go { command, package: p, build_args, args, sdk } = &c.target else { return Err(RpcError::internal("Not a Go configuration")) };
    let test = is_test(command);
    let cwd = ctx.cwd.clone();
    let go = ctx.sdk(Kind::Go, sdk, &cwd).await?.program().unwrap_or("go".into());
    let package = package(ctx, p);
    let given = ctx.vars().list(build_args);
    let (build, mut run) = if test { split(&given) } else { (given, vec![]) };

    let mut list: Vec<String> = vec!["list".into(), "-f".into(), "{{.Dir}}".into()];
    list.extend(build.iter().map(|a| a.to_string_lossy().into_owned()));
    list.push(package.to_string_lossy().into_owned());
    let list: Vec<&str> = list.iter().map(String::as_str).collect();
    let dirs = ask(&go, &list, Some(&ctx.env), Some(&cwd)).await.unwrap_or_default();
    if dirs.lines().count() > 1 {
        return Err(RpcError::new("onePackage", "Only one package can be debugged at a time"));
    }
    let home = dirs.lines().next().map(PathBuf::from).filter(|d| d.is_dir());

    let name = home.as_deref().unwrap_or(&cwd).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or("main".into());
    let exe = dir.join(format!("{name}{}{}", if test { ".test" } else { "" }, std::env::consts::EXE_SUFFIX));
    let mut a: Vec<OsString> = if test { vec!["test".into(), "-c".into()] } else { vec!["build".into()] };
    a.extend(["-gcflags=all=-N -l".into(), "-o".into(), exe.clone().into()]);
    a.extend(build);
    a.push(package);
    let terminal = std::mem::replace(&mut ctx.terminal, false);
    step(eng, s, Command::new(go, a, ctx)).await?;
    ctx.terminal = terminal;
    if !exe.is_file() {
        // 没有测试文件的包，`go test -c` 不会生成程序。
        return Err(RpcError::new("noTests", "The package has no tests"));
    }

    // 测试在包所在的目录里运行。
    if let Some(d) = home.filter(|_| test) {
        ctx.cwd = d;
    }
    run.extend(ctx.vars().list(args));
    let display = std::iter::once(exe.as_os_str()).chain(run.iter().map(|a| a.as_os_str())).map(|a| quote(&a.to_string_lossy())).collect::<Vec<_>>().join(" ");
    let mut a: Vec<OsString> = vec!["exec".into(), "--headless".into(), format!("--listen=127.0.0.1:{port}").into(), "--api-version=2".into(), "--check-go-version=false".into(), exe.into(), "--".into()];
    a.extend(run);
    let mut cmd = super::debugger::hosted(ctx, dlv, a, None);
    if cfg!(target_os = "macos") {
        crate::relay::carry(&mut cmd.env);
    }
    cmd.display = display;
    Ok(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_flags_are_split() {
        let v = |l: &[&str]| l.iter().map(OsString::from).collect::<Vec<_>>();
        let (b, r) = split(&v(&["-v", "-tags", "x y", "-run", "^TestA$", "--count=1", "-race", "-short=false", "-json", "-args", "-v", "a"]));
        assert_eq!((b, r), (v(&["-tags", "x y", "-race"]), v(&["-test.v=true", "-test.run=^TestA$", "-test.count=1", "-test.short=false", "-v", "a"])));
    }
}
