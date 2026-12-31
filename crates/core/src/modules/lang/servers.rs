//! 各语言的服务器：到哪里找、怎样启动、怎样安装。
use crate::engine::{Engine, Project};
use crate::error::{Result, RpcError};
use crate::modules::ext;
use crate::modules::sdk::{self, version, Kind, Sdk};
use crate::proc::{ask, environment, find_program, set_env};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Server {
    Typescript,
    Python,
    Go,
    Rust,
    Java,
    /// 由扩展清单说明的，这是它的编号。
    #[serde(untagged)]
    Declared(&'static str),
}
impl<'de> Deserialize<'de> for Server {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        let known = OWN.into_iter().find(|x| x.id() == s).or_else(|| ext::server(&s).map(|(_, x)| Self::Declared(&x.id)));
        known.ok_or_else(|| serde::de::Error::custom(format!("unknown server “{s}”")))
    }
}
/// 主程序自己认识的。
pub const OWN: [Server; 5] = [Server::Java, Server::Typescript, Server::Python, Server::Go, Server::Rust];

/// JDT LS 的版本与文件名。1.62 起里面的 Eclipse 模块要 JDK 25 才能启动（官方说明仍写着 21），
/// 1.61 是能在 JDK 21 上运行的最后一版，支持到 Java 26 的项目。
pub const JDTLS: (&str, &str) = ("1.61.0", "jdt-language-server-1.61.0-202609031315.tar.gz");

pub struct Launch {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub env: Vec<(OsString, OsString)>,
    /// initializationOptions
    pub options: Json,
    /// 服务器来问设置时的回答。
    pub config: Json,
    /// 自己另写日志的服务器，日志在哪个目录下。
    pub logs: Option<PathBuf>,
}

/// 找到的服务器。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    pub version: String,
    pub path: PathBuf,
    /// project（项目自带）、system（本机已装）、app（装在应用目录里）
    pub source: &'static str,
}

fn exe(name: &str) -> String {
    if cfg!(windows) { format!("{name}.exe") } else { name.into() }
}

/// 一段文字里的版本号。
fn number(text: &str) -> String {
    text.split(|c: char| c.is_whitespace() || c == '@' || c == ',').map(|w| w.trim_start_matches('v')).find(|w| w.starts_with(|c: char| c.is_ascii_digit()) && w.contains('.')).unwrap_or(text).to_string()
}

impl Server {
    pub fn of(path: &Path) -> Option<Self> {
        Some(match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts" => Self::Typescript,
            "py" | "pyi" => Self::Python,
            "go" => Self::Go,
            "rs" => Self::Rust,
            "java" => Self::Java,
            _ => Self::Declared(&ext::server_for(path)?.id),
        })
    }
    pub fn id(self) -> &'static str {
        match self {
            Self::Typescript => "typescript",
            Self::Python => "python",
            Self::Go => "go",
            Self::Rust => "rust",
            Self::Java => "java",
            Self::Declared(id) => id,
        }
    }
    pub fn program(self) -> &'static str {
        match self {
            Self::Typescript => "TypeScript",
            Self::Python => "ty",
            Self::Go => "gopls",
            Self::Rust => "rust-analyzer",
            Self::Java => "Eclipse JDT LS",
            Self::Declared(id) => ext::server(id).map_or(id, |(_, s)| &s.title),
        }
    }
    pub fn home(self, eng: &Engine) -> PathBuf {
        eng.data_dir.join("tools").join(match self {
            Self::Typescript => "typescript",
            Self::Python => "ty",
            Self::Go => "gopls",
            Self::Rust => "rust-analyzer",
            Self::Java => "jdtls",
            Self::Declared(id) => id,
        })
    }

    /// `trusted`：用户同意过在这个项目里用它。
    pub async fn find(self, eng: &Arc<Engine>, p: &Arc<Project>, trusted: bool) -> Option<Found> {
        let home = self.home(eng);
        let env = environment(true, []);
        match self {
            Self::Typescript => {
                // 7 以上自带语言服务；更早的版本用应用目录里的，它读得懂旧项目。
                let mut dirs = vec![(p.path.clone(), "project")];
                dirs.extend(p.roots.read().iter().map(|r| (r.clone(), "project")));
                dirs.push((home, "app"));
                dirs.into_iter().find_map(|(d, source)| {
                    let (version, path) = typescript(&d.join("node_modules"))?;
                    Some(Found { version, path, source })
                })
            }
            Self::Python => {
                let bin = if cfg!(windows) { "Scripts" } else { "bin" };
                let mut list = vec![];
                if let Some(s) = python(eng, p).await {
                    list.push((s.home.join(bin).join(exe("ty")), "project"));
                }
                list.extend([".venv", "venv"].map(|v| (p.path.join(v).join(bin).join(exe("ty")), "project")));
                list.extend(find_program(OsStr::new("ty"), &p.path, &env).map(|f| (f, "system")));
                list.push((home.join("bin").join(exe("ty")), "app"));
                first(list, &["--version"], trusted).await
            }
            Self::Go => {
                let mut list: Vec<(PathBuf, &str)> = find_program(OsStr::new("gopls"), &p.path, &env).map(|f| (f, "system")).into_iter().collect();
                list.extend(std::env::var_os("GOPATH").map(|g| (PathBuf::from(g).join("bin").join(exe("gopls")), "system")));
                list.extend(dirs::home_dir().map(|h| (h.join("go").join("bin").join(exe("gopls")), "system")));
                list.push((home.join(exe("gopls")), "app"));
                first(list, &["version"], true).await
            }
            Self::Rust => {
                // rustup 会放一个同名的转发程序，没装组件时它只会报错，所以要真的运行一下。
                let mut list = vec![];
                if let Some(up) = find_program(OsStr::new("rustup"), &p.path, &env) {
                    list.extend(ask(&up, &["which", "rust-analyzer"], None, None).await.map(|f| (PathBuf::from(f), "system")));
                }
                list.extend(find_program(OsStr::new("rust-analyzer"), &p.path, &env).map(|f| (f, "system")));
                first(list, &["--version"], true).await
            }
            Self::Java => {
                let jar = launcher(&home)?;
                let version = std::fs::read_to_string(home.join("VERSION")).ok()?.trim().to_string();
                Some(Found { version, path: jar, source: "app" })
            }
            Self::Declared(id) => {
                let (sdk, path) = declared(eng, p, id).await?;
                Some(Found { version: sdk.version, source: if path.starts_with(&p.path) { "project" } else { "system" }, path })
            }
        }
    }

    /// 找到之后还缺什么：JDT LS 要 JDK 21 以上才能运行。
    pub async fn lacks(self, eng: &Arc<Engine>) -> Option<&'static str> {
        match self {
            Self::Java => jdk21(eng).await.is_none().then_some("jdk21"),
            Self::Typescript => tool(eng, Kind::Node).await.is_none().then_some("node"),
            Self::Python => tool(eng, Kind::Python).await.is_none().then_some("python"),
            Self::Go => tool(eng, Kind::Go).await.is_none().then_some("go"),
            Self::Rust => find_program(OsStr::new("rustup"), &eng.data_dir, &environment(true, [])).is_none().then_some("rustup"),
            Self::Declared(id) => {
                let (m, s) = ext::server(id)?;
                let sdk = &m.programs[&s.program].sdk;
                tool(eng, Kind::named(sdk)).await.is_none().then_some(sdk)
            }
        }
    }

    pub async fn launch(self, eng: &Arc<Engine>, p: &Arc<Project>, f: &Found) -> Result<Launch> {
        let mut env = environment(true, []);
        let mut l = Launch { program: f.path.clone(), args: vec![], env: vec![], options: Json::Null, config: Json::Null, logs: None };
        match self {
            Self::Typescript => l.args = vec!["--lsp".into(), "--stdio".into()],
            Self::Python => {
                l.args = vec!["server".into()];
                if let Some(s) = python(eng, p).await {
                    s.apply(&mut env);
                    l.config = json!({"ty": {"configuration": {"environment": {"python": s.home}}, "diagnosticMode": "off"}});
                    l.options = json!({"configuration": {"environment": {"python": s.home}}, "diagnosticMode": "off"});
                }
            }
            Self::Go => {
                if let Some(s) = sdk::resolve(eng, p, &p.path, Kind::Go, None).await?.sdk {
                    s.apply(&mut env);
                }
                l.config = json!({"gopls": {"completeUnimported": true, "usePlaceholders": false}});
                l.options = l.config["gopls"].clone();
            }
            Self::Rust => {
                // 只为跳转与补全：不在保存时另跑 cargo check。
                l.options = json!({"checkOnSave": false, "diagnostics": {"enable": false}, "completion": {"callable": {"snippets": "none"}, "postfix": {"enable": false}}, "lens": {"enable": false}, "inlayHints": {"bindingModeHints": {"enable": false}}});
                l.config = json!({"rust-analyzer": l.options});
            }
            Self::Java => {
                let jdk = jdk21(eng).await.ok_or_else(|| RpcError::new("needsJdk21", "Eclipse JDT LS needs JDK 21 or later to run"))?;
                java(eng, p, &jdk, &f.path, &mut l).await?;
            }
            Self::Declared(id) => {
                let (_, s) = ext::server(id).ok_or_else(|| RpcError::internal("no server"))?;
                if let Some((sdk, _)) = declared(eng, p, id).await {
                    sdk.apply(&mut env);
                }
                (l.args, l.options, l.config) = (s.args.iter().map(OsString::from).collect(), s.options.clone(), s.config.clone());
            }
        }
        l.env = env;
        Ok(l)
    }

    /// 从哪里装、要执行什么，先给用户看。
    pub fn plan(self) -> &'static str {
        match self {
            Self::Typescript => "npm install typescript@7",
            Self::Python => "pip install ty",
            Self::Go => "go install golang.org/x/tools/gopls@latest",
            Self::Rust => "rustup component add rust-analyzer",
            Self::Java => "https://download.eclipse.org/jdtls/milestones",
            Self::Declared(_) => "",
        }
    }

    pub async fn install(self, eng: &Arc<Engine>, say: &(dyn Fn(String) + Send + Sync)) -> Result<()> {
        let tmp = self.home(eng).with_extension("tmp");
        let r = self.install_in(eng, &tmp, say).await;
        if r.is_err() {
            // 刚被结束的程序过一会儿才放开它的文件。
            for _ in 0..20 {
                if !tmp.exists() || std::fs::remove_dir_all(&tmp).is_ok() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        r
    }

    async fn install_in(self, eng: &Arc<Engine>, tmp: &Path, say: &(dyn Fn(String) + Send + Sync)) -> Result<()> {
        let home = self.home(eng);
        let _ = std::fs::remove_dir_all(tmp);
        let mut env = environment(true, []);
        let lack = |what: &str| RpcError::new("programNotFound", format!("Program not found: {what}"));
        match self {
            Self::Typescript => {
                let node = tool(eng, Kind::Node).await.ok_or_else(|| lack("node"))?;
                node.apply(&mut env);
                std::fs::create_dir_all(tmp)?;
                std::fs::write(tmp.join("package.json"), "{\"private\": true}")?;
                let npm = find_program(OsStr::new("npm"), tmp, &env).ok_or_else(|| lack("npm"))?;
                run(&npm, &["install", "typescript@7", "--no-audit", "--no-fund", "--loglevel=error"], tmp, &env, say).await?;
                typescript(&tmp.join("node_modules")).ok_or_else(|| RpcError::new("installFailed", "The package does not contain a program for this system"))?;
            }
            Self::Python => {
                let py = tool(eng, Kind::Python).await.and_then(|s| s.program()).ok_or_else(|| lack("python"))?;
                std::fs::create_dir_all(tmp)?;
                let to = tmp.to_string_lossy().into_owned();
                run(&py, &["-m", "pip", "install", "--disable-pip-version-check", "--no-deps", "--target", &to, "ty"], tmp, &env, say).await?;
            }
            Self::Go => {
                let go = tool(eng, Kind::Go).await.ok_or_else(|| lack("go"))?;
                go.apply(&mut env);
                std::fs::create_dir_all(tmp)?;
                set_env(&mut env, OsStr::new("GOBIN"), tmp.into());
                run(&go.program().unwrap_or("go".into()), &["install", "golang.org/x/tools/gopls@latest"], tmp, &env, say).await?;
            }
            // 组件归工具链所有，不放进应用目录。
            Self::Rust => {
                let up = find_program(OsStr::new("rustup"), &eng.data_dir, &env).ok_or_else(|| lack("rustup"))?;
                return run(&up, &["component", "add", "rust-analyzer"], &eng.data_dir, &env, say).await;
            }
            Self::Java => jdtls(tmp, &env, say).await?,
            // 随 SDK 提供，没有就是没装 SDK。
            Self::Declared(_) => return Err(RpcError::new("unsupported", "It comes with the SDK")),
        }
        let _ = std::fs::remove_dir_all(&home);
        crate::util::replace_file(tmp, &home)?;
        Ok(())
    }
}

/// 由清单说明的服务器随哪份 SDK 走，程序在哪里。项目里有几个工程时按第一个来。
async fn declared(eng: &Arc<Engine>, p: &Arc<Project>, id: &str) -> Option<(Sdk, PathBuf)> {
    let (m, s) = ext::server(id)?;
    let program = &m.programs[&s.program];
    let q = p.clone();
    let found = tokio::task::spawn_blocking(move || ext::projects(&q)).await.ok()?;
    let dir = found.iter().find(|f| ext::sdks_of(std::slice::from_ref(f)).contains(&program.sdk.as_str())).map_or(&p.path, |f| &f.path);
    let sdk = sdk::resolve(eng, p, dir, Kind::named(&program.sdk), None).await.ok()?.sdk?;
    let path = program.file.here().split('/').fold(sdk.home.clone(), |d, n| d.join(n));
    path.is_file().then_some((sdk, path))
}

/// 第一个能用的。`trusted` 为假时不运行项目里带来的程序，只说有这么一份。
async fn first(list: Vec<(PathBuf, &'static str)>, version: &[&str], trusted: bool) -> Option<Found> {
    for (path, source) in list {
        if path.is_file() {
            if source == "project" && !trusted {
                return Some(Found { version: String::new(), path, source });
            }
            if let Some(v) = ask(&path, version, None, None).await {
                return Some(Found { version: number(&v), path, source });
            }
        }
    }
    None
}

/// 本机版本最高的一份。
async fn tool(eng: &Arc<Engine>, kind: Kind) -> Option<Sdk> {
    let list = sdk::known(eng).await.ok()?;
    list.into_iter().filter(|s| s.kind == kind).max_by(|a, b| version::compare(kind, &a.version, &b.version))
}
async fn jdk21(eng: &Arc<Engine>) -> Option<Sdk> {
    // 供测试与没有登记 JDK 的机器指定。
    if let Some(h) = std::env::var_os("PEEKIDE_JDTLS_JAVA").map(PathBuf::from) {
        return Some(sdk::detect::make(Kind::Java, h, "21".into(), None, "manual"));
    }
    tool(eng, Kind::Java).await.filter(|s| version::numbers(Kind::Java, &s.version).first().is_some_and(|n| *n >= 21))
}
/// 项目用的 Python；是虚拟环境时能找到里面装的库。
async fn python(eng: &Arc<Engine>, p: &Project) -> Option<Sdk> {
    sdk::resolve(eng, p, &p.path, Kind::Python, None).await.ok()?.sdk
}

/// 某个 node_modules 里的 TypeScript 7+：(版本, 程序)。
fn typescript(modules: &Path) -> Option<(String, PathBuf)> {
    let v: Json = serde_json::from_slice(&std::fs::read(modules.join("typescript/package.json")).ok()?).ok()?;
    let version = v["version"].as_str()?.to_string();
    if version.split('.').next()?.parse::<u32>().ok()? < 7 {
        return None;
    }
    let os = match std::env::consts::OS {
        "windows" => "win32",
        "macos" => "darwin",
        o => o,
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        a => a,
    };
    // pnpm 把平台包放在 TypeScript 真正所在的目录旁边。
    let real = std::fs::canonicalize(modules.join("typescript")).ok().and_then(|p| p.parent().map(Path::to_path_buf));
    let file = [Some(modules.to_path_buf()), real].into_iter().flatten().map(|d| d.join(format!("@typescript/typescript-{os}-{arch}/lib")).join(exe("tsc"))).find(|f| f.is_file())?;
    Some((version, PathBuf::from(file.to_string_lossy().trim_start_matches(r"\\?\").to_string())))
}

// ── Java ──

fn launcher(home: &Path) -> Option<PathBuf> {
    std::fs::read_dir(home.join("plugins")).ok()?.flatten().map(|e| e.path()).find(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("org.eclipse.equinox.launcher_")))
}

/// 本机 Maven、Gradle 缓存里最新的 Lombok；没有它，@Data 生成的方法都找不到。
fn lombok() -> Option<PathBuf> {
    let home = dirs::home_dir()?;
    let m2 = home.join(".m2/repository/org/projectlombok/lombok");
    let gradle = home.join(".gradle/caches/modules-2/files-2.1/org.projectlombok/lombok");
    let jars = [m2, gradle].into_iter().flat_map(|d| ignore::WalkBuilder::new(d).standard_filters(false).max_depth(Some(3)).build().flatten().map(|e| e.into_path())).filter(|p| {
        let n = p.file_name().unwrap_or_default().to_string_lossy();
        n.starts_with("lombok-") && n.ends_with(".jar") && !n.contains("sources") && !n.contains("javadoc")
    });
    let key = |p: &PathBuf| p.file_stem().unwrap_or_default().to_string_lossy().split(['-', '.']).filter_map(|n| n.parse::<u32>().ok()).collect::<Vec<_>>();
    jars.max_by_key(key)
}

async fn java(eng: &Arc<Engine>, p: &Project, jdk: &Sdk, jar: &Path, l: &mut Launch) -> Result<()> {
    let home = jar.ancestors().nth(2).unwrap_or(jar);
    let config = home.join(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", _) => "config_win",
        ("macos", "aarch64") => "config_mac_arm",
        ("macos", _) => "config_mac",
        (_, "aarch64") => "config_linux_arm",
        _ => "config_linux",
    });
    // 工作区数据每个项目一份；配置目录会被改写，也各用各的。
    let data = p.data_dir.join("jdtls");
    std::fs::create_dir_all(data.join("config"))?;
    std::fs::copy(config.join("config.ini"), data.join("config/config.ini"))?;
    l.program = jdk.program().unwrap_or("java".into());
    let mut a: Vec<OsString> = ["-Declipse.application=org.eclipse.jdt.ls.core.id1", "-Dosgi.bundles.defaultStartLevel=4", "-Declipse.product=org.eclipse.jdt.ls.core.product", "-Dosgi.checkConfiguration=true", "-Dlog.level=ERROR", "-Dfile.encoding=UTF-8", "-Xms100m", "-Xmx1G", "-XX:+UseParallelGC", "-XX:GCTimeRatio=4", "-XX:AdaptiveSizePolicyWeight=90", "-Dsun.zip.disableMemoryMapping=true", "--add-modules=ALL-SYSTEM", "--add-opens", "java.base/java.util=ALL-UNNAMED", "--add-opens", "java.base/java.lang=ALL-UNNAMED"].map(OsString::from).to_vec();
    if let Some(j) = lombok() {
        let mut agent = OsString::from("-javaagent:");
        agent.push(j);
        a.push(agent);
    }
    let mut area = OsString::from("-Dosgi.sharedConfiguration.area=");
    area.push(&config);
    a.extend([area, "-Dosgi.sharedConfiguration.area.readOnly=true".into(), "-Dosgi.configuration.cascaded=true".into(), "-jar".into(), jar.into(), "-configuration".into(), data.join("config").into(), "-data".into(), data.join("workspace").into()]);
    l.args = a;
    l.logs = Some(data);
    // 项目要用哪个版本的 JDK 编译，由它自己在这些里挑。
    let mut runtimes: Vec<Json> = vec![];
    let mut seen = std::collections::HashSet::new();
    let own = sdk::resolve(eng, p, &p.path, Kind::Java, None).await.ok().and_then(|r| r.sdk);
    let known = sdk::known(eng).await?;
    for s in own.iter().chain(known.iter().filter(|s| s.kind == Kind::Java)) {
        let Some(n) = version::numbers(Kind::Java, &s.version).first().copied() else { continue };
        if seen.insert(n) {
            runtimes.push(json!({"name": if n <= 8 { format!("JavaSE-1.{n}") } else { format!("JavaSE-{n}") }, "path": s.home, "default": runtimes.is_empty()}));
        }
    }
    let settings = json!({"java": {
        "autobuild": {"enabled": false}, "configuration": {"runtimes": runtimes, "updateBuildConfiguration": "automatic", "maven": {"userSettings": crate::modules::run::maven::files(p)?.settings}},
        "import": {"maven": {"enabled": true}, "gradle": {"enabled": true}}, "maven": {"downloadSources": false}, "eclipse": {"downloadSources": false},
        "completion": {"guessMethodArguments": "off", "favoriteStaticMembers": []}, "signatureHelp": {"enabled": false}, "references": {"includeDecompiledSources": false},
        "contentProvider": {"preferred": "fernflower"},
    }});
    l.options = json!({"settings": settings, "extendedClientCapabilities": {"classFileContentsSupport": true}, "workspaceFolders": [super::client::to_uri(&p.path)]});
    l.config = settings;
    Ok(())
}

async fn jdtls(tmp: &Path, env: &[(OsString, OsString)], say: &(dyn Fn(String) + Send + Sync)) -> Result<()> {
    std::fs::create_dir_all(tmp)?;
    let url = format!("https://download.eclipse.org/jdtls/milestones/{}/{}", JDTLS.0, JDTLS.1);
    let fail = |m: String| RpcError::new("installFailed", m);
    let curl = find_program(OsStr::new("curl"), tmp, env).ok_or_else(|| RpcError::new("noCurl", "curl was not found"))?;
    // 校验和取自同一个官方站点，防的是下载不完整。
    let sum = ask(&curl, &["-fsSL", "--retry", "2", &format!("{url}.sha256")], Some(env), None).await.ok_or_else(|| fail(format!("Cannot download {url}")))?;
    let want = sum.split_whitespace().next().unwrap_or_default().to_ascii_lowercase();
    let file = tmp.join("download.tar.gz");
    let (f, done) = (file.clone(), tokio_util::sync::CancellationToken::new());
    let _stop = done.clone().drop_guard();
    let watch = async {
        loop {
            tokio::select! {
                _ = done.cancelled() => break,
                _ = tokio::time::sleep(Duration::from_millis(500)) => say(format!("{} / 48 MB", std::fs::metadata(&f).map_or(0, |m| m.len()) >> 20)),
            }
        }
    };
    let out = file.to_string_lossy().into_owned();
    let args = ["-fSL", "--retry", "2", "-sS", "-o", &out, &url];
    let get = async {
        let r = run(&curl, &args, tmp, env, &|_| {}).await;
        done.cancel();
        r
    };
    tokio::join!(get, watch).0?;
    let f = file.clone();
    let (to, w) = (tmp.to_path_buf(), want);
    tokio::task::spawn_blocking(move || -> Result<()> {
        use sha2::Digest;
        let b = std::fs::read(&f)?;
        let got: String = sha2::Sha256::digest(&b).iter().map(|b| format!("{b:02x}")).collect();
        if got != w {
            return Err(RpcError::new("installFailed", "The downloaded file is damaged; try again"));
        }
        tar::Archive::new(flate2::read::GzDecoder::new(&b[..])).unpack(&to)?;
        std::fs::remove_file(&f)?;
        std::fs::write(to.join("VERSION"), JDTLS.0)?;
        Ok(())
    })
    .await
    .map_err(|e| RpcError::internal(e.to_string()))?
}

/// 执行安装命令，把它的输出逐行交给 `say`；失败时带上最后几行。
async fn run(program: &Path, args: &[&str], dir: &Path, env: &[(OsString, OsString)], say: &(dyn Fn(String) + Send + Sync)) -> Result<()> {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let mut c = tokio::process::Command::new(program);
    c.args(args).current_dir(dir).env_clear().envs(env.iter().map(|(k, v)| (k, v))).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    crate::platform::hide_console(&mut c);
    let mut child = c.spawn().map_err(|e| RpcError::new("startFailed", format!("Cannot start {}: {e}", program.display())))?;
    let tree = crate::platform::KillOnDrop::new(crate::platform::ProcessTree::of(&child), true);
    let (out, err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let other = tx.clone();
    tokio::spawn(async move {
        let mut l = BufReader::new(out).lines();
        while let Ok(Some(x)) = l.next_line().await {
            let _ = tx.send(x);
        }
    });
    tokio::spawn(async move {
        let mut l = BufReader::new(err).lines();
        while let Ok(Some(x)) = l.next_line().await {
            let _ = other.send(x);
        }
    });
    let cancel = crate::task::current().cancel;
    let mut last = std::collections::VecDeque::new();
    loop {
        tokio::select! {
            l = rx.recv() => match l {
                Some(l) if !l.trim().is_empty() => {
                    say(l.trim().chars().take(120).collect());
                    last.push_back(l);
                    if last.len() > 8 {
                        last.pop_front();
                    }
                }
                Some(_) => {}
                None => break,
            },
            _ = cancel.cancelled() => return Err(RpcError::canceled()),
        }
    }
    let s = child.wait().await?;
    tree.release();
    if s.success() { Ok(()) } else { Err(RpcError::new("installFailed", Vec::from(last).join("\n"))) }
}
