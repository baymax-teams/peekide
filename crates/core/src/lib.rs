//! PeekIDE 核心库：与界面无关，通过 [`rpc::rpc`] 对外提供全部能力。
pub mod askpass;
pub mod base;
pub mod console;
pub mod engine;
pub mod error;
pub mod events;
pub mod framed;
pub mod git;
mod gpg;
pub mod helper;
pub mod languages;
pub mod migrate;
pub mod modules;
pub mod platform;
pub mod ports;
pub mod proc;
pub mod relay;
pub mod rpc;
pub mod selection;
pub mod settings;
pub mod task;
pub mod types;
pub mod util;

pub use engine::{Engine, EngineOptions};
pub use error::{Result, RpcError, RpcResult};
pub use git::{GitCmd, GitOutput};
