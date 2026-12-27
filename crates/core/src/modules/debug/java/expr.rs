//! 求值用的 Java 表达式。只解析，不执行。不支持 lambda、匿名类、方法引用。
use crate::error::{Result, RpcError};

#[derive(Debug, Clone, PartialEq)]
pub enum Lit {
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    Char(u16),
    Str(String),
    Bool(bool),
    Null,
}
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Lit(Lit),
    Name(String),
    This,
    Field(Box<Expr>, String),
    Call(Option<Box<Expr>>, String, Vec<Expr>),
    Index(Box<Expr>, Box<Expr>),
    Unary(&'static str, Box<Expr>),
    Binary(&'static str, Box<Expr>, Box<Expr>),
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    InstanceOf(Box<Expr>, String),
    /// 类型名保留 `[]` 后缀。
    Cast(String, Box<Expr>),
    New(String, Vec<Expr>),
    Assign(Box<Expr>, Box<Expr>),
}
impl Expr {
    /// 不会调用方法，也不改变任何东西。
    pub fn harmless(&self) -> bool {
        use Expr::*;
        match self {
            Lit(_) | Name(_) | This => true,
            Field(a, _) | Unary(_, a) | InstanceOf(a, _) | Cast(_, a) => a.harmless(),
            Index(a, b) | Binary(_, a, b) => a.harmless() && b.harmless(),
            Cond(a, b, c) => a.harmless() && b.harmless() && c.harmless(),
            Call(..) | New(..) | Assign(..) => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Lit(Lit),
    Id(String),
    Op(&'static str),
}

/// 长的在前，避免 `>>>` 被拆成三个 `>`。
const OPS: [&str; 45] = [
    ">>>=", "<<=", ">>=", ">>>", "->", "::", "++", "--", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "==", "!=", "<=", ">=", "&&", "||", "<<", ">>", "+", "-", "*", "/", "%", "&", "|", "^", "~", "!", "<", ">", "=", "?", ":", "(", ")", "[", "]", ".", ",",
];
pub const PRIMITIVES: [&str; 8] = ["boolean", "byte", "char", "short", "int", "long", "float", "double"];

fn bad(m: impl Into<String>) -> RpcError {
    RpcError::new("syntax", m)
}

fn tokens(s: &str) -> Result<Vec<Tok>> {
    let c: Vec<char> = s.chars().collect();
    let mut v = vec![];
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
        } else if ch.is_alphabetic() || ch == '_' || ch == '$' {
            let a = i;
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_' || c[i] == '$') {
                i += 1;
            }
            let w: String = c[a..i].iter().collect();
            v.push(match &*w {
                "true" => Tok::Lit(Lit::Bool(true)),
                "false" => Tok::Lit(Lit::Bool(false)),
                "null" => Tok::Lit(Lit::Null),
                _ => Tok::Id(w),
            });
        } else if ch.is_ascii_digit() || ch == '.' && c.get(i + 1).is_some_and(char::is_ascii_digit) {
            let (t, n) = number(&c[i..])?;
            v.push(Tok::Lit(t));
            i += n;
        } else if ch == '"' || ch == '\'' {
            let mut out = String::new();
            i += 1;
            while i < c.len() && c[i] != ch {
                if c[i] == '\\' {
                    i += 1;
                    match c.get(i).ok_or_else(|| bad("Unterminated string"))? {
                        'n' => out.push('\n'),
                        't' => out.push('\t'),
                        'r' => out.push('\r'),
                        'b' => out.push('\u{8}'),
                        'f' => out.push('\u{c}'),
                        '0' => out.push('\0'),
                        'u' => {
                            let h: String = c.get(i + 1..i + 5).ok_or_else(|| bad("Invalid \\u escape"))?.iter().collect();
                            out.push(u32::from_str_radix(&h, 16).ok().and_then(char::from_u32).ok_or_else(|| bad("Invalid \\u escape"))?);
                            i += 4;
                        }
                        o => out.push(*o),
                    }
                } else {
                    out.push(c[i]);
                }
                i += 1;
            }
            if i >= c.len() {
                return Err(bad("Unterminated string"));
            }
            i += 1;
            v.push(Tok::Lit(if ch == '"' {
                Lit::Str(out)
            } else {
                let mut u = out.encode_utf16();
                match (u.next(), u.next()) {
                    (Some(x), None) => Lit::Char(x),
                    _ => return Err(bad("A character literal must contain one character")),
                }
            }));
        } else {
            let op = OPS.iter().find(|o| o.chars().enumerate().all(|(k, x)| c.get(i + k) == Some(&x))).ok_or_else(|| bad(format!("Unexpected character “{ch}”")))?;
            v.push(Tok::Op(op));
            i += op.len();
        }
    }
    Ok(v)
}

fn number(c: &[char]) -> Result<(Lit, usize)> {
    let hex = c[0] == '0' && matches!(c.get(1), Some('x' | 'X'));
    let bin = c[0] == '0' && matches!(c.get(1), Some('b' | 'B'));
    let mut i = if hex || bin { 2 } else { 0 };
    let start = i;
    let mut real = false;
    while i < c.len() {
        match c[i] {
            '_' => {}
            d if d.is_ascii_digit() || hex && d.is_ascii_hexdigit() => {}
            '.' if !hex && !bin && !real && c.get(i + 1).is_none_or(|x| !x.is_alphabetic()) => real = true,
            'e' | 'E' if !hex && !bin => {
                real = true;
                if matches!(c.get(i + 1), Some('+' | '-')) {
                    i += 1;
                }
            }
            _ => break,
        }
        i += 1;
    }
    let t: String = c[start..i].iter().filter(|x| **x != '_').collect();
    let err = || bad(format!("Invalid number {t}"));
    let suffix = c.get(i).copied().filter(|x| "lLfFdD".contains(*x) && !(hex && !"lL".contains(*x)));
    let n = i + usize::from(suffix.is_some());
    if c.get(n).is_some_and(|x| x.is_alphanumeric()) {
        return Err(err());
    }
    let lit = match suffix {
        Some('f' | 'F') => Lit::Float(t.parse().map_err(|_| err())?),
        Some('d' | 'D') => Lit::Double(t.parse().map_err(|_| err())?),
        s if real => {
            debug_assert!(s.is_none());
            Lit::Double(t.parse().map_err(|_| err())?)
        }
        s => {
            let radix = if hex { 16 } else if bin { 2 } else if t.len() > 1 && t.starts_with('0') { 8 } else { 10 };
            let v = u64::from_str_radix(&t, radix).map_err(|_| err())?;
            match s {
                Some(_) => Lit::Long(v as i64),
                // 十六进制可以写满 32 位；十进制的 2147483648 只在取负时合法，这里一并放过。
                None if v <= u64::from(u32::MAX) && (radix != 10 || v <= 1 << 31) => Lit::Int(v as u32 as i32),
                None => return Err(bad(format!("{t} is too large for int; add L"))),
            }
        }
    };
    Ok((lit, n))
}

struct Parser {
    t: Vec<Tok>,
    i: usize,
}

/// 二元运算的优先级，大的先结合。
fn level(op: &str) -> u8 {
    match op {
        "||" => 1,
        "&&" => 2,
        "|" => 3,
        "^" => 4,
        "&" => 5,
        "==" | "!=" => 6,
        "<" | ">" | "<=" | ">=" => 7,
        "<<" | ">>" | ">>>" => 8,
        "+" | "-" => 9,
        "*" | "/" | "%" => 10,
        _ => 0,
    }
}

impl Parser {
    fn op(&self) -> Option<&'static str> {
        match self.t.get(self.i) {
            Some(Tok::Op(o)) => Some(o),
            _ => None,
        }
    }
    fn eat(&mut self, o: &str) -> bool {
        let hit = self.op() == Some(o);
        self.i += usize::from(hit);
        hit
    }
    fn need(&mut self, o: &str) -> Result<()> {
        if self.eat(o) { Ok(()) } else { Err(self.unexpected(&format!("“{o}” expected"))) }
    }
    fn unexpected(&self, want: &str) -> RpcError {
        let at = match self.t.get(self.i) {
            None => "the end".to_string(),
            Some(Tok::Op(o)) => format!("“{o}”"),
            Some(Tok::Id(s)) => format!("“{s}”"),
            Some(Tok::Lit(_)) => "a value".into(),
        };
        if matches!(self.op(), Some("->" | "::")) { bad("Lambdas and method references are not supported here") } else { bad(format!("{want} before {at}")) }
    }
    fn word(&self) -> Option<&str> {
        match self.t.get(self.i) {
            Some(Tok::Id(s)) => Some(s),
            _ => None,
        }
    }

    fn expr(&mut self) -> Result<Expr> {
        let a = self.cond()?;
        if self.eat("=") {
            if !matches!(a, Expr::Name(_) | Expr::Field(..) | Expr::Index(..)) {
                return Err(bad("The left side cannot be assigned"));
            }
            return Ok(Expr::Assign(Box::new(a), Box::new(self.expr()?)));
        }
        const COMPOUND: [(&str, &str); 11] = [("+=", "+"), ("-=", "-"), ("*=", "*"), ("/=", "/"), ("%=", "%"), ("&=", "&"), ("|=", "|"), ("^=", "^"), ("<<=", "<<"), (">>=", ">>"), (">>>=", ">>>")];
        if let Some((o, plain)) = COMPOUND.iter().find(|c| self.op() == Some(c.0)) {
            self.need(o)?;
            let b = self.expr()?;
            return Ok(Expr::Assign(Box::new(a.clone()), Box::new(Expr::Binary(plain, Box::new(a), Box::new(b)))));
        }
        Ok(a)
    }
    fn cond(&mut self) -> Result<Expr> {
        let c = self.binary(1)?;
        if !self.eat("?") {
            return Ok(c);
        }
        let a = self.expr()?;
        self.need(":")?;
        Ok(Expr::Cond(Box::new(c), Box::new(a), Box::new(self.cond()?)))
    }
    fn binary(&mut self, min: u8) -> Result<Expr> {
        let mut a = self.unary()?;
        loop {
            if min <= 7 && self.word() == Some("instanceof") {
                self.i += 1;
                a = Expr::InstanceOf(Box::new(a), self.type_name()?);
                continue;
            }
            let Some(o) = self.op().filter(|o| level(o) >= min) else { return Ok(a) };
            self.i += 1;
            let b = self.binary(level(o) + 1)?;
            a = Expr::Binary(o, Box::new(a), Box::new(b));
        }
    }
    fn unary(&mut self) -> Result<Expr> {
        for o in ["!", "~", "-", "+"] {
            if self.eat(o) {
                return Ok(Expr::Unary(o, Box::new(self.unary()?)));
            }
        }
        if self.op() == Some("++") || self.op() == Some("--") {
            return Err(bad("Write x = x + 1 instead of ++"));
        }
        if let Some(t) = self.cast() {
            return Ok(Expr::Cast(t, Box::new(self.unary()?)));
        }
        let a = self.primary()?;
        self.postfix(a)
    }
    /// 是类型转换就吃掉 `(类型)` 并返回类型；否则不动。
    fn cast(&mut self) -> Option<String> {
        let from = self.i;
        if self.eat("(") {
            if let Ok(t) = self.type_name() {
                if self.eat(")") {
                    let primitive = PRIMITIVES.contains(&t.trim_end_matches("[]"));
                    // `(a) + b` 是加法，`(A) b` 才是转换。
                    let value = matches!(self.t.get(self.i), Some(Tok::Lit(_) | Tok::Id(_) | Tok::Op("(" | "!" | "~"))) && self.word() != Some("instanceof");
                    if primitive && self.i < self.t.len() || value {
                        return Some(t);
                    }
                }
            }
        }
        self.i = from;
        None
    }
    fn type_name(&mut self) -> Result<String> {
        let mut s = self.word().ok_or_else(|| self.unexpected("A type name is expected"))?.to_string();
        self.i += 1;
        while self.op() == Some(".") && matches!(self.t.get(self.i + 1), Some(Tok::Id(_))) {
            self.i += 1;
            s = format!("{s}.{}", self.word().unwrap());
            self.i += 1;
        }
        // 泛型参数在运行时不存在，跳过。
        if self.op() == Some("<") {
            let from = self.i;
            let mut depth = 0i32;
            while let Some(t) = self.t.get(self.i) {
                match t {
                    Tok::Op("<") => depth += 1,
                    Tok::Op(">") => depth -= 1,
                    Tok::Op(">>") => depth -= 2,
                    Tok::Op(">>>") => depth -= 3,
                    Tok::Op("," | "." | "?" | "[" | "]" | "&") | Tok::Id(_) => {}
                    _ => break,
                }
                self.i += 1;
                if depth <= 0 {
                    break;
                }
            }
            if depth != 0 {
                self.i = from;
            }
        }
        while self.op() == Some("[") && self.t.get(self.i + 1) == Some(&Tok::Op("]")) {
            self.i += 2;
            s.push_str("[]");
        }
        Ok(s)
    }
    fn args(&mut self) -> Result<Vec<Expr>> {
        let mut v = vec![];
        if self.eat(")") {
            return Ok(v);
        }
        loop {
            v.push(self.expr()?);
            if self.eat(")") {
                return Ok(v);
            }
            self.need(",")?;
        }
    }
    fn primary(&mut self) -> Result<Expr> {
        if self.eat("(") {
            let e = self.expr()?;
            self.need(")")?;
            return Ok(e);
        }
        let t = self.t.get(self.i).cloned();
        match t {
            Some(Tok::Lit(l)) => {
                self.i += 1;
                Ok(Expr::Lit(l))
            }
            Some(Tok::Id(w)) => {
                self.i += 1;
                if w == "this" {
                    return Ok(Expr::This);
                }
                if w == "new" {
                    let t = self.type_name()?;
                    self.need("(")?;
                    return Ok(Expr::New(t, self.args()?));
                }
                if self.eat("(") {
                    return Ok(Expr::Call(None, w, self.args()?));
                }
                Ok(Expr::Name(w))
            }
            _ => Err(self.unexpected("A value is expected")),
        }
    }
    fn postfix(&mut self, mut a: Expr) -> Result<Expr> {
        loop {
            if self.eat(".") {
                let n = self.word().ok_or_else(|| self.unexpected("A name is expected"))?.to_string();
                self.i += 1;
                a = if self.eat("(") { Expr::Call(Some(Box::new(a)), n, self.args()?) } else { Expr::Field(Box::new(a), n) };
            } else if self.eat("[") {
                let i = self.expr()?;
                self.need("]")?;
                a = Expr::Index(Box::new(a), Box::new(i));
            } else if matches!(self.op(), Some("++" | "--")) {
                return Err(bad("Write x = x + 1 instead of ++"));
            } else {
                return Ok(a);
            }
        }
    }
}

pub fn parse(s: &str) -> Result<Expr> {
    let mut p = Parser { t: tokens(s.trim().trim_end_matches(';'))?, i: 0 };
    if p.t.is_empty() {
        return Err(bad("Enter an expression"));
    }
    let e = p.expr()?;
    if p.i < p.t.len() { Err(p.unexpected("An operator is expected")) } else { Ok(e) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 写成带全括号的样子，便于看出结合方式。
    fn show(e: &Expr) -> String {
        let list = |v: &[Expr]| v.iter().map(show).collect::<Vec<_>>().join(",");
        match e {
            Expr::Lit(l) => format!("{l:?}"),
            Expr::Name(n) => n.clone(),
            Expr::This => "this".into(),
            Expr::Field(a, n) => format!("{}.{n}", show(a)),
            Expr::Call(a, n, v) => format!("{}{n}({})", a.as_ref().map(|a| show(a) + ".").unwrap_or_default(), list(v)),
            Expr::Index(a, i) => format!("{}[{}]", show(a), show(i)),
            Expr::Unary(o, a) => format!("({o}{})", show(a)),
            Expr::Binary(o, a, b) => format!("({}{o}{})", show(a), show(b)),
            Expr::Cond(c, a, b) => format!("({}?{}:{})", show(c), show(a), show(b)),
            Expr::InstanceOf(a, t) => format!("({} is {t})", show(a)),
            Expr::Cast(t, a) => format!("<{t}>{}", show(a)),
            Expr::New(t, v) => format!("new {t}({})", list(v)),
            Expr::Assign(a, b) => format!("{}={}", show(a), show(b)),
        }
    }
    fn p(s: &str) -> String {
        parse(s).map(|e| show(&e)).unwrap_or_else(|e| format!("! {}", e.message))
    }

    #[test]
    fn precedence_and_postfix() {
        assert_eq!(p("a + b * c - d"), "((a+(b*c))-d)");
        assert_eq!(p("a == b && !c || d > 1"), "(((a==b)&&(!c))||(d>Int(1)))");
        assert_eq!(p("order.items.get(i + 1).name[0]"), "order.items.get((i+Int(1))).name[Int(0)]");
        assert_eq!(p("x ? 1 : y ? 2 : 3;"), "(x?Int(1):(y?Int(2):Int(3)))");
        assert_eq!(p("o instanceof java.util.Map<?, ?> && a"), "((o is java.util.Map)&&a)");
        assert_eq!(p("a = b += 1"), "a=b=(b+Int(1))");
        assert_eq!(p("this.run(a, \"x\", 'c')"), "this.run(a,Str(\"x\"),Char(99))");
    }
    #[test]
    fn casts_and_types() {
        assert_eq!(p("(int) x + 1"), "(<int>x+Int(1))");
        assert_eq!(p("(int) -x"), "<int>(-x)");
        assert_eq!(p("(a) + b"), "(a+b)");
        assert_eq!(p("((List<String>) o).size()"), "<List>o.size()");
        assert_eq!(p("(String[]) o"), "<String[]>o");
        assert_eq!(p("new java.util.ArrayList<>(a)"), "new java.util.ArrayList(a)");
        assert_eq!(p("a < b"), "(a<b)");
    }
    #[test]
    fn literals_and_errors() {
        assert_eq!(p("0xFF + 0b11 + 1_000L + 1.5f + .5 + 1e3 + 017"), "((((((Int(255)+Int(3))+Long(1000))+Float(1.5))+Double(0.5))+Double(1000.0))+Int(15))");
        assert_eq!(p("\"a\\n\\u4e2d\""), "Str(\"a\\n中\")");
        assert_eq!(p("-2147483648"), "(-Int(-2147483648))");
        for (s, m) in [("3000000000", "! 3000000000 is too large for int; add L"), ("a +", "! A value is expected before the end"), ("list.stream().map(x -> x)", "! Lambdas and method references are not supported here"), ("a b", "! An operator is expected before “b”"), ("i++", "! Write x = x + 1 instead of ++"), ("\"a", "! Unterminated string"), ("1 = 2", "! The left side cannot be assigned"), ("", "! Enter an expression")] {
            assert_eq!(p(s), m, "{s}");
        }
    }
}
