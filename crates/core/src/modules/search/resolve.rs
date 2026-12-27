//! 不靠语言服务器的类型推断：顺着变量声明、字段、返回类型和导入，推出点号前面是什么。
//! 只认项目里的源码，按行匹配常见写法；推不出来就返回空，由按名字查找兜底。
use super::symbols::{self, Entry, Kind, Lang, Symbol};
use crate::engine::Project;
use crate::util;
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

/// 一层层推下去最多走这么多步，免得互相引用时转圈。
const DEPTH: usize = 12;

macro_rules! re {
    ($name:ident, $re:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).unwrap());
    };
}

#[derive(Debug, Clone, PartialEq)]
pub struct Type {
    pub name: String,
    pub args: Vec<Type>,
}

/// 点号前面的东西是什么。
#[derive(Debug, Clone)]
enum Value {
    /// 某个类型的实例，以及类型名写在哪个文件里（靠那里的导入区分重名的类）。
    Instance(Type, Arc<Source>),
    /// 类本身：静态成员、枚举常量。
    Class(Class),
    /// 模块或包：里面的顶层定义。
    Module(Vec<PathBuf>),
}

#[derive(Debug, Clone)]
struct Class {
    source: Arc<Source>,
    symbol: Symbol,
}

/// 一个源文件：去掉注释与字符串内容后的各行。
#[derive(Debug)]
pub struct Source {
    path: PathBuf,
    lang: Lang,
    lines: Vec<String>,
    symbols: Vec<Symbol>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    pub name: String,
    pub kind: Kind,
    /// 0 起。
    pub line: u32,
    pub column: u32,
    pub path: PathBuf,
    /// 声明的写法，供补全列表显示。
    pub detail: String,
    pub owner: String,
}

/// 与类型无关、元素类型就是泛型参数的容器方法。
const ELEMENT: [&str; 22] = ["get", "next", "orElse", "orElseThrow", "orElseGet", "getFirst", "getLast", "removeFirst", "removeLast", "poll", "peek", "pop", "first", "last", "at", "find", "shift", "unwrap", "expect", "unwrap_or_default", "firstOrNull", "single"];
/// 过滤、排序之后还是同一种元素。
const SAME: [&str; 21] = ["stream", "parallelStream", "filter", "sorted", "distinct", "limit", "skip", "peek", "iterator", "iter", "into_iter", "iter_mut", "reversed", "reverse", "slice", "sort", "concat", "toList", "clone", "cloned", "findFirst"];
/// 使用时可以当作里面那个类型的包装。
const WRAPPERS: [&str; 15] = ["Arc", "Rc", "Box", "RefCell", "Mutex", "Ref", "RefMut", "Cow", "Pin", "ObjectProvider", "Provider", "Lazy", "Readonly", "Required", "Partial"];

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

impl Type {
    fn plain(name: &str) -> Self {
        Self { name: name.into(), args: vec![] }
    }

    /// 认得出的写法：`a.b.Order<Item>`、`Order[]`、`&'a mut Order`、`*Order`、`Order | null`、`Optional["Order"]`。
    pub fn parse(text: &str) -> Option<Self> {
        let mut s = text.trim().trim_matches(['"', '\'']);
        loop {
            let t = s.trim_start_matches(['&', '*', '?', '(']).trim_start();
            let t = ["final ", "const ", "mut ", "readonly ", "dyn ", "impl ", "var ", "val "].iter().fold(t, |t, k| t.strip_prefix(k).unwrap_or(t).trim_start());
            let t = match t.strip_prefix('\'') {
                // Rust 的生命周期。
                Some(r) => r.trim_start_matches(is_word).trim_start(),
                None => t,
            };
            if t == s {
                break;
            }
            s = t;
        }
        // Go 的切片：[]Order；字典取值的类型。
        if let Some(r) = s.strip_prefix('[') {
            let (_, rest) = r.split_once(']')?;
            return Some(Self { name: "[]".into(), args: vec![Self::parse(rest)?] });
        }
        if let Some(r) = s.strip_prefix("map[") {
            return Some(Self { name: "map".into(), args: vec![Self::parse(r.split_once(']')?.1)?] });
        }
        // 联合类型取第一个有意义的。
        let end = top_level(s, |c| c == '|' || c == ',' || c == ')' || c == '=' || c == ';' || c == '{');
        let (first, rest) = s.split_at(end);
        if matches!(first.trim(), "null" | "undefined" | "None") {
            return Self::parse(rest.strip_prefix('|')?);
        }
        let s = first.trim();
        let name_end = s.find(|c: char| !is_word(c) && c != '.' && c != ':').unwrap_or(s.len());
        let name = s[..name_end].trim_end_matches([':', '.']).rsplit(['.', ':']).next()?.to_string();
        if name.is_empty() || name.starts_with(|c: char| c.is_numeric()) {
            return None;
        }
        let mut t = Self { name, args: vec![] };
        let mut rest = s[name_end..].trim_start();
        let open_square = rest.starts_with('[');
        if let Some(open @ ('<' | '[')) = rest.chars().next() {
            let close = if open == '<' { '>' } else { ']' };
            let inner_end = matching(rest, open, close)?;
            let inner = &rest[1..inner_end];
            if !inner.trim().is_empty() {
                let mut from = 0;
                while from <= inner.len() {
                    let n = top_level(&inner[from..], |c| c == ',');
                    t.args.extend(Self::parse(&inner[from..from + n]));
                    from += n + 1;
                }
                rest = rest[inner_end + 1..].trim_start();
            }
        }
        // Python 的 Optional[X] 直接当 X 用；Java 的 Optional<X> 要取出来才行。
        if open_square && t.name == "Optional" && t.args.len() == 1 {
            t = t.args.remove(0);
        }
        while rest.starts_with("[]") {
            t = Self { name: "[]".into(), args: vec![t] };
            rest = rest[2..].trim_start();
        }
        Some(t)
    }

    /// 剥掉智能指针一类的包装。
    fn inner(&self) -> &Self {
        match &self.args[..] {
            [a] if WRAPPERS.contains(&self.name.as_str()) => a.inner(),
            _ => self,
        }
    }
    fn element(&self) -> Option<Self> {
        self.args.last().cloned()
    }
}

/// 括号之外第一个满足条件的字符在哪里。
fn top_level(s: &str, f: impl Fn(char) -> bool) -> usize {
    let mut depth = 0i32;
    let mut prev = ' ';
    for (i, c) in s.char_indices() {
        match c {
            '(' | '[' | '<' => depth += 1,
            // `=>`、`->` 里的不是括号。
            '>' if matches!(prev, '=' | '-') => {}
            ')' | ']' | '>' if depth > 0 => depth -= 1,
            _ if depth == 0 && f(c) => return i,
            _ => {}
        }
        prev = c;
    }
    s.len()
}
/// 与开头的括号配对的位置。
fn matching(s: &str, open: char, close: char) -> Option<usize> {
    let mut depth = 0;
    for (i, c) in s.char_indices() {
        if c == open {
            depth += 1;
        } else if c == close {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

/// 链条上的一节：`find(x)[0]` → 名字 find，有调用，有下标。
#[derive(Debug, Clone, PartialEq)]
struct Link {
    name: String,
    call: bool,
    index: bool,
    /// 前面有 new。
    new: bool,
    generic: Option<String>,
}

/// 光标前面那个表达式从哪里开始：`x = a.b(c)[0]` → `a.b(c)[0]`。`text` 不含末尾的点号。
fn receiver(text: &str) -> &str {
    let c: Vec<(usize, char)> = text.char_indices().collect();
    let mut i = c.len();
    let mut start = text.len();
    while i > 0 {
        let ch = c[i - 1].1;
        match ch {
            ')' | ']' => {
                let (open, close) = if ch == ')' { ('(', ')') } else { ('[', ']') };
                let mut depth = 0;
                let mut j = i;
                while j > 0 {
                    j -= 1;
                    if c[j].1 == close {
                        depth += 1;
                    } else if c[j].1 == open {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                }
                if depth != 0 {
                    break;
                }
                i = j;
                start = c[i].0;
                // 数组字面量、括起来的表达式：前面不是名字就到头了。
                if i == 0 || !(is_word(c[i - 1].1) || matches!(c[i - 1].1, ')' | ']' | '>' | '!')) {
                    break;
                }
            }
            '>' if i > 1 && c[i - 2].1 != '-' => {
                // 泛型参数：find<Order>(…)
                let mut depth = 0;
                let mut j = i;
                while j > 0 {
                    j -= 1;
                    match c[j].1 {
                        '>' => depth += 1,
                        '<' => depth -= 1,
                        x if is_word(x) || " ,.[]?".contains(x) => {}
                        _ => return &text[start..],
                    }
                    if depth == 0 {
                        break;
                    }
                }
                i = j;
                start = c.get(i).map_or(0, |x| x.0);
            }
            x if is_word(x) => {
                while i > 0 && is_word(c[i - 1].1) {
                    i -= 1;
                }
                start = c[i].0;
                // 名字前面不是点号就到头了。
                let before = text[..start].trim_end();
                if !before.ends_with(['.', ':']) {
                    break;
                }
                i = text[..start].trim_end().chars().count();
            }
            '.' | '?' | '!' | ':' | ' ' | '\n' => i -= 1,
            _ => break,
        }
    }
    let head = text[..start].trim_end();
    if let Some(h) = head.strip_suffix("new").filter(|h| !h.ends_with(is_word)) {
        return &text[h.len()..];
    }
    &text[start..]
}

/// 转换成某个类型，等同于拿到它的一个实例。
fn cast(t: &str) -> Vec<Link> {
    vec![Link { name: t.trim().into(), call: true, index: false, new: true, generic: None }]
}

fn links(expr: &str) -> Vec<Link> {
    let mut s = expr.trim();
    s = s.strip_prefix("await ").unwrap_or(s).trim_start();
    // `(a as B).c`、`(await f()).c`：看括号里面。
    while s.starts_with('(') {
        let Some(e) = matching(s, '(', ')') else { return vec![] };
        let (head, rest) = (s[1..e].trim(), s[e + 1..].trim_start());
        // 强制转换：(Order) x
        if rest.starts_with(|c: char| is_word(c) || c == '(') {
            return cast(head);
        }
        let mut v = match head.rsplit_once(" as ") {
            Some((_, t)) => cast(t),
            None => links(head),
        };
        v.extend(links(rest.trim_start_matches(['.', '?', '!'])));
        return v;
    }
    if let Some((_, t)) = s.rsplit_once(" as ") {
        return cast(t);
    }
    let mut out: Vec<Link> = vec![];
    let mut new = false;
    if let Some(r) = s.strip_prefix("new ") {
        (s, new) = (r.trim_start(), true);
    }
    while !s.is_empty() {
        s = s.trim_start_matches(['.', '?', '!', ':', ' ', '\n', '&', '*']);
        let end = s.find(|c: char| !is_word(c)).unwrap_or(s.len());
        if end == 0 {
            break;
        }
        let mut l = Link { name: s[..end].into(), call: false, index: false, new: std::mem::take(&mut new), generic: None };
        s = s[end..].trim_start();
        if let Some(r) = s.strip_prefix("::<") {
            s = &s[s.len() - r.len() - 1..];
        }
        if s.starts_with('<') {
            let Some(e) = matching(s, '<', '>') else { break };
            l.generic = Some(s[1..e].into());
            s = s[e + 1..].trim_start();
        }
        while let Some(o @ ('(' | '[' | '{')) = s.chars().next() {
            let Some(e) = matching(s, o, match o { '(' => ')', '[' => ']', _ => '}' }) else { return out };
            if o == '[' {
                l.index = true;
            } else {
                l.call = true;
            }
            s = s[e + 1..].trim_start();
            s = s.trim_start_matches('?').trim_start_matches(".await");
        }
        s = s.strip_prefix('!').unwrap_or(s);
        out.push(l);
    }
    out
}

pub struct Resolver {
    index: Arc<HashMap<PathBuf, Entry>>,
    file: Arc<Source>,
}

impl Source {
    pub fn new(path: PathBuf, lang: Lang, text: &str) -> Self {
        let mut block = false;
        // Python 里还没定义的类型写在引号里，不能当字符串去掉。
        re!(QUOTED, r#"(['"])([A-Z]\w*)(['"])"#);
        let unquote = |l: &str| if lang == Lang::Python && (l.contains("->") || l.contains(": ")) { QUOTED.replace_all(l, " $2 ").into_owned() } else { l.to_string() };
        let lines = text.lines().map(|l| if l.len() > 2000 { String::new() } else { symbols::blank(&unquote(l), lang, &mut block) }).collect();
        Self { path, lang, lines, symbols: symbols::parse(text, lang) }
    }
    fn read(path: &Path) -> Option<Self> {
        let lang = Lang::of(path)?;
        Some(Self::new(path.into(), lang, &util::to_lf(&util::decode_text(&std::fs::read(path).ok()?).text)))
    }
    /// 一处声明，参数写成几行时接到一起。
    fn declaration(&self, line: usize) -> String {
        let mut s = String::new();
        for l in self.lines.iter().skip(line).take(12) {
            s.push_str(if s.is_empty() { l } else { l.trim_start() });
            let open = s.matches('(').count();
            if open <= s.matches(')').count() {
                break;
            }
            s.push(' ');
        }
        s
    }
    /// 一行所在的类、函数，由内到外。
    fn enclosing(&self, line: usize) -> Vec<&Symbol> {
        let indent = |l: &str| l.len() - l.trim_start().len();
        let mut limit = usize::MAX;
        let mut out = vec![];
        for s in self.symbols.iter().rev().filter(|s| s.line as usize <= line) {
            let holds = matches!(s.kind, Kind::Function | Kind::Method) || s.kind.is_type();
            let Some(l) = self.lines.get(s.line as usize) else { continue };
            // 缩进更浅的才可能包着它；定义自己那一行算在里面。
            let here = self.lines[s.line as usize + 1..=line.max(s.line as usize)].iter().filter(|x| !x.trim().is_empty() && !x.trim_start().starts_with(['}', ')'])).map(|x| indent(x)).min();
            if holds && indent(l) < limit && here.is_none_or(|h| h > indent(l)) {
                limit = indent(l);
                out.push(s);
            }
        }
        out
    }
    /// 类的内容：到缩进回到类自己那一层为止。
    fn body(&self, class: &Symbol) -> std::ops::Range<usize> {
        let start = class.line as usize;
        let indent = |l: &str| l.len() - l.trim_start().len();
        let base = self.lines.get(start).map_or(0, |l| indent(l));
        let mut end = start + 1;
        while end < self.lines.len() {
            let l = &self.lines[end];
            let t = l.trim();
            // 左花括号可以另起一行；多行的参数、注解里的右括号也不算结束。
            if !t.is_empty() && indent(l) <= base && !t.starts_with(['{', ')', '#']) {
                break;
            }
            end += 1;
        }
        start..end
    }
}

re!(JAVA_VAR, r"(?:^|[(,;{]|\bfor\s*\(|\btry\s*\(|\bfinal\s|\bstatic\s|\bprivate\s|\bprotected\s|\bpublic\s|\bvolatile\s|\breadonly\s|\binstanceof\s|\)\s|@\w+\s)\s*(?:final\s+)?((?:[\w$]+\.)*[A-Z_$a-z][\w$]*(?:<[^=;()]*>)?(?:\[\])*)\s+([\w$]+)\s*(?:[=;,:)]|$|->)");
re!(COLON_VAR, r"(?:^|[(,{;<|]|\b(?:const|let|var|val|mut|private|public|protected|readonly|static|declare|override|lateinit|open|for)\s)\s*(?:\.\.\.)?(#?[\w$]+)[?!]?\s*:\s*([^=;]+)");
re!(ASSIGN, r"(?:^|[(,;{]|\b(?:const|let|var|val|mut|auto|private|public|protected|readonly|static|override|this\.|self\.)\s*)\s*(#?[\w$]+)\s*(?::=|=)\s*([^=].*)$");
re!(GO_VAR, r"(?:^\s*|[(,]\s*|\bvar\s+)(\w+)\s+(\*?(?:\[\])?\*?(?:\w+\.)?\w+|map\[\w+\]\*?\w+)\s*(?:[,)=`{]|$)");
re!(LAMBDA, r"([\w$]+)\s*\)?\s*(?:->|=>)");
// 一次接住几个返回值，第一个才是要的：`s, err := store.New()`。
re!(GO_MULTI, r"^\s*(?:(?:if|for|switch)\s+)?(\w+)(?:\s*,\s*\w+)*\s*:?=\s*([^=].*)$");
// 逐个取元素：`for x in xs`、`for (const x of xs)`、`for _, x := range xs`。
re!(EACH, r"\bfor\s*\(?\s*(?:(?:const|let|var|val|mut|await)\s+)?(?:\w+\s*,\s*)?&?([\w$]+)\s*(?:\bin\b|\bof\b|:?=\s*range\b)\s*(.+)$");

/// 赋值右边、参数声明里这些词不是类型。
const NOT_TYPES: [&str; 24] = ["return", "new", "throw", "else", "case", "package", "import", "goto", "in", "of", "is", "as", "await", "yield", "instanceof", "extends", "implements", "const", "let", "var", "val", "if", "while", "delete"];

#[derive(Debug)]
struct Declared {
    line: usize,
    column: usize,
    type_: Option<Type>,
    init: Option<String>,
    /// 是 `init` 里的元素。
    each: bool,
}

impl Declared {
    fn informative(&self) -> bool {
        self.type_.is_some() || self.init.is_some()
    }
}

/// 一行里有没有声明 `name`；`column` 为名字的字节位置。
fn declared_in(line: &str, name: &str, lang: Lang, n: usize) -> Option<Declared> {
    if !line.contains(name) {
        return None;
    }
    let init = || ASSIGN.captures_iter(line).find(|c| &c[1] == name).map(|c| c[2].trim().trim_end_matches([';', '{']).trim().to_string());
    let column = |i: usize| line[..i].encode_utf16().count();
    if matches!(lang, Lang::Java) {
        // 几个声明挤在一行（参数列表）时逐个看，匹配之间可以共用逗号。
        let mut at = 0;
        while let Some(c) = JAVA_VAR.captures_at(line, at) {
            let (t, v) = (c.get(1)?, c.get(2)?);
            if v.as_str() == name && (t.as_str() == "var" || !NOT_TYPES.contains(&t.as_str())) {
                let type_ = if t.as_str() == "var" { None } else { Type::parse(t.as_str()) };
                return Some(Declared { line: n, column: column(v.start()), init: init(), type_, each: false });
            }
            at = v.end();
        }
        return None;
    }
    if let Some(c) = EACH.captures(line).filter(|c| &c[1] == name) {
        let list = c[2].trim().trim_end_matches(['{', ':']).trim();
        // `for (const x of xs) {` 末尾的括号属于 for。
        let list = if list.matches(')').count() > list.matches('(').count() { list.strip_suffix(')').unwrap_or(list) } else { list };
        return Some(Declared { line: n, column: column(c.get(1)?.start()), type_: None, init: Some(list.to_string()), each: true });
    }
    if lang == Lang::Go {
        if let Some(c) = GO_MULTI.captures(line).filter(|c| &c[1] == name) {
            return Some(Declared { line: n, column: column(c.get(1)?.start()), type_: None, init: Some(c[2].trim().trim_end_matches(['{', ' ']).to_string()), each: false });
        }
        for c in GO_VAR.captures_iter(line) {
            if &c[1] == name && !["func", "return", "type", "package", "go", "defer", "case", "range"].contains(&name) && !["struct", "interface", "range"].contains(&&c[2]) {
                return Some(Declared { line: n, column: column(c.get(1)?.start()), type_: Type::parse(&c[2]), init: None, each: false });
            }
        }
    } else {
        for c in COLON_VAR.captures_iter(line) {
            if c[1].trim_start_matches('#') == name.trim_start_matches('#') {
                let t = c[2].trim();
                // 对象字面量里的 `a: 1` 不是声明。
                let end = top_level(t, |c| matches!(c, ',' | ')' | '}' | '='));
                return Some(Declared { line: n, column: column(c.get(1)?.start()), type_: Type::parse(&t[..end]), init: init(), each: false });
            }
        }
    }
    let c = ASSIGN.captures_iter(line).find(|c| &c[1] == name)?;
    Some(Declared { line: n, column: column(c.get(1)?.start()), type_: None, init: init(), each: false })
}

impl Resolver {
    /// `text` 为编辑器里现在的内容，可能还没保存。
    pub fn new(project: &Project, path: PathBuf, text: &str) -> Option<Self> {
        let lang = Lang::of(&path).filter(|l| !matches!(l, Lang::Markdown | Lang::Mapper | Lang::C))?;
        Some(Self { index: symbols::all(project), file: Arc::new(Source::new(path, lang, &util::to_lf(text))) })
    }

    /// 光标前到上一个点号为止的表达式；链式调用换行写时接上前面几行。
    fn before(&self, line: usize, column: usize) -> Option<String> {
        let cur = self.file.lines.get(line)?;
        let cut: usize = cur.char_indices().scan(0, |n, (i, c)| { let at = *n; *n += c.len_utf16(); Some((at, i)) }).find(|x| x.0 >= column).map_or(cur.len(), |x| x.1);
        let mut s = cur[..cut].trim_end_matches(is_word).trim_end().to_string();
        let mut n = line;
        while n > 0 && line - n < 20 && (s.trim_start().starts_with(['.', '?']) || s.trim().is_empty() && line != n) {
            n -= 1;
            s = format!("{}{}", self.file.lines[n].trim_end(), s.trim_start());
        }
        let s = ["?.", "!!.", "::", "."].iter().find_map(|d| s.strip_suffix(d))?.trim_end().to_string();
        Some(receiver(&s).to_string()).filter(|r| !r.is_empty())
    }

    /// 光标处名字的定义。`Some(vec![])` 表示知道是什么类型，但里面没有这个成员。
    pub fn definition(&self, name: &str, line: usize, column: usize) -> Option<Vec<Member>> {
        match self.before(line, column) {
            Some(expr) => {
                let v = self.value(&self.file, &expr, line, 0)?;
                let hit = self.member(&v, name, 0);
                Some(hit.map(|m| m.0).into_iter().collect())
            }
            None => self.plain(name, line).map(|m| vec![m]),
        }
    }

    /// 没有点号的名字：局部变量、参数，所在的类的成员，本文件与导入的定义。
    fn plain(&self, name: &str, line: usize) -> Option<Member> {
        let src = &self.file;
        let outer = src.enclosing(line);
        // 名字后面跟着括号的是方法调用，不会是局部变量。
        if let Some(f) = outer.iter().find(|s| matches!(s.kind, Kind::Function | Kind::Method)) {
            if let Some(d) = self.local(src, name, line, f.line as usize) {
                return Some(self.at(src, name, Kind::Field, d.line, d.column, &f.name));
            }
        }
        for c in outer.iter().filter(|s| s.kind.is_type()) {
            let class = Class { source: src.clone(), symbol: (*c).clone() };
            if let Some(m) = self.find(&class, name, 0) {
                return Some(m.0);
            }
        }
        if let Some(s) = src.symbols.iter().find(|s| s.name == name && s.container.is_none()) {
            return Some(self.at(src, name, s.kind, s.line as usize, s.column as usize, ""));
        }
        let c = self.imported(src, name)?;
        Some(self.at(&c.source, name, c.symbol.kind, c.symbol.line as usize, c.symbol.column as usize, ""))
    }

    /// 点号后面可以写什么。None 表示推不出来，或者光标前没有点号。
    pub fn complete(&self, line: usize, column: usize) -> Option<Vec<Member>> {
        let expr = self.before(line, column)?;
        let v = self.value(&self.file, &expr, line, 0)?;
        let own = links(&expr).first().is_some_and(|l| matches!(l.name.as_str(), "this" | "self" | "super")) && links(&expr).len() == 1;
        let mut out = vec![];
        let mut seen = HashSet::new();
        self.collect(&v, own, 0, &mut |m| {
            if seen.insert(m.name.clone()) {
                out.push(m);
            }
        });
        Some(out)
    }

    fn at(&self, src: &Source, name: &str, kind: Kind, line: usize, column: usize, owner: &str) -> Member {
        let mut detail = src.declaration(line).trim().trim_end_matches(['{', ' ', ':', ',']).to_string();
        if let Some((i, _)) = detail.char_indices().nth(160) {
            detail.truncate(i);
            detail.push('…');
        }
        Member { name: name.into(), kind, line: line as u32, column: column as u32, path: src.path.clone(), detail, owner: owner.into() }
    }

    fn open(&self, path: &Path) -> Option<Arc<Source>> {
        if path == self.file.path { Some(self.file.clone()) } else { Source::read(path).map(Arc::new) }
    }

    // ── 找类 ──

    /// `src` 里写的类型名指的是哪个类。
    fn class(&self, src: &Source, name: &str) -> Option<Class> {
        self.imported(src, name).filter(|c| c.symbol.kind.is_type())
    }

    /// 重名时靠导入、所在目录区分。
    fn imported(&self, src: &Source, name: &str) -> Option<Class> {
        let mut best: Option<(i32, &PathBuf, &Symbol)> = None;
        let import = src.lines.iter().take(400).find(|l| {
            let t = l.trim_start();
            (t.starts_with("import") || t.starts_with("from") || t.starts_with("use ") || t.starts_with("pub use ") || t.starts_with("} from") || t.contains("require(")) && t.split(|c: char| !is_word(c)).any(|w| w == name)
        });
        // 字符串内容已经去掉，JS 的路径要从原文取。
        let parts: Vec<String> = match (src.lang, import) {
            (Lang::Script, Some(_)) => self.script_import(src, name).into_iter().collect(),
            (_, Some(l)) => {
                let l = l.trim().trim_end_matches(';');
                // 只看从哪里导入，不看还导入了什么。
                let l = l.split('{').next().unwrap_or(l);
                let l = if l.starts_with("from") { l.split(" import").next().unwrap_or(l) } else { l };
                let words: Vec<&str> = l.split(|c: char| !is_word(c)).filter(|w| !w.is_empty() && !["import", "from", "use", "pub", "static", "as", "crate", "self", "super", name].contains(w)).collect();
                vec![words.join("/")]
            }
            _ => vec![],
        };
        let dir = src.path.parent();
        for (path, (_, _, list)) in self.index.iter() {
            if Lang::of(path) != Some(src.lang) && !(matches!(src.lang, Lang::Java | Lang::Kotlin) && matches!(Lang::of(path), Some(Lang::Java | Lang::Kotlin))) {
                continue;
            }
            for s in list.iter().filter(|s| s.name == name && (s.kind.is_type() || s.container.is_none())) {
                let p = path.to_string_lossy().replace('\\', "/");
                let mut score = if s.kind.is_type() { 10 } else { 0 };
                if *path == src.path {
                    score += 100;
                }
                if parts.iter().any(|x| !x.is_empty() && (p.contains(&format!("{x}/")) || p.contains(&format!("{x}.")))) {
                    score += 80;
                }
                if path.parent() == dir {
                    score += 40;
                }
                score += path.components().zip(src.path.components()).take_while(|(a, b)| a == b).count().min(20) as i32;
                if best.as_ref().is_none_or(|b| score > b.0 || score == b.0 && path < b.1) {
                    best = Some((score, path, s));
                }
            }
        }
        // 编辑器里的内容可能比索引新。
        if let Some(s) = src.symbols.iter().find(|s| s.name == name && (s.kind.is_type() || s.container.is_none())) {
            return Some(Class { source: self.open(&src.path)?, symbol: s.clone() });
        }
        let (_, path, s) = best?;
        Some(Class { source: self.open(path)?, symbol: s.clone() })
    }

    /// `import { A as name } from './b'` 里的路径，去掉相对前缀。
    fn script_import(&self, src: &Source, name: &str) -> Option<String> {
        let text = util::decode_text(&std::fs::read(&src.path).ok()?).text;
        re!(FROM, r#"(?s)\bimport\s+([^;'"]*?)\s*from\s*['"]([^'"]+)['"]|(?:const|let|var)\s+([^=;]+?)\s*=\s*require\(\s*['"]([^'"]+)['"]"#);
        let c = FROM.captures_iter(&text).find(|c| c.get(1).or(c.get(3)).is_some_and(|m| m.as_str().split(|c: char| !is_word(c)).any(|w| w == name)))?;
        let p = c.get(2).or(c.get(4))?.as_str();
        // 别名（@/a/b）与相对路径都只留后面确定的部分。
        let p = p.trim_start_matches("@/").trim_start_matches("~/");
        let p = p.rsplit_once("../").map_or(p, |x| x.1).trim_start_matches("./");
        Some(p.trim_end_matches(".js").trim_end_matches(".ts").trim_end_matches(".tsx").to_string())
    }

    // ── 找成员 ──

    /// 类里的成员与它的类型来源。
    fn find(&self, class: &Class, name: &str, depth: usize) -> Option<(Member, Arc<Source>)> {
        if depth > DEPTH {
            return None;
        }
        let mut hit = None;
        self.own(class, &mut |m, src| {
            if m.name == name && hit.is_none() {
                hit = Some((m, src));
            }
        });
        if hit.is_some() {
            return hit;
        }
        // Lombok 生成的取值、赋值方法，记录类的取值方法。
        if class.source.lang == Lang::Java {
            let field = ["get", "set", "is"].iter().find_map(|p| name.strip_prefix(p)).filter(|f| f.starts_with(|c: char| c.is_uppercase()));
            if let Some(f) = field {
                let f = f[..1].to_lowercase() + &f[1..];
                self.own(class, &mut |m, src| {
                    if m.name == f && m.kind == Kind::Field && hit.is_none() {
                        hit = Some((m, src));
                    }
                });
                if hit.is_some() {
                    return hit;
                }
            }
        }
        self.supers(class).into_iter().find_map(|c| self.find(&c, name, depth + 1))
    }

    /// 父类与接口。
    fn supers(&self, class: &Class) -> Vec<Class> {
        let src = &class.source;
        let mut head = src.declaration(class.symbol.line as usize);
        for l in src.lines.iter().skip(class.symbol.line as usize + 1).take(4) {
            if head.contains('{') || head.trim_end().ends_with(':') {
                break;
            }
            head.push(' ');
            head.push_str(l.trim());
        }
        let after = head.find(&class.symbol.name).map_or("", |i| &head[i + class.symbol.name.len()..]);
        let mut names: Vec<String> = vec![];
        match src.lang {
            Lang::Java | Lang::Script => {
                let body = after.split('{').next().unwrap_or_default();
                for part in re_split(body) {
                    names.extend(Type::parse(&part).map(|t| t.name));
                }
            }
            Lang::Kotlin => {
                let close = if after.trim_start().starts_with('(') { matching(after.trim_start(), '(', ')').map_or(after, |e| &after.trim_start()[e + 1..]) } else { after };
                let list = close.split('{').next().unwrap_or_default().trim_start().trim_start_matches(':');
                names.extend(split_top(list).iter().filter_map(|t| Type::parse(t)).map(|t| t.name));
            }
            Lang::Python => {
                if let Some(e) = after.trim_start().starts_with('(').then(|| matching(after.trim_start(), '(', ')')).flatten() {
                    names.extend(split_top(&after.trim_start()[1..e]).iter().filter(|t| !t.contains('=')).filter_map(|t| Type::parse(t)).map(|t| t.name));
                }
            }
            // 嵌入的结构体：只写类型的那几行。
            Lang::Go => {
                re!(EMBED, r"^\s+\*?(?:\w+\.)?([A-Z]\w*)\s*(?:`.*)?$");
                names.extend(src.lines[src.body(&class.symbol)].iter().filter_map(|l| EMBED.captures(l)).map(|c| c[1].to_string()));
            }
            _ => {}
        }
        names.into_iter().filter(|n| *n != class.symbol.name).filter_map(|n| self.class(src, &n)).collect()
    }

    /// 类自己写的成员。
    fn own(&self, class: &Class, f: &mut dyn FnMut(Member, Arc<Source>)) {
        let (src, name) = (&class.source, class.symbol.name.as_str());
        let body = src.body(&class.symbol);
        for s in src.symbols.iter().filter(|s| s.container.as_deref() == Some(name) && (body.contains(&(s.line as usize)) || matches!(src.lang, Lang::Go | Lang::Rust))) {
            // 构造方法不能用点号调用。
            if s.name != name && !matches!(s.name.as_str(), "constructor" | "__init__") {
                f(self.at(src, &s.name, s.kind, s.line as usize, s.column as usize, name), src.clone());
            }
        }
        // Go 的方法、Rust 的 impl 可以写在别的文件里。
        if matches!(src.lang, Lang::Go | Lang::Rust) {
            for (path, (_, _, list)) in self.index.iter() {
                let near = *path != src.path && Lang::of(path) == Some(src.lang) && (src.lang == Lang::Rust || path.parent() == src.path.parent());
                if near && list.iter().any(|s| s.container.as_deref() == Some(name)) {
                    let Some(other) = self.open(path) else { continue };
                    for s in list.iter().filter(|s| s.container.as_deref() == Some(name)) {
                        f(self.at(&other, &s.name, s.kind, s.line as usize, s.column as usize, name), other.clone());
                    }
                }
            }
        }
        self.fields(class, body, f);
    }

    /// 按名字索引里没有的：不带修饰符的字段、接口的属性、结构体的字段、构造参数、枚举常量。
    fn fields(&self, class: &Class, body: std::ops::Range<usize>, f: &mut dyn FnMut(Member, Arc<Source>)) {
        re!(JAVA_FIELD, r"^\s*(?:@\w+(?:\([^)]*\))?\s+)*(?:(?:public|protected|private|static|final|volatile|transient)\s+)*[\w.]+(?:<[^()=;]*>)?(?:\[\])*\s+(\w+)\s*(?:=|;)");
        re!(PARAM, r"(?:^|[(,])\s*(?:@\w+(?:\([^)]*\))?\s*)*[\w.]+(?:<[^()]*>)?(?:\[\])*(?:\.\.\.)?\s+(\w+)\s*(?:$|[,)])");
        re!(KOTLIN_PARAM, r"(?:val|var)\s+(\w+)\s*:");
        re!(KOTLIN_FIELD, r"^\s*(?:@\w+\s+)*(?:(?:private|public|protected|internal|override|open|abstract|lateinit|const)\s+)*va[lr]\s+(\w+)");
        re!(SCRIPT_FIELD, r"^\s*(?:(?:public|private|protected|static|readonly|declare|override|abstract|accessor)\s+)*(#?[\w$]+)[?!]?\s*(?::|=|\()");
        re!(SCRIPT_PARAM, r"(?:public|private|protected|readonly)\s+(?:readonly\s+)?([\w$]+)\??\s*:");
        re!(PYTHON_SELF, r"\bself\.(\w+)\s*(?::[^=]+)?=[^=]");
        re!(PYTHON_FIELD, r"^\s*(\w+)\s*(?::|=[^=])");
        re!(GO_FIELD, r"^\s+(\w+)\s+[*\[\]\w.]");
        re!(RUST_FIELD, r"^\s+(?:pub(?:\([^)]*\))?\s+)?(\w+)\s*:");
        re!(CONSTANT, r"^\s*([A-Z][A-Z0-9_]*)\s*(?:[(,;{]|$)");
        re!(ENUM_CASE, r"^\s*(\w+)\s*(?:[(,={]|$)");
        let (src, name) = (&class.source, class.symbol.name.as_str());
        let start = body.start;
        let indent = |l: &str| l.len() - l.trim_start().len();
        // 类内容的缩进：只看最外一层，方法里面的不算。
        let inner = src.lines[body.clone()].iter().skip(1).filter(|l| !l.trim().is_empty() && !l.trim().starts_with(['{', '}', ')'])).map(|l| indent(l)).filter(|i| *i > indent(&src.lines[start])).min();
        let mut put = |m: &str, line: usize, at: usize, kind: Kind| {
            let column = src.lines[line][..at].encode_utf16().count();
            f(self.at(src, m, kind, line, column, name), src.clone());
        };
        // 写在类头里的参数就是字段。
        let header = match src.lang {
            Lang::Java if class.symbol.kind == Kind::Record => Some(&*PARAM),
            Lang::Kotlin => Some(&*KOTLIN_PARAM),
            _ => None,
        };
        let head = src.declaration(start);
        if let (Some(re), Some(open)) = (header, head.find('(')) {
            let list = &head[open..matching(&head[open..], '(', ')').map_or(head.len(), |e| open + e + 1)];
            let mut from = 0;
            while let Some(m) = re.captures_at(list, from).and_then(|c| c.get(1)) {
                if let Some((n, at)) = (start..body.end.min(start + 12)).find_map(|n| Some((n, word(&src.lines[n], m.as_str())?))) {
                    put(m.as_str(), n, at, Kind::Field);
                }
                from = m.end();
            }
        }
        // 写成一行的枚举：enum State { OPEN, CLOSED }
        if class.symbol.kind == Kind::Enum {
            let l = src.lines[start].as_str();
            if let Some(open) = l.find('{') {
                let list = l[open + 1..].split([';', '}']).next().unwrap_or_default();
                for part in split_top(list) {
                    if let Some(c) = ENUM_CASE.captures(&part).map(|c| c[1].to_string()) {
                        if let Some(at) = word(&l[open..], &c) {
                            put(&c, start, open + at, Kind::Constant);
                        }
                    }
                }
            }
        }
        for n in body.clone().skip(1) {
            let l = src.lines[n].as_str();
            let hit = |re: &Regex| re.captures(l).and_then(|c| c.get(1)).map(|m| (m.as_str(), m.start(), m.end()));
            if src.lang == Lang::Python {
                if let Some((m, at, _)) = hit(&PYTHON_SELF) {
                    put(m, n, at, Kind::Field);
                    continue;
                }
            }
            // 更深的都是方法内容。
            if Some(indent(l)) != inner {
                continue;
            }
            let first = l.trim_start().split(|c: char| !is_word(c)).next().unwrap_or_default();
            if NOT_TYPES.contains(&first) || ["for", "try", "switch", "do", "catch", "def", "class", "pass", "async"].contains(&first) {
                continue;
            }
            let simple = match src.lang {
                Lang::Java if class.symbol.kind == Kind::Enum => {
                    // 一行可以写几个常量。
                    let constants: Vec<String> = split_top(l.trim().trim_end_matches(['}', ';'])).iter().filter_map(|p| Some(CONSTANT.captures(p)?[1].to_string())).collect();
                    for c in &constants {
                        if let Some(at) = word(l, c) {
                            put(c, n, at, Kind::Constant);
                        }
                    }
                    if constants.is_empty() { hit(&JAVA_FIELD).map(|m| (m, Kind::Field)) } else { None }
                }
                Lang::Java => hit(&JAVA_FIELD).map(|m| (m, Kind::Field)),
                Lang::Kotlin => hit(&KOTLIN_FIELD).map(|m| (m, Kind::Field)),
                Lang::Script if first == "constructor" => {
                    let text = src.declaration(n);
                    for c in SCRIPT_PARAM.captures_iter(&text) {
                        if let Some((k, at)) = (n..src.lines.len().min(n + 12)).find_map(|k| Some((k, word(&src.lines[k], &c[1])?))) {
                            put(&c[1], k, at, Kind::Field);
                        }
                    }
                    None
                }
                Lang::Script if class.symbol.kind == Kind::Enum => hit(&ENUM_CASE).map(|m| (m, Kind::Constant)),
                Lang::Script => hit(&SCRIPT_FIELD).map(|m| (m, if l[m.2..].trim_start_matches('?').trim_start().starts_with('(') { Kind::Method } else { Kind::Field })),
                Lang::Python => hit(&PYTHON_FIELD).map(|m| (m, Kind::Field)),
                Lang::Go if class.symbol.kind == Kind::Struct => hit(&GO_FIELD).map(|m| (m, Kind::Field)),
                Lang::Rust if class.symbol.kind == Kind::Struct => hit(&RUST_FIELD).map(|m| (m, Kind::Field)),
                Lang::Rust if class.symbol.kind == Kind::Enum => hit(&ENUM_CASE).map(|m| (m, Kind::Constant)),
                _ => None,
            };
            if let Some(((m, at, _), kind)) = simple {
                put(m, n, at, kind);
            }
        }
    }

    fn member(&self, v: &Value, name: &str, depth: usize) -> Option<(Member, Arc<Source>)> {
        match v {
            Value::Instance(t, src) => self.find(&self.class(src, &t.inner().name)?, name, depth),
            Value::Class(c) => self.find(c, name, depth),
            Value::Module(files) => files.iter().find_map(|p| {
                let src = self.open(p)?;
                let s = src.symbols.iter().find(|s| s.name == name && s.container.is_none())?;
                Some((self.at(&src, name, s.kind, s.line as usize, s.column as usize, ""), src.clone()))
            }),
        }
    }

    /// `own`：在类自己里面，私有成员也列。
    fn collect(&self, v: &Value, own: bool, depth: usize, f: &mut dyn FnMut(Member)) {
        let class = match v {
            Value::Instance(t, src) => self.class(src, &t.inner().name),
            Value::Class(c) => Some(c.clone()),
            Value::Module(files) => {
                for src in files.iter().filter_map(|p| self.open(p)) {
                    for s in src.symbols.iter().filter(|s| s.container.is_none() && (src.lang != Lang::Go || s.name.starts_with(|c: char| c.is_uppercase()))) {
                        f(self.at(&src, &s.name, s.kind, s.line as usize, s.column as usize, ""));
                    }
                }
                None
            }
        };
        let Some(class) = class.filter(|_| depth <= DEPTH) else { return };
        let mut fields = vec![];
        let mut names = HashSet::new();
        self.own(&class, &mut |m, src| {
            let line = &src.lines[m.line as usize];
            let head = &line[..line.find(&m.name).unwrap_or(0)];
            let hidden = !own && (head.contains("private ") || m.name.starts_with('#') || src.lang == Lang::Python && m.name.starts_with("__"));
            if m.kind == Kind::Field && src.lang == Lang::Java && head.contains("private ") {
                fields.push(m.clone());
            }
            names.insert(m.name.clone());
            if !hidden {
                f(m);
            }
        });
        // Lombok：私有字段有对应的取值、赋值方法。
        if class.source.lang == Lang::Java && !own {
            let start = class.symbol.line as usize;
            let notes = class.source.lines[start.saturating_sub(8)..=start].join(" ");
            let all = notes.contains("@Data");
            for m in fields {
                let up = m.name[..1].to_uppercase() + &m.name[1..];
                let boolean = m.detail.split_whitespace().any(|w| w == "boolean");
                let mut add = |name: String| {
                    if names.insert(name.clone()) {
                        f(Member { name, kind: Kind::Method, ..m.clone() });
                    }
                };
                if all || notes.contains("@Getter") || notes.contains("@Value") {
                    add(format!("{}{up}", if boolean { "is" } else { "get" }));
                }
                if all || notes.contains("@Setter") {
                    add(format!("set{up}"));
                }
            }
        }
        for c in self.supers(&class) {
            self.collect(&Value::Class(c), own, depth + 1, f);
        }
    }

    // ── 推断 ──

    /// `expr` 写在 `src` 的第 `line` 行，它是什么。
    fn value(&self, src: &Arc<Source>, expr: &str, line: usize, depth: usize) -> Option<Value> {
        if depth > DEPTH {
            return None;
        }
        let chain = links(expr);
        let (first, rest) = chain.split_first()?;
        let mut v = self.first(src, first, line, depth)?;
        for l in rest {
            v = self.follow(v, l, depth)?;
        }
        Some(v)
    }

    fn indexed(&self, v: Value, l: &Link) -> Option<Value> {
        if !l.index {
            return Some(v);
        }
        match v {
            Value::Instance(t, s) => Some(Value::Instance(t.element()?, s)),
            _ => None,
        }
    }

    fn first(&self, src: &Arc<Source>, l: &Link, line: usize, depth: usize) -> Option<Value> {
        let name = l.name.as_str();
        let outer = src.enclosing(line);
        let class = outer.iter().find(|s| s.kind.is_type());
        if l.new {
            return self.indexed(Value::Instance(Type::parse(&match &l.generic { Some(g) => format!("{name}<{g}>"), None => name.to_string() })?, src.clone()), l);
        }
        if matches!(name, "this" | "self" | "Self" | "cls" | "super") {
            // Rust、Go 的方法不写在类型里面，由索引记着归属。
            let owner = match class {
                Some(c) => (*c).clone(),
                None => self.class(src, outer.first()?.container.as_deref()?)?.symbol,
            };
            let c = Class { source: src.clone(), symbol: owner };
            if name == "super" {
                return self.supers(&c).into_iter().next().map(Value::Class);
            }
            // 类型定义可能在别的文件。
            let c = if c.source.symbols.contains(&c.symbol) { c } else { self.class(src, &c.symbol.name)? };
            return Some(Value::Class(c));
        }
        // 局部变量与参数，再到外层的函数。
        if !l.call {
            for f in outer.iter().filter(|s| matches!(s.kind, Kind::Function | Kind::Method)) {
                if let Some(v) = self.variable(src, name, line, f.line as usize, depth) {
                    return self.indexed(v, l);
                }
            }
            if let Some(v) = self.lambda(src, name, line, depth) {
                return Some(v);
            }
        }
        // 所在类的成员。
        for c in outer.iter().filter(|s| s.kind.is_type()) {
            let c = Class { source: src.clone(), symbol: (*c).clone() };
            if let Some((m, from)) = self.find(&c, name, 0) {
                if m.kind.is_type() {
                    return self.class(&from, name).map(Value::Class);
                }
                return self.indexed(self.typed(&m, &from, depth)?, l);
            }
        }
        // 文件里的顶层变量。
        if !l.call {
            let top = src.lines.iter().enumerate().find_map(|(n, x)| (!x.starts_with([' ', '\t'])).then(|| declared_in(x, name, src.lang, n)).flatten().filter(Declared::informative));
            if let Some(v) = top.and_then(|d| self.declared_value(src, d, depth)) {
                return self.indexed(v, l);
            }
        }
        if let Some(c) = self.imported(src, name) {
            if c.symbol.kind.is_type() {
                // Python、Kotlin 直接用类名构造；其余的是类本身。
                return Some(if l.call { Value::Instance(Type::plain(name), src.clone()) } else { Value::Class(c) });
            }
            let m = self.at(&c.source, name, c.symbol.kind, c.symbol.line as usize, c.symbol.column as usize, "");
            return self.indexed(self.typed(&m, &c.source, depth)?, l);
        }
        self.module(src, name).map(Value::Module)
    }

    /// 导入的模块、Go 的包。
    fn module(&self, src: &Source, name: &str) -> Option<Vec<PathBuf>> {
        match src.lang {
            Lang::Go => {
                let v: Vec<PathBuf> = self.index.keys().filter(|p| Lang::of(p) == Some(Lang::Go) && p.parent().and_then(|d| d.file_name()).is_some_and(|d| d.to_string_lossy() == name) && !p.to_string_lossy().ends_with("_test.go")).cloned().collect();
                (!v.is_empty()).then_some(v)
            }
            Lang::Python | Lang::Script => {
                let path = if src.lang == Lang::Script {
                    self.script_import(src, name)?
                } else {
                    re!(IMPORT, r"^\s*(?:from\s+([\w.]+)\s+)?import\s+(.+)$");
                    let c = src.lines.iter().filter_map(|l| IMPORT.captures(l)).find(|c| c[2].split(|c: char| !is_word(c)).any(|w| w == name))?;
                    let item = c[2].split(',').find(|i| i.split(|c: char| !is_word(c)).any(|w| w == name))?.split(" as ").next()?.trim().to_string();
                    c.get(1).map_or(item.clone(), |m| format!("{}.{item}", m.as_str().trim_start_matches('.'))).replace('.', "/")
                };
                let hits: Vec<PathBuf> = self.index.keys().filter(|p| {
                    let s = p.with_extension("").to_string_lossy().replace('\\', "/");
                    Lang::of(p) == Some(src.lang) && [&path, &format!("{path}/index"), &format!("{path}/__init__")].iter().any(|e| s == **e || s.ends_with(&format!("/{e}")))
                }).cloned().collect();
                // 同名的文件不止一个时取最近的。
                let near = |p: &PathBuf| p.components().zip(src.path.components()).take_while(|(a, b)| a == b).count();
                hits.into_iter().max_by_key(near).map(|p| vec![p])
            }
            _ => None,
        }
    }

    fn local(&self, src: &Source, name: &str, line: usize, from: usize) -> Option<Declared> {
        // 参数可能分几行写，都在函数那一行之后；从近到远，同名时离得近的算。
        (from..=line).rev().find_map(|n| declared_in(&src.lines[n], name, src.lang, n))
    }
    fn variable(&self, src: &Arc<Source>, name: &str, line: usize, from: usize, depth: usize) -> Option<Value> {
        // 正在写的这一行里，变量可能正被自己的旧值赋值，从上一处有用的声明取。
        (from..=line).rev().filter_map(|n| declared_in(&src.lines[n], name, src.lang, n)).filter(Declared::informative).take(4).find_map(|d| self.declared_value(src, d, depth))
    }
    fn declared_value(&self, src: &Arc<Source>, d: Declared, depth: usize) -> Option<Value> {
        if let Some(t) = d.type_ {
            return Some(Value::Instance(t, src.clone()));
        }
        let init = d.init?;
        // Rust、Go 的 Foo { … }，以及各语言的 new Foo(…)。
        let init = init.trim_start_matches(['&', '*']).trim();
        let awaited = init.starts_with("await ") || init.contains(".await");
        let v = self.value(src, &init[..end_of(init)], d.line, depth + 1)?;
        match v {
            Value::Instance(t, s) if d.each => Some(Value::Instance(t.inner().element()?, s)),
            Value::Instance(t, s) if awaited && matches!(t.name.as_str(), "Promise" | "Future" | "Awaitable" | "Coroutine") => Some(Value::Instance(t.element()?, s)),
            // Go 与 Rust 的字面量写法里没有括号。
            Value::Class(c) if init[..end_of(init)].trim_end().ends_with('}') || matches!(src.lang, Lang::Go | Lang::Rust) => Some(Value::Instance(Type::plain(&c.symbol.name), src.clone())),
            v => Some(v),
        }
    }

    /// `orders.stream().filter(o -> …).forEach(o -> o.`：参数就是集合的元素。
    fn lambda(&self, src: &Arc<Source>, name: &str, line: usize, depth: usize) -> Option<Value> {
        for n in (line.saturating_sub(15)..=line).rev() {
            let l = &src.lines[n];
            for c in LAMBDA.captures_iter(l) {
                if &c[1] != name {
                    continue;
                }
                let mut before = l[..c.get(1)?.start()].trim_end().trim_end_matches('(').trim_end().to_string();
                let mut k = n;
                while k > 0 && before.trim_start().starts_with('.') {
                    k -= 1;
                    before = format!("{}{}", src.lines[k].trim_end(), before.trim_start());
                }
                let call = receiver(&before).to_string();
                let (object, _) = call.rsplit_once('.')?;
                let Value::Instance(t, s) = self.value(src, object, n, depth + 1)? else { return None };
                return Some(Value::Instance(t.element()?, s));
            }
        }
        None
    }

    fn follow(&self, v: Value, l: &Link, depth: usize) -> Option<Value> {
        if let Value::Instance(t, src) = &v {
            let t = t.inner();
            // 项目之外的容器：按约定取元素。
            if !t.args.is_empty() && self.class(src, &t.name).is_none() {
                if SAME.contains(&l.name.as_str()) {
                    return self.indexed(Value::Instance(t.clone(), src.clone()), l);
                }
                if ELEMENT.contains(&l.name.as_str()) {
                    return Some(Value::Instance(t.element()?, src.clone()));
                }
                return None;
            }
        }
        // 构造：Foo::new(…)、Foo.builder().build() 之类按声明的返回类型走。
        let (m, from) = self.member(&v, &l.name, depth)?;
        if m.kind.is_type() {
            let c = self.class(&from, &m.name)?;
            return Some(if l.call { Value::Instance(Type::plain(&m.name), from) } else { Value::Class(c) });
        }
        self.indexed(self.typed(&m, &from, depth)?, l)
    }

    /// 成员的类型：字段的声明类型、方法的返回类型。
    fn typed(&self, m: &Member, src: &Arc<Source>, depth: usize) -> Option<Value> {
        let text = src.declaration(m.line as usize);
        let at = word(&text, &m.name)?;
        let after = &text[at + m.name.len()..];
        let owner = || Some(Value::Instance(Type::plain(&m.owner), src.clone())).filter(|_| !m.owner.is_empty());
        let method = matches!(m.kind, Kind::Method | Kind::Function);
        let t = match src.lang {
            Lang::Java => {
                if m.kind == Kind::Constant && !text[..at].contains(is_word) {
                    return owner();
                }
                re!(LAST_TYPE, r"([\w.$]+(?:<.*>)?(?:\[\])*)\s*$");
                Type::parse(&LAST_TYPE.captures(text[..at].trim_end())?[1])
            }
            Lang::Go if method => {
                let params = after.find('(').and_then(|o| matching(&after[o..], '(', ')').map(|e| o + e + 1))?;
                let r = after[params..].trim_start();
                Type::parse(r.strip_prefix('(').unwrap_or(r))
            }
            Lang::Go => Type::parse(after),
            _ if method => {
                let rest = match after.trim_start().trim_start_matches(['?', '!']) {
                    r if r.starts_with('<') => &r[matching(r, '<', '>')? + 1..],
                    r => r,
                };
                let arrow = rest.trim_start().starts_with(['=', ':']);
                let open = rest.find('(')?;
                let end = open + matching(&rest[open..], '(', ')')? + 1;
                let r = rest[end..].trim_start();
                match r.strip_prefix("->").or(r.strip_prefix(':')) {
                    Some(r) if !r.trim().is_empty() => Type::parse(r),
                    // 没写返回类型的 `x => foo(x)`、`fun f() = expr`
                    _ => {
                        let e = r.strip_prefix("=>").or(r.strip_prefix('='))?.trim();
                        if e.starts_with('{') || arrow && e.is_empty() {
                            return None;
                        }
                        return self.value(src, &e[..end_of(e)], m.line as usize, depth + 1);
                    }
                }
            }
            _ if m.kind == Kind::Constant && class_like(src, m) => return owner(),
            _ => {
                let d = declared_in(&text, &m.name, src.lang, m.line as usize).or_else(|| Some(Declared { line: m.line as usize, column: 0, type_: Type::parse(after.trim_start().trim_start_matches(['?', '!']).strip_prefix(':')?), init: None, each: false }))?;
                return self.declared_value(src, d, depth);
            }
        }?;
        // `Self`、`this` 指的是自己。
        if matches!(t.name.as_str(), "Self" | "this") {
            return owner();
        }
        Some(Value::Instance(t, src.clone()))
    }
}

/// 枚举里的常量。
fn class_like(src: &Source, m: &Member) -> bool {
    src.symbols.iter().any(|s| s.name == m.owner && s.kind == Kind::Enum)
}
/// `name` 作为完整的单词出现在哪里。
fn word(text: &str, name: &str) -> Option<usize> {
    text.match_indices(name).map(|x| x.0).find(|i| !text[..*i].ends_with(is_word) && !text[i + name.len()..].starts_with(is_word))
}
/// 一条语句里第一个完整的表达式到哪里为止：运算符、逗号、分号处断开。
fn end_of(s: &str) -> usize {
    let skip = if s.starts_with("new ") { 4 } else if s.starts_with("await ") { 6 } else { 0 };
    skip + top_level(&s[skip..], |c| matches!(c, ';' | ',' | '+' | '/' | '%' | '|' | '=' | ' ' | '`'))
}
fn split_top(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut from = 0;
    while from <= s.len() {
        let n = top_level(&s[from..], |c| c == ',');
        out.push(s[from..from + n].trim().to_string());
        from += n + 1;
    }
    out
}
/// `<T> extends A<B> implements C, D` → A<B>、C、D
fn re_split(s: &str) -> Vec<String> {
    let s = s.trim_start();
    let s = if s.starts_with('<') { matching(s, '<', '>').map_or(s, |e| &s[e + 1..]) } else { s };
    let mut out = vec![];
    for part in s.split(" extends ").flat_map(|p| p.split(" implements ")).skip(1) {
        out.extend(split_top(part.trim()));
    }
    // 开头没有空格的情况。
    if out.is_empty() {
        if let Some(r) = s.trim_start().strip_prefix("extends ").or(s.trim_start().strip_prefix("implements ")) {
            out.extend(r.split(" implements ").flat_map(split_top));
        }
    }
    out.into_iter().filter(|p| !p.is_empty()).collect()
}
