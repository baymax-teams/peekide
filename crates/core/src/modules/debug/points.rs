//! 断点、异常断点与监视的表达式。属于个人，存在项目数据目录里。
use crate::engine::Project;
use crate::error::Result;
use crate::types::FileId;
use crate::util;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

fn yes() -> bool {
    true
}
fn blank(s: &Option<String>) -> bool {
    s.as_deref().is_none_or(|s| s.trim().is_empty())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Breakpoint {
    #[serde(default)]
    pub id: String,
    pub file: FileId,
    /// 0 起。
    pub line: u32,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "blank")]
    pub condition: Option<String>,
    /// 命中时把这个表达式的值写进控制台，不停下。
    #[serde(default, skip_serializing_if = "blank")]
    pub log: Option<String>,
    /// 第几次命中才停。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hits: Option<u32>,
    /// 只挂起当前线程。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub thread_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ExceptionPoint {
    #[serde(default)]
    pub id: String,
    /// 完整类名；空表示任意异常。
    #[serde(default)]
    pub class: String,
    #[serde(default)]
    pub caught: bool,
    #[serde(default = "yes")]
    pub uncaught: bool,
    #[serde(default = "yes")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Points {
    pub breakpoints: Vec<Breakpoint>,
    pub exceptions: Vec<ExceptionPoint>,
    /// 暂时忽略全部断点。
    pub muted: bool,
    pub watches: Vec<String>,
}

#[derive(Default)]
struct Store(Mutex<Option<Points>>);

fn file(p: &Project) -> std::path::PathBuf {
    p.data_dir.join("breakpoints.json")
}

pub fn get(p: &Project) -> Points {
    load(p, &mut p.state.get::<Store>().0.lock()).clone()
}
fn load<'a>(p: &Project, s: &'a mut Option<Points>) -> &'a mut Points {
    s.get_or_insert_with(|| {
        util::read_json(&file(p)).ok().flatten().unwrap_or_else(|| Points {
            // 与 IDEA 相同：没人处理的异常默认会停下，但要先打开。
            exceptions: vec![ExceptionPoint { id: util::random_id(), class: String::new(), caught: false, uncaught: true, enabled: false }],
            ..Default::default()
        })
    })
}

/// 修改并保存；返回修改前后是否不同。
pub fn edit(p: &Project, f: impl FnOnce(&mut Points)) -> Result<bool> {
    // 切换分支后各个文件会同时上报新行号：从读到写都拿着锁，不然后写的会盖掉先写的。
    let store = p.state.get::<Store>();
    let mut s = store.0.lock();
    let old = load(p, &mut s);
    let mut new = old.clone();
    f(&mut new);
    if new == *old {
        return Ok(false);
    }
    std::fs::create_dir_all(&p.data_dir)?;
    util::write_atomic(&file(p), &serde_json::to_vec_pretty(&new)?)?;
    *old = new;
    Ok(true)
}
