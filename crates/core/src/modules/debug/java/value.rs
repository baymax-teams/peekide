//! 变量怎样显示、怎样展开。
//!
//! 展开用的引用是一段文字：`obj:编号` 字段，`arr:编号:起点` 数组的一段，`list:`、`map:` 集合的元素，
//! `raw:` 集合的内部字段，`static:类` 静态字段。只在这一次停下期间有效。
use super::eval::Cx;
use super::jvm::{readable, short, Class, Target};
use super::wire::{tag, Value};
use crate::error::{Result, RpcError};
use serde::Serialize;

/// 一次列出多少个元素。
const PAGE: usize = 100;
/// 列表里的字符串只显示这么长，完整内容另取。
const TEXT: usize = 500;

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Var {
    pub name: String,
    #[serde(rename = "type")]
    pub type_: String,
    pub value: String,
    /// this、arg、local、field、static、element、entry、more、note
    pub kind: &'static str,
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// 可以改的写明改哪里，见 [`Cx::store`]。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub set: Option<String>,
    /// 程序自己的类有 `toString()`，要用户点了才调用。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lazy: Option<String>,
    /// value 只是开头一段的字符串。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub long: Option<String>,
}

#[derive(Default)]
pub struct Shown {
    pub type_: String,
    pub text: String,
    pub reference: Option<String>,
    pub lazy: Option<String>,
    pub long: Option<String>,
}
impl Shown {
    pub fn var(self, name: impl Into<String>, kind: &'static str) -> Var {
        Var { name: name.into(), type_: self.type_, value: self.text, kind, reference: self.reference, lazy: self.lazy, long: self.long, set: None }
    }
}

/// 与 Java 的写法一致：`1.0`、`1.0E10`。
pub fn java_double(d: f64, short: Option<f32>) -> String {
    if !d.is_finite() {
        return if d.is_nan() { "NaN".into() } else if d > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    let a = d.abs();
    if a != 0.0 && !(1e-3..1e7).contains(&a) {
        let s = short.map_or_else(|| format!("{d:e}"), |f| format!("{f:e}"));
        let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
        return format!("{}{}E{e}", m, if m.contains('.') { "" } else { ".0" });
    }
    let s = short.map_or_else(|| d.to_string(), |f| f.to_string());
    if s.contains('.') { s } else { s + ".0" }
}

pub fn quote(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if c.is_control() => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o + "\""
}

/// 基本类型的文字；对象返回 None。
pub fn primitive(v: &Value) -> Option<String> {
    Some(match *v {
        Value::Void => "void".into(),
        Value::Boolean(b) => b.to_string(),
        Value::Byte(b) => b.to_string(),
        Value::Short(s) => s.to_string(),
        Value::Int(i) => i.to_string(),
        Value::Long(l) => l.to_string(),
        Value::Float(f) => java_double(f.into(), Some(f)),
        Value::Double(d) => java_double(d, None),
        Value::Char(c) => String::from_utf16_lossy(&[c]),
        Value::Object { .. } => return None,
    })
}

const BOXES: [&str; 8] = ["Ljava/lang/Integer;", "Ljava/lang/Long;", "Ljava/lang/Boolean;", "Ljava/lang/Double;", "Ljava/lang/Float;", "Ljava/lang/Character;", "Ljava/lang/Short;", "Ljava/lang/Byte;"];
pub fn is_box(signature: &str) -> bool {
    BOXES.contains(&signature)
}

/// JDK 里表示一个值的类：直接显示 `toString()`，没有副作用。
fn is_plain(sig: &str) -> bool {
    ["Ljava/time/", "Ljava/math/", "Ljava/util/UUID;", "Ljava/util/Date;", "Ljava/util/Optional", "Ljava/util/concurrent/atomic/", "Ljava/util/Locale;", "Ljava/util/Currency;", "Ljava/io/File;", "Ljava/net/URI;", "Ljava/net/URL;", "Ljava/lang/StringBuilder;", "Ljava/lang/StringBuffer;", "Ljava/sql/Timestamp;", "Ljava/sql/Date;", "Ljava/sql/Time;", "Lsun/nio/fs/", "Ljava/util/regex/Pattern;", "Ljava/util/Map$Entry;", "Ljava/util/AbstractMap$Simple", "Ljava/util/KeyValueHolder;", "Ljava/util/HashMap$Node;"]
        .iter()
        .any(|p| sig.starts_with(p))
}

impl Cx<'_> {
    /// 变量窗口里怎样显示一个值。
    pub async fn show(&self, v: &Value) -> Result<Shown> {
        if let Some(t) = primitive(v) {
            let t = if let Value::Char(c) = v { format!("'{t}' {c}") } else { t };
            return Ok(Shown { type_: readable(&(v.tag() as char).to_string()), text: t, ..Default::default() });
        }
        let Value::Object { tag: kind, id } = *v else { unreachable!() };
        if id == 0 {
            return Ok(Shown { text: "null".into(), ..Default::default() });
        }
        if kind == tag::STRING {
            let s = self.jvm.string(id).await?;
            let cut = s.char_indices().nth(TEXT).map(|x| x.0);
            return Ok(Shown { type_: "String".into(), text: quote(&s[..cut.unwrap_or(s.len())]) + if cut.is_some() { "…" } else { "" }, long: cut.map(|_| format!("obj:{id}")), ..Default::default() });
        }
        let class = self.jvm.class_of(id).await?;
        self.object(id, &class).await
    }

    async fn object(&self, id: u64, class: &Class) -> Result<Shown> {
        let sig = class.signature.as_str();
        let type_ = short(&readable(sig));
        if let Some(element) = sig.strip_prefix('[') {
            let n = self.jvm.array_length(id).await?;
            // 基本类型的短数组直接显示内容。
            let mut text = format!("{}[{n}]", short(&readable(element)));
            if element.len() == 1 && n > 0 {
                let part: Vec<String> = self.jvm.array(id, 0, n.min(20)).await?.iter().filter_map(primitive).collect();
                text += &format!(" {{{}{}}}", part.join(", "), if n > 20 { ", …" } else { "" });
            }
            return Ok(Shown { type_, text, reference: (n > 0).then(|| format!("arr:{id}:0")), ..Default::default() });
        }
        if is_box(sig) {
            if let Some(v) = self.unboxed(id, class).await? {
                return Ok(Shown { type_, text: primitive(&v).unwrap_or_default(), ..Default::default() });
            }
        }
        let reference = Some(format!("obj:{id}"));
        let line = self.jvm.lineage(class.id).await?;
        let mut names = Vec::with_capacity(line.len());
        for c in &line {
            names.push(self.jvm.signature(*c).await?);
        }
        let is = |s: &str| names.iter().any(|n| n == s);
        if is("Ljava/lang/Enum;") {
            if let Some(v) = self.field_named(id, &line, "name").await? {
                return Ok(Shown { type_, text: self.jvm.string(v.object().unwrap_or(0)).await?, reference, ..Default::default() });
            }
        }
        if is("Ljava/lang/Throwable;") {
            let m = match self.field_named(id, &line, "detailMessage").await?.and_then(|v| v.object()) {
                Some(m) if m != 0 => self.jvm.string(m).await?,
                _ => String::new(),
            };
            return Ok(Shown { type_, text: quote(&m), reference, ..Default::default() });
        }
        let jdk = sig.starts_with("Ljava/") || sig.starts_with("Lsun/") || sig.starts_with("Lkotlin/");
        // 求值失败（例如锁被占着）不影响列表里的其余变量。
        if jdk && (is("Ljava/util/Collection;") || is("Ljava/util/Map;")) {
            if let Ok(Value::Int(n)) = self.call_named(id, class.id, "size", "()I").await {
                let kind = if is("Ljava/util/Map;") { "map" } else { "list" };
                return Ok(Shown { type_, text: format!("size = {n}"), reference: Some(if n > 0 { format!("{kind}:{id}") } else { format!("raw:{id}") }), ..Default::default() });
            }
        }
        // record 的 toString 由编译器生成，只读取各个分量。
        if is_plain(sig) || is("Ljava/util/Map$Entry;") && jdk || is("Ljava/lang/Record;") {
            if let Ok(t) = self.to_string(id, class.id).await {
                return Ok(Shown { type_, text: t, reference, ..Default::default() });
            }
        }
        if sig == "Ljava/lang/Class;" {
            if let Ok(t) = self.to_string(id, class.id).await {
                return Ok(Shown { type_, text: t, reference, ..Default::default() });
            }
        }
        // 继承自 Object 的 toString 只会显示类名，不必提供。
        let mut own = false;
        for c in &line {
            if self.jvm.methods(*c).await?.iter().any(|m| m.name == "toString" && m.signature == "()Ljava/lang/String;" && m.modifiers & 0x400 == 0) {
                own = self.jvm.signature(*c).await? != "Ljava/lang/Object;";
                break;
            }
        }
        Ok(Shown { text: format!("{type_}@{id}"), type_, reference, lazy: own.then(|| format!("obj:{id}")), ..Default::default() })
    }

    /// 完整文字：字符串本身，或对象的 `toString()`。
    pub async fn object_text(&self, id: u64) -> Result<String> {
        let class = self.jvm.class_of(id).await?;
        if class.signature == "Ljava/lang/String;" { self.jvm.string(id).await } else { self.to_string(id, class.id).await }
    }

    pub async fn to_string(&self, id: u64, class: u64) -> Result<String> {
        let v = self.call_named(id, class, "toString", "()Ljava/lang/String;").await?;
        match v.object() {
            Some(s) if s != 0 => self.jvm.string(s).await,
            _ => Ok("null".into()),
        }
    }

    /// 沿着父类找字段的值。
    pub async fn field_named(&self, id: u64, line: &[u64], name: &str) -> Result<Option<Value>> {
        for c in line {
            if let Some(f) = self.jvm.fields(*c).await?.iter().find(|f| f.name == name && !f.is_static()) {
                return Ok(self.jvm.get_fields(id, &[f.id]).await?.pop());
            }
        }
        Ok(None)
    }

    /// 包装类型里的值。
    pub async fn unboxed(&self, id: u64, class: &Class) -> Result<Option<Value>> {
        if !is_box(&class.signature) {
            return Ok(None);
        }
        self.field_named(id, &[class.id], "value").await
    }

    /// 调用一个已知签名的无参方法。
    pub async fn call_named(&self, id: u64, class: u64, name: &str, signature: &str) -> Result<Value> {
        for c in self.jvm.lineage(class).await? {
            // 抽象声明不能直接调用，继续找实现；JVM 会按对象的实际类型分派，但类必须声明了它。
            if let Some(m) = self.jvm.methods(c).await?.iter().find(|m| m.name == name && m.signature == signature && !m.is_static()).cloned() {
                return self.invoke(Target::Object(id), c, m.id, &[]).await;
            }
        }
        Err(RpcError::not_found(format!("No method {name}")))
    }

    /// 展开一个引用。
    pub async fn children(&self, reference: &str) -> Result<Vec<Var>> {
        let mut p = reference.split(':');
        let kind = p.next().unwrap_or_default();
        let id: u64 = p.next().and_then(|s| s.parse().ok()).ok_or_else(|| RpcError::invalid("Bad reference"))?;
        match kind {
            "obj" | "raw" => self.fields_of(id).await,
            "static" => self.statics_of(id).await,
            "arr" => self.elements(id, p.next().and_then(|s| s.parse().ok()).unwrap_or(0), true).await,
            "list" => {
                let class = self.jvm.class_of(id).await?;
                let a = self.call_named(id, class.id, "toArray", "()[Ljava/lang/Object;").await?;
                let mut v = self.elements(a.object().unwrap_or(0), 0, false).await?;
                v.push(Var { name: "raw".into(), kind: "note", reference: Some(format!("raw:{id}")), type_: short(&readable(&class.signature)), ..Default::default() });
                Ok(v)
            }
            "map" => {
                let class = self.jvm.class_of(id).await?;
                let set = self.call_named(id, class.id, "entrySet", "()Ljava/util/Set;").await?.object().unwrap_or(0);
                let a = self.call_named(set, self.jvm.class_of(set).await?.id, "toArray", "()[Ljava/lang/Object;").await?.object().unwrap_or(0);
                let n = self.jvm.array_length(a).await?;
                let mut out = vec![];
                for e in self.jvm.array(a, 0, n.min(PAGE)).await? {
                    let e = e.object().unwrap_or(0);
                    let c = self.jvm.class_of(e).await?.id;
                    let k = self.call_named(e, c, "getKey", "()Ljava/lang/Object;").await?;
                    let v = self.call_named(e, c, "getValue", "()Ljava/lang/Object;").await?;
                    let key = self.show(&k).await?;
                    out.push(self.show(&v).await?.var(key.text, "entry"));
                }
                if n > PAGE {
                    out.push(Var { name: format!("{} more", n - PAGE), kind: "more", reference: Some(format!("arr:{a}:{PAGE}")), ..Default::default() });
                }
                out.push(Var { name: "raw".into(), kind: "note", reference: Some(format!("raw:{id}")), type_: short(&readable(&class.signature)), ..Default::default() });
                Ok(out)
            }
            _ => Err(RpcError::invalid("Bad reference")),
        }
    }

    async fn elements(&self, id: u64, start: usize, editable: bool) -> Result<Vec<Var>> {
        let n = self.jvm.array_length(id).await?;
        let mut out = vec![];
        for (i, v) in self.jvm.array(id, start, PAGE.min(n.saturating_sub(start))).await?.iter().enumerate() {
            let mut x = self.show(v).await?.var((start + i).to_string(), "element");
            x.set = editable.then(|| format!("elem:{id}:{}", start + i));
            out.push(x);
        }
        if n > start + PAGE {
            out.push(Var { name: format!("{} more", n - start - PAGE), kind: "more", reference: Some(format!("arr:{id}:{}", start + PAGE)), ..Default::default() });
        }
        Ok(out)
    }

    async fn fields_of(&self, id: u64) -> Result<Vec<Var>> {
        let class = self.jvm.class_of(id).await?;
        let mut out = vec![];
        let mut statics = vec![];
        let mut at = class.id;
        while at != 0 {
            let all = self.jvm.fields(at).await?;
            let own: Vec<_> = all.iter().filter(|f| !f.is_static()).collect();
            let values = self.jvm.get_fields(id, &own.iter().map(|f| f.id).collect::<Vec<_>>()).await?;
            for (f, v) in own.iter().zip(values) {
                let mut x = self.show(&v).await?.var(f.name.clone(), "field");
                if x.type_.is_empty() {
                    x.type_ = short(&readable(&f.signature));
                }
                x.set = Some(format!("field:{id}:{}:{at}", f.id));
                out.push(x);
            }
            if all.iter().any(|f| f.is_static()) {
                let s = self.jvm.signature(at).await?;
                if !s.starts_with("Ljava/") {
                    statics.push(static_group(at, &s));
                }
            }
            at = self.jvm.superclass(at).await?;
        }
        out.extend(statics);
        Ok(out)
    }

    async fn statics_of(&self, class: u64) -> Result<Vec<Var>> {
        let all = self.jvm.fields(class).await?;
        let own: Vec<_> = all.iter().filter(|f| f.is_static()).collect();
        let values = self.jvm.statics(class, &own.iter().map(|f| f.id).collect::<Vec<_>>()).await?;
        let mut out = vec![];
        for (f, v) in own.iter().zip(values) {
            let mut x = self.show(&v).await?.var(f.name.clone(), "static");
            x.set = Some(format!("static:{class}:{}", f.id));
            out.push(x);
        }
        Ok(out)
    }

    /// 停住的那一帧里能看到的变量。
    pub async fn variables(&self) -> Result<Vec<Var>> {
        let f = self.jvm.frame(self.thread, self.frame).await?;
        let mut out = vec![];
        let this = self.jvm.this(self.thread, f.id).await.unwrap_or(0);
        if this != 0 {
            out.push(self.show(&Value::Object { tag: tag::OBJECT, id: this }).await?.var("this", "this"));
        }
        match self.jvm.locals(f.at.class, f.at.method).await? {
            None => out.push(Var { name: "noLocals".into(), kind: "note", ..Default::default() }),
            Some(l) => {
                let mut seen: Vec<_> = l.list.iter().filter(|v| v.start <= f.at.index && f.at.index < v.start + u64::from(v.length) && v.name != "this").collect();
                // 槽位的次序就是声明的次序。
                seen.sort_by_key(|v| v.slot);
                let slots: Vec<(i32, u8)> = seen.iter().map(|v| (v.slot, v.signature.as_bytes()[0])).collect();
                // 显示时可能调用方法，之后帧编号会变，所以一次把值都取出来。
                let values = self.jvm.frame_values(self.thread, f.id, &slots).await?;
                for (v, x) in seen.iter().zip(values) {
                    let mut s = self.show(&x).await?.var(v.name.clone(), if v.slot < l.args { "arg" } else { "local" });
                    if s.type_.is_empty() {
                        s.type_ = short(&readable(&v.signature));
                    }
                    s.set = Some(format!("local:{}:{}", v.slot, v.signature));
                    out.push(s);
                }
            }
        }
        if self.jvm.fields(f.at.class).await?.iter().any(|f| f.is_static()) {
            out.push(static_group(f.at.class, &self.jvm.signature(f.at.class).await?));
        }
        Ok(out)
    }
}

fn static_group(class: u64, signature: &str) -> Var {
    Var { name: "static".into(), type_: short(&readable(signature)), kind: "static", reference: Some(format!("static:{class}")), ..Default::default() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts() {
        let d = |x: f64| java_double(x, None);
        assert_eq!((d(1.0), d(0.1), d(1e7), d(1.5e-5), d(-0.0), d(f64::NAN)), ("1.0".into(), "0.1".into(), "1.0E7".into(), "1.5E-5".into(), "-0.0".into(), "NaN".into()));
        assert_eq!(primitive(&Value::Float(0.1)), Some("0.1".into()));
        assert_eq!(quote("a\"\n\\中\u{1}"), "\"a\\\"\\n\\\\中\\u0001\"");
        assert!(is_plain("Ljava/time/LocalDate;") && !is_plain("Ldemo/Order;") && is_box("Ljava/lang/Integer;"));
    }
}
