//! 仓库自带的运行配置可以执行任意命令：第一次运行前要用户看过内容并确认，内容变了重新确认。
use super::config::{Config, Item};
use crate::engine::Project;
use crate::error::{Result, RpcError};
use crate::util;
use serde_json::json;
use std::collections::BTreeSet;
use std::path::PathBuf;

fn file(p: &Project) -> PathBuf {
    p.data_dir.join("run-trusted.json")
}
fn known(p: &Project) -> BTreeSet<String> {
    util::read_json(&file(p)).ok().flatten().unwrap_or_default()
}
fn digest(c: &Config) -> String {
    util::sha1_hex(&serde_json::to_vec(&Config { id: String::new(), ..c.clone() }).unwrap_or_default())
}

pub fn check<'a>(p: &Project, items: impl Iterator<Item = &'a Item>) -> Result<()> {
    let known = known(p);
    let new: Vec<&Config> = items.filter(|i| i.shared).map(|i| &i.config).filter(|c| !known.contains(&digest(c))).collect();
    if new.is_empty() {
        return Ok(());
    }
    Err(RpcError::new("untrustedRun", "These run configurations come from the project and have not been confirmed").with(json!({"configs": new})))
}

pub fn accept<'a>(p: &Project, configs: impl Iterator<Item = &'a Config>) -> Result<()> {
    let mut k = known(p);
    k.extend(configs.map(digest));
    util::write_atomic(&file(p), &serde_json::to_vec_pretty(&k)?)
}
