//! `.http` 文件的格式：`###` 分隔请求，`{{变量}}`，写法与 IDEA、VS Code REST Client 通用的部分。
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Request {
    /// 请求行所在的行，0 起。
    pub line: usize,
    /// 到哪一行为止（不含）。
    pub end: usize,
    pub name: String,
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Body,
}
#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum Body {
    None,
    Text(String),
    /// 文字与 `< 文件` 交错，文件原样插入。
    Parts(Vec<Part>),
}
#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum Part {
    Text(String),
    /// (路径, 是否替换其中的变量)
    File(String, bool),
}

const METHODS: [&str; 9] = ["GET", "POST", "PUT", "DELETE", "PATCH", "HEAD", "OPTIONS", "TRACE", "CONNECT"];

fn comment(l: &str) -> bool {
    l.starts_with('#') || l.starts_with("//")
}
/// 请求行：`POST https://…`，或只写网址。
fn request_line(l: &str) -> Option<(String, String)> {
    let l = l.trim();
    let (first, rest) = l.split_once(char::is_whitespace).unwrap_or((l, ""));
    let (method, url) = if METHODS.contains(&first) { (first, rest) } else if l.starts_with("http://") || l.starts_with("https://") || l.starts_with("{{") { ("GET", l) } else { return None };
    // 末尾的协议版本可写可不写。
    let url = match url.trim().rsplit_once(char::is_whitespace) {
        Some((u, v)) if v.starts_with("HTTP/") => u.trim_end(),
        _ => url.trim(),
    };
    (!url.is_empty()).then(|| (method.into(), url.into()))
}

/// 文件里的变量定义（`@名字 = 值`）与全部请求。
pub fn parse(text: &str) -> (BTreeMap<String, String>, Vec<Request>) {
    let lines: Vec<&str> = text.lines().collect();
    let mut vars = BTreeMap::new();
    let mut out = vec![];
    let mut i = 0;
    let mut name = String::new();
    while i < lines.len() {
        let l = lines[i].trim_end();
        if let Some(n) = l.strip_prefix("###") {
            name = n.trim().to_string();
            i += 1;
            continue;
        }
        if let Some(v) = l.strip_prefix('@') {
            if let Some((k, v)) = v.split_once('=') {
                vars.insert(k.trim().to_string(), v.trim().to_string());
            }
            i += 1;
            continue;
        }
        if comment(l) {
            if let Some((_, n)) = l.split_once("@name") {
                name = n.trim_start_matches([' ', '=']).trim().to_string();
            }
            i += 1;
            continue;
        }
        let Some((method, mut url)) = request_line(l) else {
            i += 1;
            continue;
        };
        let line = i;
        i += 1;
        // 查询参数可以分行写。
        while i < lines.len() && !lines[i].trim().is_empty() && (lines[i].starts_with([' ', '\t']) || lines[i].starts_with(['?', '&'])) {
            url.push_str(lines[i].trim());
            i += 1;
        }
        if let Some((u, v)) = url.rsplit_once(char::is_whitespace) {
            if v.starts_with("HTTP/") {
                url = u.trim_end().to_string();
            }
        }
        let mut headers = vec![];
        while i < lines.len() && !lines[i].trim().is_empty() && !lines[i].starts_with("###") {
            if !comment(lines[i]) {
                if let Some((k, v)) = lines[i].split_once(':') {
                    headers.push((k.trim().to_string(), v.trim().to_string()));
                }
            }
            i += 1;
        }
        let start = (i + 1).min(lines.len());
        let end = (i..lines.len()).find(|j| lines[*j].starts_with("###")).unwrap_or(lines.len());
        let body = if start < end { body(&lines[start..end], &headers) } else { Body::None };
        let title = if name.is_empty() { format!("{method} {}", url.split('?').next().unwrap_or(&url)) } else { std::mem::take(&mut name) };
        out.push(Request { line, end, name: title, method, url, headers, body });
        name.clear();
        i = end;
    }
    (vars, out)
}

fn body(lines: &[&str], headers: &[(String, String)]) -> Body {
    let kind = headers.iter().find(|h| h.0.eq_ignore_ascii_case("content-type")).map(|h| h.1.to_lowercase()).unwrap_or_default();
    // 响应处理脚本与保存响应的写法不发送。
    let mut keep: Vec<&str> = vec![];
    let mut script = false;
    for l in lines {
        if l.starts_with("> {%") {
            script = !l.contains("%}");
        } else if script {
            script = !l.contains("%}");
        } else if !(l.starts_with("> ") || l.starts_with(">> ") || l.starts_with(">>! ") || l.starts_with("<> ")) {
            keep.push(l);
        }
    }
    while keep.last().is_some_and(|l| l.trim().is_empty()) {
        keep.pop();
    }
    if keep.is_empty() {
        return Body::None;
    }
    if kind.starts_with("application/x-www-form-urlencoded") {
        // 每行一个参数，行首行尾的 `&` 只是续行。
        return Body::Text(keep.iter().map(|l| l.trim()).collect::<String>());
    }
    // multipart 规定用 CRLF 分行。
    let eol = if kind.starts_with("multipart/") { "\r\n" } else { "\n" };
    let file = |l: &str| {
        let (l, vars) = match l.strip_prefix("<@") {
            Some(r) => (r, true),
            None => (l.strip_prefix('<')?, false),
        };
        l.starts_with(char::is_whitespace).then(|| (l.trim().to_string(), vars))
    };
    if !keep.iter().any(|l| file(l).is_some()) {
        let mut s = keep.join(eol);
        if kind.starts_with("multipart/") {
            s.push_str(eol);
        }
        return Body::Text(s);
    }
    let mut parts = vec![];
    let mut text = String::new();
    for (k, l) in keep.iter().enumerate() {
        if let Some((f, vars)) = file(l) {
            if !text.is_empty() {
                parts.push(Part::Text(std::mem::take(&mut text)));
            }
            parts.push(Part::File(f, vars));
        } else {
            text.push_str(l);
        }
        if k + 1 < keep.len() || kind.starts_with("multipart/") {
            text.push_str(eol);
        }
    }
    if !text.is_empty() {
        parts.push(Part::Text(text));
    }
    Body::Parts(parts)
}

/// 替换 `{{名字}}`。找不到的记下来，由调用者报告。
pub fn expand(s: &str, find: &dyn Fn(&str) -> Option<String>, missing: &mut Vec<String>) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("{{") {
        let Some(n) = rest[i..].find("}}") else { break };
        out.push_str(&rest[..i]);
        let name = rest[i + 2..i + n].trim();
        match find(name) {
            Some(v) => out.push_str(&v),
            None => {
                missing.push(name.to_string());
                out.push_str(&rest[i..i + n + 2]);
            }
        }
        rest = &rest[i + n + 2..];
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_and_variables() {
        let t = "@host = http://localhost:8080\n@a=1\n\n### 查询订单\n# 注释\nGET {{host}}/orders\n    ?page=1\n    &size=20 HTTP/1.1\nAccept: application/json\n// X: 1\nAuthorization: Bearer {{token}}\n\n###\n# @name create\nPOST {{host}}/orders\nContent-Type: application/json\n\n{\n  \"id\": 1\n}\n\n> {%\n client.log(1)\n%}\n\n###\nhttps://example.com\n";
        let (v, r) = parse(t);
        assert_eq!(v["host"], "http://localhost:8080");
        assert_eq!(r.iter().map(|r| (r.line, r.name.as_str(), r.method.as_str())).collect::<Vec<_>>(), [(5, "查询订单", "GET"), (14, "create", "POST"), (26, "GET https://example.com", "GET")]);
        assert_eq!(r[0].url, "{{host}}/orders?page=1&size=20");
        assert_eq!(r[0].headers, [("Accept".to_string(), "application/json".to_string()), ("Authorization".into(), "Bearer {{token}}".into())]);
        assert_eq!(r[1].body, Body::Text("{\n  \"id\": 1\n}".into()));
        assert_eq!((&r[0].body, r[2].end), (&Body::None, 27));
    }

    #[test]
    fn bodies() {
        let one = |s: &str| parse(s).1.remove(0).body;
        assert_eq!(one("POST http://x\nContent-Type: application/x-www-form-urlencoded\n\na=1&\nb=2\n&c=3\n"), Body::Text("a=1&b=2&c=3".into()));
        assert_eq!(one("POST http://x\n\n< ./a.json\n"), Body::Parts(vec![Part::File("./a.json".into(), false)]));
        assert_eq!(one("POST http://x\nContent-Type: multipart/form-data; boundary=B\n\n--B\nContent-Disposition: form-data; name=\"f\"\n\n<@ a.txt\n--B--\n"), Body::Parts(vec![Part::Text("--B\r\nContent-Disposition: form-data; name=\"f\"\r\n\r\n".into()), Part::File("a.txt".into(), true), Part::Text("\r\n--B--\r\n".into())]));
        assert_eq!(one("POST http://x\n\n<xml/>\n"), Body::Text("<xml/>".into()));
    }

    #[test]
    fn expansion() {
        let mut m = vec![];
        let f = |n: &str| (n == "a").then(|| "1".to_string());
        assert_eq!((expand("x{{a}}{{ b }}y{{", &f, &mut m), m), ("x1{{ b }}y{{".into(), vec!["b".to_string()]));
    }
}
