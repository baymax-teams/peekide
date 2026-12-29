//! 内置终端：每个会话是一个伪终端里的命令解释器。输出由前端长轮询读取，与运行控制台相同。
use crate::engine::{Engine, Project};
use crate::error::{Result, RpcError, RpcResult};
use crate::modules::sdk::{self, Kind};
use crate::proc::{self, environment, find_program, get_env, set_env, Output, Proc, Spec};
use crate::rpc;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// 一次读取最多等多久；到时返回空页，由前端接着读。
const POLL: Duration = Duration::from_secs(25);
/// 按键的回显要快，只等很短的时间合并输出。
const COALESCE: Duration = Duration::from_millis(4);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Shell {
    pub id: String,
    pub name: String,
    pub program: PathBuf,
    #[serde(default)]
    pub args: Vec<String>,
}

struct Term {
    project: Option<String>,
    cwd: PathBuf,
    shell: Shell,
    /// 打开的先后。
    order: u64,
    out: Arc<Output>,
    proc: Arc<Proc>,
}
static ORDER: AtomicU64 = AtomicU64::new(0);
#[derive(Default)]
struct Terms(Mutex<BTreeMap<String, Arc<Term>>>);

#[derive(Deserialize)]
struct OpenArgs {
    project: Option<String>,
    cwd: PathBuf,
    /// `terminal.shells` 里的编号；缺省或已不存在时用第一个。
    shell: Option<String>,
    cols: u16,
    rows: u16,
}
#[derive(Deserialize)]
struct ProjectArgs {
    project: String,
}
#[derive(Deserialize)]
struct IdArgs {
    id: String,
}
#[derive(Deserialize)]
struct ReadArgs {
    id: String,
    from: u64,
}
#[derive(Deserialize)]
struct WriteArgs {
    id: String,
    data: String,
}
#[derive(Deserialize)]
struct SizeArgs {
    id: String,
    cols: u16,
    rows: u16,
}

pub async fn dispatch(eng: &Arc<Engine>, cmd: &str, a: Value) -> RpcResult {
    let terms = eng.state.get::<Terms>();
    let get = |id: &str| terms.0.lock().get(id).cloned().ok_or_else(|| RpcError::not_found("The terminal is closed"));
    match cmd {
        "terminal.shells" => {
            let git = eng.git_executable();
            rpc::ok(tokio::task::spawn_blocking(move || shells(&git)).await.map_err(|e| RpcError::internal(e.to_string()))?)
        }
        "terminal.open" => rpc::ok(open(eng, &terms, rpc::args(a)?).await?),
        "terminal.read" => {
            let a: ReadArgs = rpc::args(a)?;
            let t = get(&a.id)?;
            let page = t.out.wait_with(a.from, POLL, COALESCE, || t.proc.exit().is_some()).await;
            let mut v = serde_json::to_value(page)?;
            let exit = t.proc.exit();
            v["ended"] = exit.is_some().into();
            v["exit"] = json!(exit.and_then(|e| e.code));
            Ok(v)
        }
        "terminal.write" => {
            let a: WriteArgs = rpc::args(a)?;
            get(&a.id)?.proc.write(a.data.as_bytes());
            Ok(Value::Null)
        }
        "terminal.resize" => {
            let a: SizeArgs = rpc::args(a)?;
            get(&a.id)?.proc.resize(a.cols, a.rows);
            Ok(Value::Null)
        }
        // 项目还开着的终端：在同一个窗口里换走又换回来时接着用。
        "terminal.list" => {
            let project = rpc::args::<ProjectArgs>(a)?.project;
            let mut v: Vec<_> = terms.0.lock().iter().filter(|(_, t)| t.project.as_deref() == Some(&project) && t.proc.exit().is_none()).map(|(id, t)| (t.order, json!({"id": id, "cwd": t.cwd, "shell": t.shell.id, "name": t.shell.name}))).collect();
            v.sort_by_key(|x| x.0);
            Ok(v.into_iter().map(|x| x.1).collect())
        }
        // 用户不再要这个项目了。
        "terminal.closeAll" => {
            close(eng, Some(&rpc::args::<ProjectArgs>(a)?.project));
            Ok(Value::Null)
        }
        // 关闭标签即结束里面的一切；已经结束的只是清掉记录。
        "terminal.close" => {
            if let Some(t) = terms.0.lock().remove(&rpc::args::<IdArgs>(a)?.id) {
                t.proc.kill();
                t.out.touch();
            }
            Ok(Value::Null)
        }
        _ => rpc::unknown(cmd),
    }
}

/// 还开着的终端各属于哪个项目。
pub fn alive(eng: &Engine) -> Vec<String> {
    eng.state.get::<Terms>().0.lock().values().filter(|t| t.proc.exit().is_none()).filter_map(|t| t.project.clone()).collect()
}

/// 结束某个项目（`None` 为全部）的终端。
pub fn close(eng: &Engine, project: Option<&str>) {
    let terms = eng.state.get::<Terms>();
    terms.0.lock().retain(|_, t| {
        let gone = project.is_none() || t.project.as_deref() == project;
        if gone {
            t.proc.kill();
        }
        !gone
    });
}

async fn open(eng: &Arc<Engine>, terms: &Terms, a: OpenArgs) -> Result<Value> {
    let list = shells(&eng.git_executable());
    let shell = list.iter().find(|s| Some(&s.id) == a.shell.as_ref()).or(list.first()).ok_or_else(|| RpcError::new("noShell", "No command interpreter was found"))?;
    let mut env = environment(true, []);
    // 本应用自己用的变量不该影响用户在终端里运行的程序。
    env.retain(|(k, _)| !k.to_string_lossy().to_ascii_uppercase().starts_with("SLIMSTUDIO_"));
    let project = a.project.as_deref().map(|p| eng.project(p)).transpose()?;
    if let Some(p) = &project {
        use_project_sdks(eng, p, &a.cwd, &mut env).await;
    }
    if shell.id == "gitbash" {
        // 登录 shell 默认会切到主目录。
        set_env(&mut env, OsStr::new("CHERE_INVOKING"), "1".into());
    }
    let out = Arc::new(Output::default());
    let spec = Spec { program: shell.program.clone().into(), args: shell.args.iter().map(OsString::from).collect(), cwd: a.cwd.clone(), env, encoding: None, pty: Some((a.cols, a.rows)), deep: false };
    let proc = proc::spawn(spec, out.clone(), &eng.helper.exe)?;
    let id = crate::util::random_id();
    terms.0.lock().insert(id.clone(), Arc::new(Term { project: a.project, cwd: a.cwd, shell: shell.clone(), order: ORDER.fetch_add(1, Ordering::Relaxed), out, proc }));
    Ok(json!({"id": id, "shell": shell}))
}

/// 项目选用的 JDK、Node 等在终端里同样生效，与“运行”用的是同一份。
async fn use_project_sdks(eng: &Arc<Engine>, p: &Project, cwd: &Path, env: &mut Vec<(OsString, OsString)>) {
    for kind in [Kind::Java, Kind::Node, Kind::Python, Kind::Go] {
        let Ok(r) = sdk::resolve(eng, p, cwd, kind, None).await else { continue };
        // 项目没有要求时保持用户系统里原来的那份。
        if !matches!(r.origin.as_str(), "default" | "environment" | "newest") {
            if let Some(s) = &r.sdk {
                s.apply(env);
            }
        }
    }
}

/// 本机可用的命令解释器，推荐的在前。
fn shells(git: &Path) -> Vec<Shell> {
    let env = environment(true, []);
    let here = PathBuf::from(if cfg!(windows) { "C:\\" } else { "/" });
    let find = |n: &str| find_program(OsStr::new(n), &here, &env);
    let mut v: Vec<Shell> = vec![];
    let mut add = |id: &str, name: &str, program: Option<PathBuf>, args: &[&str]| {
        if let Some(program) = program.filter(|p| p.is_file() && !v.iter().any(|s| s.program == *p || s.id == id)) {
            v.push(Shell { id: id.into(), name: name.into(), program, args: args.iter().map(|a| a.to_string()).collect() });
        }
    };
    if cfg!(windows) {
        let dir = |k: &str| get_env(&env, k).map(PathBuf::from);
        let system = dir("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()).join("System32");
        add("pwsh", "PowerShell", find("pwsh.exe").or_else(|| dir("ProgramFiles").map(|d| d.join("PowerShell\\7\\pwsh.exe"))), &["-NoLogo"]);
        add("powershell", "Windows PowerShell", Some(system.join("WindowsPowerShell\\v1.0\\powershell.exe")), &["-NoLogo"]);
        add("cmd", "Command Prompt", Some(system.join("cmd.exe")), &[]);
        // git.exe 在安装目录的 cmd、bin 或 mingw64\bin 下。
        let exe = if git.is_absolute() { Some(git.to_path_buf()) } else { find("git.exe") };
        let bash = exe.and_then(|g| g.ancestors().skip(1).take(4).map(|d| d.join("bin\\bash.exe")).find(|b| b.is_file() && b.parent().and_then(Path::parent).is_some_and(|r| r.join("usr").is_dir())));
        add("gitbash", "Git Bash", bash, &["--login", "-i"]);
        // 这个程序总是存在，装过发行版才有用。
        let distro = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).is_some_and(|d| d.join("wsl").is_dir());
        add("wsl", "WSL", distro.then(|| system.join("wsl.exe")), &[]);
        return v;
    }
    let own = get_env(&env, "SHELL").map(PathBuf::from).filter(|p| p.is_file());
    let title = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    if let Some(p) = own {
        add(&title(&p), &title(&p), Some(p.clone()), &["-l"]);
    }
    for n in ["zsh", "bash", "fish", "sh"] {
        add(n, n, find(n), &["-l"]);
    }
    v
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_shells() {
        let v = super::shells(std::path::Path::new("git"));
        assert!(!v.is_empty());
        let ids: std::collections::HashSet<_> = v.iter().map(|s| &s.id).collect();
        assert_eq!(ids.len(), v.len(), "{v:?}");
    }
}
