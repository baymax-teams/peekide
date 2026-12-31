//! 按主类启动 Java：借助构建工具编译并取得 classpath，再由自己拼 `java` 命令，不需要语言服务器。
use super::build::{gradle_command, maven_command, missing, quote, Command, Context};
use super::config::{Config, Target};
use crate::error::{Result, RpcError};
use crate::modules::sdk::{version, Kind, Sdk};
use crate::util;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::ffi::OsString;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Windows 的命令行上限约 32767 个字符，留出余量。
const MAX_COMMAND: usize = if cfg!(windows) { 30_000 } else { 120_000 };

/// 等调试器连上才开始执行，第一行的断点也停得住；只监听本机。
pub fn agent(port: u16) -> String {
    format!("-agentlib:jdwp=transport=dt_socket,server=y,suspend=y,address=127.0.0.1:{port}")
}

/// 虚拟机参数：编码、调试端口，以及用户自己写的。
pub fn jvm_args(ctx: &Context<'_>, utf8: bool, own: &[String]) -> Vec<OsString> {
    let mut a: Vec<OsString> = vec![];
    a.extend(ctx.jvm_debug().map(|p| agent(p).into()));
    let has = |k: &str| own.iter().any(|o| o.starts_with(k));
    if utf8 {
        // 中文 Windows 上旧版 JDK 默认输出 GBK；JDK 19 起标准输出另有自己的设置。
        for k in ["file.encoding", "stdout.encoding", "stderr.encoding"] {
            if !has(&format!("-D{k}=")) {
                a.push(format!("-D{k}=UTF-8").into());
            }
        }
    }
    a.extend(ctx.vars().list(own));
    a
}

/// 一个可以单独编译运行的模块。
#[derive(Debug, Clone, PartialEq)]
pub struct Module {
    pub dir: PathBuf,
    /// 多模块工程的最外层；单模块时与 dir 相同。
    pub root: PathBuf,
    pub gradle: bool,
}

const GRADLE_FILES: [&str; 2] = ["build.gradle", "build.gradle.kts"];
fn is_gradle(d: &Path) -> bool {
    GRADLE_FILES.iter().any(|f| d.join(f).is_file())
}

/// `dir` 或它上层最近的模块。
pub fn module_of(dir: &Path, project: &Path) -> Option<Module> {
    let found = dir.ancestors().take_while(|d| d.starts_with(project)).find(|d| d.join("pom.xml").is_file() || is_gradle(d))?;
    let gradle = !found.join("pom.xml").is_file();
    let mut root = found.to_path_buf();
    for d in found.ancestors().skip(1).take_while(|d| d.starts_with(project)) {
        let holds = if gradle { ["settings.gradle", "settings.gradle.kts"].iter().any(|f| d.join(f).is_file()) } else { std::fs::read_to_string(d.join("pom.xml")).is_ok_and(|t| t.contains("<module>")) };
        if holds {
            root = d.to_path_buf();
        } else if !gradle && !d.join("pom.xml").is_file() {
            break;
        }
    }
    Some(Module { dir: found.to_path_buf(), root, gradle })
}

/// 没有指明模块时，找到主类的源文件，取它所在的模块。
pub fn find_module(ctx: &Context<'_>, main_class: &str, module: &Option<String>) -> Result<Option<Module>> {
    let project = &ctx.project.path;
    if let Some(m) = module.as_deref().filter(|m| !m.trim().is_empty()) {
        let dir = ctx.vars().path(m);
        return module_of(&dir, project).filter(|x| x.dir == dir).map(Some).ok_or_else(|| RpcError::new("noModule", format!("No pom.xml or build.gradle in {}", dir.display())).with(json!({"path": dir})));
    }
    let source = main_class.split('$').next().unwrap_or(main_class).replace('.', "/");
    let ends: Vec<PathBuf> = ["java", "kt"].iter().map(|e| PathBuf::from(format!("{source}.{e}"))).collect();
    let hit = super::discover::source_files(project).find(|p| ends.iter().any(|e| p.ends_with(e)));
    Ok(match hit {
        Some(f) => module_of(f.parent().unwrap_or(project), project),
        None => module_of(&ctx.cwd, project).filter(|m| m.dir == m.root || !m.gradle),
    })
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Cached {
    /// 全部 pom 的内容摘要；变了才需要重新解析依赖。
    key: String,
    entries: Vec<PathBuf>,
    /// 上次编译成功的时刻（毫秒）。
    built: u64,
}

/// 上次在这里编译完时，一个模块的 `target/classes` 是什么样、用的哪些 Maven Profile。
/// 同一工程的几个程序共用模块，所以按模块记，不跟着程序记。
#[derive(PartialEq, Serialize, Deserialize)]
struct Built {
    profiles: Vec<String>,
    files: u64,
}
impl Built {
    fn file(cache: &Path, module: &Path) -> PathBuf {
        cache.join(format!("{}.built", &util::sha1_hex(module.to_string_lossy().as_bytes())[..16]))
    }
    /// 现在的样子：每个文件的路径、大小、修改时间。
    fn now(module: &Path, profiles: &[String]) -> Self {
        let root = module.join("target/classes");
        let files = ignore::WalkBuilder::new(&root).standard_filters(false).build().flatten().filter_map(|e| {
            let m = e.metadata().ok().filter(|m| m.is_file())?;
            let mut h = DefaultHasher::new();
            (e.path().strip_prefix(&root).ok()?, m.len(), m.modified().ok()?).hash(&mut h);
            Some(h.finish())
        });
        Self { profiles: profiles.to_vec(), files: files.fold(0, u64::wrapping_add) }
    }
    /// 已有的结果不是这里用这些 Profile 编出来的：换过 Profile，或者在“Maven”窗口、终端、别的工具里编译过。
    fn foreign(cache: &Path, module: &Path, profiles: &[String]) -> bool {
        module.join("target/classes").is_dir() && util::read_json::<Self>(&Self::file(cache, module)).ok().flatten() != Some(Self::now(module, profiles))
    }
}

fn modified(p: &Path) -> u64 {
    std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64)
}

/// 工程里的全部 pom.xml，按 `<module>` 逐层找。
fn poms(root: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    let mut queue = vec![root.to_path_buf()];
    while let Some(d) = queue.pop() {
        let f = d.join("pom.xml");
        let Ok(t) = std::fs::read_to_string(&f) else { continue };
        if out.contains(&f) || out.len() > 500 {
            continue;
        }
        out.push(f);
        for m in t.split("<module>").skip(1) {
            queue.push(d.join(m.split('<').next().unwrap_or_default().trim()));
        }
    }
    out.sort();
    out
}

/// 目录下最新的修改时间，含目录自身：删除文件也要能看出来。
fn newest(dir: &Path) -> u64 {
    ignore::WalkBuilder::new(dir).standard_filters(false).build().flatten().map(|e| modified(e.path())).max().unwrap_or(0)
}

/// 忘掉 `root` 之下各模块解析好的依赖，下次启动重新解析。快照更新、`settings.xml` 改动不会反映在 pom 里，只能这样。
pub fn forget(data_dir: &Path, root: &Path) {
    for f in std::fs::read_dir(data_dir.join("classpath")).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")) {
        let cached: Cached = util::read_json(&f).ok().flatten().unwrap_or_default();
        // 第一项总是模块自己的输出目录。
        if cached.entries.first().is_some_and(|e| e.starts_with(root)) {
            let _ = std::fs::remove_file(f);
        }
    }
}

/// classpath 里属于本工程的模块。第一项总是主类所在的模块。
fn own<'a>(entries: &'a [PathBuf], m: &'a Module) -> impl Iterator<Item = &'a Path> {
    entries.iter().filter(|e| e.starts_with(&m.root) && e.ends_with("target/classes")).filter_map(|e| e.ancestors().nth(2))
}

/// 自上次编译以来源码有没有变。
fn stale(c: &Cached, m: &Module) -> bool {
    own(&c.entries, m).any(|d| !d.join("target/classes").is_dir() || newest(&d.join("src/main")) > c.built)
}

/// 一步准备工作：命令，以及成功之后要做的事。
pub struct Prepare {
    pub command: Command,
    after: After,
}
enum After {
    Maven { file: Option<PathBuf>, cache: PathBuf, cached: Cached, profiles: Vec<String>, started: u64 },
    /// `done` 存在说明依赖已经准备过一次。
    Gradle { done: PathBuf },
}

const GRADLE_MARK: &str = "PEEKIDE_CLASSPATH=";
const GRADLE_INIT: &str = r#"allprojects { p ->
  p.plugins.withId('java') {
    p.tasks.register('peekideClasspath') {
      dependsOn 'classes'
      def cp = p.sourceSets.main.runtimeClasspath
      doLast { println 'PEEKIDE_CLASSPATH=' + cp.asPath }
    }
  }
}
"#;

pub enum Plan {
    /// 已经是最新，可以直接启动。
    Ready(Vec<PathBuf>),
    Run(Box<Prepare>),
}

/// 决定启动前要不要编译、要不要重新解析依赖。
pub async fn plan(ctx: &mut Context<'_>, c: &Config, m: &Module) -> Result<Plan> {
    let Target::Java { sdk, build, include_provided, .. } = &c.target else { return Err(RpcError::internal("Not a Java configuration")) };
    let old = std::mem::replace(&mut ctx.cwd, m.root.clone());
    let terminal = std::mem::replace(&mut ctx.terminal, false);
    let debug = ctx.debug.take();
    let r = plan_inner(ctx, m, sdk, *build, *include_provided).await;
    (ctx.cwd, ctx.terminal, ctx.debug) = (old, terminal, debug);
    r
}

async fn plan_inner(ctx: &mut Context<'_>, m: &Module, sdk: &Option<String>, build: bool, provided: bool) -> Result<Plan> {
    let rel = m.dir.strip_prefix(&m.root).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
    if m.gradle {
        ctx.sdk(Kind::Java, sdk, &m.dir).await?;
        let init = ctx.tmp_file("classpath.gradle")?;
        std::fs::write(&init, GRADLE_INIT)?;
        let task = format!(":{}peekideClasspath", if rel.is_empty() { String::new() } else { format!("{}:", rel.replace('/', ":")) });
        let mut args = vec!["--console=plain".into(), "-I".into(), init.into(), task.into()];
        // 第一次要下载依赖，可能好几分钟，得让人看见它在做什么；以后只关心结果。
        let done = ctx.eng.data_dir.join("classpath").join(format!("{}.gradle", &util::sha1_hex(m.dir.to_string_lossy().as_bytes())[..16]));
        if done.exists() {
            args.insert(0, "-q".into());
        }
        return Ok(Plan::Run(Box::new(Prepare { command: gradle_command(ctx, &None, args).await?, after: After::Gradle { done } })));
    }
    // “Maven”窗口里勾选的 Profile 决定依赖、资源目录和资源里填的值，编译时要带上。
    let maven = super::maven::options(ctx.project)?;
    let mut profiles = maven.profiles;
    profiles.sort();
    let mut text = format!("provided={provided}\n");
    if !profiles.is_empty() {
        text.push_str(&format!("profiles={}\n", profiles.join(",")));
    }
    let poms = poms(&m.root);
    for p in &poms {
        text.push_str(&std::fs::read_to_string(p).unwrap_or_default());
    }
    let key = util::sha1_hex(text.as_bytes());
    let dir = ctx.eng.data_dir.join("classpath");
    let cache = dir.join(format!("{}.json", &util::sha1_hex(m.dir.to_string_lossy().as_bytes())[..16]));
    let mut cached: Cached = util::read_json(&cache).ok().flatten().unwrap_or_default();
    // 本地仓库可能被清理过，缺了任何一个都要重新解析。
    let fresh = cached.key == key && !cached.entries.is_empty() && cached.entries.iter().all(|e| e.exists());
    // 没有 Profile 的工程，谁编译结果都一样，不必核对。
    let foreign = |d: &Path| Built::foreign(&dir, d, &profiles);
    let other = (!profiles.is_empty() || text.contains("<profile>")) && if fresh { build && own(&cached.entries, m).any(foreign) } else { poms.iter().filter_map(|p| p.parent()).any(foreign) };
    if fresh && !other && (!build || !stale(&cached, m)) {
        return Ok(Plan::Ready(cached.entries));
    }
    // 要下载依赖时照常输出；只是重新编译时不必。
    let mut args: Vec<OsString> = vec![if fresh { "-q" } else { "-B" }.into()];
    if maven.offline {
        args.push("-o".into());
    }
    if !profiles.is_empty() {
        args.extend(["-P".into(), profiles.join(",").into()]);
    }
    if other {
        // 同名的资源要换成现在这一份；Maven 默认只在源文件更新时才覆盖。
        args.push("-Dmaven.resources.overwrite=true".into());
    }
    if !rel.is_empty() {
        args.extend(["-pl".into(), rel.into(), "-am".into()]);
    }
    args.push("compile".into());
    let file = if fresh {
        None
    } else {
        std::fs::create_dir_all(&dir)?;
        let f = cache.with_extension("txt");
        let _ = std::fs::remove_file(&f);
        args.push("dependency:build-classpath".into());
        args.push(format!("-Dmdep.outputFile={}", f.display()).into());
        // 不写范围时包含全部；默认去掉只在编译期需要的，与打包后的行为一致。
        if !provided {
            args.push("-Dmdep.includeScope=runtime".into());
        }
        Some(f)
    };
    cached.key = key;
    let started = util::now_ms() as u64;
    let command = maven_command(ctx, sdk, &None, &[], args).await?;
    Ok(Plan::Run(Box::new(Prepare { command, after: After::Maven { file, cache, cached, profiles, started } })))
}

impl Prepare {
    /// 准备命令成功后取得 classpath。`output` 是它的全部输出。
    pub fn finish(self, m: &Module, output: &str) -> Result<Vec<PathBuf>> {
        match self.after {
            After::Gradle { done } => {
                let line = output.lines().rev().find_map(|l| l.trim().strip_prefix(GRADLE_MARK)).ok_or_else(|| RpcError::new("noClasspath", "Gradle did not report the classpath"))?;
                if let Some(d) = done.parent() {
                    let _ = std::fs::create_dir_all(d).and_then(|_| std::fs::write(&done, ""));
                }
                Ok(std::env::split_paths(line).collect())
            }
            After::Maven { file, cache, mut cached, profiles, started } => {
                if let Some(f) = file {
                    // Maven 按 JVM 的默认编码写文件，中文路径可能是 GBK。
                    let b = std::fs::read(&f).map_err(|e| RpcError::new("noClasspath", format!("Cannot read {}: {e}", f.display())))?;
                    let text = std::str::from_utf8(&b).map(str::to_string).unwrap_or_else(|_| crate::platform::ansi_encoding().decode(&b).0.into_owned());
                    cached.entries = std::iter::once(m.dir.join("target").join("classes")).chain(std::env::split_paths(text.trim()).filter(|p| !p.as_os_str().is_empty())).collect();
                    let _ = std::fs::remove_file(f);
                }
                cached.built = started;
                let dir = cache.parent().unwrap_or(&cache);
                for d in own(&cached.entries, m) {
                    util::write_atomic(&Built::file(dir, d), &serde_json::to_vec(&Built::now(d, &profiles))?)?;
                }
                util::write_atomic(&cache, &serde_json::to_vec(&cached)?)?;
                Ok(cached.entries)
            }
        }
    }
}

/// 最终的 `java` 命令。
pub async fn command(ctx: &mut Context<'_>, c: &Config, classpath: Vec<PathBuf>, module: Option<&Module>) -> Result<Command> {
    let Target::Java { main_class, sdk, vm_args, args, profiles, utf8, .. } = &c.target else { return Err(RpcError::internal("Not a Java configuration")) };
    let main_class = main_class.trim();
    if main_class.is_empty() {
        return Err(missing("mainClass"));
    }
    let dir = module.map(|m| m.dir.clone()).unwrap_or_else(|| ctx.cwd.clone());
    let java: Sdk = ctx.sdk(Kind::Java, sdk, &dir).await?;
    ctx.default_env("SPRING_OUTPUT_ANSI_ENABLED", "always");
    let mut a = jvm_args(ctx, *utf8, vm_args);
    if !profiles.is_empty() {
        a.push(format!("-Dspring.profiles.active={}", ctx.vars().expand(&profiles.join(","))).into());
    }
    let program = java.program().unwrap_or("java".into());
    if main_class.ends_with(".java") {
        if version::numbers(Kind::Java, &java.version).first().is_some_and(|n| *n < 11) {
            return Err(RpcError::new("sourceLaunch", "Running a single source file requires JDK 11 or later").with(json!({"version": java.version})));
        }
        a.push(ctx.vars().path(main_class).into());
        a.extend(ctx.vars().list(args));
        return Ok(Command::new(program, a, ctx));
    }
    let own = ctx.vars().list(args);
    let joined = std::env::join_paths(&classpath).map_err(|e| RpcError::new("noClasspath", e.to_string()))?;
    let length: usize = [&joined].into_iter().chain(&a).chain(&own).map(|s| s.len() + 3).sum::<usize>() + main_class.len();
    let cp: OsString = if length > MAX_COMMAND { pathing_jar(ctx, &classpath)?.into() } else { joined };
    a.extend(["-cp".into(), cp]);
    a.push(main_class.into());
    a.extend(own);
    let mut cmd = Command::new(program.clone(), a, ctx);
    if cmd.display.len() > 4000 {
        // 完整的 classpath 动辄上万字符，会淹没控制台；复制命令时仍给完整的。
        let shown: Vec<String> = cmd.args.iter().map(|x| if x.len() > 1000 { "<classpath>".into() } else { quote(&x.to_string_lossy()) }).collect();
        cmd.display = format!("{} {}", quote(&program.to_string_lossy()), shown.join(" "));
    }
    Ok(cmd)
}

/// 只含 `Class-Path` 清单的空 JAR，用来绕开命令行长度限制。各版本 JDK 都支持，也不受系统编码影响。
fn pathing_jar(ctx: &Context<'_>, classpath: &[PathBuf]) -> Result<PathBuf> {
    let urls: Vec<String> = classpath.iter().map(|p| file_url(p)).collect();
    let m = manifest(&urls.join(" "));
    let f = ctx.tmp_file(&format!("cp-{}.jar", &util::sha1_hex(m.as_bytes())[..16]))?;
    if !f.is_file() {
        util::write_atomic(&f, &zip_one("META-INF/MANIFEST.MF", m.as_bytes()))?;
    }
    Ok(f)
}

fn file_url(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let mut u = String::from(if s.starts_with('/') { "file:" } else { "file:/" });
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"/:-._~!$&'()*+,;=@".contains(&b) { u.push(b as char) } else { u.push_str(&format!("%{b:02X}")) }
    }
    if p.is_dir() {
        u.push('/');
    }
    u
}

/// 清单每行最多 72 字节，续行以空格开头。网址只含 ASCII，不会切断字符。
fn manifest(class_path: &str) -> String {
    let line = format!("Class-Path: {class_path}");
    let mut out = String::from("Manifest-Version: 1.0\r\n");
    let mut rest = line.as_str();
    let mut room = 72;
    while !rest.is_empty() {
        let (a, b) = rest.split_at(rest.len().min(room));
        if room < 72 {
            out.push(' ');
        }
        out.push_str(a);
        out.push_str("\r\n");
        (rest, room) = (b, 71);
    }
    out + "\r\n"
}

/// 只有一个文件、不压缩的 ZIP。
fn zip_one(name: &str, data: &[u8]) -> Vec<u8> {
    let crc = !data.iter().fold(!0u32, |c, b| (0..8).fold(c ^ *b as u32, |c, _| if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 }));
    let common = |v: &mut Vec<u8>| {
        // 版本 1.0、无标志、不压缩、1980-01-01 00:00。
        v.extend_from_slice(&[10, 0, 0, 0, 0, 0, 0, 0, 0x21, 0]);
        for n in [crc, data.len() as u32, data.len() as u32] {
            v.extend_from_slice(&n.to_le_bytes());
        }
        v.extend_from_slice(&(name.len() as u16).to_le_bytes());
        v.extend_from_slice(&[0, 0]);
    };
    let mut out = b"PK\x03\x04".to_vec();
    common(&mut out);
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(data);
    let start = out.len() as u32;
    out.extend_from_slice(b"PK\x01\x02\x0a\x00");
    common(&mut out);
    out.extend_from_slice(&[0; 14]);
    out.extend_from_slice(name.as_bytes());
    let size = out.len() as u32 - start;
    out.extend_from_slice(b"PK\x05\x06\x00\x00\x00\x00\x01\x00\x01\x00");
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&start.to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_lines_are_wrapped() {
        let m = manifest(&"x".repeat(200));
        assert!(m.lines().all(|l| l.len() <= 72));
        assert_eq!(m.replace("\r\n ", ""), format!("Manifest-Version: 1.0\r\nClass-Path: {}\r\n\r\n", "x".repeat(200)));
    }

    #[test]
    fn urls_are_ascii() {
        assert_eq!(file_url(Path::new("/a b/中.jar")), "file:/a%20b/%E4%B8%AD.jar");
        assert!(file_url(&std::env::temp_dir()).ends_with('/'));
    }

    #[test]
    fn modules() {
        let d = tempfile::tempdir().unwrap();
        let put = |p: &str, t: &str| {
            let f = d.path().join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, t).unwrap();
        };
        put("shop/pom.xml", "<project><modules><module>core</module><module> app </module></modules></project>");
        put("shop/core/pom.xml", "<project/>");
        put("shop/app/pom.xml", "<project/>");
        put("shop/app/src/main/java/A.java", "");
        put("other/build.gradle", "");
        let at = |p: &str| p.split('/').fold(d.path().to_path_buf(), |a, s| a.join(s));
        assert_eq!(module_of(&at("shop/app/src/main/java"), d.path()), Some(Module { dir: at("shop/app"), root: at("shop"), gradle: false }));
        assert_eq!(module_of(&at("other"), d.path()), Some(Module { dir: at("other"), root: at("other"), gradle: true }));
        assert_eq!(module_of(d.path(), d.path()), None);
        assert_eq!(poms(&at("shop")).len(), 3);
    }

    #[test]
    fn forgets_only_below_the_root() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("classpath");
        std::fs::create_dir_all(&dir).unwrap();
        let root = d.path().join("shop");
        for (name, module) in [("a", root.join("app")), ("b", root.clone()), ("c", d.path().join("shop2"))] {
            let c = Cached { entries: vec![module.join("target").join("classes")], ..Default::default() };
            std::fs::write(dir.join(format!("{name}.json")), serde_json::to_vec(&c).unwrap()).unwrap();
        }
        std::fs::write(dir.join("d.gradle"), "").unwrap();
        forget(d.path(), &root);
        let mut left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["c.json", "d.gradle"]);
        forget(&d.path().join("none"), &root);
    }
}
