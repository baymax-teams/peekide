//! 发送 `.http` 文件里的请求。实际收发交给系统自带的 curl，不为此带一套网络库。
mod parse;

use crate::engine::{Engine, Project};
use crate::error::{Result, RpcError, RpcResult};
use crate::modules::files::check_root;
use crate::proc::{environment, find_program};
use crate::types::FileId;
use crate::{rpc, util};
use parse::{expand, Body, Part, Request};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use tokio::io::AsyncWriteExt;

const ENV_FILES: [&str; 2] = ["http-client.env.json", "http-client.private.env.json"];
/// 界面里显示的响应内容上限，更大的只存成文件。
const MAX_BODY: u64 = 8 << 20;

#[derive(Deserialize)]
struct FileArgs {
    project: String,
    file: FileId,
    text: String,
}
#[derive(Deserialize)]
struct SendArgs {
    project: String,
    file: FileId,
    /// 编辑器里现在的内容，不要求先保存。
    text: String,
    /// 请求所在的任意一行，0 起。
    line: usize,
    env: Option<String>,
    /// 不检查证书，用于自签名的开发环境。
    #[serde(default)]
    insecure: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Response {
    status: u16,
    reason: String,
    version: String,
    headers: Vec<(String, String)>,
    /// 毫秒。
    time: u64,
    size: u64,
    /// 重定向之后的最终地址。
    url: String,
    method: String,
    /// 文本内容；二进制或过大时为空。
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    /// 完整内容所在的临时文件。
    file: PathBuf,
}

pub async fn dispatch(eng: &Arc<Engine>, cmd: &str, a: Value) -> RpcResult {
    match cmd {
        // 文件里有哪些请求、有哪些环境可选。
        "http.requests" => {
            let a: FileArgs = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            let (_, list) = parse::parse(&a.text);
            let envs: Vec<String> = environments(&p, &a.file)?.into_keys().collect();
            Ok(json!({"requests": list.iter().map(|r| json!({"line": r.line, "name": r.name, "method": r.method})).collect::<Vec<_>>(), "environments": envs}))
        }
        "http.send" => rpc::ok(send(eng, rpc::args(a)?).await?),
        "http.curl" => {
            let a: SendArgs = rpc::args(a)?;
            let p = eng.project(&a.project)?;
            let (r, body) = prepare(&p, &a)?;
            Ok(Value::String(as_curl(&r, &body)))
        }
        _ => rpc::unknown(cmd),
    }
}

/// 从请求文件所在目录往上，直到项目目录：近的覆盖远的，private 覆盖公开的。
fn environments(p: &Project, f: &FileId) -> Result<BTreeMap<String, Map<String, Value>>> {
    check_root(p, &f.root)?;
    let at = util::join_repo_path(&f.root, &f.path)?;
    let mut dirs: Vec<&Path> = at.ancestors().skip(1).take_while(|d| d.starts_with(&p.path) || d.starts_with(&f.root)).collect();
    dirs.reverse();
    let mut out: BTreeMap<String, Map<String, Value>> = BTreeMap::new();
    for d in dirs {
        for n in ENV_FILES {
            let Ok(b) = std::fs::read(d.join(n)) else { continue };
            let v: Value = serde_json::from_str(&util::decode_text(&b).text).map_err(|e| RpcError::new("envFile", format!("{n}: {e}")).with(json!({"path": d.join(n)})))?;
            for (k, v) in v.as_object().into_iter().flatten() {
                out.entry(k.clone()).or_default().extend(v.as_object().cloned().unwrap_or_default());
            }
        }
    }
    Ok(out)
}

fn dynamic(name: &str) -> Option<String> {
    use rand::RngExt;
    Some(match name {
        "$uuid" | "$guid" | "$random.uuid" => {
            let mut b: [u8; 16] = rand::rng().random();
            b[6] = b[6] & 0x0f | 0x40;
            b[8] = b[8] & 0x3f | 0x80;
            let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
            format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
        }
        "$timestamp" => (util::now_ms() / 1000).to_string(),
        "$isoTimestamp" => chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        "$randomInt" => rand::rng().random_range(0..1000).to_string(),
        n => return std::env::var(n.strip_prefix("$env.").or_else(|| n.strip_prefix("$processEnv "))?).ok(),
    })
}

/// 找到这一行所在的请求，替换变量，读入引用的文件。
fn prepare(p: &Project, a: &SendArgs) -> Result<(Request, Vec<u8>)> {
    let (own, list) = parse::parse(&a.text);
    let mut r = list.into_iter().rev().find(|r| r.line <= a.line).ok_or_else(|| RpcError::not_found("There is no request here"))?;
    let mut env = environments(p, &a.file)?;
    let env = match a.env.as_deref().filter(|e| !e.is_empty()) {
        Some(e) => env.remove(e).unwrap_or_default(),
        None => Map::new(),
    };
    let plain = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_string);
    // 变量的值里可以再引用别的变量；层数有限，互相引用时不会转个不停。
    fn find(n: &str, own: &BTreeMap<String, String>, env: &BTreeMap<String, String>, depth: u8) -> Option<String> {
        let v = own.get(n).or_else(|| env.get(n)).cloned().or_else(|| dynamic(n))?;
        if depth == 0 || !v.contains("{{") {
            return Some(v);
        }
        Some(expand(&v, &|x| find(x, own, env, depth - 1), &mut vec![]))
    }
    let env: BTreeMap<String, String> = env.iter().map(|(k, v)| (k.clone(), plain(v))).collect();
    let get = |n: &str| find(n, &own, &env, 5);
    let mut missing = vec![];
    r.url = expand(&r.url, &get, &mut missing);
    for h in &mut r.headers {
        h.1 = expand(&h.1, &get, &mut missing);
    }
    let dir = util::join_repo_path(&a.file.root, &a.file.path)?.parent().map(Path::to_path_buf).unwrap_or_default();
    let body = match &r.body {
        Body::None => vec![],
        Body::Text(t) => expand(t, &get, &mut missing).into_bytes(),
        Body::Parts(parts) => {
            let mut out = vec![];
            for x in parts {
                match x {
                    Part::Text(t) => out.extend(expand(t, &get, &mut missing).into_bytes()),
                    Part::File(f, vars) => {
                        let path = dir.join(expand(f, &get, &mut missing));
                        let b = std::fs::read(&path).map_err(|e| RpcError::new("bodyFile", format!("{}: {e}", path.display())).with(json!({"path": path})))?;
                        out.extend(if *vars { expand(&util::decode_text(&b).text, &get, &mut missing).into_bytes() } else { b });
                    }
                }
            }
            out
        }
    };
    missing.sort();
    missing.dedup();
    if !missing.is_empty() {
        return Err(RpcError::new("undefinedVariable", format!("Undefined variables: {}", missing.join(", "))).with(json!({"names": missing})));
    }
    // 只写了主机或路径时补上协议。
    if !r.url.contains("://") {
        r.url = format!("http://{}", r.url);
    }
    // 查询参数里的空格与中文要编码，其余保持用户写的样子。
    r.url = r.url.chars().map(|c| if c == ' ' || !c.is_ascii() { c.to_string().bytes().map(|b| format!("%{b:02X}")).collect() } else { c.to_string() }).collect();
    if !r.url.starts_with("http://") && !r.url.starts_with("https://") {
        return Err(RpcError::invalid("Only http and https are supported"));
    }
    Ok((r, body))
}

/// curl 配置文件里的一项。
fn option(k: &str, v: &str) -> String {
    format!("{k} = \"{}\"\n", v.replace('\\', "\\\\").replace('"', "\\\"").replace(['\r', '\n'], " "))
}

async fn send(eng: &Arc<Engine>, a: SendArgs) -> Result<Response> {
    let p = eng.project(&a.project)?;
    let (r, body) = prepare(&p, &a)?;
    let env = environment(true, []);
    let curl = find_program(OsStr::new("curl"), &p.path, &env).ok_or_else(|| RpcError::new("noCurl", "curl was not found"))?;
    let dir = eng.data_dir.join("http");
    std::fs::create_dir_all(&dir)?;
    // 只保留最近几次的响应。
    let mut old: Vec<PathBuf> = std::fs::read_dir(&dir)?.flatten().map(|e| e.path()).collect();
    old.sort();
    old.iter().take(old.len().saturating_sub(60)).for_each(|f| drop(std::fs::remove_file(f)));
    let id = format!("{}-{}", util::now_ms(), &util::random_id()[..6]);
    let (out, head, data) = (dir.join(format!("{id}.body")), dir.join(format!("{id}.head")), dir.join(format!("{id}.data")));
    // 配置从标准输入传给 curl：令牌等不会出现在进程的命令行里。
    let mut c = String::from("silent\nshow-error\ngloboff\n");
    c += &option("url", &r.url);
    if r.method == "HEAD" {
        c += "head\n";
    } else {
        c += &option("request", &r.method);
    }
    c += &option("output", &out.to_string_lossy());
    c += &option("dump-header", &head.to_string_lossy());
    c += "location\nmax-time = 300\nconnect-timeout = 20\n";
    // 重定向后 POST 改成 GET 由 curl 按规范处理；不能把方法强加给后续请求。
    if a.insecure {
        c += "insecure\n";
    }
    for (k, v) in &r.headers {
        // 空值在 curl 里要写成 `名字;` 才会发出去。
        c += &option("header", &if v.is_empty() { format!("{k};") } else { format!("{k}: {v}") });
    }
    let typed = r.headers.iter().any(|h| h.0.eq_ignore_ascii_case("content-type"));
    if !body.is_empty() {
        std::fs::write(&data, &body)?;
        c += &option("data-binary", &format!("@{}", data.display()));
        if !typed {
            // curl 默认当作表单，会误导服务器。
            c += &option("header", if serde_json::from_slice::<Value>(&body).is_ok() { "Content-Type: application/json" } else { "Content-Type: text/plain" });
        }
    } else if matches!(r.method.as_str(), "POST" | "PUT" | "PATCH") {
        c += &option("header", "Content-Length: 0");
    }
    c += &option("write-out", "%{http_code}\\n%{time_total}\\n%{size_download}\\n%{http_version}\\n%{url_effective}").replace("\\\\n", "\\n");
    let mut cmd = tokio::process::Command::new(curl);
    // `-q` 必须在最前：不读用户的 .curlrc，结果才只由请求文件决定。
    cmd.args(["-q", "-K", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    crate::platform::hide_console(&mut cmd);
    let mut child = cmd.spawn()?;
    if let Some(mut w) = child.stdin.take() {
        w.write_all(c.as_bytes()).await?;
    }
    let cancel = crate::task::current().cancel;
    let o = tokio::select! {
        o = child.wait_with_output() => o?,
        _ = cancel.cancelled() => return Err(RpcError::canceled()),
    };
    let _ = std::fs::remove_file(&data);
    let info = String::from_utf8_lossy(&o.stdout).into_owned();
    if !o.status.success() {
        let m = util::decode_text(&o.stderr).text;
        let m = m.trim();
        // `curl: (7) Failed to connect …`：去掉前面的程序名与编号。
        let code = o.status.code().unwrap_or(-1);
        return Err(RpcError::new("requestFailed", m.split_once(") ").map_or(m, |x| x.1).to_string()).with(json!({"curl": code, "url": r.url})));
    }
    let mut f = info.lines();
    let mut next = || f.next().unwrap_or_default().to_string();
    let (status, time, size, version, url) = (next(), next(), next(), next(), next());
    let (reason, headers) = last_head(&util::decode_text(&std::fs::read(&head).unwrap_or_default()).text);
    let _ = std::fs::remove_file(&head);
    let length = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
    let text = if length == 0 {
        Some(String::new())
    } else if length > MAX_BODY {
        None
    } else {
        let b = std::fs::read(&out)?;
        let charset = headers.iter().find(|h| h.0.eq_ignore_ascii_case("content-type")).and_then(|h| h.1.to_lowercase().split("charset=").nth(1).map(|c| c.trim_matches(['"', ' ', ';']).to_string()));
        let known = charset.and_then(|c| encoding_rs::Encoding::for_label(c.as_bytes()));
        (!util::is_binary(&b)).then(|| known.map_or_else(|| util::decode_text(&b).text, |e| util::to_lf(&e.decode(&b).0).into_owned()))
    };
    Ok(Response { status: status.parse().unwrap_or(0), reason, version, headers, time: (time.parse::<f64>().unwrap_or(0.0) * 1000.0) as u64, size: size.parse::<f64>().unwrap_or(0.0) as u64, url, method: r.method, text, file: out })
}

/// 有重定向时每一跳各有一段响应头，取最后一段。
fn last_head(text: &str) -> (String, Vec<(String, String)>) {
    let mut reason = String::new();
    let mut headers = vec![];
    for l in text.lines() {
        if l.starts_with("HTTP/") {
            reason = l.splitn(3, ' ').nth(2).unwrap_or_default().trim().to_string();
            headers.clear();
        } else if let Some((k, v)) = l.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    (reason, headers)
}

fn as_curl(r: &Request, body: &[u8]) -> String {
    let q = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let mut v = vec!["curl".to_string()];
    if r.method != "GET" {
        v.push(format!("-X {}", r.method));
    }
    v.push(q(&r.url));
    v.extend(r.headers.iter().map(|(k, x)| format!("-H {}", q(&format!("{k}: {x}")))));
    if !body.is_empty() {
        v.push(format!("--data-raw {}", q(&String::from_utf8_lossy(body))));
    }
    v.join(" \\\n  ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heads_and_options() {
        let (r, h) = last_head("HTTP/1.1 302 Found\r\nLocation: /b\r\n\r\nHTTP/2 200 \r\ncontent-type: text/html\r\nx: a:b\r\n\r\n");
        assert_eq!((r.as_str(), h), ("", vec![("content-type".to_string(), "text/html".to_string()), ("x".into(), "a:b".into())]));
        assert_eq!(option("header", "A: \"x\\y\"\nInjected: 1"), "header = \"A: \\\"x\\\\y\\\" Injected: 1\"\n");
        let u = dynamic("$uuid").unwrap();
        assert!(u.len() == 36 && u.as_bytes()[14] == b'4' && dynamic("$nope").is_none());
    }
}
