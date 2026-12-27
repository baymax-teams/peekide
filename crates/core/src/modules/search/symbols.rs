//! 类、方法、函数等定义的索引。按行用正则识别，不做完整的语法分析：
//! 够用来按名字跳转和列大纲，代价是个别写法特殊的定义认不出来。
use crate::util::decode_text;
use crate::engine::Project;
use crate::modules::files::index;
use parking_lot::Mutex;
use regex::Regex;
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant, SystemTime};

const MAX_SIZE: u64 = 1 << 20;
/// 超过这个时间才重新核对文件的修改时间。
const FRESH: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Class,
    Interface,
    Enum,
    Record,
    Struct,
    Trait,
    Object,
    Module,
    Type,
    Function,
    Method,
    Field,
    Constant,
    /// MyBatis 映射里的语句。
    Statement,
    /// Markdown 标题。
    Heading,
}
impl Kind {
    /// 里面还会有别的定义。
    fn holds(self) -> bool {
        !matches!(self, Kind::Field | Kind::Constant | Kind::Type | Kind::Statement)
    }
    pub fn is_type(self) -> bool {
        matches!(self, Kind::Class | Kind::Interface | Kind::Enum | Kind::Record | Kind::Struct | Kind::Trait | Kind::Object | Kind::Type)
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Symbol {
    pub name: String,
    pub kind: Kind,
    /// 0 起；列按 UTF-16 码元，指向名字开头。
    pub line: u32,
    pub column: u32,
    /// 所在的类或模块。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    /// 嵌套层数，供大纲缩进。
    pub depth: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lang {
    Java,
    Kotlin,
    Script,
    Python,
    Go,
    Rust,
    C,
    Mapper,
    Markdown,
}
impl Lang {
    pub fn of(path: &Path) -> Option<Self> {
        Some(match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "java" | "cs" => Self::Java,
            "kt" | "kts" | "scala" | "groovy" | "gradle" => Self::Kotlin,
            "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts" | "vue" | "svelte" => Self::Script,
            "py" | "pyi" => Self::Python,
            "go" => Self::Go,
            "rs" => Self::Rust,
            "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "m" | "mm" => Self::C,
            "xml" => Self::Mapper,
            "md" | "markdown" => Self::Markdown,
            _ => return None,
        })
    }
}

struct Rule {
    re: Regex,
    kind: Kind,
}
macro_rules! rules {
    ($name:ident, $($kind:ident: $re:expr),* $(,)?) => {
        static $name: LazyLock<Vec<Rule>> = LazyLock::new(|| vec![$(Rule { re: Regex::new($re).unwrap(), kind: Kind::$kind }),*]);
    };
}

// 每条规则的第一个分组是名字。同一行按先后顺序取第一条符合的。
rules!(JAVA,
    Class: r"^\s*(?:@\w+(?:\([^)]*\))?\s+)*(?:(?:public|protected|private|internal|static|final|abstract|sealed|non-sealed|partial|strictfp)\s+)*class\s+(\w+)",
    Interface: r"^\s*(?:(?:public|protected|private|internal|static|abstract|sealed|non-sealed|partial)\s+)*@?interface\s+(\w+)",
    Enum: r"^\s*(?:(?:public|protected|private|internal|static)\s+)*enum\s+(\w+)",
    Record: r"^\s*(?:(?:public|protected|private|internal|static|final|sealed)\s+)*record\s+(\w+)\s*[(<]",
    Method: r"^\s*(?:@\w+(?:\([^)]*\))?\s+)*(?:(?:public|protected|private|internal|static|final|abstract|synchronized|native|default|virtual|override|async)\s+)*(?:<[^>()]+(?:<[^>]*>)?>\s+)?[\w.]+(?:<[^()=;]*>)?(?:\[\])*\s+(\w+)\s*\([^;={}]*(?:\)\s*(?:throws\s+[\w.,\s]+)?(?:;|\{.*)?\s*|,\s*)?$",
    Method: r"^\s*(?:public|protected|private)\s+(\w+)\s*\(",
    Constant: r"^\s*(?:(?:public|protected|private)\s+)?(?:static\s+final|final\s+static|const)\s+[\w.]+(?:<[^()=;]*>)?(?:\[\])*\s+(\w+)\s*[=;]",
    Field: r"^\s*(?:@\w+(?:\([^)]*\))?\s+)*(?:(?:public|protected|private|internal|static|final|volatile|transient|readonly)\s+)+[\w.]+(?:<[^()=;]*>)?(?:\[\])*\s+(\w+)\s*[=;{]",
);
rules!(KOTLIN,
    Interface: r"^\s*(?:(?:public|private|internal|protected|sealed|fun)\s+)*(?:interface|trait)\s+(\w+)",
    Object: r"^\s*(?:(?:public|private|internal|protected|companion|case|data)\s+)*object\s+(\w+)",
    Enum: r"^\s*(?:(?:public|private|internal)\s+)*enum\s+(?:class\s+)?(\w+)",
    Class: r"^\s*(?:@\w+(?:\([^)]*\))?\s+)*(?:(?:public|private|internal|protected|abstract|final|open|sealed|data|inner|annotation|value|case|implicit)\s+)*class\s+(\w+)",
    Method: r"^\s*(?:@\w+(?:\([^)]*\))?\s+)*(?:(?:public|private|internal|protected|abstract|final|open|override|suspend|inline|operator|infix|tailrec|implicit|static)\s+)*(?:fun|def)\s+(?:<[^>]+>\s+)?(?:[\w<>?]+\.)?(\w+)\s*[(\[:=]",
    Constant: r"^\s*(?:(?:public|private|internal)\s+)?const\s+val\s+(\w+)",
    Field: r"^\s{0,4}(?:(?:public|private|internal|protected|abstract|open|override|lateinit|lazy)\s+)*va[lr]\s+(\w+)",
);
rules!(SCRIPT,
    Class: r"^\s*(?:export\s+)?(?:default\s+)?(?:declare\s+)?(?:abstract\s+)?class\s+([\w$]+)",
    Interface: r"^\s*(?:export\s+)?(?:default\s+)?(?:declare\s+)?interface\s+([\w$]+)",
    Enum: r"^\s*(?:export\s+)?(?:declare\s+)?(?:const\s+)?enum\s+([\w$]+)",
    Type: r"^\s*(?:export\s+)?(?:declare\s+)?type\s+([\w$]+)\s*[=<]",
    Function: r"^\s*(?:export\s+)?(?:default\s+)?(?:declare\s+)?(?:async\s+)?function\s*\*?\s*([\w$]+)",
    Function: r"^\s*(?:export\s+)?(?:const|let|var)\s+([\w$]+)\s*(?::[^=]+)?=\s*(?:async\s*)?(?:function\b|\([^)]*\)\s*(?::[^=]+)?=>|[\w$]+\s*=>|\(\s*$|(?:React\.)?(?:memo|forwardRef)\b)",
    Constant: r"^(?:export\s+)?(?:const|let|var)\s+([\w$]+)\s*[:=]",
    Method: r"^\s+(?:(?:public|private|protected|static|readonly|override|async|get|set)\s+)*\*?(#?[\w$]+)\s*(?:<[^>]*>)?\([^)]*\)\s*(?::[^{=]+)?\{\s*(?:.*\})?\s*(?://.*)?$",
    Method: r"^\s+(?:(?:public|private|protected|static|readonly)\s+)*(#?[\w$]+)\s*(?::[^=]+)?=\s*(?:async\s*)?\([^)]*\)\s*(?::[^=]+)?=>",
);
rules!(PYTHON,
    Class: r"^\s*class\s+(\w+)",
    Function: r"^\s*(?:async\s+)?def\s+(\w+)",
    Constant: r"^([A-Za-z_]\w*)\s*(?::[^=]+)?=[^=]",
);
rules!(GO,
    Method: r"^func\s+\([^)]*\)\s*(\w+)",
    Function: r"^func\s+(\w+)",
    Struct: r"^\s*(?:type\s+)?(\w+)(?:\[[^\]]*\])?\s+struct\s*\{",
    Interface: r"^\s*(?:type\s+)?(\w+)(?:\[[^\]]*\])?\s+interface\s*\{",
    Type: r"^type\s+(\w+)",
    Constant: r"^(?:const|var)\s+(\w+)",
);
rules!(RUST,
    Function: r#"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:default\s+)?(?:const\s+)?(?:async\s+)?(?:unsafe\s+)?(?:extern\s+"[^"]*"\s+)?fn\s+(\w+)"#,
    Struct: r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:struct|union)\s+(\w+)",
    Enum: r"^\s*(?:pub(?:\([^)]*\))?\s+)?enum\s+(\w+)",
    Trait: r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:unsafe\s+)?trait\s+(\w+)",
    Object: r"^\s*(?:unsafe\s+)?impl(?:<[^{]*?>)?\s+(?:[\w:]+(?:<[^{]*?>)?\s+for\s+)?(?:&(?:'\w+\s+)?)?(?:\w+::)*(\w+)",
    Type: r"^\s*(?:pub(?:\([^)]*\))?\s+)?type\s+(\w+)",
    Constant: r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:const|static)\s+(?:mut\s+)?(\w+)\s*:",
    Module: r"^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*\{",
    Function: r"^\s*macro_rules!\s*(\w+)",
);
rules!(C,
    Class: r"^\s*(?:template\s*<[^>]*>\s*)?class\s+(?:\w+\s+)?(\w+)\s*(?:final\s*)?[:{]?\s*$",
    Struct: r"^\s*(?:typedef\s+)?(?:struct|union)\s+(\w+)\s*[:{]?\s*$",
    Enum: r"^\s*(?:typedef\s+)?enum\s+(?:class\s+)?(\w+)\s*[:{]?",
    Module: r"^\s*namespace\s+(\w+)",
    Constant: r"^\s*#\s*define\s+(\w+)",
    Function: r"^(?:[\w*&:<>,]+\s+)+[*&]*(?:\w+::)*(~?\w+)\s*\([^;]*(?:\)[^;]*)?$",
);
rules!(MAPPER,
    Statement: r#"<(?:select|insert|update|delete|resultMap|sql)\b[^>]*?\bid\s*=\s*"([^"]+)""#,
    Class: r#"<mapper\b[^>]*?\bnamespace\s*=\s*"(?:[\w.]*\.)?(\w+)""#,
);

/// 方法调用、控制语句会被当成定义，这些词出现在名字或返回类型的位置就不是。
const NOT_NAMES: [&str; 17] = ["if", "for", "while", "switch", "catch", "return", "new", "else", "throw", "do", "try", "synchronized", "super", "this", "case", "assert", "await"];
/// 只在 JavaScript 里是关键字；Java 的 `List.of` 就是普通方法。
const SCRIPT_NOT_NAMES: [&str; 7] = ["function", "in", "of", "typeof", "yield", "delete", "using"];

fn u16s(s: &str) -> u32 {
    s.encode_utf16().count() as u32
}

/// 去掉注释与字符串的内容（换成空格），位置不变。`block` 记住跨行的块注释。
pub fn blank(line: &str, lang: Lang, block: &mut bool) -> String {
    let b = line.as_bytes();
    let mut out = b.to_vec();
    let slash = !matches!(lang, Lang::Python | Lang::Mapper | Lang::Markdown);
    let mut i = 0;
    let mut quote = 0u8;
    while i < b.len() {
        let two = &b[i..(i + 2).min(b.len())];
        if *block {
            if two == b"*/" {
                *block = false;
                out[i] = b' ';
                out[i + 1] = b' ';
                i += 2;
                continue;
            }
            out[i] = b' ';
        } else if quote != 0 {
            if b[i] == b'\\' {
                out[i] = b' ';
                i += 1;
                if i < b.len() {
                    out[i] = b' ';
                }
            } else if b[i] == quote {
                quote = 0;
            } else {
                out[i] = b' ';
            }
        } else if slash && two == b"/*" {
            *block = true;
            out[i] = b' ';
        } else if slash && two == b"//" || lang == Lang::Python && b[i] == b'#' {
            out.truncate(i);
            break;
        } else if b[i] == b'"' || (b[i] == b'\'' && lang != Lang::Rust) || (b[i] == b'`' && lang == Lang::Script) {
            quote = b[i];
        }
        i += 1;
    }
    // 只会把整个多字节字符换成空格；被截断的情况不会出现，保险起见仍按宽松方式转换。
    String::from_utf8_lossy(&out).into_owned()
}

/// `text` 以 `\n` 换行。
pub fn parse(text: &str, lang: Lang) -> Vec<Symbol> {
    if lang == Lang::Markdown {
        return headings(text);
    }
    if lang == Lang::Mapper && !text.contains("<mapper") {
        return vec![];
    }
    let rules = match lang {
        Lang::Java => &JAVA,
        Lang::Kotlin => &KOTLIN,
        Lang::Script => &SCRIPT,
        Lang::Python => &PYTHON,
        Lang::Go => &GO,
        Lang::Rust => &RUST,
        Lang::C => &C,
        Lang::Mapper | Lang::Markdown => &MAPPER,
    };
    let mut out: Vec<Symbol> = vec![];
    // (缩进, 名字, 是否为类型)：靠缩进判断归属，与各语言的惯例一致。
    let mut open: Vec<(usize, String, Kind)> = vec![];
    let mut block = false;
    for (n, raw) in text.lines().enumerate() {
        if raw.len() > 1000 {
            continue;
        }
        let owned;
        let line = if lang == Lang::Mapper {
            raw
        } else {
            owned = blank(raw, lang, &mut block);
            &owned
        };
        if line.trim().len() < 3 {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        let Some((kind, m)) = rules.iter().find_map(|r| {
            let c = r.re.captures(line)?;
            let m = c.get(1)?;
            let first = line.trim_start().split(|c: char| !c.is_alphanumeric() && c != '_').next().unwrap_or("");
            // 其余语言的定义前面都有 fn、def、func，不会认错；Rust 的 `fn new` 是正经名字。
            let reserved = |w: &str| matches!(lang, Lang::Java | Lang::Script | Lang::C) && NOT_NAMES.contains(&w) || lang == Lang::Script && SCRIPT_NOT_NAMES.contains(&w);
            let bad = reserved(m.as_str()) || matches!(r.kind, Kind::Method | Kind::Field) && reserved(first);
            (!bad).then_some((r.kind, m))
        }) else {
            continue;
        };
        while open.last().is_some_and(|o| o.0 >= indent) {
            open.pop();
        }
        let parent = open.last();
        // 函数体里的局部变量与内嵌调用不算定义。
        let local = parent.is_some_and(|p| matches!(p.2, Kind::Function | Kind::Method));
        if local && (!kind.holds() || kind == Kind::Method) {
            continue;
        }
        // 对象字面量里的方法没有名字可循，只有在类里才算方法。
        let mut kind = kind;
        if lang == Lang::Script && kind == Kind::Method && parent.is_none() {
            continue;
        }
        if kind == Kind::Function && parent.is_some_and(|p| p.2.is_type()) {
            kind = Kind::Method;
        }
        let name = m.as_str().to_string();
        let container = parent.map(|p| p.1.clone()).or_else(|| (lang == Lang::Go && kind == Kind::Method).then(|| receiver(line)).flatten());
        let at = u16s(&raw[..m.start().min(raw.len())]);
        if !(lang == Lang::Rust && kind == Kind::Object) {
            out.push(Symbol { name: name.clone(), kind, line: n as u32, column: at, container, depth: open.len() as u32 });
        }
        if kind.holds() {
            open.push((indent, name, kind));
        }
    }
    out
}

/// `func (s *Server) Run()` 里的 `Server`。
fn receiver(line: &str) -> Option<String> {
    let r = line.split('(').nth(1)?.split(')').next()?;
    let t = r.split_whitespace().last()?.trim_start_matches('*');
    Some(t.split('[').next().unwrap_or(t).to_string())
}

fn headings(text: &str) -> Vec<Symbol> {
    let mut out: Vec<Symbol> = vec![];
    let mut fence: Option<&str> = None;
    for (n, line) in text.lines().enumerate() {
        let t = line.trim_start();
        if let Some(f) = ["```", "~~~"].into_iter().find(|f| t.starts_with(f)) {
            fence = match fence {
                None => Some(f),
                Some(o) if o == f => None,
                o => o,
            };
            continue;
        }
        let level = line.len() - line.trim_start_matches('#').len();
        let rest = &line[level..];
        if fence.is_some() || !(1..=6).contains(&level) || !rest.starts_with([' ', '\t']) {
            continue;
        }
        let name = rest.trim().trim_end_matches('#').trim_end();
        if !name.is_empty() {
            out.push(Symbol { name: name.into(), kind: Kind::Heading, line: n as u32, column: u16s(&line[..line.find(name).unwrap_or(0)]), container: None, depth: level as u32 - 1 });
        }
    }
    // 从最浅的一级开始缩进。
    let top = out.iter().map(|s| s.depth).min().unwrap_or(0);
    out.iter_mut().for_each(|s| s.depth -= top);
    out
}

pub type Entry = (SystemTime, u64, Arc<Vec<Symbol>>);
#[derive(Default)]
struct Cache(Mutex<(Option<Instant>, Arc<HashMap<PathBuf, Entry>>)>);

/// 全项目的定义。只重新解析修改过的文件。阻塞。
pub fn all(p: &Project) -> Arc<HashMap<PathBuf, Entry>> {
    let cache = p.state.get::<Cache>();
    let mut c = cache.0.lock();
    if c.0.is_some_and(|t| t.elapsed() < FRESH) {
        return c.1.clone();
    }
    let files = index::files(p, FRESH);
    let list: Vec<(&PathBuf, Lang)> = files.files.iter().filter_map(|f| Some((f, Lang::of(f).filter(|l| *l != Lang::Markdown)?))).collect();
    let old = &c.1;
    let work = |part: &[(&PathBuf, Lang)]| -> Vec<(PathBuf, Entry)> {
        part.iter()
            .filter_map(|(f, lang)| {
                let m = std::fs::metadata(f).ok().filter(|m| m.len() <= MAX_SIZE)?;
                let t = m.modified().ok()?;
                if let Some(e) = old.get(*f).filter(|e| e.0 == t && e.1 == m.len()) {
                    return Some(((*f).clone(), e.clone()));
                }
                let text = decode_text(&std::fs::read(f).ok()?).text;
                Some(((*f).clone(), (t, m.len(), Arc::new(parse(&text, *lang)))))
            })
            .collect()
    };
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    let size = list.len().div_ceil(threads).max(1);
    let map: HashMap<PathBuf, Entry> = std::thread::scope(|s| {
        let running: Vec<_> = list.chunks(size).map(|part| s.spawn(|| work(part))).collect();
        running.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    });
    *c = (Some(Instant::now()), Arc::new(map));
    c.1.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(text: &str, lang: Lang) -> Vec<String> {
        parse(text, lang).iter().map(|s| format!("{}{}{}", "  ".repeat(s.depth as usize), s.container.as_ref().map(|c| format!("{c}.")).unwrap_or_default(), s.name)).collect()
    }

    #[test]
    fn java() {
        let t = r#"package a;
/* class Fake { */
@Service
public class OrderService extends Base<Order> implements Runnable {
    private static final int MAX = 3; // class No
    private final OrderDao dao;
    @Resource private UserDao users = null;
    public OrderService(OrderDao dao) {
        this.dao = dao;
        String s = "void nope() {";
        return doIt(s);
    }
    @Override
    public <T extends A> Map<String, List<T>> find(String id,
            int page) {
        if (x) { call(id); }
        for (Order o : list) {
        }
        Order o = new Order(id);
        o.save(id);
    }
    void run() throws IOException, X {}
    abstract int size();
    enum State { ON, OFF }
    interface Cb { void done(int a); }
    record Point(int x, int y) {}
}
"#;
        assert_eq!(names(t, Lang::Java), ["OrderService", "  OrderService.MAX", "  OrderService.dao", "  OrderService.users", "  OrderService.OrderService", "  OrderService.find", "  OrderService.run", "  OrderService.size", "  OrderService.State", "  OrderService.Cb", "  OrderService.Point"]);
        let s = &parse(t, Lang::Java)[0];
        assert_eq!((s.line, s.column, s.kind), (3, 13, Kind::Class));
    }

    #[test]
    fn scripts() {
        let t = "export default async function main() {\n  const inner = 1;\n  if (a) {\n  }\n}\nexport class A<T> extends B {\n  private x = 1;\n  async run(a: string): Promise<void> {\n    foo(a);\n  }\n  onClick = (e) => {}\n}\nexport const App = ({ a }) => {\n};\nconst LIMIT = 3;\ntype T1 = 'a';\ninterface P { a: 1 }\nfoo(1);\nexport const use = create<S>(() => 1);\n";
        assert_eq!(names(t, Lang::Script), ["main", "A", "  A.run", "  A.onClick", "App", "LIMIT", "T1", "P", "use"]);
    }

    #[test]
    fn other_languages() {
        assert_eq!(names("class A(B):\n    def run(self):\n        def inner():\n            pass\n    async def go(self): pass\nMAX = 1\nif x == 1:\n    pass\n", Lang::Python), ["A", "  A.run", "    run.inner", "  A.go", "MAX"]);
        assert_eq!(names("type Server struct {\n\tname string\n}\nfunc (s *Server) Run(a int) error {\n}\nfunc main() {\n}\ntype ID int\n", Lang::Go), ["Server", "Server.Run", "main", "ID"]);
        assert_eq!(names("pub struct A<'a>(u8);\nimpl<'a> Iterator for A<'a> {\n    pub(crate) async fn next(&mut self) {}\n}\npub const X: u8 = 1;\nmod tests {\n    fn t() {}\n}\n", Lang::Rust), ["A", "  A.next", "X", "tests", "  tests.t"]);
        assert_eq!(names("data class User(val id: Int)\nobject Db {\n    suspend fun load(id: Int): User {\n        val x = 1\n    }\n}\nfun String.trimAll() = 1\n", Lang::Kotlin), ["User", "Db", "  Db.load", "trimAll"]);
        assert_eq!(names("#define MAX 3\nstruct node {\n};\nstatic int *find(struct node *n, int k)\n{\n  return go(n);\n}\nint decl(void);\n", Lang::C), ["MAX", "node", "find"]);
        assert_eq!(names("<mapper namespace=\"com.shop.OrderDao\">\n  <select id=\"selectById\" resultType=\"x\">\n  </select>\n</mapper>", Lang::Mapper), ["OrderDao", "  OrderDao.selectById"]);
        assert_eq!(names("## 一、背景\n```\n# no\n```\n### 细节 ##\n#tag\n", Lang::Markdown), ["一、背景", "  细节"]);
    }
}
