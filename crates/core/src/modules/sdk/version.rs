//! 版本号比较，以及项目文件里各种写法的版本要求。
use super::{Kind, Sdk};

/// `17.0.2`、`1.8.0_191`、`v22.1.0`、`temurin-17.0.2+8`、`1.26.4` → 数字序列；Java 的 1.8 记作 8。
pub fn numbers(kind: Kind, v: &str) -> Vec<u32> {
    let start = v.find(|c: char| c.is_ascii_digit()).unwrap_or(v.len());
    let body = &v[start..];
    let end = body.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '_')).unwrap_or(body.len());
    let mut n: Vec<u32> = body[..end].split(['.', '_']).filter(|s| !s.is_empty()).map(|s| s.parse().unwrap_or(0)).collect();
    if kind == Kind::Java && n.len() > 1 && n[0] == 1 {
        n.remove(0);
    }
    n
}

fn cmp(a: &[u32], b: &[u32]) -> std::cmp::Ordering {
    let at = |v: &[u32], i: usize| v.get(i).copied().unwrap_or(0);
    (0..a.len().max(b.len())).map(|i| at(a, i).cmp(&at(b, i))).find(|o| o.is_ne()).unwrap_or(std::cmp::Ordering::Equal)
}
pub fn compare(kind: Kind, a: &str, b: &str) -> std::cmp::Ordering {
    cmp(&numbers(kind, a), &numbers(kind, b))
}

/// 长期支持版的代号。
const NODE_LTS: [(&str, u32); 11] = [("argon", 4), ("boron", 6), ("carbon", 8), ("dubnium", 10), ("erbium", 12), ("fermium", 14), ("gallium", 16), ("hydrogen", 18), ("iron", 20), ("jod", 22), ("krypton", 24)];

/// 版本是否满足要求。支持：`17`（前缀）、`17+`（不低于）、`>=18 <21`、`^20.1`、`~3.12`、`20.x`、`18 || 20`、`lts/*`。
pub fn satisfies(kind: Kind, spec: &str, version: &str) -> bool {
    let spec = spec.trim();
    let v = numbers(kind, version);
    if v.is_empty() {
        return false;
    }
    if spec.is_empty() || spec == "*" || spec == "latest" || spec == "node" {
        return true;
    }
    if let Some(name) = spec.strip_prefix("lts/").or_else(|| (spec == "lts").then_some("*")) {
        return match NODE_LTS.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
            Some((_, major)) => v[0] == *major,
            None => v[0] % 2 == 0,
        };
    }
    if let Some(min) = spec.strip_suffix('+') {
        return cmp(&v, &numbers(kind, min)).is_ge();
    }
    spec.split("||").any(|alt| all_of(kind, alt, &v))
}

fn all_of(kind: Kind, text: &str, v: &[u32]) -> bool {
    // `>= 18` 中间的空格不能把运算符与版本拆开。
    let mut t = text.replace(',', " ");
    for op in [">=", "<=", "==", "~=", ">", "<", "=", "^", "~"] {
        t = t.replace(&format!("{op} "), op);
    }
    let mut parts = t.split_whitespace().peekable();
    if parts.peek().is_none() {
        return true;
    }
    parts.filter(|p| *p != "-").all(|p| one(kind, p, v))
}

fn one(kind: Kind, p: &str, v: &[u32]) -> bool {
    let at = p.find(|c: char| !"<>=^~!".contains(c)).unwrap_or(p.len());
    let (op, rest) = p.split_at(at);
    let mut n = numbers(kind, rest);
    let wild = rest.contains(['x', 'X', '*']);
    let prefix = |n: &[u32]| v.len() >= n.len() && v[..n.len()] == *n || cmp(v, n).is_eq();
    match op {
        ">=" => cmp(v, &n).is_ge(),
        ">" => cmp(v, &n).is_gt() && !(n.len() < v.len() && prefix(&n)),
        "<=" => cmp(v, &n).is_le() || prefix(&n),
        "<" => cmp(v, &n).is_lt(),
        "!=" => !prefix(&n),
        "^" => cmp(v, &n).is_ge() && v[0] == n.first().copied().unwrap_or(0),
        // `~3.12` 与 `~=3.12.1`：只允许最后一段变大。
        "~" | "~=" => {
            let ok = cmp(v, &n).is_ge();
            if n.len() > 1 && (op == "~=" || n.len() > 2) {
                n.pop();
            }
            ok && prefix(&n)
        }
        _ if n.is_empty() => wild || rest.is_empty(),
        _ => prefix(&n),
    }
}

/// 满足要求的里面挑最合适的：通常是最新的；`17+` 表示按 17 编写，优先同一大版本，没有才用更高的。
pub fn choose<'a>(kind: Kind, spec: &str, list: impl Iterator<Item = &'a Sdk>) -> Option<&'a Sdk> {
    if kind == Kind::Rust {
        // 工具链按名字选：`stable`、`1.75`、`nightly-2026-01-01`。
        let mut l: Vec<&Sdk> = list.collect();
        return match l.iter().position(|s| s.vendor.as_deref().is_some_and(|n| n == spec || n.starts_with(&format!("{spec}-")))) {
            Some(i) => Some(l.swap_remove(i)),
            None => l.into_iter().filter(|s| spec.starts_with(|c: char| c.is_ascii_digit()) && satisfies(kind, spec, &s.version)).max_by(|a, b| compare(kind, &a.version, &b.version)),
        };
    }
    // 清单里说明的可以按渠道名选，例如 `stable`。
    let ok: Vec<&Sdk> = list.filter(|s| (matches!(kind, Kind::Declared(_)) && s.vendor.as_deref() == Some(spec)) || satisfies(kind, spec, &s.version)).collect();
    let newest = |l: &[&'a Sdk]| l.iter().copied().max_by(|a, b| compare(kind, &a.version, &b.version));
    if let (Some(min), Kind::Java) = (spec.strip_suffix('+'), kind) {
        let major = numbers(kind, min).first().copied();
        let same: Vec<&Sdk> = ok.iter().copied().filter(|s| numbers(kind, &s.version).first().copied() == major).collect();
        return newest(&same).or_else(|| ok.iter().copied().min_by(|a, b| compare(kind, &a.version, &b.version)));
    }
    newest(&ok)
}

/// 目录里声明的版本要求：文件名与要求。靠前的文件优先。
pub fn declared(kind: Kind, dir: &std::path::Path) -> Option<(String, String)> {
    let read = |n: &str| std::fs::read_to_string(dir.join(n)).ok();
    let first = |n: &str| read(n).and_then(|t| t.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#')).map(str::to_string));
    let found = |n: &str, v: Option<String>| v.map(|v| (n.to_string(), v.trim().to_string())).filter(|x| !x.1.is_empty());
    let tool = match kind {
        Kind::Node => "node",
        Kind::Java => "java",
        Kind::Python => "python",
        Kind::Go => "go",
        Kind::Rust => "rust",
        Kind::Maven => "maven",
        Kind::Gradle => "gradle",
        Kind::Declared(id) => id,
    };
    let sdkman = || found(".sdkmanrc", read(".sdkmanrc").and_then(|t| t.lines().find_map(|l| Some(l.trim().strip_prefix(tool)?.trim_start().strip_prefix('=')?.trim().to_string()))));
    let tools = || {
        found(".tool-versions", read(".tool-versions").and_then(|t| t.lines().find_map(|l| {
            let mut w = l.split_whitespace();
            let name = w.next()?;
            (name == tool || (tool == "node" && name == "nodejs") || (tool == "go" && name == "golang")).then(|| w.next().map(str::to_string)).flatten()
        })))
    };
    let mise = || {
        ["mise.toml", ".mise.toml"].iter().find_map(|f| {
            let t = read(f)?;
            let at = t.find("[tools]")?;
            let section = t[at + 7..].split("\n[").next()?;
            let l = section.lines().find(|l| l.split('=').next().is_some_and(|k| k.trim().trim_matches('"') == tool))?;
            found(f, l.split('"').nth(1).map(str::to_string))
        })
    };
    match kind {
        Kind::Java => {
            let pom = || {
                let t = read("pom.xml")?;
                let v = ["maven.compiler.release", "java.version", "maven.compiler.source", "maven.compiler.target"].iter().find_map(|k| tag(&t, k))?;
                found("pom.xml", v.starts_with(|c: char| c.is_ascii_digit()).then(|| format!("{v}+")))
            };
            let gradle = || {
                ["build.gradle", "build.gradle.kts"].iter().find_map(|f| {
                    let t = read(f)?;
                    let at = t.find("JavaLanguageVersion.of(")? + "JavaLanguageVersion.of(".len();
                    let n: String = t[at..].chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit()).collect();
                    found(f, Some(n))
                })
            };
            sdkman().or_else(|| found(".java-version", first(".java-version"))).or_else(tools).or_else(mise).or_else(pom).or_else(gradle)
        }
        Kind::Node => {
            let engines = || {
                let v: serde_json::Value = serde_json::from_str(&read("package.json")?).ok()?;
                found("package.json", v["engines"]["node"].as_str().map(str::to_string))
            };
            found(".nvmrc", first(".nvmrc")).or_else(|| found(".node-version", first(".node-version"))).or_else(tools).or_else(mise).or_else(engines)
        }
        Kind::Python => {
            let project = || {
                let t = read("pyproject.toml")?;
                let l = t.lines().find(|l| l.trim_start().starts_with("requires-python"))?;
                found("pyproject.toml", l.split(['"', '\'']).nth(1).map(str::to_string))
            };
            found(".python-version", first(".python-version")).or_else(tools).or_else(mise).or_else(project)
        }
        Kind::Go => {
            let module = || {
                let t = read("go.mod")?;
                found("go.mod", t.lines().find_map(|l| l.trim().strip_prefix("go ")).map(|v| format!("{}+", v.trim())))
            };
            tools().or_else(mise).or_else(module)
        }
        Kind::Rust => {
            let channel = || {
                let t = read("rust-toolchain.toml").or_else(|| read("rust-toolchain"))?;
                let quoted = t.lines().find(|l| l.trim_start().starts_with("channel")).and_then(|l| l.split('"').nth(1)).map(str::to_string);
                found("rust-toolchain.toml", quoted.or_else(|| t.lines().next().map(|l| l.trim().to_string()).filter(|l| !l.contains(['[', '=']))))
            };
            channel().or_else(tools).or_else(mise)
        }
        Kind::Maven | Kind::Gradle => sdkman().or_else(tools).or_else(mise),
        Kind::Declared(_) => kind.declared().into_iter().flat_map(|k| &k.declares).find_map(|v| found(&v.file, v.read(dir))).or_else(tools).or_else(mise),
    }
}

/// XML 里第一个 `<name>值</name>`；引用其他属性的不解析。
fn tag(xml: &str, name: &str) -> Option<String> {
    let at = xml.find(&format!("<{name}>"))? + name.len() + 2;
    let v = xml[at..].split('<').next()?.trim();
    (!v.is_empty()).then(|| v.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn requirements() {
        let ok = |k, spec: &str, yes: &[&str], no: &[&str]| {
            yes.iter().for_each(|v| assert!(satisfies(k, spec, v), "{spec} should accept {v}"));
            no.iter().for_each(|v| assert!(!satisfies(k, spec, v), "{spec} should reject {v}"));
        };
        ok(Kind::Java, "17", &["17", "17.0.2"], &["1.7.0", "21.0.1", "1.8.0_191"]);
        ok(Kind::Java, "1.8", &["1.8.0_191"], &["11.0.2"]);
        ok(Kind::Java, "8", &["1.8.0_191"], &["18.0.1"]);
        ok(Kind::Java, "17.0.2-tem", &["17.0.2"], &["17.0.3"]);
        ok(Kind::Java, "temurin-17.0.2+8", &["17.0.2"], &["11.0.2"]);
        ok(Kind::Java, "11+", &["11.0.2", "17.0.2"], &["1.8.0_191"]);
        ok(Kind::Node, "v22.1.0", &["22.1.0"], &["22.2.0"]);
        ok(Kind::Node, ">=18 <21", &["18.0.0", "20.9.1"], &["16.1.0", "21.0.0"]);
        ok(Kind::Node, ">= 18.12.0", &["18.12.0", "22.0.0"], &["18.11.9"]);
        ok(Kind::Node, "^20.1 || 18.x", &["20.1.0", "20.9.0", "18.3.1"], &["20.0.9", "21.1.0", "19.0.0"]);
        ok(Kind::Node, "lts/iron", &["20.1.0"], &["22.1.0"]);
        ok(Kind::Node, "lts/*", &["22.1.0"], &["21.1.0"]);
        ok(Kind::Python, ">=3.10,<3.13", &["3.10", "3.12.4"], &["3.9.1", "3.13.0"]);
        ok(Kind::Python, "~=3.11.2", &["3.11.5"], &["3.11.1", "3.12.0"]);
        ok(Kind::Python, "~3.11", &["3.11.5"], &["3.12.0"]);
        ok(Kind::Python, "3.1", &["3.1.4"], &["3.11.0"]);
        ok(Kind::Node, "*", &["1.0.0"], &["bad"]);
    }

    #[test]
    fn best_match() {
        let l: Vec<Sdk> = ["1.8.0_191", "11.0.2", "17.0.2", "17.0.9", "21.0.1"].iter().map(|v| super::super::detect::make(Kind::Java, PathBuf::from(v), v.to_string(), None, "x")).collect();
        let pick = |s: &str| choose(Kind::Java, s, l.iter()).map(|s| s.version.as_str());
        assert_eq!((pick("17"), pick("17+"), pick("15+"), pick("8"), pick("22")), (Some("17.0.9"), Some("17.0.9"), Some("17.0.2"), Some("1.8.0_191"), None));
        let r: Vec<Sdk> = [("1.80.0", "stable-x86_64"), ("1.75.0", "1.75-x86_64")].iter().map(|(v, n)| super::super::detect::make(Kind::Rust, PathBuf::from(n), v.to_string(), Some(n.to_string()), "x")).collect();
        let pick = |s: &str| choose(Kind::Rust, s, r.iter()).map(|s| s.version.as_str());
        assert_eq!((pick("stable"), pick("1.75"), pick("1.80.0"), pick("nightly")), (Some("1.80.0"), Some("1.75.0"), Some("1.80.0"), None));
    }

    #[test]
    fn declared_in_files() {
        let d = tempfile::tempdir().unwrap();
        let put = |n: &str, t: &str| std::fs::write(d.path().join(n), t).unwrap();
        let get = |k| declared(k, d.path()).map(|(f, v)| format!("{f}:{v}")).unwrap_or_default();
        assert_eq!(get(Kind::Java), "");
        put("pom.xml", "<project><properties><java.version>17</java.version></properties></project>");
        assert_eq!(get(Kind::Java), "pom.xml:17+");
        put(".tool-versions", "# x\nnodejs 20.1.0\njava temurin-21.0.1+12\ngolang 1.22.0\n");
        assert_eq!((get(Kind::Java), get(Kind::Node), get(Kind::Go)), (".tool-versions:temurin-21.0.1+12".into(), ".tool-versions:20.1.0".into(), ".tool-versions:1.22.0".into()));
        put(".sdkmanrc", "# e\njava=17.0.2-tem\n");
        put(".nvmrc", "v18\n");
        assert_eq!((get(Kind::Java), get(Kind::Node)), (".sdkmanrc:17.0.2-tem".into(), ".nvmrc:v18".into()));
        put("pyproject.toml", "[project]\nname = 'x'\nrequires-python = '>=3.10'\n");
        put("mise.toml", "[env]\na = \"1\"\n[tools]\nrust = \"1.75\"\npython = \"3.12\"\n[settings]\n");
        assert_eq!((get(Kind::Python), get(Kind::Rust)), ("mise.toml:3.12".into(), "mise.toml:1.75".into()));
        put("rust-toolchain.toml", "[toolchain]\nchannel = \"nightly-2026-01-01\"\n");
        assert_eq!(get(Kind::Rust), "rust-toolchain.toml:nightly-2026-01-01");
        std::fs::remove_file(d.path().join(".tool-versions")).unwrap();
        put("go.mod", "module x\n\ngo 1.22\n");
        assert_eq!(get(Kind::Go), "go.mod:1.22+");
        std::fs::remove_file(d.path().join(".nvmrc")).unwrap();
        put("package.json", "{\"engines\":{\"node\":\">=20\"}}");
        assert_eq!(get(Kind::Node), "package.json:>=20");
    }
}
