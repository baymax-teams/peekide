//! 用到的 JDWP 命令。类的信息在加载后不再变化（热替换除外），取过一次就缓存。
use super::conn::{code_of, Conn};
use super::wire::{Location, Reader, Value, Writer};
use crate::error::{Result, RpcError};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

/// 求值时调用程序里的方法最多等多久。
pub const INVOKE_TIMEOUT: Duration = Duration::from_secs(5);
const INVOKE_SINGLE_THREADED: i32 = 1;

pub mod event {
    pub const STEP: u8 = 1;
    pub const BREAKPOINT: u8 = 2;
    pub const EXCEPTION: u8 = 4;
    pub const THREAD_START: u8 = 6;
    pub const THREAD_DEATH: u8 = 7;
    pub const CLASS_PREPARE: u8 = 8;
    pub const CLASS_UNLOAD: u8 = 9;
    pub const VM_START: u8 = 90;
    pub const VM_DEATH: u8 = 99;
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Suspend {
    None = 0,
    Thread = 1,
    All = 2,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Depth {
    Into = 0,
    Over = 1,
    Out = 2,
}

#[derive(Debug, Clone)]
pub enum Modifier {
    Count(i32),
    Thread(u64),
    ClassMatch(String),
    ClassExclude(String),
    Location(Location),
    /// 类为 0 表示任意异常。
    Exception { class: u64, caught: bool, uncaught: bool },
    Step { thread: u64, depth: Depth },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Start { thread: u64 },
    Step { request: i32, thread: u64, at: Location },
    Breakpoint { request: i32, thread: u64, at: Location },
    Exception { request: i32, thread: u64, at: Location, exception: u64, caught: bool },
    ClassPrepare { thread: u64, class: u64, signature: String },
    Death,
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Class {
    pub id: u64,
    pub kind: u8,
    pub signature: String,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Method {
    pub id: u64,
    pub name: String,
    pub signature: String,
    pub modifiers: i32,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub id: u64,
    pub name: String,
    pub signature: String,
    pub modifiers: i32,
}
impl Field {
    pub fn is_static(&self) -> bool {
        self.modifiers & 8 != 0
    }
}
impl Method {
    pub fn is_static(&self) -> bool {
        self.modifiers & 8 != 0
    }
    pub fn is_varargs(&self) -> bool {
        self.modifiers & 0x80 != 0
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Local {
    pub start: u64,
    pub length: u32,
    pub name: String,
    pub signature: String,
    pub slot: i32,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Locals {
    /// 参数占用的槽位数，用来区分参数与局部变量。
    pub args: i32,
    pub list: Vec<Local>,
}
#[derive(Debug, Clone, Copy)]
pub struct Frame {
    pub id: u64,
    pub at: Location,
}
#[derive(Debug, Clone, Copy, Default)]
pub struct Capabilities {
    pub redefine: bool,
    pub pop_frames: bool,
}

type Lines = Arc<Vec<(u64, i32)>>;
#[derive(Default)]
struct Cache {
    signatures: HashMap<u64, String>,
    sources: HashMap<u64, Option<String>>,
    methods: HashMap<u64, Arc<Vec<Method>>>,
    fields: HashMap<u64, Arc<Vec<Field>>>,
    lines: HashMap<(u64, u64), Lines>,
    locals: HashMap<(u64, u64), Option<Arc<Locals>>>,
    parents: HashMap<u64, u64>,
    interfaces: HashMap<u64, Arc<Vec<u64>>>,
}

pub struct Jvm {
    pub conn: Arc<Conn>,
    cache: Mutex<Cache>,
    pub caps: Capabilities,
    pub version: String,
}

macro_rules! cached {
    ($self:ident.$map:ident[$key:expr], $make:expr) => {{
        let hit = $self.cache.lock().$map.get(&$key).cloned();
        match hit {
            Some(v) => Ok(v),
            None => {
                let v = $make;
                $self.cache.lock().$map.insert($key, v.clone());
                Ok(v)
            }
        }
    }};
}

impl Jvm {
    pub async fn new(conn: Arc<Conn>) -> Result<Self> {
        let sizes = conn.sizes();
        let b = conn.call(1, 1, |w| w).await?;
        let mut r = Reader::new(&b, sizes);
        r.string()?;
        r.int()?;
        r.int()?;
        let version = r.string()?;
        let b = conn.call(1, 17, |w| w).await?;
        let on = |i: usize| b.get(i).is_some_and(|x| *x != 0);
        let caps = Capabilities { redefine: on(7), pop_frames: on(10) };
        Ok(Self { conn, cache: Default::default(), caps, version })
    }
    fn reader<'a>(&self, b: &'a [u8]) -> Reader<'a> {
        Reader::new(b, self.conn.sizes())
    }
    async fn call(&self, set: u8, cmd: u8, f: impl FnOnce(Writer) -> Writer) -> Result<Vec<u8>> {
        self.conn.call(set, cmd, f).await
    }
    /// 热替换之后，方法与行号都变了。
    pub fn forget(&self, class: u64) {
        let mut c = self.cache.lock();
        c.methods.remove(&class);
        c.lines.retain(|k, _| k.0 != class);
        c.locals.retain(|k, _| k.0 != class);
    }

    // ── 整个程序 ──
    pub async fn resume(&self) -> Result<()> {
        self.call(1, 9, |w| w).await.map(drop)
    }
    pub async fn suspend(&self) -> Result<()> {
        self.call(1, 8, |w| w).await.map(drop)
    }
    /// 断开：清掉所有断点并恢复运行。
    pub async fn dispose(&self) -> Result<()> {
        self.call(1, 6, |w| w).await.map(drop)
    }
    pub async fn classes(&self) -> Result<Vec<Class>> {
        let b = self.call(1, 3, |w| w).await?;
        let mut r = self.reader(&b);
        let n = r.count()?;
        let mut v = Vec::with_capacity(n.min(100_000));
        for _ in 0..n {
            let c = Class { kind: r.u8()?, id: r.class()?, signature: r.string()? };
            // 位 2 表示已经准备好；没准备好的取不到行号表，等加载事件。
            if r.int()? & 2 != 0 {
                v.push(c);
            }
        }
        Ok(v)
    }
    pub async fn find_class(&self, signature: &str) -> Result<Option<Class>> {
        let b = self.call(1, 2, |w| w.string(signature)).await?;
        let mut r = self.reader(&b);
        if r.count()? == 0 {
            return Ok(None);
        }
        Ok(Some(Class { kind: r.u8()?, id: r.class()?, signature: signature.into() }))
    }
    pub async fn new_string(&self, s: &str) -> Result<Value> {
        let b = self.call(1, 11, |w| w.string(s)).await?;
        Ok(Value::Object { tag: super::wire::tag::STRING, id: self.reader(&b).object()? })
    }
    pub async fn redefine(&self, classes: &[(u64, Vec<u8>)]) -> Result<()> {
        self.call(1, 18, |mut w| {
            w = w.int(classes.len() as i32);
            for (id, b) in classes {
                w = w.class(*id).bytes(b);
            }
            w
        })
        .await?;
        classes.iter().for_each(|c| self.forget(c.0));
        Ok(())
    }

    // ── 类 ──
    pub async fn signature(&self, class: u64) -> Result<String> {
        cached!(self.signatures[class], {
            let b = self.call(2, 1, |w| w.class(class)).await?;
            self.reader(&b).string()?
        })
    }
    /// 类加载器；JDK 自带的类为 0。
    pub async fn loader(&self, class: u64) -> Result<u64> {
        let b = self.call(2, 2, |w| w.class(class)).await?;
        self.reader(&b).object()
    }
    pub async fn source(&self, class: u64) -> Result<Option<String>> {
        cached!(self.sources[class], {
            match self.call(2, 7, |w| w.class(class)).await {
                Ok(b) => Some(self.reader(&b).string()?),
                Err(e) if code_of(&e) == Some(101) => None,
                Err(e) => return Err(e),
            }
        })
    }
    pub async fn methods(&self, class: u64) -> Result<Arc<Vec<Method>>> {
        cached!(self.methods[class], {
            let b = self.call(2, 5, |w| w.class(class)).await?;
            let mut r = self.reader(&b);
            let mut v = vec![];
            for _ in 0..r.count()? {
                v.push(Method { id: r.method()?, name: r.string()?, signature: r.string()?, modifiers: r.int()? });
            }
            Arc::new(v)
        })
    }
    pub async fn fields(&self, class: u64) -> Result<Arc<Vec<Field>>> {
        cached!(self.fields[class], {
            let b = self.call(2, 4, |w| w.class(class)).await?;
            let mut r = self.reader(&b);
            let mut v = vec![];
            for _ in 0..r.count()? {
                v.push(Field { id: r.field()?, name: r.string()?, signature: r.string()?, modifiers: r.int()? });
            }
            Arc::new(v)
        })
    }
    pub async fn interfaces(&self, class: u64) -> Result<Arc<Vec<u64>>> {
        cached!(self.interfaces[class], {
            let b = self.call(2, 10, |w| w.class(class)).await?;
            let mut r = self.reader(&b);
            let mut v = vec![];
            for _ in 0..r.count()? {
                v.push(r.class()?);
            }
            Arc::new(v)
        })
    }
    /// 父类；`Object` 与接口为 0。
    pub async fn superclass(&self, class: u64) -> Result<u64> {
        cached!(self.parents[class], {
            match self.call(3, 1, |w| w.class(class)).await {
                Ok(b) => self.reader(&b).class()?,
                // 接口、数组没有这个命令。
                Err(_) => 0,
            }
        })
    }
    /// 自己、父类、全部接口，由近到远，不重复。
    pub async fn lineage(&self, class: u64) -> Result<Vec<u64>> {
        let mut out = vec![];
        let mut at = class;
        while at != 0 && !out.contains(&at) {
            out.push(at);
            at = self.superclass(at).await?;
        }
        let mut i = 0;
        while i < out.len() {
            for x in self.interfaces(out[i]).await.unwrap_or_default().iter() {
                if !out.contains(x) {
                    out.push(*x);
                }
            }
            i += 1;
        }
        Ok(out)
    }
    pub async fn statics(&self, class: u64, fields: &[u64]) -> Result<Vec<Value>> {
        if fields.is_empty() {
            return Ok(vec![]);
        }
        let b = self.call(2, 6, |w| fields.iter().fold(w.class(class).int(fields.len() as i32), |w, f| w.field(*f))).await?;
        self.values(&b)
    }
    pub async fn set_static(&self, class: u64, field: u64, v: &Value) -> Result<()> {
        self.call(3, 2, |w| w.class(class).int(1).field(field).raw(v)).await.map(drop)
    }
    fn values(&self, b: &[u8]) -> Result<Vec<Value>> {
        let mut r = self.reader(b);
        (0..r.count()?).map(|_| r.value()).collect()
    }
    /// (字节码位置, 行号)，按位置排序。没有行号信息时为空。
    pub async fn lines(&self, class: u64, method: u64) -> Result<Lines> {
        cached!(self.lines[(class, method)], {
            let mut v = vec![];
            match self.call(6, 1, |w| w.class(class).method(method)).await {
                Ok(b) => {
                    let mut r = self.reader(&b);
                    r.long()?;
                    r.long()?;
                    for _ in 0..r.count()? {
                        v.push((r.long()?, r.int()?));
                    }
                }
                // 抽象方法、本地方法。
                Err(e) if matches!(code_of(&e), Some(101 | 511)) => {}
                Err(e) => return Err(e),
            }
            v.sort_unstable();
            Arc::new(v)
        })
    }
    /// 没有局部变量表（编译时没带 `-g`）时为 None。
    pub async fn locals(&self, class: u64, method: u64) -> Result<Option<Arc<Locals>>> {
        cached!(self.locals[(class, method)], {
            match self.call(6, 2, |w| w.class(class).method(method)).await {
                Ok(b) => {
                    let mut r = self.reader(&b);
                    let args = r.int()?;
                    let mut list = vec![];
                    for _ in 0..r.count()? {
                        list.push(Local { start: r.long()?, name: r.string()?, signature: r.string()?, length: r.int()? as u32, slot: r.int()? });
                    }
                    Some(Arc::new(Locals { args, list }))
                }
                Err(e) if matches!(code_of(&e), Some(101 | 511)) => None,
                Err(e) => return Err(e),
            }
        })
    }
    pub async fn line_of(&self, l: &Location) -> Option<i32> {
        let lines = self.lines(l.class, l.method).await.ok()?;
        lines.iter().take_while(|x| x.0 <= l.index).last().map(|x| x.1)
    }

    // ── 对象 ──
    /// 对象的类。
    pub async fn class_of(&self, object: u64) -> Result<Class> {
        let b = self.call(9, 1, |w| w.object(object)).await?;
        let mut r = self.reader(&b);
        let (kind, id) = (r.u8()?, r.class()?);
        Ok(Class { kind, id, signature: self.signature(id).await? })
    }
    pub async fn get_fields(&self, object: u64, fields: &[u64]) -> Result<Vec<Value>> {
        if fields.is_empty() {
            return Ok(vec![]);
        }
        let b = self.call(9, 2, |w| fields.iter().fold(w.object(object).int(fields.len() as i32), |w, f| w.field(*f))).await?;
        self.values(&b)
    }
    pub async fn set_field(&self, object: u64, field: u64, v: &Value) -> Result<()> {
        self.call(9, 3, |w| w.object(object).int(1).field(field).raw(v)).await.map(drop)
    }
    /// 求值得到的对象没有别处引用，不拦着就可能被回收。
    pub async fn pin(&self, object: u64) {
        let _ = self.call(9, 7, |w| w.object(object)).await;
    }
    pub async fn unpin(&self, object: u64) {
        let _ = self.call(9, 8, |w| w.object(object)).await;
    }
    pub async fn string(&self, object: u64) -> Result<String> {
        let b = self.call(10, 1, |w| w.object(object)).await?;
        self.reader(&b).string()
    }
    pub async fn array_length(&self, object: u64) -> Result<usize> {
        let b = self.call(13, 1, |w| w.object(object)).await?;
        self.reader(&b).count()
    }
    pub async fn array(&self, object: u64, start: usize, count: usize) -> Result<Vec<Value>> {
        if count == 0 {
            return Ok(vec![]);
        }
        let b = self.call(13, 2, |w| w.object(object).int(start as i32).int(count as i32)).await?;
        self.reader(&b).array()
    }
    pub async fn set_array(&self, object: u64, index: usize, values: &[Value]) -> Result<()> {
        self.call(13, 3, |w| values.iter().fold(w.object(object).int(index as i32).int(values.len() as i32), |w, v| w.raw(v))).await.map(drop)
    }
    pub async fn new_array(&self, class: u64, len: usize) -> Result<Value> {
        let b = self.call(4, 1, |w| w.class(class).int(len as i32)).await?;
        self.reader(&b).value()
    }

    // ── 线程与帧 ──
    pub async fn threads(&self) -> Result<Vec<u64>> {
        let b = self.call(1, 4, |w| w).await?;
        let mut r = self.reader(&b);
        (0..r.count()?).map(|_| r.object()).collect()
    }
    pub async fn thread_name(&self, thread: u64) -> Result<String> {
        let b = self.call(11, 1, |w| w.object(thread)).await?;
        self.reader(&b).string()
    }
    /// (线程状态, 是否挂起)。
    pub async fn thread_status(&self, thread: u64) -> Result<(i32, bool)> {
        let b = self.call(11, 4, |w| w.object(thread)).await?;
        let mut r = self.reader(&b);
        Ok((r.int()?, r.int()? & 1 != 0))
    }
    pub async fn resume_thread(&self, thread: u64) -> Result<()> {
        self.call(11, 3, |w| w.object(thread)).await.map(drop)
    }
    pub async fn frame_count(&self, thread: u64) -> Result<usize> {
        let b = self.call(11, 7, |w| w.object(thread)).await?;
        self.reader(&b).count()
    }
    pub async fn frames(&self, thread: u64, start: usize, count: usize) -> Result<Vec<Frame>> {
        let total = self.frame_count(thread).await?;
        if start >= total {
            return Ok(vec![]);
        }
        let b = self.call(11, 6, |w| w.object(thread).int(start as i32).int(count.min(total - start) as i32)).await?;
        let mut r = self.reader(&b);
        (0..r.count()?).map(|_| Ok(Frame { id: r.frame()?, at: r.location()? })).collect()
    }
    /// 帧的编号在程序跑过任何代码之后就失效，每次用之前按序号重取。
    pub async fn frame(&self, thread: u64, index: usize) -> Result<Frame> {
        self.frames(thread, index, 1).await?.into_iter().next().ok_or_else(|| RpcError::new("resumed", "The stack frame no longer exists"))
    }
    pub async fn frame_values(&self, thread: u64, frame: u64, slots: &[(i32, u8)]) -> Result<Vec<Value>> {
        if slots.is_empty() {
            return Ok(vec![]);
        }
        let b = self.call(16, 1, |w| slots.iter().fold(w.object(thread).frame(frame).int(slots.len() as i32), |w, s| w.int(s.0).u8(s.1))).await?;
        self.values(&b)
    }
    pub async fn set_frame_value(&self, thread: u64, frame: u64, slot: i32, v: &Value) -> Result<()> {
        self.call(16, 2, |w| w.object(thread).frame(frame).int(1).int(slot).value(v)).await.map(drop)
    }
    /// 静态方法与本地方法里为 0。
    pub async fn this(&self, thread: u64, frame: u64) -> Result<u64> {
        let b = self.call(16, 3, |w| w.object(thread).frame(frame)).await?;
        Ok(self.reader(&b).value()?.object().unwrap_or(0))
    }
    pub async fn pop_frame(&self, thread: u64, frame: u64) -> Result<()> {
        self.call(16, 4, |w| w.object(thread).frame(frame)).await.map(drop)
    }

    // ── 调用程序里的方法 ──
    /// 目标：对象上的方法、静态方法，或构造器。返回 (结果, 抛出的异常)。
    pub async fn invoke(&self, target: Target, thread: u64, class: u64, method: u64, args: &[Value]) -> Result<(Value, u64)> {
        let put = |w: Writer| args.iter().fold(w.method(method).int(args.len() as i32), |w, a| w.value(a)).int(INVOKE_SINGLE_THREADED);
        let run = async {
            match target {
                Target::Object(o) => self.call(9, 6, |w| put(w.object(o).object(thread).class(class))).await,
                Target::Class => self.call(3, 3, |w| put(w.class(class).object(thread))).await,
                Target::Interface => self.call(5, 1, |w| put(w.class(class).object(thread))).await,
                Target::New => self.call(3, 4, |w| put(w.class(class).object(thread))).await,
            }
        };
        let b = tokio::time::timeout(INVOKE_TIMEOUT, run).await.map_err(|_| RpcError::new("invokeTimeout", "The method did not return in time; it may be waiting for a lock held by another suspended thread"))??;
        let mut r = self.reader(&b);
        Ok((r.value()?, r.value()?.object().unwrap_or(0)))
    }

    // ── 事件 ──
    pub async fn request(&self, kind: u8, suspend: Suspend, mods: &[Modifier]) -> Result<i32> {
        let b = self
            .call(15, 1, |w| {
                mods.iter().fold(w.u8(kind).u8(suspend as u8).int(mods.len() as i32), |w, m| match m {
                    Modifier::Count(n) => w.u8(1).int(*n),
                    Modifier::Thread(t) => w.u8(3).object(*t),
                    Modifier::ClassMatch(s) => w.u8(5).string(s),
                    Modifier::ClassExclude(s) => w.u8(6).string(s),
                    Modifier::Location(l) => w.u8(7).location(l),
                    Modifier::Exception { class, caught, uncaught } => w.u8(8).class(*class).bool(*caught).bool(*uncaught),
                    Modifier::Step { thread, depth } => w.u8(10).object(*thread).int(1).int(*depth as i32),
                })
            })
            .await?;
        self.reader(&b).int()
    }
    pub async fn clear(&self, kind: u8, request: i32) {
        let _ = self.call(15, 2, |w| w.u8(kind).int(request)).await;
    }
    /// 事件包：挂起方式与其中的事件。
    pub fn events(&self, b: &[u8]) -> Result<(Suspend, Vec<Event>)> {
        let mut r = self.reader(b);
        let policy = match r.u8()? {
            0 => Suspend::None,
            1 => Suspend::Thread,
            _ => Suspend::All,
        };
        let mut v = vec![];
        for _ in 0..r.count()? {
            let kind = r.u8()?;
            let request = r.int()?;
            v.push(match kind {
                event::VM_START => Event::Start { thread: r.object()? },
                event::STEP => Event::Step { request, thread: r.object()?, at: r.location()? },
                event::BREAKPOINT => Event::Breakpoint { request, thread: r.object()?, at: r.location()? },
                event::EXCEPTION => {
                    let (thread, at) = (r.object()?, r.location()?);
                    let exception = r.value()?.object().unwrap_or(0);
                    Event::Exception { request, thread, at, exception, caught: r.location()?.class != 0 }
                }
                event::CLASS_PREPARE => {
                    let thread = r.object()?;
                    r.u8()?;
                    let (class, signature) = (r.class()?, r.string()?);
                    r.int()?;
                    Event::ClassPrepare { thread, class, signature }
                }
                event::THREAD_START | event::THREAD_DEATH => {
                    r.object()?;
                    Event::Other
                }
                event::CLASS_UNLOAD => {
                    r.string()?;
                    Event::Other
                }
                event::VM_DEATH => Event::Death,
                _ => return Err(RpcError::new("jdwp", format!("Unexpected event {kind}"))),
            });
        }
        Ok((policy, v))
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Target {
    Object(u64),
    Class,
    Interface,
    New,
}

/// `Ljava/util/Map$Entry;` → `java.util.Map$Entry`，`[I` → `int[]`。
pub fn readable(signature: &str) -> String {
    let dims = signature.len() - signature.trim_start_matches('[').len();
    let base = match &signature[dims..] {
        "Z" => "boolean",
        "B" => "byte",
        "C" => "char",
        "S" => "short",
        "I" => "int",
        "J" => "long",
        "F" => "float",
        "D" => "double",
        "V" => "void",
        s => return s.strip_prefix('L').unwrap_or(s).trim_end_matches(';').replace('/', ".") + &"[]".repeat(dims),
    };
    base.to_string() + &"[]".repeat(dims)
}
/// 去掉包名：`java.util.Map$Entry` → `Map.Entry`。
pub fn short(name: &str) -> String {
    let (base, dims) = name.split_at(name.find('[').unwrap_or(name.len()));
    let s = base.rsplit('.').next().unwrap_or(base);
    // 匿名类与 lambda 名字里的 `$1` 保留原样。
    let nested = s.split('$').skip(1).all(|p| p.starts_with(|c: char| c.is_alphabetic()));
    format!("{}{dims}", if nested { s.replace('$', ".") } else { s.to_string() })
}
/// 方法签名里的参数类型与返回类型。
pub fn split_signature(s: &str) -> (Vec<String>, String) {
    let Some((args, ret)) = s.strip_prefix('(').and_then(|s| s.split_once(')')) else { return (vec![], s.into()) };
    let mut v = vec![];
    let b = args.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let start = i;
        while i < b.len() && b[i] == b'[' {
            i += 1;
        }
        if b.get(i) == Some(&b'L') {
            while i < b.len() && b[i] != b';' {
                i += 1;
            }
        }
        i += 1;
        v.push(args[start..i.min(b.len())].to_string());
    }
    (v, ret.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!((readable("Ljava/util/Map$Entry;"), readable("[[I"), readable("[Ljava/lang/String;")), ("java.util.Map$Entry".into(), "int[][]".into(), "java.lang.String[]".into()));
        assert_eq!((short("java.util.Map$Entry"), short("a.B$1"), short("a.b.C[]"), short("int")), ("Map.Entry".into(), "B$1".into(), "C[]".into(), "int".into()));
        assert_eq!(split_signature("(I[Ljava/lang/String;[[JLa/B;)V"), (vec!["I".into(), "[Ljava/lang/String;".into(), "[[J".into(), "La/B;".into()], "V".into()));
        assert_eq!(split_signature("()Ljava/lang/Object;"), (vec![], "Ljava/lang/Object;".into()));
    }
}
