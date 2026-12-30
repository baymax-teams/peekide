//! 变量怎样显示、怎样展开。
//!
//! 展开用的引用以制表符分隔：`scope 编号 路径` 一个作用域，`obj 编号 路径` 对象，`arr 编号 起点 总数 路径` 数组的一段。
//! 路径是取到它的表达式，写不出时为空。
use crate::modules::debug::session::Var;
use serde_json::Value as Json;

pub const PAGE: usize = 100;
/// 列表里的字符串只显示这么长，完整内容另取。
const TEXT: usize = 500;

/// 能直接写成变量名。
pub fn is_name(s: &str) -> bool {
    s.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_' || c == '$') && s.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$')
}

/// 取成员的写法：`.name`、`[0]`、`["a b"]`。
pub fn member(path: &str, name: &str) -> Option<String> {
    if path.is_empty() {
        return None;
    }
    Some(if name.starts_with('#') || is_name(name) {
        format!("{path}.{name}")
    } else if !name.is_empty() && name.bytes().all(|b| b.is_ascii_digit()) {
        format!("{path}[{name}]")
    } else {
        format!("{path}[{}]", Json::from(name))
    })
}

fn quote(s: &str) -> String {
    Json::from(s).to_string()
}
fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or_default()
}

/// 不是对象的值属于哪一类，用 JavaScript 里的叫法。
pub fn kind_of(v: &Json) -> &str {
    match v["type"].as_str().unwrap_or_default() {
        "string" => "String",
        "number" => "Number",
        "boolean" => "Boolean",
        "bigint" => "BigInt",
        "symbol" => "Symbol",
        "object" => "null",
        t => t,
    }
}

/// 函数只显示名字与参数。
fn function(description: &str) -> String {
    let d = first_line(description).trim();
    if d.starts_with("class") {
        return d.trim_end_matches('{').trim_end().to_string();
    }
    let head = d.strip_prefix("async ").unwrap_or(d);
    let head = head.strip_prefix("function").map_or(head, |h| h.trim_start_matches('*').trim_start());
    let end = head.find(')').map_or(head.len(), |i| i + 1);
    format!("ƒ {}", &head[..end])
}

/// 预览里的一个值。
fn part(p: &Json) -> String {
    let v = p["value"].as_str().unwrap_or_default();
    match (p["type"].as_str().unwrap_or_default(), p["subtype"].as_str()) {
        ("string", _) => quote(v),
        ("function", _) => "ƒ".into(),
        ("accessor", _) => "(…)".into(),
        ("undefined", _) => "undefined".into(),
        ("object", Some("null")) => "null".into(),
        ("object", _) => match v {
            "Object" => "{…}".into(),
            v => first_line(v).into(),
        },
        _ => v.into(),
    }
}
/// 预览里 Map、Set 的键或值，它自己又是一份预览。
fn nested(p: &Json) -> String {
    match p["type"].as_str() {
        Some("string") => quote(p["description"].as_str().unwrap_or_default()),
        Some("object") if p["subtype"] != "null" => preview(p),
        _ => p["description"].as_str().unwrap_or("undefined").to_string(),
    }
}
fn preview(p: &Json) -> String {
    let name = p["description"].as_str().unwrap_or("Object");
    let more = if p["overflow"] == true { ", …" } else { "" };
    let list = |v: Vec<String>| v.join(", ") + if v.is_empty() { more.trim_start_matches(", ") } else { more };
    let props = p["properties"].as_array().map(Vec::as_slice).unwrap_or_default();
    match p["subtype"].as_str() {
        Some("array") => {
            let values = list(props.iter().filter(|x| x["name"].as_str().is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))).map(part).collect());
            if more.is_empty() { format!("[{values}]") } else { format!("{name} [{values}]") }
        }
        Some("typedarray") => format!("{name} [{}]", list(props.iter().map(part).collect())),
        Some("map" | "set" | "weakmap" | "weakset") => {
            let e = p["entries"].as_array().map(Vec::as_slice).unwrap_or_default();
            format!("{name} {{{}}}", list(e.iter().map(|e| if e["key"].is_null() { nested(&e["value"]) } else { format!("{} → {}", nested(&e["key"]), nested(&e["value"])) }).collect()))
        }
        Some("error" | "date" | "regexp" | "proxy" | "node") => first_line(name).into(),
        _ => {
            let body = list(props.iter().map(|x| format!("{}: {}", x["name"].as_str().unwrap_or_default(), part(x))).collect());
            if name == "Object" { format!("{{{body}}}") } else { format!("{name} {{{body}}}") }
        }
    }
}

/// `v` 为协议里的 RemoteObject；`path` 是取到它的表达式。
pub fn show(name: impl Into<String>, v: &Json, kind: &'static str, path: Option<String>) -> Var {
    let (t, sub, desc) = (v["type"].as_str().unwrap_or("undefined"), v["subtype"].as_str(), v["description"].as_str().unwrap_or_default());
    let mut out = Var { name: name.into(), kind, type_: t.into(), path: path.clone(), ..Default::default() };
    let p = path.unwrap_or_default();
    match t {
        "undefined" => (out.type_, out.value) = (String::new(), "undefined".into()),
        "string" => {
            let s = v["value"].as_str().unwrap_or_default();
            let cut = s.char_indices().nth(TEXT).map(|x| x.0);
            out.value = quote(&s[..cut.unwrap_or(s.len())]) + if cut.is_some() { "…" } else { "" };
            out.long = cut.filter(|_| !p.is_empty()).map(|_| p);
        }
        "object" if sub == Some("null") => (out.type_, out.value) = (String::new(), "null".into()),
        "object" | "function" => {
            let id = v["objectId"].as_str().unwrap_or_default();
            out.type_ = v["className"].as_str().unwrap_or(t).into();
            out.value = match (t, &v["preview"]) {
                ("function", _) => function(desc),
                (_, Json::Object(_)) if sub != Some("error") => preview(&v["preview"]),
                _ => first_line(desc).to_string(),
            };
            let n = desc.rsplit_once('(').and_then(|x| x.1.strip_suffix(')')).and_then(|n| n.parse::<usize>().ok());
            out.table = !p.is_empty() && matches!(sub, Some("array" | "typedarray" | "map" | "set")) && n.is_some_and(|n| n > 0);
            out.reference = Some(match n {
                Some(n) if matches!(sub, Some("array" | "typedarray")) && n > PAGE => format!("arr\t{id}\t0\t{n}\t{p}"),
                _ => format!("obj\t{id}\t{p}"),
            });
        }
        // 数字、布尔、bigint、symbol
        _ => out.value = v["unserializableValue"].as_str().map(String::from).or_else(|| (!desc.is_empty()).then(|| desc.to_string())).unwrap_or_else(|| v["value"].to_string()),
    }
    out
}

/// 展开一个对象：`r` 为 Runtime.getProperties 的结果。
pub fn members(r: &Json, id: &str, path: &str) -> Vec<Var> {
    let mut out = vec![];
    for p in r["result"].as_array().into_iter().flatten() {
        let name = p["name"].as_str().unwrap_or_default();
        if name == "__proto__" {
            continue;
        }
        // Symbol 键写不成简单的表达式。
        let own = if p["symbol"].is_object() { None } else { member(path, name) };
        if p["value"].is_object() {
            let mut v = show(name, &p["value"], "field", own);
            if p["writable"] == true && !p["symbol"].is_object() {
                v.set = Some(format!("prop\t{id}\t{name}"));
            }
            out.push(v);
        } else if p["get"]["type"] == "function" {
            // 取值会运行程序的代码，要用户点了才取。
            out.push(Var { name: name.into(), kind: "field", value: "(…)".into(), lazy: own.clone(), path: own, ..Default::default() });
        }
    }
    for p in r["internalProperties"].as_array().into_iter().flatten() {
        let (name, v) = (p["name"].as_str().unwrap_or_default(), &p["value"]);
        match name {
            "[[Entries]]" => out.push(Var { name: "entries".into(), kind: "scope", reference: v["objectId"].as_str().map(|i| format!("entries\t{i}")), ..Default::default() }),
            "[[PromiseState]]" | "[[PromiseResult]]" | "[[PrimitiveValue]]" | "[[Target]]" | "[[Handler]]" | "[[TargetFunction]]" | "[[BoundThis]]" => out.push(show(name.trim_matches(['[', ']']), v, "field", None)),
            "[[Prototype]]" if v["objectId"].is_string() => out.push(Var { name: "prototype".into(), kind: "scope", type_: v["description"].as_str().unwrap_or_default().into(), reference: v["objectId"].as_str().map(|i| format!("obj\t{i}\t")), ..Default::default() }),
            _ => {}
        }
    }
    out
}
/// Map、Set 的各项。
pub fn entries(r: &Json) -> Vec<Var> {
    r["result"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["value"]["subtype"] == "internal#entry")
        .map(|p| {
            let get = |n: &str| p["value"]["preview"]["properties"].as_array().into_iter().flatten().find(|x| x["name"] == n).map(part);
            let name = get("key").unwrap_or_else(|| p["name"].as_str().unwrap_or_default().to_string());
            let value = get("value").unwrap_or_default();
            Var { name, value, kind: "entry", reference: p["value"]["objectId"].as_str().map(|i| format!("obj\t{i}\t")), ..Default::default() }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn paths() {
        assert_eq!(member("a", "b"), Some("a.b".into()));
        assert_eq!(member("a", "0"), Some("a[0]".into()));
        assert_eq!(member("a", "x-y"), Some("a[\"x-y\"]".into()));
        assert_eq!(member("", "b"), None);
    }

    #[test]
    fn values() {
        let text = |v: Json| show("x", &v, "local", Some("x".into())).value;
        assert_eq!(text(json!({"type": "string", "value": "a\"b\n"})), r#""a\"b\n""#);
        assert_eq!(text(json!({"type": "number", "value": 1.5, "description": "1.5"})), "1.5");
        assert_eq!(text(json!({"type": "bigint", "unserializableValue": "7n", "description": "7n"})), "7n");
        assert_eq!(text(json!({"type": "function", "className": "Function", "description": "async function go(a, b) {\n  x();\n}", "objectId": "1"})), "ƒ go(a, b)");
        assert_eq!(text(json!({"type": "function", "className": "Function", "description": "(a) => a + 1", "objectId": "1"})), "ƒ (a)");
        let o = json!({"type": "object", "className": "Order", "description": "Order", "objectId": "1", "preview": {"type": "object", "description": "Order", "overflow": true, "properties": [{"name": "id", "type": "string", "value": "A1"}, {"name": "tags", "type": "object", "subtype": "array", "value": "Array(2)"}]}});
        assert_eq!(text(o), "Order {id: \"A1\", tags: Array(2), …}");
        let long = show("s", &json!({"type": "string", "value": "字".repeat(900)}), "local", Some("s".into()));
        assert_eq!((long.value.chars().count(), long.long.as_deref()), (TEXT + 3, Some("s")));
        let big = show("a", &json!({"type": "object", "subtype": "array", "className": "Array", "description": "Array(250)", "objectId": "9"}), "local", Some("a".into()));
        assert_eq!(big.reference.as_deref(), Some("arr\t9\t0\t250\ta"));
    }
}
