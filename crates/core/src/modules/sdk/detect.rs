//! 在本机寻找各语言的 SDK：从环境变量、PATH 和惯用目录出发，再扫描每个命中目录的同级目录。
//! 解压安装的 SDK 不会登记在注册表里，但几乎总是并排放在一起。
use super::{Kind, Sdk};
use crate::modules::ext::manifest::SdkKind;
use crate::platform;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

const EXE: &str = if cfg!(windows) { ".exe" } else { "" };

fn children(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir).map(|d| d.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()).unwrap_or_default()
}

/// 系统当前的环境变量。Windows 上应用启动后自己的环境就固定了，刚装的 SDK 只有直接读注册表才看得到。
pub struct Env {
    fresh: Vec<(String, String)>,
}

impl Env {
    pub fn current() -> Self {
        #[cfg(windows)]
        {
            let mut fresh: Vec<(String, String)> = vec![];
            let hives = [
                (winreg::enums::HKEY_LOCAL_MACHINE, "SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment"),
                (winreg::enums::HKEY_CURRENT_USER, "Environment"),
            ];
            for (hive, key) in hives {
                let Ok(k) = winreg::RegKey::predef(hive).open_subkey(key) else { continue };
                for name in k.enum_values().flatten().map(|v| v.0) {
                    let Ok(v) = k.get_value::<String, _>(&name) else { continue };
                    let v = expand(&v);
                    match fresh.iter_mut().find(|(n, _)| n.eq_ignore_ascii_case(&name)) {
                        // 用户与系统的 PATH 是拼接关系，其余变量用户的优先。
                        Some(e) if name.eq_ignore_ascii_case("path") => e.1 = format!("{};{v}", e.1),
                        Some(e) => e.1 = v,
                        None => fresh.push((name, v)),
                    }
                }
            }
            Self { fresh }
        }
        #[cfg(not(windows))]
        Self { fresh: vec![] }
    }

    fn var(&self, name: &str) -> Option<PathBuf> {
        let fresh = self.fresh.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| OsString::from(v));
        let shell = || platform::shell_env().and_then(|e| e.iter().find(|(k, _)| k == name)).map(|(_, v)| v.clone());
        fresh.or_else(shell).or_else(|| std::env::var_os(name)).filter(|v| !v.is_empty()).map(PathBuf::from)
    }

    fn path(&self) -> Vec<PathBuf> {
        let mut all: Vec<PathBuf> = vec![];
        let own = platform::augmented_path().or_else(|| std::env::var_os("PATH"));
        for v in [self.var("PATH").map(OsString::from), own].into_iter().flatten() {
            for d in std::env::split_paths(&v) {
                if !d.as_os_str().is_empty() && !all.contains(&d) {
                    all.push(d);
                }
            }
        }
        all
    }
}

#[cfg(windows)]
fn expand(v: &str) -> String {
    let mut out = String::new();
    let mut rest = v;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 1..];
        match tail.find('%') {
            Some(j) if j > 0 && std::env::var(&tail[..j]).is_ok() => {
                out.push_str(&std::env::var(&tail[..j]).unwrap());
                rest = &tail[j + 1..];
            }
            _ => {
                out.push('%');
                rest = tail;
            }
        }
    }
    out + rest
}

/// PATH 里可能的文件名。
fn on_path(k: &SdkKind) -> Vec<String> {
    let ends: &[&str] = if cfg!(windows) { &[".exe", ".bat", ".cmd"] } else { &[""] };
    k.find.on_path.iter().flat_map(|n| ends.iter().map(move |e| format!("{n}{e}"))).collect()
}

/// 清单里写的安装位置：`~/` 开头，或 `${env:名字}/` 开头；一段写成 `*` 表示其中的每个目录。
fn places(pattern: &str, env: &Env) -> Vec<PathBuf> {
    let start = match pattern.strip_prefix("~/") {
        Some(rest) => dirs::home_dir().map(|h| (h, rest)),
        None => pattern.strip_prefix("${env:").and_then(|p| p.split_once("}/")).and_then(|(n, rest)| {
            let v = env.var(n)?;
            // `C:` 只是盘符，要加上分隔符才是它的根目录。
            Some((if v.to_string_lossy().ends_with(':') { v.join(std::path::MAIN_SEPARATOR_STR) } else { v }, rest))
        }),
    };
    let Some((base, rest)) = start.filter(|(b, _)| b.is_absolute() || cfg!(windows) && b.has_root()) else { return vec![] };
    rest.split('/').fold(vec![base], |at, s| if s == "*" { at.iter().flat_map(|d| children(d)).collect() } else { at.into_iter().map(|d| d.join(s)).collect() })
}

/// 项目目录里指向 SDK 的位置，返回写法与真实路径。
pub fn linked(k: &SdkKind, dir: &Path) -> Option<(String, PathBuf)> {
    k.find.project.iter().find_map(|rel| {
        let p = dir.join(rel);
        p.is_dir().then(|| (rel.clone(), crate::modules::project::roots::real_path(&p)))
    })
}

/// 用户在环境变量里选定的那一份：平时在终端里敲命令用的就是它。
pub fn preferred(kind: Kind, env: &Env) -> Option<PathBuf> {
    let vars: &[&str] = match kind {
        Kind::Java => &["JAVA_HOME"],
        Kind::Maven => &["MAVEN_HOME", "M2_HOME"],
        Kind::Gradle => &["GRADLE_HOME"],
        Kind::Go => &["GOROOT"],
        _ => &[],
    };
    let declared = kind.declared();
    let own: Vec<String> = declared.map(on_path).unwrap_or_default();
    let own: Vec<&str> = own.iter().map(String::as_str).collect();
    let vars: Vec<&str> = vars.iter().copied().chain(declared.into_iter().flat_map(|k| &k.find.env).map(String::as_str)).collect();
    let from_vars = vars.iter().filter_map(|n| env.var(n));
    let names: &[&str] = match kind {
        Kind::Java => &["java", "java.exe"],
        Kind::Maven => &["mvn", "mvn.cmd"],
        Kind::Gradle => &["gradle", "gradle.bat"],
        Kind::Node => &["node", "node.exe"],
        Kind::Python => &["python3", "python", "python.exe"],
        Kind::Go => &["go", "go.exe"],
        Kind::Rust => &[],
        Kind::Declared(_) => &own,
    };
    let from_path = env.path().into_iter().filter(|d| !is_stub(d) && names.iter().any(|n| d.join(n).is_file())).map(|d| if d.file_name().is_some_and(|n| n.eq_ignore_ascii_case("bin") || n.eq_ignore_ascii_case("scripts")) { d.parent().unwrap_or(&d).to_path_buf() } else { d });
    // Java 以 JAVA_HOME 为准：Windows 的安装程序会往 PATH 最前面塞自己的 java.exe。
    from_vars.chain(from_path).find(|p| main_program(kind, p).is_some()).map(|p| clean(&p))
}

/// 某种 SDK 可能的安装目录，未经验证。
fn candidates(kind: Kind, env: &Env) -> Vec<PathBuf> {
    let home = dirs::home_dir().unwrap_or_default();
    let mut v: Vec<PathBuf> = vec![];
    // 从 PATH 里的可执行文件反推：`bin` 之下的取上一级。
    let mut from_path = |names: &[&str]| {
        for d in env.path() {
            if names.iter().any(|n| d.join(n).is_file()) {
                let d = std::fs::canonicalize(d.join(names.iter().find(|n| d.join(n).is_file()).unwrap())).ok().filter(|_| !cfg!(windows)).and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or(d);
                let up = d.file_name().is_some_and(|n| n.eq_ignore_ascii_case("bin") || n.eq_ignore_ascii_case("scripts"));
                v.push(if up { d.parent().unwrap_or(&d).to_path_buf() } else { d });
            }
        }
    };
    let java = format!("java{EXE}");
    let node = format!("node{EXE}");
    let go = format!("go{EXE}");
    match kind {
        Kind::Java => from_path(&[&java]),
        Kind::Maven => from_path(&["mvn", "mvn.cmd"]),
        Kind::Gradle => from_path(&["gradle", "gradle.bat"]),
        Kind::Node => from_path(&[&node]),
        Kind::Python if cfg!(windows) => from_path(&["python.exe"]),
        Kind::Python => from_path(&["python3", "python"]),
        Kind::Go => from_path(&[&go]),
        Kind::Rust => {}
        Kind::Declared(_) => {
            let names = kind.declared().map(on_path).unwrap_or_default();
            from_path(&names.iter().map(String::as_str).collect::<Vec<_>>());
        }
    }
    let vars: &[&str] = match kind {
        Kind::Java => &["JAVA_HOME", "JDK_HOME"],
        Kind::Maven => &["MAVEN_HOME", "M2_HOME"],
        Kind::Gradle => &["GRADLE_HOME"],
        Kind::Go => &["GOROOT"],
        _ => &[],
    };
    v.extend(vars.iter().filter_map(|n| env.var(n)));
    let sdkman = |n: &str| children(&home.join(".sdkman/candidates").join(n));
    let mise = |n: &str| {
        let base = env.var("MISE_DATA_DIR").unwrap_or_else(|| if cfg!(windows) { env.var("LOCALAPPDATA").unwrap_or_default().join("mise") } else { home.join(".local/share/mise") });
        children(&base.join("installs").join(n))
    };
    let programs: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)"].iter().filter_map(|n| env.var(n)).chain(env.var("LOCALAPPDATA").map(|p| p.join("Programs"))).collect();
    match kind {
        Kind::Java => {
            for vendor in ["Java", "Eclipse Adoptium", "Eclipse Foundation", "AdoptOpenJDK", "Zulu", "Amazon Corretto", "Microsoft", "BellSoft", "Semeru", "SapMachine", "GraalVM"] {
                v.extend(programs.iter().flat_map(|p| children(&p.join(vendor))));
            }
            for d in [home.join(".jdks"), "/usr/lib/jvm".into(), "/Library/Java/JavaVirtualMachines".into(), home.join("Library/Java/JavaVirtualMachines")] {
                v.extend(children(&d));
            }
            v.extend(sdkman("java"));
            v.extend(mise("java"));
            // macOS 的 JDK 包把真正的目录放在里层。
            let inner: Vec<PathBuf> = v.iter().map(|p| p.join("Contents/Home")).filter(|p| p.is_dir()).collect();
            v.extend(inner);
        }
        Kind::Maven => {
            v.extend(sdkman("maven"));
            v.extend(children(&home.join(".m2/wrapper/dists")).iter().flat_map(|d| children(d)));
            v.extend(["/usr/share/maven", "/opt/homebrew/opt/maven/libexec", "/usr/local/opt/maven/libexec"].map(PathBuf::from));
        }
        Kind::Gradle => {
            v.extend(sdkman("gradle"));
            v.extend(children(&home.join(".gradle/wrapper/dists")).iter().flat_map(|d| children(d)).flat_map(|d| children(&d)));
            v.extend(["/opt/homebrew/opt/gradle/libexec", "/usr/local/opt/gradle/libexec"].map(PathBuf::from));
        }
        Kind::Node => {
            v.extend(programs.iter().map(|p| p.join("nodejs")));
            v.extend(env.var("NVM_HOME").iter().flat_map(|d| children(d)));
            v.extend(children(&home.join(".nvm/versions/node")));
            for d in [env.var("FNM_DIR"), env.var("APPDATA").map(|d| d.join("fnm")), Some(home.join(".local/share/fnm"))].into_iter().flatten() {
                v.extend(children(&d.join("node-versions")).into_iter().map(|p| p.join("installation")));
            }
            for d in [env.var("VOLTA_HOME"), env.var("LOCALAPPDATA").map(|d| d.join("Volta")), Some(home.join(".volta"))].into_iter().flatten() {
                v.extend(children(&d.join("tools/image/node")));
            }
            v.extend(mise("node"));
        }
        Kind::Python => {
            v.extend(programs.iter().flat_map(|p| children(&p.join("Python"))));
            for d in [env.var("UV_PYTHON_INSTALL_DIR"), env.var("APPDATA").map(|d| d.join("uv/python")), Some(home.join(".local/share/uv/python")), Some(home.join(".pyenv/versions")), Some(home.join(".pyenv/pyenv-win/versions"))].into_iter().flatten() {
                v.extend(children(&d));
            }
            for n in ["miniconda3", "anaconda3", "miniforge3", "mambaforge"] {
                v.push(home.join(n));
            }
            let envs: Vec<PathBuf> = v.iter().filter(|p| p.join("conda-meta").is_dir()).flat_map(|p| children(&p.join("envs"))).collect();
            v.extend(envs);
            v.extend(mise("python"));
            #[cfg(windows)]
            for hive in [winreg::enums::HKEY_CURRENT_USER, winreg::enums::HKEY_LOCAL_MACHINE] {
                let Ok(k) = winreg::RegKey::predef(hive).open_subkey("SOFTWARE\\Python\\PythonCore") else { continue };
                for ver in k.enum_keys().flatten() {
                    if let Ok(p) = k.open_subkey(format!("{ver}\\InstallPath")).and_then(|k| k.get_value::<String, _>("")) {
                        v.push(p.into());
                    }
                }
            }
        }
        Kind::Go => {
            v.extend(children(&home.join("sdk")));
            v.extend(programs.iter().map(|p| p.join("Go")));
            v.extend(["/usr/local/go", "/opt/homebrew/opt/go/libexec"].map(PathBuf::from));
            v.extend(mise("go"));
        }
        Kind::Rust => v.extend(children(&env.var("RUSTUP_HOME").unwrap_or_else(|| home.join(".rustup")).join("toolchains"))),
        Kind::Declared(id) => {
            let find = kind.declared().map(|k| &k.find);
            v.extend(find.into_iter().flat_map(|f| &f.env).filter_map(|n| env.var(n)));
            v.extend(find.into_iter().flat_map(|f| &f.dirs).flat_map(|d| places(d, env)));
            v.extend(mise(id));
            v.extend(children(&home.join(".asdf/installs").join(id)));
        }
    }
    v.retain(|p| main_program(kind, p).is_some());
    if kind == Kind::Python {
        // 虚拟环境记着自己是由哪个解释器创建的。
        let bases: Vec<PathBuf> = v.iter().filter_map(|p| property(&std::fs::read_to_string(p.join("pyvenv.cfg")).ok()?, "home")).map(PathBuf::from).collect();
        v.extend(bases.into_iter().map(|b| if b.file_name().is_some_and(|n| n == "bin") { b.parent().unwrap_or(&b).to_path_buf() } else { b }));
    }
    // 同级目录。放在盘符根、用户目录或系统程序目录下的不扫，那里都是别的东西。
    let broad = |p: &Path| p.parent().is_none() || p == home || ["program files", "program files (x86)", "usr", "opt", "local"].iter().any(|n| p.file_name().is_some_and(|f| f.eq_ignore_ascii_case(n)));
    let siblings: BTreeSet<PathBuf> = v.iter().filter_map(|p| p.parent()).filter(|p| !broad(p)).map(Path::to_path_buf).collect();
    v.extend(siblings.iter().flat_map(|d| children(d)));
    v
}

/// 目录确实是一份可用的 SDK 时返回它的主程序。
pub fn main_program(kind: Kind, home: &Path) -> Option<PathBuf> {
    let has = |rel: &str| Some(home.join(rel)).filter(|p| p.is_file());
    match kind {
        // 只有 JRE 的目录不能编译，不算。
        Kind::Java => has(&format!("bin/javac{EXE}")).and_then(|_| has(&format!("bin/java{EXE}"))),
        Kind::Maven => maven_core(home).and_then(|_| has(if cfg!(windows) { "bin/mvn.cmd" } else { "bin/mvn" }).or_else(|| has("bin/mvn"))),
        Kind::Gradle => has(if cfg!(windows) { "bin/gradle.bat" } else { "bin/gradle" }),
        Kind::Node if cfg!(windows) => has("node.exe"),
        Kind::Node => has("bin/node"),
        Kind::Python if cfg!(windows) => has("python.exe").or_else(|| has("Scripts/python.exe")).or_else(|| has("bin/python.exe")),
        Kind::Python => has("bin/python3").or_else(|| has("bin/python")),
        Kind::Go => has("VERSION").and_then(|_| has(&format!("bin/go{EXE}"))),
        Kind::Rust => has(&format!("bin/rustc{EXE}")).and_then(|_| has(&format!("bin/cargo{EXE}"))),
        // 第一样是主程序，其余的在就行。
        Kind::Declared(_) => {
            let proof = &kind.declared()?.proof;
            proof.iter().all(|p| home.join(p.here()).exists()).then(|| has(proof[0].here())).flatten()
        }
    }
}

/// `/usr/bin/java` 这类链接指向真正的安装目录；直接用 /usr 当作 SDK 目录会缺库文件。
/// 虚拟环境的 python 也是链接，但它自己就是要用的那个，不能跟过去。
pub fn real_home(kind: Kind, home: &Path, program: &Path) -> PathBuf {
    if cfg!(windows) || kind == Kind::Python {
        return home.to_path_buf();
    }
    let real = std::fs::canonicalize(program).ok().and_then(|p| Some(p.parent()?.parent()?.to_path_buf()));
    real.filter(|h| main_program(kind, h).is_some()).unwrap_or_else(|| home.to_path_buf())
}

fn jar_version(dir: &Path, prefix: &str) -> Option<String> {
    std::fs::read_dir(dir).ok()?.flatten().find_map(|e| {
        let n = e.file_name().to_string_lossy().into_owned();
        n.strip_prefix(prefix)?.strip_suffix(".jar").filter(|v| v.starts_with(|c: char| c.is_ascii_digit())).map(str::to_string)
    })
}
fn maven_core(home: &Path) -> Option<String> {
    jar_version(&home.join("lib"), "maven-core-")
}

fn property(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        (k.trim() == key).then(|| v.trim().trim_matches('"').to_string()).filter(|v| !v.is_empty())
    })
}

fn run(program: &Path, args: &[&str]) -> Option<String> {
    let mut c = std::process::Command::new(program);
    c.args(args).stdin(std::process::Stdio::null());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000);
    let o = c.output().ok().filter(|o| o.status.success())?;
    Some(format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
}

/// 版本与厂商。能从文件里读到的就不启动进程。
pub fn describe(kind: Kind, home: &Path) -> Option<(String, Option<String>)> {
    ask(kind, home, run)
}
/// 同上，但绝不运行它：在项目目录里的程序可能是跟着仓库来的，用户还没有同意运行。读不到版本时为空。
pub fn describe_quietly(kind: Kind, home: &Path) -> Option<(String, Option<String>)> {
    main_program(kind, home)?;
    Some(ask(kind, home, |_, _| None).unwrap_or_else(|| (String::new(), (kind == Kind::Python && home.join("pyvenv.cfg").is_file()).then(|| "venv".into()))))
}
fn ask(kind: Kind, home: &Path, run: fn(&Path, &[&str]) -> Option<String>) -> Option<(String, Option<String>)> {
    let program = main_program(kind, home)?;
    let word = |s: String, n: usize| s.split_whitespace().nth(n).map(str::to_string);
    let read = |rel: &str| std::fs::read_to_string(home.join(rel)).ok();
    match kind {
        Kind::Java => {
            let release = read("release");
            let vendor = release.as_deref().and_then(|t| property(t, "IMPLEMENTOR"));
            // JDK 7 只写 1.7.0，小版本号要问它自己。
            let version = release.as_deref().and_then(|t| property(t, "JAVA_VERSION")).filter(|v| v != "1.7.0");
            let asked = || run(&program, &["-version"]).and_then(|t| t.split('"').nth(1).map(str::to_string));
            Some((version.or_else(asked)?, vendor))
        }
        Kind::Maven => Some((maven_core(home)?, None)),
        Kind::Gradle => {
            let lib = home.join("lib");
            let v = ["gradle-launcher-", "gradle-core-", "gradle-core-api-", "gradle-base-services-"].iter().find_map(|p| jar_version(&lib, p));
            Some((v?, None))
        }
        Kind::Node => Some((run(&program, &["-v"])?.trim().trim_start_matches('v').to_string(), None)),
        Kind::Python => {
            let cfg = read("pyvenv.cfg");
            let v = cfg.as_deref().and_then(|t| property(t, "version").or_else(|| property(t, "version_info"))).map(|v| v.split('.').take(3).collect::<Vec<_>>().join("."));
            let vendor = if cfg.is_some() { Some("venv".to_string()) } else { home.join("conda-meta").is_dir().then(|| "conda".to_string()) };
            Some((v.or_else(|| word(run(&program, &["-V"])?, 1))?, vendor))
        }
        Kind::Go => Some((read("VERSION")?.lines().next()?.trim().trim_start_matches("go").to_string(), None)),
        Kind::Rust => {
            let name = home.file_name()?.to_string_lossy().into_owned();
            Some((word(run(&program, &["-V"])?, 1)?, Some(name)))
        }
        // 只读文件。刚取下来、还没运行过的读不到版本，照样能用。
        Kind::Declared(_) => {
            let k = kind.declared()?;
            Some((k.version.iter().find_map(|v| v.read(home)).unwrap_or_default(), k.note.as_ref().and_then(|v| v.read(home))))
        }
    }
}

/// 微软商店的占位程序不是真的 Python，运行它只会打开商店。
fn is_stub(p: &Path) -> bool {
    p.components().any(|c| c.as_os_str().eq_ignore_ascii_case("WindowsApps"))
}

pub fn all(kind: Kind, env: &Env) -> Vec<PathBuf> {
    let mut seen = BTreeSet::new();
    let mut out = vec![];
    for c in candidates(kind, env) {
        if is_stub(&c) || main_program(kind, &c).is_none() {
            continue;
        }
        // 符号链接、目录联接指向同一份时只留一个，保留先发现的写法。
        let real = std::fs::canonicalize(&c).unwrap_or_else(|_| c.clone());
        if seen.insert(real) {
            out.push(clean(&c));
        }
    }
    out
}

/// 统一分隔符，去掉末尾的分隔符。
pub fn clean(p: &Path) -> PathBuf {
    p.components().collect()
}

/// IDEA 的 `jdk.table.xml`。只取类型与位置，版本由我们自己核实。
pub fn from_idea(xml: &str, home: &Path) -> Vec<(Kind, PathBuf)> {
    let attr = |block: &str, tag: &str| -> Option<String> {
        let at = block.find(&format!("<{tag} value=\""))? + tag.len() + 9;
        let v = &block[at..];
        Some(v[..v.find('"')?].replace("$USER_HOME$", &home.to_string_lossy()).replace("&amp;", "&"))
    };
    xml.split("<jdk ")
        .skip(1)
        .filter_map(|b| {
            let kind = match attr(b, "type")?.as_str() {
                "JavaSDK" => Kind::Java,
                "Python SDK" => Kind::Python,
                "Go SDK" => Kind::Go,
                _ => return None,
            };
            let p = PathBuf::from(attr(b, "homePath")?);
            // Python 记录的是解释器本身，其余是安装目录。
            let p = if kind == Kind::Python {
                let d = p.parent()?;
                if d.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Scripts") || n == "bin") { d.parent()?.to_path_buf() } else { d.to_path_buf() }
            } else {
                p
            };
            Some((kind, clean(&p)))
        })
        .collect()
}

/// 本机各个版本 IDEA 的 SDK 表。
pub fn idea_tables() -> Vec<PathBuf> {
    let base = if cfg!(target_os = "macos") { dirs::home_dir().map(|h| h.join("Library/Application Support")) } else { dirs::config_dir() };
    let mut v: Vec<PathBuf> = base.map(|b| children(&b.join("JetBrains"))).unwrap_or_default().into_iter().map(|d| d.join("options/jdk.table.xml")).filter(|p| p.is_file()).collect();
    v.sort();
    v
}

pub fn make(kind: Kind, home: PathBuf, version: String, vendor: Option<String>, source: &str) -> Sdk {
    let id = crate::util::sha1_hex(format!("{kind:?}:{}", home.to_string_lossy()).as_bytes())[..12].to_string();
    Sdk { id, kind, version, vendor, home, source: source.into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idea_table() {
        let xml = r#"<application><component name="ProjectJdkTable">
    <jdk version="2"><name value="17" /><type value="JavaSDK" /><version value="java version &quot;17&quot;" /><homePath value="$USER_HOME$/.jdks/a &amp; b" /></jdk>
    <jdk version="2"><name value="k" /><type value="KotlinSDK" /><homePath value="" /></jdk>
    <jdk version="2"><name value="py" /><type value="Python SDK" /><homePath value="/x/venv/Scripts/python.exe" /></jdk>
  </component></application>"#;
        assert_eq!(from_idea(xml, Path::new("/home/u")), [(Kind::Java, "/home/u/.jdks/a & b".into()), (Kind::Python, "/x/venv".into())]);
    }

    #[cfg(windows)]
    #[test]
    fn variables_are_expanded() {
        assert_eq!(expand("%NO_SUCH%\\a;100%"), "%NO_SUCH%\\a;100%");
        assert_eq!(expand("%SystemRoot%\\x"), format!("{}\\x", std::env::var("SystemRoot").unwrap()));
    }

    /// 命中一个之后，并排放着的都能找到；只有 JRE 的不算。
    #[test]
    fn siblings_are_found() {
        let d = tempfile::tempdir().unwrap();
        for (name, v, jdk) in [("jdk-17", "17.0.2", true), ("jdk 21", "21.0.1", true), ("jre-8", "1.8.0", false)] {
            let h = d.path().join("Java").join(name);
            std::fs::create_dir_all(h.join("bin")).unwrap();
            std::fs::write(h.join(format!("bin/java{EXE}")), "").unwrap();
            if jdk {
                std::fs::write(h.join(format!("bin/javac{EXE}")), "").unwrap();
            }
            std::fs::write(h.join("release"), format!("IMPLEMENTOR=\"测试\"\nJAVA_VERSION=\"{v}\"\n")).unwrap();
        }
        let env = Env { fresh: vec![("JAVA_HOME".into(), d.path().join("Java/jdk-17").to_string_lossy().into_owned())] };
        let found: Vec<PathBuf> = all(Kind::Java, &env).into_iter().filter(|p| p.starts_with(d.path())).collect();
        assert_eq!(found, [clean(&d.path().join("Java/jdk-17")), clean(&d.path().join("Java/jdk 21"))]);
        assert_eq!(describe(Kind::Java, &found[1]), Some(("21.0.1".into(), Some("测试".into()))));
    }
}
