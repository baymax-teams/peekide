//! 由扩展清单说明的运行类型：拼命令、列选项、给建议，认出行号旁的按钮。
use super::build::{Command, Context};
use super::config::{Config, Target};
use super::discover::{make, Suggestion};
use crate::engine::{Engine, Project};
use crate::error::{Result, RpcError};
use crate::modules::ext::manifest::{fill, matches, Control, Field, FieldKind, Manifest, RunKind};
use crate::modules::debug::{declared::Adapter, Launch};
use crate::modules::ext::{self, Found};
use crate::modules::sdk::{self, Kind};
use crate::proc::{self, Output, Stream};
use crate::util;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

type Fields = Map<String, Value>;

/// 清单里的说明和这项配置自己的字段；内置的类型、没有对应扩展的为 None。
fn of(c: &Config) -> Option<(&'static Manifest, &'static RunKind, &Fields)> {
    let Target::Declared { kind, fields } = &c.target else { return None };
    ext::run_kind(kind).map(|(m, r)| (m, r, fields))
}
fn known(c: &Config) -> Result<(&'static Manifest, &'static RunKind, &Fields)> {
    let kind = if let Target::Declared { kind, .. } = &c.target { kind.as_str() } else { "" };
    of(c).ok_or_else(|| RpcError::new("unknownRunType", format!("This version of PeekIDE does not know the type “{kind}”")).with(json!({"type": kind})))
}

/// 用户选过的，例如哪台设备。按“类型加目录”记在本机：设备各人不同，写进配置对别人没有用。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Chosen {
    pub field: String,
    pub value: String,
    /// 给人看的名字。
    pub text: String,
}
type Choices = BTreeMap<String, Vec<Chosen>>;

fn choices_file(p: &Project) -> PathBuf {
    p.data_dir.join("run-choices.json")
}
fn slot(c: &Config) -> String {
    let kind = if let Target::Declared { kind, .. } = &c.target { kind.as_str() } else { "" };
    format!("{kind}:{}", c.cwd.as_deref().unwrap_or_default().trim().replace('\\', "/").trim_matches('/'))
}
pub fn choose(p: &Project, c: &Config, new: Chosen) -> Result<()> {
    let mut all: Choices = util::read_json(&choices_file(p))?.unwrap_or_default();
    let mine = all.entry(slot(c)).or_default();
    mine.retain(|x| x.field != new.field);
    if !new.value.is_empty() {
        mine.push(new);
    }
    util::write_atomic(&choices_file(p), &serde_json::to_vec_pretty(&all)?)
}
/// 运行前要有值、配置里又没写的那几栏：上次选的，或者 None。
fn asked<'a>(p: &Project, c: &Config, r: &'a RunKind, fields: &Fields) -> Result<Vec<(&'a Field, Option<Chosen>)>> {
    let need: Vec<&Field> = r.fields.iter().filter(|f| f.ask && r.value(fields, &f.key).is_empty()).collect();
    if need.is_empty() {
        return Ok(vec![]);
    }
    let all: Choices = util::read_json(&choices_file(p))?.unwrap_or_default();
    let mine = all.get(&slot(c));
    Ok(need.into_iter().map(|f| (f, mine.and_then(|m| m.iter().find(|x| x.field == f.key)).cloned())).collect())
}
fn required(c: &Config, list: Vec<(&Field, Option<Chosen>)>) -> Result<Vec<Chosen>> {
    list.into_iter().map(|(f, v)| v.ok_or_else(|| RpcError::new("choiceNeeded", format!("“{}” needs a value for “{}”", c.name, f.key)).with(json!({"config": c, "field": f.key})))).collect()
}

/// 这个程序用哪份 SDK：配置里那一栏写的。
fn sdk_spec(r: &RunKind, fields: &Fields, sdk: &str) -> Option<String> {
    let key = &r.fields.iter().find(|f| f.kind == FieldKind::Sdk && f.sdk.as_deref() == Some(sdk))?.key;
    Some(r.value(fields, key).to_string()).filter(|v| !v.is_empty())
}

/// 要用户先决定的事，赶在停掉旧的之前问完：陌生的 SDK 能不能运行，还没选的选项。没装 SDK 的留到启动时说明，与别的类型一样。
pub async fn check(eng: &Arc<Engine>, p: &Arc<Project>, c: &Config) -> Result<()> {
    let Some((m, r, fields)) = of(c) else { return Ok(()) };
    let ctx = Context::new(eng, p, c, None, None)?;
    let sdk = &m.programs[&r.program].sdk;
    if let Some(s) = sdk::resolve(eng, p, &ctx.cwd, Kind::named(sdk), sdk_spec(r, fields, sdk).as_deref()).await?.sdk {
        sdk::allowed(eng, &s)?;
    }
    required(c, asked(p, c, r, fields)?).map(drop)
}

/// 选好 SDK，返回程序的位置。
async fn program(ctx: &mut Context<'_>, m: &'static Manifest, r: &RunKind, fields: &Fields, name: &str) -> Result<PathBuf> {
    let x = &m.programs[name];
    let cwd = ctx.cwd.clone();
    let s = ctx.sdk(Kind::named(&x.sdk), &sdk_spec(r, fields, &x.sdk), &cwd).await?;
    sdk::allowed(ctx.eng, &s)?;
    ctx.sdk_home = Some(s.home.clone());
    Ok(x.file.here().split('/').fold(s.home, |d, n| d.join(n)))
}

/// `out` 是这次运行专用的目录，测试结果之类的写在里面。
pub async fn command(ctx: &mut Context<'_>, c: &Config, out: &Path) -> Result<Command> {
    let (m, r, fields) = known(c)?;
    let exe = program(ctx, m, r, fields, &r.program).await?;
    let mut filled = Fields::new();
    for f in &r.fields {
        let v = match f.kind {
            FieldKind::Args => json!(ctx.vars().list(&fields.get(&f.key).and_then(|v| serde_json::from_value::<Vec<String>>(v.clone()).ok()).unwrap_or_default()).iter().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>()),
            FieldKind::File if !r.value(fields, &f.key).is_empty() => {
                // 配置里相对整个项目，命令在 `cwd` 里运行。
                let path = ctx.vars().path(r.value(fields, &f.key));
                let own = path.strip_prefix(&ctx.cwd).ok().filter(|p| !p.as_os_str().is_empty());
                json!(own.map_or_else(|| path.to_string_lossy().into_owned(), |p| p.to_string_lossy().replace('\\', "/")))
            }
            _ => json!(ctx.vars().expand(r.value(fields, &f.key))),
        };
        filled.insert(f.key.clone(), v);
    }
    ctx.chosen = required(c, asked(ctx.project, c, r, fields)?)?;
    filled.extend(ctx.chosen.iter().map(|x| (x.field.clone(), json!(x.value))));
    std::fs::create_dir_all(out)?;
    for f in &r.prepare {
        let to = inside(out, &f.file);
        std::fs::create_dir_all(to.parent().unwrap_or(out))?;
        std::fs::write(to, &f.text)?;
    }
    let text = |p: &Path| p.to_string_lossy().into_owned();
    let given = BTreeMap::from([("out", text(out)), ("cwd", text(&ctx.cwd)), ("sdkHome", ctx.sdk_home.as_deref().map(text).unwrap_or_default()), ("app", "PeekIDE".to_string())]);
    let mut args: Vec<OsString> = r.arguments(&filled, &given).into_iter().map(OsString::from).collect();
    if let (Some(Launch::Declared(slot)), Some(d)) = (ctx.debug.clone().as_deref(), &r.debug) {
        args.extend(d.args.iter().map(OsString::from));
        let how = m.debuggers.iter().find(|x| x.id == d.with).ok_or_else(|| RpcError::internal("no debugger"))?;
        let program = program(ctx, m, r, fields, &how.program).await?;
        *slot.lock() = Some(Adapter { how, program, cwd: ctx.cwd.clone(), env: ctx.env.clone(), address: &d.address });
    }
    Ok(Command::new(exe, args, ctx))
}

#[derive(Debug, Serialize)]
pub struct Choice {
    value: String,
    text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
}

/// 运行清单里的命令，得到一栏可以选什么。在空目录里运行：打开下拉框不等于同意运行项目里的东西。
pub async fn choices(eng: &Arc<Engine>, p: &Arc<Project>, c: &Config, field: &str) -> Result<Vec<Choice>> {
    let (m, r, fields) = known(c)?;
    let from = r.fields.iter().find(|f| f.key == field).and_then(|f| f.from.as_ref()).ok_or_else(|| RpcError::invalid(format!("Nothing to choose for {field}")))?;
    let mut ctx = Context::new(eng, p, c, None, None)?;
    let exe = program(&mut ctx, m, r, fields, &from.program).await?;
    ctx.cwd = eng.data_dir.join("tmp").join("empty");
    ctx.terminal = false;
    std::fs::create_dir_all(&ctx.cwd)?;
    let cmd = Command::new(exe, from.args.iter().map(OsString::from).collect(), &ctx);
    let out = Arc::new(Output::default());
    let run = proc::spawn(cmd.spec(), out.clone(), &eng.helper.exe)?;
    let cancel = crate::task::current().cancel;
    let limit = Duration::from_secs(from.timeout);
    let exit = tokio::select! {
        e = run.wait() => Ok(e),
        _ = cancel.cancelled() => Err(RpcError::canceled()),
        _ = tokio::time::sleep(limit) => Err(RpcError::new("timeout", "The program did not respond")),
    };
    let exit = match exit {
        Ok(e) => e,
        Err(e) => {
            run.kill();
            run.wait().await;
            return Err(e);
        }
    };
    parse(&out.only(Stream::Out), from).filter(|_| exit.code == Some(0)).ok_or_else(|| {
        let said = super::maven::strip_ansi(&out.text());
        let tail: Vec<&str> = said.lines().filter(|l| !l.trim().is_empty()).collect();
        RpcError::new("choicesFailed", tail[tail.len().saturating_sub(8)..].join("\n"))
    })
}

fn parse(text: &str, from: &ext::manifest::ChoicesFrom) -> Option<Vec<Choice>> {
    // 第一次运行时，前面可能夹着几行提示。
    let list: Vec<Value> = [Some(text), text.find("\n[").map(|i| &text[i..])].into_iter().flatten().find_map(|t| serde_json::from_str(t.trim()).ok())?;
    let get = |v: &Value, k: &str| v[k].as_str().map(str::to_string);
    Some(list.iter().filter_map(|v| Some(Choice { value: get(v, &from.value)?, text: get(v, &from.text)?, note: from.note.as_ref().and_then(|n| get(v, n)) })).collect())
}

// ── 运行中 ──

/// 输出里出现这句话才算就绪。
pub fn ready(c: &Config) -> Option<&'static str> {
    of(c)?.1.ready.as_deref()
}
/// 请它自己退出要写什么。
pub fn farewell(c: &Config) -> Option<&'static str> {
    of(c)?.1.stop.send.as_deref()
}
/// 它自己退出最多要几秒。
pub fn patience(c: &Config) -> Option<u32> {
    of(c)?.1.stop.within
}
/// 测试结果写在哪里。`out` 与拼命令时的是同一个目录。
pub fn results(c: &Config, out: &Path) -> Option<PathBuf> {
    Some(inside(out, &of(c)?.1.results.as_ref()?.file))
}
/// `${out}/a/b` → 实际位置。清单检查过，都以 `${out}/` 开头。
fn inside(out: &Path, file: &str) -> PathBuf {
    file.trim_start_matches("${out}/").split('/').fold(out.to_path_buf(), |d, n| d.join(n))
}
/// 这项配置运行时有哪些按钮。
pub fn controls(c: &Config) -> Vec<&'static Control> {
    let Some((_, r, fields)) = of(c) else { return vec![] };
    r.controls.iter().filter(|x| x.field.as_ref().is_none_or(|f| r.holds(f, &x.is, fields))).collect()
}

// ── 认出可以运行的 ──

fn rel(p: &Path, base: &Path) -> String {
    p.strip_prefix(base).unwrap_or(p).to_string_lossy().replace('\\', "/")
}
/// 类型、字段和工程所在的目录，合成一项配置。
fn config(r: &RunKind, name: String, dir: &str, fields: &BTreeMap<String, String>, value: impl Fn(&str) -> Option<String>) -> Config {
    let mut v: Fields = fields.iter().map(|(k, t)| (k.clone(), json!(fill(t, &value)))).filter(|(_, v)| v != "").collect();
    if !dir.is_empty() {
        v.insert("cwd".into(), json!(dir));
    }
    make(name, &r.kind, Value::Object(v))
}

pub fn suggest(p: &Project) -> Vec<Suggestion> {
    let mut out = vec![];
    for f in ext::projects(p) {
        for r in ext::all().iter().flat_map(|e| &e.manifest.runs).filter(|r| r.project.as_deref() == Some(f.kind)) {
            out.extend(r.suggest.iter().filter(|s| f.path.join(&s.file).is_file()).map(|s| Suggestion { config: suggested(r, s, &f), source: rel(&f.path.join(&s.file), &p.path) }));
        }
    }
    out
}
fn suggested(r: &RunKind, s: &ext::manifest::Suggest, f: &Found) -> Config {
    let project = |n: &str| (n == "project").then(|| f.name.clone());
    config(r, fill(&s.name, project), &f.dir, &s.fields, |_| None)
}

/// 行号（0 起）与配置。
pub fn gutter(path: &Path, project: &Path, text: &str) -> Vec<(usize, Config)> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let any = |list: &[String]| list.iter().any(|g| matches(g, &name));
    let file = rel(path, project);
    let first = |re: &str| regex::Regex::new(re).ok().and_then(|re| text.lines().position(|l| re.is_match(l)));
    let mut out = vec![];
    for m in ext::all().iter().map(|e| &e.manifest) {
        // 往上找到它属于哪个工程；没有要求工程的在项目目录里运行。
        let owner = |kind: &Option<String>| match kind {
            Some(k) => path.ancestors().skip(1).take_while(|d| d.starts_with(project)).find_map(|d| ext::at(k, d, project)).map(Some),
            None => Some(None),
        };
        for r in &m.runs {
            for g in r.gutter.iter().filter(|g| any(&g.files) && !any(&g.not)) {
                let (Some(line), Some(own)) = (first(&g.line), owner(&r.project)) else { continue };
                // 就是建议里的那个入口时用同一份，免得同一个东西存成两份配置。
                let same = own.as_ref().and_then(|f| r.suggest.iter().find(|s| f.path.join(&s.file) == path).map(|s| suggested(r, s, f)));
                let dir = own.map(|f| f.dir).unwrap_or_default();
                out.push((line, same.unwrap_or_else(|| config(r, name.to_string(), &dir, &g.fields, |n| (n == "file").then(|| file.clone())))));
            }
        }
        for t in m.tests.iter().filter(|t| any(&t.files)) {
            let (Some(r), Some(own)) = (m.runs.iter().find(|r| r.kind == t.run), owner(&t.project)) else { continue };
            let dir = own.map(|f| f.dir).unwrap_or_default();
            let value = |n: &str, found: &str| match n {
                "file" => Some(file.clone()),
                // 正则里有含义的字符都当成“任意一个字符”，这样也不用管命令行怎么转义。
                "1" if t.escape.is_some() => Some(found.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '_' { c } else { '.' }).collect()),
                "1" => Some(found.to_string()),
                _ => None,
            };
            if let Some(line) = first(&t.whole.line) {
                out.push((line, config(r, name.to_string(), &dir, &t.whole.fields, |n| value(n, ""))));
            }
            for one in &t.one {
                let Ok(re) = regex::Regex::new(&one.line) else { continue };
                for (n, l) in text.lines().enumerate() {
                    if let Some(found) = re.captures(l).and_then(|c| c.get(1)) {
                        out.push((n, config(r, found.as_str().to_string(), &dir, &one.fields, |n| value(n, found.as_str()))));
                    }
                }
            }
        }
    }
    out.sort_by_key(|x| x.0);
    out
}

/// 从文件上直接运行的是什么：入口，或者整个测试文件。
pub fn for_file(path: &Path, project: &Path) -> Option<Config> {
    let name = path.file_name()?.to_string_lossy().into_owned();
    let mentioned = ext::all().iter().flat_map(|e| &e.manifest.runs).flat_map(|r| &r.gutter).flat_map(|g| &g.files).chain(ext::all().iter().flat_map(|e| &e.manifest.tests).flat_map(|t| &t.files)).any(|g| matches(g, &name));
    if !mentioned {
        return None;
    }
    let text = util::decode_text(&std::fs::read(path).ok()?).text;
    gutter(path, project, &text).into_iter().next().map(|x| x.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns() {
        assert!(matches("*.dart", "a.dart") && matches("*_test.dart", "a_test.dart") && matches("Make*", "Makefile") && matches("a*b*c", "aXbYc") && matches("x", "x"));
        assert!(!matches("*.dart", "a.dart.bak") && !matches("*_test.dart", "test.dart") && !matches("x", "xy") && !matches("a*b*c", "acb"));
    }
}
