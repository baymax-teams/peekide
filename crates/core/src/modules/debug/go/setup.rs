//! 找到能用的 Delve；没有时用用户自己的 Go 编译一份，装进应用的数据目录。
use crate::engine::Engine;
use crate::error::{Result, RpcError};
use crate::modules::sdk::{version, Kind, Sdk};
use crate::proc::{ask, environment, find_program, get_env, set_env};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// 项目用的 Go，以及它要求什么样的 Delve。
pub struct Toolchain {
    go: PathBuf,
    env: Vec<(OsString, OsString)>,
    minor: u32,
    /// 编译 Delve 时要加的标志。
    tags: Option<&'static str>,
    dlv: Option<PathBuf>,
}

fn exe() -> &'static str {
    if cfg!(windows) { "dlv.exe" } else { "dlv" }
}
/// `…: go1.26.4`、`Version: 1.28.0` 里的次版本号。
fn minor(text: &str, mark: &str) -> Option<u32> {
    text.split(mark).nth(1)?.trim_start().split('.').nth(1)?.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

impl Toolchain {
    pub async fn new(eng: &Engine, sdk: &Sdk, dir: &Path) -> Self {
        let mut env = environment(true, []);
        sdk.apply(&mut env);
        let go = sdk.program().unwrap_or("go".into());
        // 项目的 go.mod 可能要求比本机更新的 Go，那时实际编译用的是自动下载的那一份。
        let real = ask(&go, &["env", "GOVERSION", "GOOS", "GOARCH"], Some(&env), Some(dir)).await.unwrap_or_default();
        let minor = minor(&real, "go").or_else(|| version::numbers(Kind::Go, &sdk.version).get(1).copied()).unwrap_or(0);
        // Delve 把这个平台标为实验性，不加标志不给编译。
        let tags = real.lines().map(str::trim).skip(1).eq(["windows", "arm64"]).then_some("exp.winarm64");
        let mut t = Self { go, env, minor, tags, dlv: None };
        t.dlv = t.find(eng).await;
        t
    }
    fn home(&self, eng: &Engine) -> PathBuf {
        eng.data_dir.join("tools").join("delve").join(format!("go1.{}", self.minor))
    }
    pub fn ready(&self) -> Option<&Path> {
        self.dlv.as_deref()
    }

    /// 用比程序更旧的 Go 编译出来的 Delve 读不懂它的调试信息；Delve 自己的版本也不能比 Go 旧。
    async fn fits(&self, dlv: &Path) -> bool {
        let built = ask(&self.go, &["version", &dlv.to_string_lossy()], Some(&self.env), None).await;
        let own = ask(dlv, &["version"], Some(&self.env), None).await;
        built.and_then(|t| minor(&t, ": go")).is_some_and(|m| m >= self.minor) && own.and_then(|t| minor(&t, "Version: ")).is_some_and(|m| m >= self.minor)
    }
    async fn find(&self, eng: &Engine) -> Option<PathBuf> {
        let own = self.home(eng).join(exe());
        if own.is_file() {
            return Some(own);
        }
        let mut list: Vec<PathBuf> = find_program(OsStr::new("dlv"), &eng.data_dir, &self.env).into_iter().collect();
        list.extend(get_env(&self.env, "GOBIN").map(|d| Path::new(d).join(exe())));
        list.extend(get_env(&self.env, "GOPATH").into_iter().flat_map(std::env::split_paths).map(|d| d.join("bin").join(exe())));
        list.extend(dirs::home_dir().map(|h| h.join("go").join("bin").join(exe())));
        for p in list.into_iter().filter(|p| p.is_file()) {
            if self.fits(&p).await {
                return Some(p);
            }
        }
        None
    }

    /// 安装用的命令：(程序, 参数, 环境变量, 装到的临时目录)。
    #[allow(clippy::type_complexity)]
    pub fn install(&self, eng: &Engine) -> Result<(PathBuf, Vec<OsString>, Vec<(OsString, OsString)>, PathBuf)> {
        let to = eng.data_dir.join("tools").join("delve").join(format!("go1.{}.tmp", self.minor));
        let _ = std::fs::remove_dir_all(&to);
        std::fs::create_dir_all(&to)?;
        let mut env = self.env.clone();
        set_env(&mut env, OsStr::new("GOBIN"), to.clone().into());
        // 用户为自己的项目设的选项（如 -mod=vendor）会让它编译不了。
        set_env(&mut env, OsStr::new("GOFLAGS"), "".into());
        // 1.21 起 Go 会自动取得更新的工具链；再早的只能用当时的 Delve。
        let version = if self.minor < 21 { "v1.21.2" } else { "latest" };
        let mut args: Vec<OsString> = vec!["install".into()];
        args.extend(self.tags.map(|t| format!("-tags={t}").into()));
        args.push(format!("github.com/go-delve/delve/cmd/dlv@{version}").into());
        Ok((self.go.clone(), args, env, to))
    }
    /// 装好之后放到正式的位置。
    pub fn installed(&self, eng: &Engine, from: &Path) -> Result<PathBuf> {
        let to = self.home(eng);
        let _ = std::fs::remove_dir_all(&to);
        crate::util::replace_file(from, &to)?;
        Some(to.join(exe())).filter(|p| p.is_file()).ok_or_else(|| RpcError::new("debuggerMissing", "Delve was not installed"))
    }
}

#[cfg(test)]
mod tests {
    use super::minor;

    #[test]
    fn versions() {
        assert_eq!(minor("go1.26.4", "go"), Some(26));
        assert_eq!(minor("C:\\go\\bin\\dlv.exe: go1.25rc1 X:foo", ": go"), Some(25));
        assert_eq!(minor("Delve Debugger\nVersion: 1.28.0\nBuild: $Id$", "Version: "), Some(28));
        assert_eq!(minor("(devel)", ": go"), None);
    }
}
