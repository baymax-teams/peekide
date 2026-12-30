//! 找到 debugpy；没有时用用户自己的 pip 装进应用的数据目录，不改动项目的环境。
use crate::engine::Engine;
use crate::error::{Result, RpcError};
use crate::proc::{environment, find_program};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

/// 输出六行：版本、实现与位数、已装的 debugpy、有没有 pip、基础解释器。
const PROBE: &str = "import sys,importlib.util as u
s=u.find_spec('debugpy')
print('%d.%d'%sys.version_info[:2])
print('%s-%d'%(sys.implementation.cache_tag,64 if sys.maxsize>2**32 else 32))
print(list(s.submodule_search_locations)[0] if s and s.submodule_search_locations else '')
print('pip' if u.find_spec('pip') else '')
print(getattr(sys,'_base_executable',None) or sys.executable)";

pub struct Python {
    pub program: PathBuf,
    /// 如 `cpython-313-64`。编译过的部分只适用于同一个版本。
    tag: String,
    installed: Option<PathBuf>,
    pip: bool,
    base: PathBuf,
}

pub async fn probe(program: &Path) -> Result<Python> {
    let mut c = tokio::process::Command::new(program);
    // 隔离模式：不受当前目录与 PYTHONPATH 里的同名文件影响。
    c.args(["-I", "-c", PROBE]).env("PYTHONIOENCODING", "utf-8").stdin(Stdio::null()).kill_on_drop(true);
    crate::platform::hide_console(&mut c);
    let fail = |e: String| RpcError::new("startFailed", format!("Cannot start {}: {e}", program.display()));
    let o = tokio::time::timeout(Duration::from_secs(20), c.output()).await.map_err(|_| fail("timed out".into()))?.map_err(|e| fail(e.to_string()))?;
    let text = crate::util::decode_text(&o.stdout).text;
    let l: Vec<&str> = text.lines().map(str::trim).collect();
    let [version, tag, installed, pip, base] = l[..] else {
        return Err(fail(crate::util::decode_text(&o.stderr).text.trim().lines().last().unwrap_or_default().to_string()));
    };
    if version.split_once('.').and_then(|v| Some((v.0.parse::<u32>().ok()?, v.1.parse::<u32>().ok()?))).is_none_or(|v| v < (3, 6)) {
        return Err(RpcError::new("pythonTooOld", "Debugging requires Python 3.6 or later"));
    }
    Ok(Python { program: program.into(), tag: tag.into(), installed: Some(PathBuf::from(installed)).filter(|p| p.join("__main__.py").is_file()), pip: !pip.is_empty(), base: base.into() })
}

impl Python {
    fn own(&self, eng: &Engine) -> PathBuf {
        eng.data_dir.join("tools").join("debugpy").join(&self.tag)
    }
    /// debugpy 包所在的目录。
    pub fn debugpy(&self, eng: &Engine) -> Option<PathBuf> {
        let own = self.own(eng).join("debugpy");
        let dir = self.installed.clone().or_else(|| own.join("__main__.py").is_file().then_some(own))?;
        // Windows 的短文件名（RUNNER~1）会让它报一大段警告，换成完整的写法。
        let full = std::fs::canonicalize(&dir).ok().map(|p| PathBuf::from(p.to_string_lossy().trim_start_matches(r"\\?\").to_string()));
        Some(full.unwrap_or(dir))
    }
    /// 安装命令与安装到的临时目录。
    pub fn install(&self, eng: &Engine) -> Result<(PathBuf, Vec<OsString>, PathBuf)> {
        let to = self.own(eng).with_extension("tmp");
        let _ = std::fs::remove_dir_all(&to);
        std::fs::create_dir_all(&to)?;
        let args = |head: &[&OsStr]| {
            let mut a: Vec<OsString> = head.iter().map(|s| s.to_os_string()).collect();
            a.extend(["--target".into(), to.clone().into(), "--no-deps".into(), "debugpy".into()]);
            a
        };
        let pip: [&OsStr; 4] = ["-m", "pip", "install", "--disable-pip-version-check"].map(OsStr::new);
        // uv 建的虚拟环境里没有 pip。
        let (program, a) = if self.pip {
            (self.program.clone(), args(&pip))
        } else if let Some(uv) = find_program(OsStr::new("uv"), &eng.data_dir, &environment(true, [])) {
            (uv, args(&[OsStr::new("pip"), OsStr::new("install"), OsStr::new("--python"), self.program.as_os_str()]))
        } else {
            (self.base.clone(), args(&pip))
        };
        Ok((program, a, to))
    }
    /// 装好之后放到正式的位置。
    pub fn installed(&self, eng: &Engine, from: &Path) -> Result<PathBuf> {
        let to = self.own(eng);
        let _ = std::fs::remove_dir_all(&to);
        crate::util::replace_file(from, &to)?;
        self.debugpy(eng).ok_or_else(|| RpcError::new("debuggerMissing", "debugpy was not installed"))
    }
}
