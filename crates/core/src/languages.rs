//! 用不着的语言可以关掉：不找它的 SDK，不给运行建议，行号旁不出按钮，也不启动它的语言服务器。
//! 已有的配置和断点都留着，运行时说明是关着的。由扩展清单说明的，以扩展的编号为准。
use crate::engine::Engine;
use crate::error::{Result, RpcError};
use crate::modules::ext;
use crate::modules::lang::servers::Server;
use crate::modules::run::config::{Config, Target};
use crate::modules::sdk::Kind;
use serde_json::json;

pub const JAVA: &str = "java";
pub const NODE: &str = "node";
pub const PYTHON: &str = "python";
pub const GO: &str = "go";
pub const RUST: &str = "rust";

pub fn known(id: &str) -> bool {
    [JAVA, NODE, PYTHON, GO, RUST].contains(&id) || ext::all().iter().any(|e| e.manifest.id == id)
}
/// 关掉的那些。
pub fn off(eng: &Engine) -> Vec<String> {
    eng.settings.get().languages.off
}

/// 命令、组合不属于哪种语言。
pub fn of_run(t: &Target) -> Option<&'static str> {
    Some(match t {
        Target::Java { .. } | Target::Jar { .. } | Target::Maven { .. } | Target::Gradle { .. } => JAVA,
        Target::Npm { .. } | Target::Node { .. } => NODE,
        Target::Python { .. } => PYTHON,
        Target::Go { .. } => GO,
        Target::Cargo { .. } => RUST,
        Target::Declared { kind, .. } => &ext::run_kind(kind)?.0.id,
        _ => return None,
    })
}
pub fn of_sdk(k: Kind) -> Option<&'static str> {
    Some(match k {
        Kind::Java | Kind::Maven | Kind::Gradle => JAVA,
        Kind::Node => NODE,
        Kind::Python => PYTHON,
        Kind::Go => GO,
        Kind::Rust => RUST,
        Kind::Declared(id) => &ext::all().iter().find(|e| e.manifest.sdks.iter().any(|s| s.id == id))?.manifest.id,
    })
}
pub fn of_server(s: Server) -> Option<&'static str> {
    Some(match s {
        Server::Java => JAVA,
        Server::Typescript => NODE,
        Server::Python => PYTHON,
        Server::Go => GO,
        Server::Rust => RUST,
        Server::Declared(id) => &ext::server(id)?.0.id,
    })
}

/// 运行关掉的语言的配置：先问要不要打开。
pub fn check(eng: &Engine, c: &Config) -> Result<()> {
    match of_run(&c.target).filter(|l| off(eng).iter().any(|o| o == l)) {
        Some(l) => Err(RpcError::new("languageOff", format!("The language of “{}” is turned off", c.name)).with(json!({"language": l, "name": c.name}))),
        None => Ok(()),
    }
}
