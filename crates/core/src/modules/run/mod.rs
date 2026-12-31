//! 运行配置：定义、启动、控制台、自动发现与导入。
pub mod build;
mod cargo;
pub mod config;
mod debugger;
pub mod declared;
pub mod discover;
mod golang;
pub mod import;
pub mod java;
pub mod maven;
pub mod session;
mod results;
mod tests_in;
mod trust;
pub mod vars;

use crate::engine::Engine;
use crate::error::{RpcError, RpcResult};
use crate::modules::files::check_root;
use crate::rpc;
use crate::types::FileId;
use config::{Config, Item};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// 控制台没有新内容时，一次读取最多等这么久。
const POLL: Duration = Duration::from_secs(20);

#[derive(Deserialize)]
struct ProjectArgs {
    project: String,
}
#[derive(Deserialize)]
struct IdArgs {
    project: String,
    id: String,
}
#[derive(Deserialize)]
struct SaveArgs {
    project: String,
    config: Config,
    shared: bool,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StartArgs {
    project: String,
    /// 已保存的配置。
    id: Option<String>,
    /// 或直接给出内容，不保存。
    config: Option<Config>,
    /// 启动之后留下一份临时配置，内容与已有的相同时就用已有的。
    #[serde(default)]
    keep: bool,
    #[serde(default)]
    options: session::Options,
}
#[derive(Deserialize)]
struct SessionArgs {
    session: String,
    #[serde(default)]
    force: bool,
}
#[derive(Deserialize)]
struct ReadArgs {
    session: String,
    from: u64,
    /// 没有新内容时等待；否则立即返回。
    #[serde(default)]
    wait: bool,
}
#[derive(Deserialize)]
struct WriteArgs {
    session: String,
    /// 为空表示输入结束。
    data: Option<String>,
}
#[derive(Deserialize)]
struct ResizeArgs {
    session: String,
    cols: u16,
    rows: u16,
}
#[derive(Deserialize)]
struct FileArgs {
    project: String,
    file: FileId,
    text: Option<String>,
}
#[derive(Deserialize)]
struct ChoiceArgs {
    project: String,
    config: Config,
    field: String,
    /// 下面两样只在记住选择时有；空的表示忘掉。
    #[serde(default)]
    value: String,
    #[serde(default)]
    text: String,
}
#[derive(Deserialize)]
struct ControlArgs {
    session: String,
    id: String,
}
#[derive(Deserialize)]
struct TrustArgs {
    project: String,
    configs: Vec<Config>,
}
#[derive(Deserialize)]
struct ImportArgs {
    project: String,
    /// 只取这些名称；缺省为先列出可以导入的。
    names: Option<Vec<String>>,
}

/// 不是关掉的语言的。
fn shown(c: &config::Config, off: &[String]) -> bool {
    off.is_empty() || crate::languages::of_run(&c.target).is_none_or(|l| off.iter().all(|o| o != l))
}

pub async fn dispatch(eng: &Arc<Engine>, cmd: &str, a: Value) -> RpcResult {
    match cmd {
        "run.list" => {
            let p = eng.project(&rpc::args::<ProjectArgs>(a)?.project)?;
            let l = config::load(&p);
            Ok(json!({"configs": l.items, "problems": l.problems, "sessions": session::infos(eng, &p.id)}))
        }
        "run.save" => {
            let a: SaveArgs = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            let item = config::save(&p, a.config, a.shared)?;
            if a.shared {
                // 自己刚写的，不必再问自己。
                trust::accept(&p, std::iter::once(&item.config))?;
            }
            eng.emit("run.changed", json!({"project": p.id}));
            rpc::ok(item)
        }
        "run.delete" => {
            let a: IdArgs = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            config::delete(&p, &a.id)?;
            eng.emit("run.changed", json!({"project": p.id}));
            Ok(Value::Null)
        }
        "run.start" => {
            let a: StartArgs = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            let item = match (a.id, a.config) {
                (Some(id), _) => config::find(&p, &id)?,
                (None, Some(c)) if a.keep => config::adopt(&p, c),
                (None, Some(mut c)) => {
                    if c.id.is_empty() {
                        // 同一个临时配置再次运行时要接替上一次的控制台。
                        c.id = format!("temp:{}", crate::util::sha1_hex(&serde_json::to_vec(&c)?));
                    }
                    Item { config: c, shared: false }
                }
                _ => return Err(RpcError::invalid("id or config is required")),
            };
            let sessions = session::start(eng, &p, item.clone(), a.options).await?;
            if a.keep {
                let live: Vec<String> = session::of_project(eng, &p.id).iter().filter(|s| !s.ended()).map(|s| s.config.id.clone()).collect();
                config::keep(&p, &item, &live)?;
                eng.emit("run.changed", json!({"project": p.id}));
            }
            Ok(json!({"sessions": sessions}))
        }
        "run.stop" => {
            let a: SessionArgs = rpc::args(a)?;
            session::stop(eng, &session::get(eng, &a.session)?, a.force);
            Ok(Value::Null)
        }
        "run.remove" => {
            session::remove(eng, &rpc::args::<SessionArgs>(a)?.session);
            Ok(Value::Null)
        }
        "run.read" => {
            let a: ReadArgs = rpc::args(a)?;
            let s = session::get(eng, &a.session)?;
            let page = if a.wait { s.out.wait(a.from, POLL, || s.ended()).await } else { s.out.read(a.from) };
            let mut v = serde_json::to_value(page)?;
            v["ended"] = s.ended().into();
            Ok(v)
        }
        "run.clear" => {
            session::get(eng, &rpc::args::<SessionArgs>(a)?.session)?.out.clear();
            Ok(Value::Null)
        }
        "run.threadDump" => rpc::ok(session::get(eng, &rpc::args::<SessionArgs>(a)?.session)?.thread_dump().await?),
        "run.tests" => {
            let s = session::get(eng, &rpc::args::<SessionArgs>(a)?.session)?;
            let p = eng.project(&s.project)?;
            let scratch = session::scratch(eng, &s.id);
            rpc::ok(tokio::task::spawn_blocking(move || results::read(&p, &s, &scratch)).await.map_err(|e| RpcError::internal(e.to_string()))?)
        }
        "run.write" => {
            let a: WriteArgs = rpc::args(a)?;
            let s = session::get(eng, &a.session)?;
            match a.data {
                Some(d) => s.write(d.as_bytes()),
                None => s.close_input(),
            }
            Ok(Value::Null)
        }
        "run.resize" => {
            let a: ResizeArgs = rpc::args(a)?;
            session::get(eng, &a.session)?.resize(a.cols, a.rows);
            Ok(Value::Null)
        }
        "run.discover" => {
            let p = eng.project(&rpc::args::<ProjectArgs>(a)?.project)?;
            let off = crate::languages::off(eng);
            rpc::ok(tokio::task::spawn_blocking(move || discover::suggest(&p.path).into_iter().chain(declared::suggest(&p)).filter(|s| shown(&s.config, &off)).collect::<Vec<_>>()).await.map_err(|e| RpcError::internal(e.to_string()))?)
        }
        "run.forFile" | "run.gutter" => {
            let a: FileArgs = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            check_root(&p, &a.file.root)?;
            let path = crate::util::join_repo_path(&a.file.root, &a.file.path)?;
            let off = crate::languages::off(eng);
            if cmd == "run.forFile" {
                return rpc::ok(discover::for_file(&path, &p.path).filter(|c| shown(c, &off)));
            }
            let text = match a.text {
                Some(t) => t,
                None => std::fs::read_to_string(&path)?,
            };
            Ok(discover::gutter(&path, &p.path, &text).into_iter().filter(|(_, c)| shown(c, &off)).map(|(line, config)| json!({"line": line, "config": config})).collect())
        }
        "run.choices" => {
            let a: ChoiceArgs = rpc::args(a)?;
            rpc::ok(declared::choices(eng, &eng.project(&a.project)?, &a.config, &a.field).await?)
        }
        "run.choose" => {
            let a: ChoiceArgs = rpc::args(a)?;
            declared::choose(&*eng.project(&a.project)?, &a.config, declared::Chosen { field: a.field, value: a.value, text: a.text })?;
            Ok(Value::Null)
        }
        "run.control" => {
            let a: ControlArgs = rpc::args(a)?;
            session::get(eng, &a.session)?.control(&a.id)?;
            Ok(Value::Null)
        }
        "run.trust" => {
            let a: TrustArgs = rpc::args(a)?;
            trust::accept(&*eng.project(&a.project)?, a.configs.iter())?;
            Ok(Value::Null)
        }
        "run.import" => {
            let a: ImportArgs = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            let (e, dir) = (eng.clone(), p.path.clone());
            let found = tokio::task::spawn_blocking(move || import::scan(&dir, &crate::modules::ide::setup(&e, &dir))).await.map_err(|e| RpcError::internal(e.to_string()))?;
            let Some(names) = a.names else { return rpc::ok(found) };
            let mut added = 0;
            for mut f in found.items.into_iter().filter(|f| names.contains(&f.config.name)) {
                f.config.temporary = false;
                match config::save(&p, f.config, false) {
                    Ok(_) => added += 1,
                    // 已有同名的保持不动。
                    Err(e) if e.code == "nameExists" => {}
                    Err(e) => return Err(e),
                }
            }
            eng.emit("run.changed", json!({"project": p.id}));
            Ok(json!({ "added": added }))
        }
        "run.modules" => {
            let p = eng.project(&rpc::args::<ProjectArgs>(a)?.project)?;
            let dir: PathBuf = p.path.clone();
            rpc::ok(tokio::task::spawn_blocking(move || java_modules(&dir)).await.map_err(|e| RpcError::internal(e.to_string()))?)
        }
        "ports.list" => rpc::ok(tokio::task::spawn_blocking(crate::ports::listeners).await.map_err(|e| RpcError::internal(e.to_string()))?),
        "ports.kill" => {
            #[derive(Deserialize)]
            struct A {
                port: u16,
                pid: u32,
            }
            let a: A = rpc::args(a)?;
            kill_owner(a.port, a.pid).await?;
            Ok(Value::Null)
        }
        _ => rpc::unknown(cmd),
    }
}

/// 项目里的 Maven / Gradle 模块目录，相对项目目录。
pub fn java_modules(dir: &std::path::Path) -> Vec<String> {
    let mut v: Vec<String> = ignore::WalkBuilder::new(dir)
        .max_depth(Some(6))
        .build()
        .flatten()
        .filter(|e| ["pom.xml", "build.gradle", "build.gradle.kts"].iter().any(|n| e.file_name() == *n))
        .filter_map(|e| Some(e.path().parent()?.strip_prefix(dir).ok()?.to_string_lossy().replace('\\', "/")))
        .map(|s| if s.is_empty() { ".".to_string() } else { s })
        .collect();
    v.sort();
    v.dedup();
    v
}

/// 结束占用端口的进程。先核对它确实还占着，进程号可能已经换了主人。
async fn kill_owner(port: u16, pid: u32) -> crate::error::Result<()> {
    let still = tokio::task::spawn_blocking(move || crate::ports::listeners().iter().any(|l| l.port == port && l.pid == pid)).await.unwrap_or(false);
    if !still {
        return Ok(());
    }
    if pid == std::process::id() {
        return Err(RpcError::invalid("Cannot end this application"));
    }
    let mut c = if cfg!(windows) {
        let mut c = tokio::process::Command::new("taskkill");
        c.args(["/T", "/F", "/PID", &pid.to_string()]);
        c
    } else {
        let mut c = tokio::process::Command::new("kill");
        c.arg(pid.to_string());
        c
    };
    crate::platform::hide_console(&mut c);
    let o = c.output().await?;
    if !o.status.success() {
        let text = [&o.stderr[..], &o.stdout[..]].concat();
        let text = std::str::from_utf8(&text).map(str::to_string).unwrap_or_else(|_| crate::platform::ansi_encoding().decode(&text).0.into_owned());
        return Err(RpcError::new("killFailed", text.trim().to_string()).with(json!({"pid": pid})));
    }
    // 端口真正释放之后再返回，调用方接着就要用它。
    for _ in 0..60 {
        if !tokio::task::spawn_blocking(move || crate::ports::is_open(port)).await.unwrap_or(false) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok(())
}
