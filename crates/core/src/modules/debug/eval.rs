//! 在停住的那一帧里求值。方法调用由程序自己执行，见设计文档第 5 节的限制。
use super::expr::{Expr, Lit, PRIMITIVES};
use super::jvm::{readable, split_signature, Class, Jvm, Method, Target};
use super::value::{java_double, primitive};
use super::wire::{tag, Value};
use crate::error::{Result, RpcError};
use parking_lot::Mutex;
use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;

/// 源文件里与类名有关的部分。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Names {
    pub package: String,
    pub imports: Vec<String>,
    /// `import a.b.*`。
    pub stars: Vec<String>,
}
impl Names {
    pub fn of(text: &str) -> Self {
        let mut n = Self::default();
        for l in text.lines().map(str::trim).take(2000) {
            let word = |p: &str| l.strip_prefix(p).map(|r| r.split(';').next().unwrap_or(r).trim().to_string());
            if let Some(p) = word("package ") {
                n.package = p;
            } else if let Some(i) = word("import ").filter(|i| !i.starts_with("static ")) {
                match i.strip_suffix(".*") {
                    Some(s) => n.stars.push(s.into()),
                    None => n.imports.push(i),
                }
            }
        }
        n
    }
}

/// 求值的环境：哪个线程、第几帧。
pub struct Cx<'a> {
    pub jvm: &'a Jvm,
    pub thread: u64,
    pub frame: usize,
    /// 正在执行求值调用的线程；它们碰到的断点要放过。
    pub busy: &'a Mutex<HashSet<u64>>,
    /// 求值产生的对象，程序恢复时放开。
    pub pins: &'a Mutex<Vec<u64>>,
    pub names: Names,
    /// 表达式里提到还没加载的类时，让程序去加载它。鼠标悬停时不做，那会执行静态初始化。
    pub load: bool,
}

enum Place {
    Local { slot: i32, signature: String },
    Field { object: u64, field: u64, signature: String },
    Static { class: u64, field: u64, signature: String },
    Element { array: u64, index: usize, signature: String },
}
/// 名字可能指值，也可能指类，或只是包名的一段。
enum Item {
    Value(Value),
    Place(Place),
    Type(Class),
    Package(String),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Num {
    I(i32),
    L(i64),
    F(f32),
    D(f64),
}

fn fail<T>(m: impl Into<String>) -> Result<T> {
    Err(RpcError::new("eval", m))
}
type Fut<'b, T> = Pin<Box<dyn Future<Output = Result<T>> + Send + 'b>>;

fn number(v: &Value) -> Option<Num> {
    Some(match *v {
        Value::Byte(b) => Num::I(b.into()),
        Value::Short(s) => Num::I(s.into()),
        Value::Char(c) => Num::I(c.into()),
        Value::Int(i) => Num::I(i),
        Value::Long(l) => Num::L(l),
        Value::Float(f) => Num::F(f),
        Value::Double(d) => Num::D(d),
        _ => return None,
    })
}
impl Num {
    fn value(self) -> Value {
        match self {
            Num::I(i) => Value::Int(i),
            Num::L(l) => Value::Long(l),
            Num::F(f) => Value::Float(f),
            Num::D(d) => Value::Double(d),
        }
    }
    fn f64(self) -> f64 {
        match self {
            Num::I(i) => i.into(),
            Num::L(l) => l as f64,
            Num::F(f) => f.into(),
            Num::D(d) => d,
        }
    }
    fn i64(self) -> i64 {
        match self {
            Num::I(i) => i.into(),
            Num::L(l) => l,
            // Rust 的转换与 Java 一样会饱和，NaN 为 0。
            Num::F(f) => f as i64,
            Num::D(d) => d as i64,
        }
    }
    fn rank(self) -> u8 {
        match self {
            Num::I(_) => 0,
            Num::L(_) => 1,
            Num::F(_) => 2,
            Num::D(_) => 3,
        }
    }
}

/// 强制转换到基本类型，规则同 Java 的显式转换。
fn cast_number(n: Num, t: &str) -> Option<Value> {
    // 浮点先饱和到 int，再截断到更小的类型。
    let i = || match n {
        Num::F(f) => f as i32,
        Num::D(d) => d as i32,
        n => n.i64() as i32,
    };
    Some(match t {
        "byte" | "B" => Value::Byte(i() as i8),
        "short" | "S" => Value::Short(i() as i16),
        "char" | "C" => Value::Char(i() as u16),
        "int" | "I" => Value::Int(i()),
        "long" | "J" => Value::Long(n.i64()),
        "float" | "F" => Value::Float(if let Num::F(f) = n { f } else if let Num::L(l) = n { l as f32 } else { n.f64() as f32 }),
        "double" | "D" => Value::Double(n.f64()),
        _ => return None,
    })
}
/// 不写转换也允许的数值变化：放宽，或放得下的 int 常量收窄。
fn assign_number(v: &Value, sig: &str) -> Option<Value> {
    let order = |t: u8| b"BSIJFD".iter().position(|x| *x == t);
    let want = sig.as_bytes()[0];
    if v.tag() == want {
        return Some(*v);
    }
    let widen = match (order(v.tag()), order(want)) {
        (Some(a), Some(b)) => a < b,
        (None, Some(b)) => v.tag() == b'C' && b >= 2,
        _ => false,
    };
    let n = number(v)?;
    let fits = matches!((n, want), (Num::I(i), b'B') if i8::try_from(i).is_ok()) || matches!((n, want), (Num::I(i), b'S') if i16::try_from(i).is_ok()) || matches!((n, want), (Num::I(i), b'C') if u16::try_from(i).is_ok());
    (widen || fits).then(|| cast_number(n, sig)).flatten()
}

fn arithmetic(op: &str, a: Num, b: Num) -> Result<Value> {
    let rank = a.rank().max(b.rank());
    if matches!(op, "&" | "|" | "^" | "<<" | ">>" | ">>>") {
        if rank > 1 {
            return fail(format!("“{op}” does not apply to floating-point numbers"));
        }
        // 移位的结果类型只看左边。
        let long = if op.len() > 1 { a.rank() == 1 } else { rank == 1 };
        let (x, y) = (a.i64(), b.i64());
        if long {
            let s = (y & 63) as u32;
            return Ok(Value::Long(match op {
                "&" => x & y,
                "|" => x | y,
                "^" => x ^ y,
                "<<" => x << s,
                ">>" => x >> s,
                _ => ((x as u64) >> s) as i64,
            }));
        }
        let (x, z, s) = (x as i32, y as i32, (y & 31) as u32);
        return Ok(Value::Int(match op {
            "&" => x & z,
            "|" => x | z,
            "^" => x ^ z,
            "<<" => x << s,
            ">>" => x >> s,
            _ => ((x as u32) >> s) as i32,
        }));
    }
    macro_rules! go {
        ($x:expr, $y:expr, $v:path) => {{
            let (x, y) = ($x, $y);
            $v(match op {
                "+" => x + y,
                "-" => x - y,
                "*" => x * y,
                "/" => x / y,
                _ => x % y,
            })
        }};
    }
    macro_rules! whole {
        ($x:expr, $y:expr, $v:path) => {{
            let (x, y) = ($x, $y);
            if y == 0 && matches!(op, "/" | "%") {
                return fail("/ by zero");
            }
            $v(match op {
                "+" => x.wrapping_add(y),
                "-" => x.wrapping_sub(y),
                "*" => x.wrapping_mul(y),
                "/" => x.wrapping_div(y),
                _ => x.wrapping_rem(y),
            })
        }};
    }
    Ok(match rank {
        0 => whole!(a.i64() as i32, b.i64() as i32, Value::Int),
        1 => whole!(a.i64(), b.i64(), Value::Long),
        2 => go!(a.f64() as f32, b.f64() as f32, Value::Float),
        _ => go!(a.f64(), b.f64(), Value::Double),
    })
}
fn compare(op: &str, a: Num, b: Num) -> bool {
    let o = if a.rank().max(b.rank()) > 1 { a.f64().partial_cmp(&b.f64()) } else { Some(a.i64().cmp(&b.i64())) };
    match op {
        "<" => o.is_some_and(|o| o.is_lt()),
        ">" => o.is_some_and(|o| o.is_gt()),
        "<=" => o.is_some_and(|o| o.is_le()),
        ">=" => o.is_some_and(|o| o.is_ge()),
        "==" => o.is_some_and(|o| o.is_eq()),
        _ => !o.is_some_and(|o| o.is_eq()),
    }
}

impl Cx<'_> {
    /// 让程序执行一个方法。抛出异常时以错误返回，说明异常类型与消息。
    pub async fn invoke(&self, target: Target, class: u64, method: u64, args: &[Value]) -> Result<Value> {
        self.busy.lock().insert(self.thread);
        let r = self.jvm.invoke(target, self.thread, class, method, args).await;
        // 超时的那次还没有真正结束，标记留到程序恢复。
        if !r.as_ref().is_err_and(|e| e.code == "invokeTimeout") {
            self.busy.lock().remove(&self.thread);
        }
        let (v, thrown) = r?;
        if thrown != 0 {
            self.jvm.pin(thrown).await;
            self.pins.lock().push(thrown);
            let c = self.jvm.class_of(thrown).await?;
            let line = self.jvm.lineage(c.id).await?;
            let m = match self.field_named(thrown, &line, "detailMessage").await?.and_then(|v| v.object()) {
                Some(m) if m != 0 => format!(": {}", self.jvm.string(m).await?),
                _ => String::new(),
            };
            return Err(RpcError::new("threw", format!("{}{m}", readable(&c.signature))));
        }
        if let Some(id) = v.object().filter(|i| *i != 0) {
            self.jvm.pin(id).await;
            self.pins.lock().push(id);
        }
        Ok(v)
    }

    pub async fn eval(&self, e: &Expr) -> Result<Value> {
        self.value(e).await
    }
    /// 条件断点用：必须得到布尔值。
    pub async fn truth(&self, e: &Expr) -> Result<bool> {
        match self.unbox(self.value(e).await?).await? {
            Value::Boolean(b) => Ok(b),
            _ => fail("The condition is not a boolean"),
        }
    }

    fn value<'b>(&'b self, e: &'b Expr) -> Fut<'b, Value> {
        Box::pin(async move {
            match e {
                Expr::Lit(l) => Ok(match l {
                    Lit::Int(i) => Value::Int(*i),
                    Lit::Long(l) => Value::Long(*l),
                    Lit::Float(f) => Value::Float(*f),
                    Lit::Double(d) => Value::Double(*d),
                    Lit::Char(c) => Value::Char(*c),
                    Lit::Bool(b) => Value::Boolean(*b),
                    Lit::Null => Value::NULL,
                    Lit::Str(s) => self.string(s).await?,
                }),
                Expr::This => self.this().await?.ok_or_else(|| RpcError::new("eval", "There is no “this” in a static method")),
                Expr::Name(_) | Expr::Field(..) | Expr::Index(..) => match self.item(e).await? {
                    Item::Value(v) => Ok(v),
                    Item::Place(p) => self.load(&p).await,
                    Item::Type(c) => fail(format!("{} is a class, not a value", readable(&c.signature))),
                    Item::Package(p) => fail(format!("Cannot find “{p}”")),
                },
                Expr::Call(on, name, args) => self.call(on.as_deref(), name, args).await,
                Expr::New(t, args) => {
                    let c = self.find_type(t).await?.ok_or_else(|| RpcError::new("eval", format!("The class {t} is not loaded")))?;
                    let args = self.args(args).await?;
                    let (m, args) = self.pick(&self.jvm.methods(c.id).await?.iter().filter(|m| m.name == "<init>").map(|m| (c.id, m.clone())).collect::<Vec<_>>(), &args).await?.ok_or_else(|| RpcError::new("eval", format!("No matching constructor in {t}")))?;
                    self.invoke(Target::New, c.id, m.1.id, &args).await
                }
                Expr::Unary(op, a) => {
                    // -2147483648 写出来时数字部分已经越过上限，取负后正好。
                    let v = self.unbox(self.value(a).await?).await?;
                    match (*op, v) {
                        ("!", Value::Boolean(b)) => Ok(Value::Boolean(!b)),
                        ("!", _) => fail("“!” needs a boolean"),
                        (op, v) => match (op, number(&v)) {
                            ("-", Some(n)) => Ok(match n {
                                Num::I(i) => Value::Int(i.wrapping_neg()),
                                Num::L(l) => Value::Long(l.wrapping_neg()),
                                Num::F(f) => Value::Float(-f),
                                Num::D(d) => Value::Double(-d),
                            }),
                            ("+", Some(n)) => Ok(n.value()),
                            ("~", Some(Num::I(i))) => Ok(Value::Int(!i)),
                            ("~", Some(Num::L(l))) => Ok(Value::Long(!l)),
                            _ => fail(format!("“{op}” needs a number")),
                        },
                    }
                }
                Expr::Binary(op @ ("&&" | "||"), a, b) => {
                    let x = self.truth(a).await?;
                    if x == (*op == "||") {
                        return Ok(Value::Boolean(x));
                    }
                    Ok(Value::Boolean(self.truth(b).await?))
                }
                Expr::Binary(op, a, b) => {
                    let (x, y) = (self.value(a).await?, self.value(b).await?);
                    self.binary(op, x, y).await
                }
                Expr::Cond(c, a, b) => self.value(if self.truth(c).await? { a } else { b }).await,
                Expr::InstanceOf(a, t) => {
                    let id = self.value(a).await?.object().ok_or_else(|| RpcError::new("eval", "instanceof needs an object"))?;
                    Ok(Value::Boolean(id != 0 && self.is_a(id, t).await?))
                }
                Expr::Cast(t, a) => {
                    let v = self.value(a).await?;
                    if PRIMITIVES.contains(&t.as_str()) {
                        let v = self.unbox(v).await?;
                        return match v {
                            Value::Boolean(_) if t == "boolean" => Ok(v),
                            _ => number(&v).and_then(|n| cast_number(n, t)).ok_or_else(|| RpcError::new("eval", format!("Cannot cast to {t}"))),
                        };
                    }
                    match v.object() {
                        None => self.boxed(v).await,
                        Some(0) => Ok(v),
                        Some(id) if self.is_a(id, t).await? => Ok(v),
                        Some(id) => fail(format!("{} cannot be cast to {t}", readable(&self.jvm.class_of(id).await?.signature))),
                    }
                }
                Expr::Assign(a, b) => {
                    let v = self.value(b).await?;
                    match self.item(a).await? {
                        Item::Place(p) => self.put(&p, v).await,
                        _ => fail("The left side cannot be assigned"),
                    }
                }
            }
        })
    }

    async fn string(&self, s: &str) -> Result<Value> {
        let v = self.jvm.new_string(s).await?;
        let id = v.object().unwrap_or(0);
        self.jvm.pin(id).await;
        self.pins.lock().push(id);
        Ok(v)
    }

    async fn binary(&self, op: &str, a: Value, b: Value) -> Result<Value> {
        let is_string = |v: &Value| v.tag() == tag::STRING && v.object() != Some(0);
        if op == "+" && (is_string(&a) || is_string(&b)) {
            return self.string(&(self.text(&a).await? + &self.text(&b).await?)).await;
        }
        if matches!(op, "==" | "!=") {
            if let (Some(x), Some(y)) = (a.object(), b.object()) {
                return Ok(Value::Boolean((x == y) == (op == "==")));
            }
        }
        let (x, y) = (self.unbox(a).await?, self.unbox(b).await?);
        if let (Value::Boolean(x), Value::Boolean(y)) = (x, y) {
            return Ok(Value::Boolean(match op {
                "==" => x == y,
                "!=" | "^" => x != y,
                "&" => x & y,
                "|" => x | y,
                _ => return fail(format!("“{op}” does not apply to booleans")),
            }));
        }
        let (Some(x), Some(y)) = (number(&x), number(&y)) else { return fail(format!("“{op}” does not apply to these types")) };
        if matches!(op, "<" | ">" | "<=" | ">=" | "==" | "!=") { Ok(Value::Boolean(compare(op, x, y))) } else { arithmetic(op, x, y) }
    }

    /// 与字符串相加时的写法；对象会调用它的 `toString()`。
    pub async fn text(&self, v: &Value) -> Result<String> {
        match *v {
            Value::Double(d) => Ok(java_double(d, None)),
            Value::Object { id: 0, .. } => Ok("null".into()),
            Value::Object { tag: tag::STRING, id } => self.jvm.string(id).await,
            Value::Object { id, .. } => {
                let c = self.jvm.class_of(id).await?;
                if c.signature.starts_with('[') {
                    return Ok(self.show(v).await?.text);
                }
                self.to_string(id, c.id).await
            }
            _ => Ok(primitive(v).unwrap_or_default()),
        }
    }

    async fn unbox(&self, v: Value) -> Result<Value> {
        let Some(id) = v.object() else { return Ok(v) };
        if id == 0 {
            return Err(RpcError::new("threw", "java.lang.NullPointerException"));
        }
        if v.tag() == tag::STRING {
            return Ok(v);
        }
        let c = self.jvm.class_of(id).await?;
        Ok(self.unboxed(id, &c).await?.unwrap_or(v))
    }
    async fn boxed(&self, v: Value) -> Result<Value> {
        let class = match v.tag() {
            b'Z' => "Boolean",
            b'B' => "Byte",
            b'C' => "Character",
            b'S' => "Short",
            b'I' => "Integer",
            b'J' => "Long",
            b'F' => "Float",
            b'D' => "Double",
            _ => return Ok(v),
        };
        let sig = format!("Ljava/lang/{class};");
        let c = self.jvm.find_class(&sig).await?.ok_or_else(|| RpcError::new("eval", format!("java.lang.{class} is not loaded")))?;
        let want = format!("({}){sig}", v.tag() as char);
        let m = self.jvm.methods(c.id).await?.iter().find(|m| m.name == "valueOf" && m.signature == want).cloned().ok_or_else(|| RpcError::new("eval", "No valueOf"))?;
        self.invoke(Target::Class, c.id, m.id, &[v]).await
    }

    async fn this(&self) -> Result<Option<Value>> {
        let f = self.jvm.frame(self.thread, self.frame).await?;
        Ok(Some(self.jvm.this(self.thread, f.id).await.unwrap_or(0)).filter(|i| *i != 0).map(|id| Value::Object { tag: tag::OBJECT, id }))
    }

    // ── 名字 ──

    fn item<'b>(&'b self, e: &'b Expr) -> Fut<'b, Item> {
        Box::pin(async move {
            match e {
                Expr::Name(n) => self.name(n).await,
                Expr::Field(a, n) => {
                    let on = match a.as_ref() {
                        Expr::Name(_) | Expr::Field(..) => self.item(a).await?,
                        a => Item::Value(self.value(a).await?),
                    };
                    let v = match on {
                        Item::Value(v) => v,
                        Item::Place(p) => self.load(&p).await?,
                        Item::Type(c) => {
                            if let Some(p) = self.static_field(c.id, n).await? {
                                return Ok(Item::Place(p));
                            }
                            let inner = format!("{}${n};", c.signature.trim_end_matches(';'));
                            return match self.jvm.find_class(&inner).await? {
                                Some(c) => Ok(Item::Type(c)),
                                None => fail(format!("{} has no static field “{n}”", readable(&c.signature))),
                            };
                        }
                        Item::Package(p) => {
                            let full = format!("{p}.{n}");
                            return Ok(match self.class(&full.replace('.', "/")).await? {
                                Some(c) => Item::Type(c),
                                None => Item::Package(full),
                            });
                        }
                    };
                    let id = v.object().ok_or_else(|| RpcError::new("eval", format!("A primitive value has no field “{n}”")))?;
                    if id == 0 {
                        return Err(RpcError::new("threw", "java.lang.NullPointerException"));
                    }
                    let c = self.jvm.class_of(id).await?;
                    if n == "length" && c.signature.starts_with('[') {
                        return Ok(Item::Value(Value::Int(self.jvm.array_length(id).await? as i32)));
                    }
                    match self.field(id, c.id, n).await? {
                        Some(p) => Ok(Item::Place(p)),
                        None => fail(format!("{} has no field “{n}”", readable(&c.signature))),
                    }
                }
                Expr::Index(a, i) => {
                    let id = self.value(a).await?.object().filter(|i| *i != 0).ok_or_else(|| RpcError::new("eval", "Not an array"))?;
                    let c = self.jvm.class_of(id).await?;
                    let Some(sig) = c.signature.strip_prefix('[') else { return fail("Not an array; use get() for lists and maps") };
                    let Some(n) = number(&self.unbox(self.value(i).await?).await?) else { return fail("The index is not a number") };
                    let (n, len) = (n.i64(), self.jvm.array_length(id).await?);
                    if n < 0 || n as usize >= len {
                        return fail(format!("Index {n} out of bounds for length {len}"));
                    }
                    Ok(Item::Place(Place::Element { array: id, index: n as usize, signature: sig.into() }))
                }
                e => Ok(Item::Value(self.value(e).await?)),
            }
        })
    }

    async fn name(&self, n: &str) -> Result<Item> {
        let f = self.jvm.frame(self.thread, self.frame).await?;
        if let Some(l) = self.jvm.locals(f.at.class, f.at.method).await? {
            // 同名的取作用域最小的那个。
            if let Some(v) = l.list.iter().filter(|v| v.name == n && v.start <= f.at.index && f.at.index < v.start + u64::from(v.length)).min_by_key(|v| v.length) {
                return Ok(Item::Place(Place::Local { slot: v.slot, signature: v.signature.clone() }));
            }
        }
        let mut this = self.jvm.this(self.thread, f.id).await.unwrap_or(0);
        // 自己的字段，被匿名类捕获的变量，再到外层对象。
        for _ in 0..10 {
            if this == 0 {
                break;
            }
            let c = self.jvm.class_of(this).await?.id;
            if let Some(p) = match self.field(this, c, n).await? {
                Some(p) => Some(p),
                None => self.field(this, c, &format!("val${n}")).await?,
            } {
                return Ok(Item::Place(p));
            }
            let outer = self.jvm.fields(c).await?.iter().find(|f| f.name.starts_with("this$")).map(|f| f.id);
            this = match outer {
                Some(o) => self.jvm.get_fields(this, &[o]).await?.first().and_then(Value::object).unwrap_or(0),
                None => 0,
            };
        }
        // 静态字段：当前类及外层类。
        let mut sig = self.jvm.signature(f.at.class).await?;
        loop {
            if let Some(c) = self.jvm.find_class(&sig).await? {
                if let Some(p) = self.static_field(c.id, n).await? {
                    return Ok(Item::Place(p));
                }
            }
            match sig.rfind('$') {
                Some(i) => sig = format!("{};", &sig[..i]),
                None => break,
            }
        }
        Ok(match self.find_type(n).await? {
            Some(c) => Item::Type(c),
            None => Item::Package(n.into()),
        })
    }

    async fn field(&self, object: u64, class: u64, n: &str) -> Result<Option<Place>> {
        for c in self.jvm.lineage(class).await? {
            if let Some(f) = self.jvm.fields(c).await?.iter().find(|f| f.name == n) {
                return Ok(Some(if f.is_static() { Place::Static { class: c, field: f.id, signature: f.signature.clone() } } else { Place::Field { object, field: f.id, signature: f.signature.clone() } }));
            }
        }
        Ok(None)
    }
    async fn static_field(&self, class: u64, n: &str) -> Result<Option<Place>> {
        for c in self.jvm.lineage(class).await? {
            if let Some(f) = self.jvm.fields(c).await?.iter().find(|f| f.name == n && f.is_static()) {
                return Ok(Some(Place::Static { class: c, field: f.id, signature: f.signature.clone() }));
            }
        }
        Ok(None)
    }

    /// 源码里的类名对应哪个已加载的类。
    async fn find_type(&self, name: &str) -> Result<Option<Class>> {
        let dims = name.matches("[]").count();
        let base = name.trim_end_matches("[]");
        let wrap = |sig: &str| format!("{}{sig}", "[".repeat(dims));
        if let Some(i) = PRIMITIVES.iter().position(|p| *p == base) {
            return self.jvm.find_class(&wrap(&["Z", "B", "C", "S", "I", "J", "F", "D"][i])).await;
        }
        let mut tries: Vec<String> = vec![];
        if base.contains('.') {
            // `Map.Entry`、`java.util.Map.Entry`：点号可能是包，也可能是内部类。
            let parts: Vec<&str> = base.split('.').collect();
            for k in (1..=parts.len()).rev() {
                let head = parts[..k].join("/");
                let tail: String = parts[k..].iter().map(|p| format!("${p}")).collect();
                tries.push(head.clone() + &tail);
                if k == 1 {
                    tries.extend(self.simple(parts[0]).await?.into_iter().map(|s| s + &tail));
                }
            }
        } else {
            tries = self.simple(base).await?;
        }
        for t in &tries {
            if let Some(c) = self.jvm.find_class(&wrap(&format!("L{t};"))).await? {
                return Ok(Some(c));
            }
        }
        if dims > 0 {
            return Ok(None);
        }
        for t in &tries {
            if let Some(c) = self.class(t).await? {
                return Ok(Some(c));
            }
        }
        // 最后在全部已加载的类里找，恰好只有一个同名时才用。
        let ends = [format!("/{base};"), format!("${base};")];
        let mut hits = self.jvm.classes().await?.into_iter().filter(|c| ends.iter().any(|e| c.signature.ends_with(e)) && !c.signature.starts_with('['));
        Ok(hits.next().filter(|_| hits.next().is_none()))
    }
    /// 按内部名（`a/b/C$D`）找类，没加载过就用当前类的加载器去加载。
    async fn class(&self, name: &str) -> Result<Option<Class>> {
        let sig = format!("L{name};");
        if let Some(c) = self.jvm.find_class(&sig).await? {
            return Ok(Some(c));
        }
        // 变量名不会以大写开头，省得为它们白白触发一次异常。
        if !self.load || !name.rsplit(['/', '$']).next().is_some_and(|n| n.starts_with(char::is_uppercase)) {
            return Ok(None);
        }
        let f = self.jvm.frame(self.thread, self.frame).await?;
        let loader = self.jvm.loader(f.at.class).await?;
        let Some(class) = self.jvm.find_class("Ljava/lang/Class;").await? else { return Ok(None) };
        let Some(m) = self.jvm.methods(class.id).await?.iter().find(|m| m.name == "forName" && m.signature == "(Ljava/lang/String;ZLjava/lang/ClassLoader;)Ljava/lang/Class;").cloned() else { return Ok(None) };
        let args = [self.string(&name.replace('/', ".")).await?, Value::Boolean(true), Value::Object { tag: tag::OBJECT, id: loader }];
        match self.invoke(Target::Class, class.id, m.id, &args).await {
            Ok(_) => self.jvm.find_class(&sig).await,
            Err(e) if e.code == "threw" => Ok(None),
            Err(e) => Err(e),
        }
    }
    async fn simple(&self, n: &str) -> Result<Vec<String>> {
        let f = self.jvm.frame(self.thread, self.frame).await?;
        let own = self.jvm.signature(f.at.class).await?;
        let own = own.trim_start_matches('L').trim_end_matches(';');
        let slash = |s: &str| s.replace('.', "/");
        let mut v = vec![];
        let mut at = own;
        loop {
            v.push(format!("{at}${n}"));
            match at.rfind('$') {
                Some(i) => at = &at[..i],
                None => break,
            }
        }
        v.extend(self.names.imports.iter().filter(|i| i.rsplit('.').next() == Some(n)).map(|i| slash(i)));
        v.push(at.rfind('/').map_or(n.to_string(), |i| format!("{}/{n}", &at[..i])));
        v.push(format!("java/lang/{n}"));
        v.extend(self.names.stars.iter().map(|s| format!("{}/{n}", slash(s))));
        Ok(v)
    }
    async fn is_a(&self, id: u64, t: &str) -> Result<bool> {
        let Some(want) = self.find_type(t).await? else {
            // 没加载的类不可能有实例。
            return Ok(false);
        };
        let c = self.jvm.class_of(id).await?;
        Ok(self.jvm.lineage(c.id).await?.contains(&want.id) || want.signature == "Ljava/lang/Object;")
    }

    // ── 读写 ──

    async fn load(&self, p: &Place) -> Result<Value> {
        let v = match p {
            Place::Local { slot, signature } => {
                let f = self.jvm.frame(self.thread, self.frame).await?;
                self.jvm.frame_values(self.thread, f.id, &[(*slot, signature.as_bytes()[0])]).await?
            }
            Place::Field { object, field, .. } => self.jvm.get_fields(*object, &[*field]).await?,
            Place::Static { class, field, .. } => self.jvm.statics(*class, &[*field]).await?,
            Place::Element { array, index, .. } => self.jvm.array(*array, *index, 1).await?,
        };
        v.first().copied().ok_or_else(|| RpcError::new("eval", "No value"))
    }
    async fn put(&self, p: &Place, v: Value) -> Result<Value> {
        let sig = match p {
            Place::Local { signature, .. } | Place::Field { signature, .. } | Place::Static { signature, .. } | Place::Element { signature, .. } => signature,
        };
        let v = self.convert(v, sig).await?.ok_or_else(|| RpcError::new("eval", format!("Incompatible types: {} is required", readable(sig))))?;
        match p {
            Place::Local { slot, .. } => {
                let f = self.jvm.frame(self.thread, self.frame).await?;
                self.jvm.set_frame_value(self.thread, f.id, *slot, &v).await?;
            }
            Place::Field { object, field, .. } => self.jvm.set_field(*object, *field, &v).await?,
            Place::Static { class, field, .. } => self.jvm.set_static(*class, *field, &v).await?,
            Place::Element { array, index, .. } => self.jvm.set_array(*array, *index, &[v]).await?,
        }
        Ok(v)
    }
    /// 变量窗口里的 `set` 字段：改哪里。
    pub async fn store(&self, at: &str, v: Value) -> Result<Value> {
        let p: Vec<&str> = at.splitn(4, ':').collect();
        let n = |i: usize| p.get(i).and_then(|s| s.parse::<u64>().ok()).ok_or_else(|| RpcError::invalid("Bad target"));
        let field = |list: &[super::jvm::Field], id: u64| list.iter().find(|f| f.id == id).map(|f| f.signature.clone()).ok_or_else(|| RpcError::invalid("Bad target"));
        let place = match p[0] {
            "local" => Place::Local { slot: n(1)? as i32, signature: p.get(2..).map(|s| s.join(":")).unwrap_or_default() },
            "field" => Place::Field { object: n(1)?, field: n(2)?, signature: field(&self.jvm.fields(n(3)?).await?, n(2)?)? },
            "static" => Place::Static { class: n(1)?, field: n(2)?, signature: field(&self.jvm.fields(n(1)?).await?, n(2)?)? },
            "elem" => {
                let c = self.jvm.class_of(n(1)?).await?;
                Place::Element { array: n(1)?, index: n(2)? as usize, signature: c.signature.trim_start_matches('[').to_string() }
            }
            _ => return Err(RpcError::invalid("Bad target")),
        };
        if matches!(&place, Place::Local { signature, .. } if signature.is_empty()) {
            return Err(RpcError::invalid("Bad target"));
        }
        self.put(&place, v).await
    }

    /// 赋值、传参时的转换；不允许时为 None。
    async fn convert(&self, v: Value, sig: &str) -> Result<Option<Value>> {
        if sig.len() == 1 {
            if sig == "Z" {
                return Ok(match v.object() {
                    Some(0) => None,
                    Some(_) => Some(self.unbox(v).await?).filter(|v| matches!(v, Value::Boolean(_))),
                    None => matches!(v, Value::Boolean(_)).then_some(v),
                });
            }
            let v = if v.object().is_some_and(|i| i != 0) { self.unbox(v).await? } else { v };
            return Ok(assign_number(&v, sig));
        }
        let Some(id) = v.object() else {
            let b = match sig {
                // `Long x = 1` 在 Java 里不合法，但在这里显然是想要长整数。
                "Ljava/lang/Long;" => assign_number(&v, "J").unwrap_or(v),
                "Ljava/lang/Double;" => assign_number(&v, "D").unwrap_or(v),
                "Ljava/lang/Float;" => assign_number(&v, "F").unwrap_or(v),
                "Ljava/lang/Short;" => assign_number(&v, "S").unwrap_or(v),
                "Ljava/lang/Byte;" => assign_number(&v, "B").unwrap_or(v),
                _ => v,
            };
            let b = self.boxed(b).await?;
            return Ok(self.fits(b.object().unwrap_or(0), sig).await?.then_some(b));
        };
        Ok((id == 0 || self.fits(id, sig).await?).then_some(v))
    }
    async fn fits(&self, id: u64, sig: &str) -> Result<bool> {
        if sig == "Ljava/lang/Object;" {
            return Ok(true);
        }
        let c = self.jvm.class_of(id).await?;
        if c.signature == sig {
            return Ok(true);
        }
        for x in self.jvm.lineage(c.id).await? {
            if self.jvm.signature(x).await? == sig {
                return Ok(true);
            }
        }
        // 对象数组：String[] 可以当 Object[] 用。
        Ok(c.signature.starts_with("[L") && sig == "[Ljava/lang/Object;")
    }

    // ── 方法调用 ──

    async fn args(&self, args: &[Expr]) -> Result<Vec<Value>> {
        let mut v = vec![];
        for a in args {
            v.push(self.value(a).await?);
        }
        Ok(v)
    }

    async fn call(&self, on: Option<&Expr>, name: &str, args: &[Expr]) -> Result<Value> {
        let target = match on {
            Some(e @ (Expr::Name(_) | Expr::Field(..))) => self.item(e).await?,
            Some(e) => Item::Value(self.value(e).await?),
            None => {
                let f = self.jvm.frame(self.thread, self.frame).await?;
                let args = self.args(args).await?;
                // 自己的方法，再到外层对象的方法。
                let mut this = self.jvm.this(self.thread, f.id).await.unwrap_or(0);
                for _ in 0..10 {
                    if this == 0 {
                        break;
                    }
                    let c = self.jvm.class_of(this).await?.id;
                    if let Some(r) = self.call_on(Some(this), c, name, &args).await? {
                        return Ok(r);
                    }
                    let outer = self.jvm.fields(c).await?.iter().find(|f| f.name.starts_with("this$")).map(|f| f.id);
                    this = match outer {
                        Some(o) => self.jvm.get_fields(this, &[o]).await?.first().and_then(Value::object).unwrap_or(0),
                        None => 0,
                    };
                }
                let mut sig = self.jvm.signature(f.at.class).await?;
                loop {
                    if let Some(c) = self.jvm.find_class(&sig).await? {
                        if let Some(r) = self.call_on(None, c.id, name, &args).await? {
                            return Ok(r);
                        }
                    }
                    match sig.rfind('$') {
                        Some(i) => sig = format!("{};", &sig[..i]),
                        None => return fail(format!("No method {name} matches these arguments")),
                    }
                }
            }
        };
        let v = match target {
            Item::Value(v) => v,
            Item::Place(p) => self.load(&p).await?,
            Item::Type(c) => {
                let args = self.args(args).await?;
                return self.call_on(None, c.id, name, &args).await?.ok_or_else(|| RpcError::new("eval", format!("{} has no static method {name} for these arguments", readable(&c.signature))));
            }
            Item::Package(p) => return fail(format!("Cannot find “{p}”")),
        };
        let id = v.object().ok_or_else(|| RpcError::new("eval", "A primitive value has no methods"))?;
        if id == 0 {
            return Err(RpcError::new("threw", "java.lang.NullPointerException"));
        }
        // 参数求值可能很久，先把对象拦住。
        let args = self.args(args).await?;
        let c = self.jvm.class_of(id).await?;
        if c.signature.starts_with('[') {
            return fail("Arrays have no methods; use .length or [index]");
        }
        self.call_on(Some(id), c.id, name, &args).await?.ok_or_else(|| RpcError::new("eval", format!("{} has no method {name} for these arguments", readable(&c.signature))))
    }

    async fn call_on(&self, object: Option<u64>, class: u64, name: &str, args: &[Value]) -> Result<Option<Value>> {
        let mut all: Vec<(u64, Method)> = vec![];
        for c in self.jvm.lineage(class).await? {
            for m in self.jvm.methods(c).await?.iter().filter(|m| m.name == name && (object.is_some() || m.is_static())) {
                // 子类里重写过的不再考虑；桥接方法与它的目标同名同参，返回类型不同，留先出现的。
                if !all.iter().any(|(_, x)| split_signature(&x.signature).0 == split_signature(&m.signature).0) {
                    all.push((c, m.clone()));
                }
            }
        }
        let Some(((class, m), args)) = self.pick(&all, args).await? else { return Ok(None) };
        let target = match object {
            Some(o) if !m.is_static() => Target::Object(o),
            _ if self.jvm.superclass(class).await? == 0 && self.jvm.signature(class).await? != "Ljava/lang/Object;" => Target::Interface,
            _ => Target::Class,
        };
        self.invoke(target, class, m.id, &args).await.map(Some)
    }

    /// 选最合适的重载，并把参数转换好。
    async fn pick(&self, all: &[(u64, Method)], args: &[Value]) -> Result<Option<((u64, Method), Vec<Value>)>> {
        let mut best: Option<(u32, &(u64, Method))> = None;
        for m in all {
            let (want, _) = split_signature(&m.1.signature);
            if want.len() != args.len() {
                continue;
            }
            let mut cost = 0;
            for (s, v) in want.iter().zip(args) {
                match self.cost(v, s).await? {
                    Some(c) => cost += c,
                    None => {
                        cost = u32::MAX;
                        break;
                    }
                }
            }
            if cost < best.map_or(u32::MAX, |b| b.0) {
                best = Some((cost, m));
            }
        }
        if let Some((_, m)) = best {
            let mut out = vec![];
            for (s, v) in split_signature(&m.1.signature).0.iter().zip(args) {
                out.push(self.convert(*v, s).await?.ok_or_else(|| RpcError::new("eval", "Incompatible argument"))?);
            }
            return Ok(Some((m.clone(), out)));
        }
        // 可变参数：多出来的收进一个数组。
        for m in all.iter().filter(|m| m.1.is_varargs()) {
            let (want, _) = split_signature(&m.1.signature);
            let fixed = want.len() - 1;
            if args.len() < fixed {
                continue;
            }
            let element = want[fixed].strip_prefix('[').unwrap_or("Ljava/lang/Object;").to_string();
            let mut out = vec![];
            let mut ok = true;
            for (i, v) in args.iter().enumerate() {
                match self.convert(*v, if i < fixed { &want[i] } else { &element }).await? {
                    Some(v) => out.push(v),
                    None => {
                        ok = false;
                        break;
                    }
                }
            }
            if !ok {
                continue;
            }
            let rest = out.split_off(fixed);
            let class = self.jvm.find_class(&want[fixed]).await?.ok_or_else(|| RpcError::new("eval", format!("{} is not loaded", readable(&want[fixed]))))?;
            let a = self.jvm.new_array(class.id, rest.len()).await?;
            let id = a.object().unwrap_or(0);
            self.jvm.pin(id).await;
            self.pins.lock().push(id);
            if !rest.is_empty() {
                self.jvm.set_array(id, 0, &rest).await?;
            }
            out.push(a);
            return Ok(Some((m.clone(), out)));
        }
        Ok(None)
    }
    async fn cost(&self, v: &Value, sig: &str) -> Result<Option<u32>> {
        let Some(id) = v.object() else {
            if sig.len() == 1 {
                return Ok(if v.tag() == sig.as_bytes()[0] { Some(0) } else { assign_number(v, sig).filter(|_| v.tag() != b'I' || !matches!(sig, "B" | "S" | "C")).map(|_| 1 + b"BSCIJFD".iter().position(|x| *x == sig.as_bytes()[0]).unwrap_or(0) as u32) });
            }
            let own = match v.tag() {
                b'Z' => "Ljava/lang/Boolean;",
                b'B' => "Ljava/lang/Byte;",
                b'C' => "Ljava/lang/Character;",
                b'S' => "Ljava/lang/Short;",
                b'I' => "Ljava/lang/Integer;",
                b'J' => "Ljava/lang/Long;",
                b'F' => "Ljava/lang/Float;",
                _ => "Ljava/lang/Double;",
            };
            return Ok(match sig {
                s if s == own => Some(20),
                "Ljava/lang/Number;" if !matches!(v.tag(), b'Z' | b'C') => Some(30),
                "Ljava/lang/Comparable;" => Some(35),
                "Ljava/lang/Object;" => Some(40),
                _ => None,
            });
        };
        if id == 0 {
            return Ok((sig.len() > 1).then_some(u32::from(sig == "Ljava/lang/Object;")));
        }
        let c = self.jvm.class_of(id).await?;
        if sig.len() == 1 {
            return Ok(match self.unboxed(id, &c).await? {
                Some(x) if x.tag() == sig.as_bytes()[0] => Some(20),
                Some(x) => assign_number(&x, sig).map(|_| 25),
                None => None,
            });
        }
        if sig == "Ljava/lang/Object;" {
            return Ok(Some(50));
        }
        for (i, x) in self.jvm.lineage(c.id).await?.into_iter().enumerate() {
            if self.jvm.signature(x).await? == sig {
                return Ok(Some(i as u32));
            }
        }
        Ok((c.signature.starts_with("[L") && sig == "[Ljava/lang/Object;").then_some(10))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_follow_java() {
        let a = |op: &str, x: Num, y: Num| arithmetic(op, x, y).unwrap();
        assert_eq!(a("+", Num::I(i32::MAX), Num::I(1)), Value::Int(i32::MIN));
        assert_eq!(a("/", Num::I(-7), Num::I(2)), Value::Int(-3));
        assert_eq!(a("%", Num::D(5.5), Num::I(2)), Value::Double(1.5));
        assert_eq!(a(">>>", Num::I(-1), Num::I(28)), Value::Int(15));
        assert_eq!(a("<<", Num::L(1), Num::I(40)), Value::Long(1 << 40));
        assert_eq!(a("+", Num::I(1), Num::L(2)), Value::Long(3));
        assert_eq!(arithmetic("/", Num::I(1), Num::I(0)).unwrap_err().message, "/ by zero");
        assert!(compare("==", Num::I(1), Num::D(1.0)) && !compare("==", Num::D(f64::NAN), Num::D(f64::NAN)) && compare("!=", Num::D(f64::NAN), Num::I(0)));
        assert_eq!((cast_number(Num::D(300.7), "byte"), cast_number(Num::D(1e20), "int"), cast_number(Num::I(97), "char")), (Some(Value::Byte(44)), Some(Value::Int(i32::MAX)), Some(Value::Char(97))));
        assert_eq!((assign_number(&Value::Int(5), "B"), assign_number(&Value::Int(500), "B"), assign_number(&Value::Int(1), "D"), assign_number(&Value::Double(1.0), "I"), assign_number(&Value::Char(97), "I")), (Some(Value::Byte(5)), None, Some(Value::Double(1.0)), None, Some(Value::Int(97))));
    }

    #[test]
    fn names_from_source() {
        let n = Names::of("package a.b;\nimport java.util.List;\nimport static x.Y.z;\nimport java.io.*;\nclass C {}\n");
        assert_eq!(n, Names { package: "a.b".into(), imports: vec!["java.util.List".into()], stars: vec!["java.io".into()] });
    }
}
