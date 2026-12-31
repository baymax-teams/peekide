//! 测试结果：运行结束后读取构建工具留下的 JUnit XML 报告，或者清单里说明的结果文件。
use super::config::Target;
use super::session::Session;
use crate::engine::Project;
use crate::modules::files::index;
use crate::types::FileId;
use crate::util;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

const REPORTS: [&str; 5] = ["target/surefire-reports", "target/failsafe-reports", "build/test-results/test", "build/test-results/integrationTest", "test-results"];
/// 一条失败说明最多保留这么长。
const MAX_TEXT: usize = 200_000;

#[derive(Debug, Serialize, PartialEq, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Passed,
    Failed,
    /// 不是断言不成立，而是抛出了别的异常。
    Error,
    Skipped,
}
#[derive(Debug, Serialize, PartialEq)]
pub struct Case {
    pub name: String,
    pub class: String,
    pub status: Status,
    /// 秒。
    pub time: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// 堆栈与测试的输出。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// 写在哪里；结果里没有说明时，由界面按名字去找。行、列从 0 起。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<Place>,
}
#[derive(Debug, Serialize, PartialEq)]
pub struct Place {
    pub file: FileId,
    pub line: u32,
    pub column: u32,
}
#[derive(Debug, Serialize, PartialEq)]
pub struct Suite {
    pub name: String,
    pub time: f64,
    pub cases: Vec<Case>,
    /// 测试类的源文件。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<FileId>,
}

/// 这次运行留下的报告；配置不是跑测试的、没有报告时为空。阻塞。
pub fn read(p: &Project, s: &Session, scratch: &Path) -> Vec<Suite> {
    if let Some(f) = super::declared::results(&s.config, scratch) {
        return std::fs::read(f).map(|b| dart(p, &util::decode_text(&b).text)).unwrap_or_default();
    }
    if !matches!(s.config.target, Target::Maven { .. } | Target::Gradle { .. }) {
        return vec![];
    }
    // 文件时间可能只精确到两秒。
    let since = UNIX_EPOCH + Duration::from_millis((s.started() - 2000).max(0) as u64);
    let mut out = vec![];
    for m in super::java_modules(&p.path) {
        for r in REPORTS {
            for e in std::fs::read_dir(p.path.join(&m).join(r)).into_iter().flatten().flatten() {
                let f = e.path();
                let fresh = e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t >= since);
                if fresh && f.extension().is_some_and(|x| x == "xml") {
                    if let Some(s) = std::fs::read(&f).ok().and_then(|b| parse(&util::decode_text(&b).text)) {
                        out.push(s);
                    }
                }
            }
        }
    }
    // 测试类可能刚建好。
    let i = index::files(p, Duration::from_secs(2));
    for s in &mut out {
        s.file = source(p, &i, &s.name);
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

fn source(p: &Project, i: &index::Index, class: &str) -> Option<FileId> {
    let top = class.split('$').next()?.replace('.', "/");
    ["java", "kt", "groovy"].iter().find_map(|e| {
        let want = PathBuf::from(format!("{top}.{e}"));
        let name = want.file_name()?.to_string_lossy().into_owned();
        let hit = i.named(&name).find(|f| f.ends_with(&want))?;
        index::file_id(p, Path::new(hit))
    })
}

fn cut(s: &str) -> String {
    s.char_indices().nth(MAX_TEXT).map_or(s, |x| &s[..x.0]).trim_end().to_string()
}

/// `package:test` 的 JSON 报告：一行一个事件。运行中断时，没有结束事件的不算。
fn dart(p: &Project, text: &str) -> Vec<Suite> {
    struct Running {
        suite: i64,
        name: String,
        began: f64,
        at: Option<Place>,
        errors: Vec<(String, String)>,
        printed: Vec<String>,
    }
    let owner = index::Owner::new(p);
    let place = |t: &Value, url: &str, line: &str, column: &str| {
        let path = crate::modules::lang::path_of(t[url].as_str()?, p)?;
        let at = |k: &str| t[k].as_u64().unwrap_or(1).saturating_sub(1) as u32;
        Some(Place { file: owner.file_id(&path)?, line: at(line), column: at(column) })
    };
    let mut suites: Vec<(i64, Suite)> = vec![];
    let mut tests: HashMap<i64, Running> = HashMap::new();
    for v in text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
        let time = v["time"].as_f64().unwrap_or(0.0) / 1000.0;
        let id = v["testID"].as_i64().unwrap_or(-1);
        let said = |k: &str| v[k].as_str().unwrap_or_default().to_string();
        match v["type"].as_str().unwrap_or_default() {
            "suite" => {
                let path = PathBuf::from(v["suite"]["path"].as_str().unwrap_or_default());
                let file = owner.file_id(&path);
                let name = file.as_ref().map_or_else(|| path.to_string_lossy().into_owned(), |f| f.path.clone());
                suites.push((v["suite"]["id"].as_i64().unwrap_or(-1), Suite { name, time: 0.0, cases: vec![], file }));
            }
            "testStart" => {
                let t = &v["test"];
                // 经过别的函数声明的（例如界面测试），外面那一处才是用户写的。
                let at = place(t, "root_url", "root_line", "root_column").or_else(|| place(t, "url", "line", "column"));
                let name = t["name"].as_str().unwrap_or_default().to_string();
                tests.insert(t["id"].as_i64().unwrap_or(-1), Running { suite: t["suiteID"].as_i64().unwrap_or(-1), name, began: time, at, errors: vec![], printed: vec![] });
            }
            "error" => {
                if let Some(t) = tests.get_mut(&id) {
                    t.errors.push((said("error"), said("stackTrace")));
                }
            }
            "print" => {
                if let Some(t) = tests.get_mut(&id) {
                    t.printed.push(said("message"));
                }
            }
            "testDone" => {
                let Some(t) = tests.remove(&id) else { continue };
                let status = match v["result"].as_str() {
                    _ if v["skipped"] == true => Status::Skipped,
                    Some("success") => Status::Passed,
                    Some("failure") => Status::Failed,
                    _ => Status::Error,
                };
                // 装载测试文件也算一条，平时藏着；编译不过时要让人看见。
                if v["hidden"] == true && status == Status::Passed {
                    continue;
                }
                let Some((_, s)) = suites.iter_mut().find(|s| s.0 == t.suite) else { continue };
                let mut parts: Vec<String> = t.errors.iter().map(|(e, stack)| format!("{}\n\n{}", e.trim_end(), stack.trim_end()).trim_end().to_string()).collect();
                parts.extend((!t.printed.is_empty()).then(|| t.printed.join("\n")));
                s.cases.push(Case {
                    name: if t.at.is_none() && t.name.starts_with("loading ") { format!("loading {}", s.name) } else { t.name },
                    class: String::new(),
                    status,
                    time: (time - t.began).max(0.0),
                    message: t.errors.first().map(|e| cut(e.0.trim())).or_else(|| t.printed.first().filter(|_| status == Status::Skipped).map(|m| cut(m))).filter(|m| !m.is_empty()),
                    detail: Some(cut(&parts.join("\n\n"))).filter(|d| !d.is_empty()),
                    at: t.at,
                });
            }
            _ => {}
        }
    }
    let mut out: Vec<Suite> = suites.into_iter().map(|(_, s)| Suite { time: s.cases.iter().map(|c| c.time).sum(), ..s }).filter(|s| !s.cases.is_empty()).collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

fn parse(text: &str) -> Option<Suite> {
    // 测试输出里可能混进 XML 不允许的控制字符。
    let clean: String = text.trim_start_matches('\u{feff}').chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t')).collect();
    let doc = roxmltree::Document::parse(&clean).ok()?;
    let root = doc.descendants().find(|n| n.has_tag_name("testsuite"))?;
    let secs = |n: roxmltree::Node| n.attribute("time").and_then(|t| t.replace(',', "").parse().ok()).unwrap_or(0.0);
    let mut cases = vec![];
    for c in root.children().filter(|n| n.has_tag_name("testcase")) {
        let child = |k: &str| c.children().find(|n| n.has_tag_name(k));
        let (status, node) = match (child("failure"), child("error"), child("skipped")) {
            (Some(f), ..) => (Status::Failed, Some(f)),
            (_, Some(e), _) => (Status::Error, Some(e)),
            (.., Some(s)) => (Status::Skipped, Some(s)),
            _ => (Status::Passed, None),
        };
        let mut detail = node.and_then(|n| n.text()).map(str::trim_end).unwrap_or_default().to_string();
        for k in ["system-out", "system-err"] {
            if let Some(t) = child(k).and_then(|n| n.text()).filter(|t| !t.trim().is_empty()) {
                detail = format!("{detail}{}{}", if detail.is_empty() { "" } else { "\n\n" }, t.trim_end());
            }
        }
        cases.push(Case {
            name: c.attribute("name").unwrap_or_default().into(),
            class: c.attribute("classname").unwrap_or_default().into(),
            status,
            time: secs(c),
            message: node.and_then(|n| n.attribute("message").or(n.attribute("type"))).map(cut).filter(|m| !m.is_empty()),
            detail: Some(cut(&detail)).filter(|d| !d.is_empty()),
            at: None,
        });
    }
    Some(Suite { name: root.attribute("name").unwrap_or_default().into(), time: secs(root), cases, file: None })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_junit_xml() {
        let t = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuite name=\"demo.ATest\" time=\"1,234.5\" tests=\"4\">\n<properties/>\n<testcase name=\"adds\" classname=\"demo.ATest\" time=\"0.01\"><system-out>hi\u{1b}[0m\n</system-out></testcase>\n<testcase name=\"bad\" classname=\"demo.ATest\"><failure message=\"expected:&lt;2&gt; but was:&lt;3&gt;\" type=\"java.lang.AssertionError\"><![CDATA[java.lang.AssertionError: x\n\tat demo.ATest.bad(ATest.java:9)\n]]></failure></testcase>\n<testcase name=\"boom\" classname=\"demo.ATest\"><error type=\"java.lang.NullPointerException\"/></testcase>\n<testcase name=\"later\" classname=\"demo.ATest\"><skipped/></testcase>\n</testsuite>";
        let s = parse(t).unwrap();
        assert_eq!((s.name.as_str(), s.time, s.cases.iter().map(|c| c.status).collect::<Vec<_>>()), ("demo.ATest", 1234.5, vec![Status::Passed, Status::Failed, Status::Error, Status::Skipped]));
        assert_eq!(s.cases[0].detail.as_deref(), Some("hi[0m"));
        assert_eq!((s.cases[1].message.as_deref(), s.cases[1].detail.as_deref()), (Some("expected:<2> but was:<3>"), Some("java.lang.AssertionError: x\n\tat demo.ATest.bad(ATest.java:9)")));
        assert_eq!(s.cases[2].message.as_deref(), Some("java.lang.NullPointerException"));
        assert!(parse("<html/>").is_none() && parse("broken").is_none());
    }
}
