//! 测试结果：运行结束后读取构建工具留下的 JUnit XML 报告。
use super::config::Target;
use super::session::Session;
use crate::engine::Project;
use crate::modules::files::index;
use crate::types::FileId;
use crate::util;
use serde::Serialize;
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
pub fn read(p: &Project, s: &Session) -> Vec<Suite> {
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

fn parse(text: &str) -> Option<Suite> {
    // 测试输出里可能混进 XML 不允许的控制字符。
    let clean: String = text.trim_start_matches('\u{feff}').chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t')).collect();
    let doc = roxmltree::Document::parse(&clean).ok()?;
    let root = doc.descendants().find(|n| n.has_tag_name("testsuite"))?;
    let secs = |n: roxmltree::Node| n.attribute("time").and_then(|t| t.replace(',', "").parse().ok()).unwrap_or(0.0);
    let cut = |s: &str| s.char_indices().nth(MAX_TEXT).map_or(s, |x| &s[..x.0]).trim_end().to_string();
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
