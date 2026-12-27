//! JDWP 数据包的编码与解码。整数一律大端；各类编号的长度由 JVM 告知。
use crate::error::{Result, RpcError};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sizes {
    pub field: usize,
    pub method: usize,
    pub object: usize,
    pub reference: usize,
    pub frame: usize,
}
impl Default for Sizes {
    fn default() -> Self {
        Self { field: 8, method: 8, object: 8, reference: 8, frame: 8 }
    }
}

/// 类型签名的首字符。
pub mod tag {
    pub const OBJECT: u8 = b'L';
    pub const STRING: u8 = b's';
    pub const VOID: u8 = b'V';
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Value {
    Void,
    Boolean(bool),
    Byte(i8),
    Char(u16),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    /// `id` 为 0 表示 null。tag 区分字符串、数组、线程、类对象等。
    Object { tag: u8, id: u64 },
}
impl Value {
    pub const NULL: Value = Value::Object { tag: tag::OBJECT, id: 0 };
    pub fn tag(&self) -> u8 {
        match self {
            Value::Void => tag::VOID,
            Value::Boolean(_) => b'Z',
            Value::Byte(_) => b'B',
            Value::Char(_) => b'C',
            Value::Short(_) => b'S',
            Value::Int(_) => b'I',
            Value::Long(_) => b'J',
            Value::Float(_) => b'F',
            Value::Double(_) => b'D',
            Value::Object { tag, .. } => *tag,
        }
    }
    pub fn object(&self) -> Option<u64> {
        match self {
            Value::Object { id, .. } => Some(*id),
            _ => None,
        }
    }
}

/// 代码中的一处：类、方法、字节码位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Location {
    pub kind: u8,
    pub class: u64,
    pub method: u64,
    pub index: u64,
}

#[derive(Clone)]
pub struct Writer {
    pub buf: Vec<u8>,
    sizes: Sizes,
}
impl Writer {
    pub fn new(sizes: Sizes) -> Self {
        Self { buf: vec![], sizes }
    }
    pub fn u8(mut self, v: u8) -> Self {
        self.buf.push(v);
        self
    }
    pub fn bool(self, v: bool) -> Self {
        self.u8(v as u8)
    }
    pub fn int(mut self, v: i32) -> Self {
        self.buf.extend(v.to_be_bytes());
        self
    }
    pub fn long(mut self, v: u64) -> Self {
        self.buf.extend(v.to_be_bytes());
        self
    }
    fn id(mut self, v: u64, size: usize) -> Self {
        self.buf.extend(&v.to_be_bytes()[8 - size.min(8)..]);
        self
    }
    pub fn object(self, v: u64) -> Self {
        let n = self.sizes.object;
        self.id(v, n)
    }
    pub fn class(self, v: u64) -> Self {
        let n = self.sizes.reference;
        self.id(v, n)
    }
    pub fn method(self, v: u64) -> Self {
        let n = self.sizes.method;
        self.id(v, n)
    }
    pub fn field(self, v: u64) -> Self {
        let n = self.sizes.field;
        self.id(v, n)
    }
    pub fn frame(self, v: u64) -> Self {
        let n = self.sizes.frame;
        self.id(v, n)
    }
    pub fn string(mut self, s: &str) -> Self {
        self = self.int(s.len() as i32);
        self.buf.extend(s.as_bytes());
        self
    }
    pub fn bytes(mut self, b: &[u8]) -> Self {
        self = self.int(b.len() as i32);
        self.buf.extend(b);
        self
    }
    pub fn location(self, l: &Location) -> Self {
        self.u8(l.kind).class(l.class).method(l.method).long(l.index)
    }
    /// 不带类型标记的值，类型由接收方已知的签名决定。
    pub fn raw(mut self, v: &Value) -> Self {
        match *v {
            Value::Void => {}
            Value::Boolean(b) => self.buf.push(b as u8),
            Value::Byte(b) => self.buf.push(b as u8),
            Value::Char(c) => self.buf.extend(c.to_be_bytes()),
            Value::Short(s) => self.buf.extend(s.to_be_bytes()),
            Value::Int(i) => self.buf.extend(i.to_be_bytes()),
            Value::Long(l) => self.buf.extend(l.to_be_bytes()),
            Value::Float(f) => self.buf.extend(f.to_be_bytes()),
            Value::Double(d) => self.buf.extend(d.to_be_bytes()),
            Value::Object { id, .. } => return self.object(id),
        }
        self
    }
    pub fn value(self, v: &Value) -> Self {
        self.u8(v.tag()).raw(v)
    }
}

pub struct Reader<'a> {
    data: &'a [u8],
    sizes: Sizes,
}
impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8], sizes: Sizes) -> Self {
        Self { data, sizes }
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if n > self.data.len() {
            return Err(RpcError::new("jdwp", "The debugged program sent an incomplete reply"));
        }
        let (a, b) = self.data.split_at(n);
        self.data = b;
        Ok(a)
    }
    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    pub fn bool(&mut self) -> Result<bool> {
        Ok(self.u8()? != 0)
    }
    pub fn int(&mut self) -> Result<i32> {
        Ok(i32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }
    /// 元素个数；负数当作 0。
    pub fn count(&mut self) -> Result<usize> {
        Ok(self.int()?.max(0) as usize)
    }
    pub fn long(&mut self) -> Result<u64> {
        Ok(u64::from_be_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn id(&mut self, size: usize) -> Result<u64> {
        Ok(self.take(size)?.iter().fold(0, |a, b| a << 8 | u64::from(*b)))
    }
    pub fn object(&mut self) -> Result<u64> {
        self.id(self.sizes.object)
    }
    pub fn class(&mut self) -> Result<u64> {
        self.id(self.sizes.reference)
    }
    pub fn method(&mut self) -> Result<u64> {
        self.id(self.sizes.method)
    }
    pub fn field(&mut self) -> Result<u64> {
        self.id(self.sizes.field)
    }
    pub fn frame(&mut self) -> Result<u64> {
        self.id(self.sizes.frame)
    }
    pub fn string(&mut self) -> Result<String> {
        let n = self.count()?;
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
    pub fn location(&mut self) -> Result<Location> {
        Ok(Location { kind: self.u8()?, class: self.class()?, method: self.method()?, index: self.long()? })
    }
    pub fn raw(&mut self, tag: u8) -> Result<Value> {
        Ok(match tag {
            b'V' => Value::Void,
            b'Z' => Value::Boolean(self.bool()?),
            b'B' => Value::Byte(self.u8()? as i8),
            b'C' => Value::Char(u16::from_be_bytes(self.take(2)?.try_into().unwrap())),
            b'S' => Value::Short(i16::from_be_bytes(self.take(2)?.try_into().unwrap())),
            b'I' => Value::Int(self.int()?),
            b'J' => Value::Long(self.long()? as i64),
            b'F' => Value::Float(f32::from_be_bytes(self.take(4)?.try_into().unwrap())),
            b'D' => Value::Double(f64::from_be_bytes(self.take(8)?.try_into().unwrap())),
            _ => Value::Object { tag, id: self.object()? },
        })
    }
    pub fn value(&mut self) -> Result<Value> {
        let t = self.u8()?;
        self.raw(t)
    }
    /// 数组的一段：基本类型不逐个带标记，对象逐个带。
    pub fn array(&mut self) -> Result<Vec<Value>> {
        let t = self.u8()?;
        let n = self.count()?;
        let primitive = b"ZBCSIJFD".contains(&t);
        (0..n).map(|_| if primitive { self.raw(t) } else { self.value() }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let sizes = Sizes { object: 8, reference: 4, method: 4, field: 4, frame: 8 };
        let l = Location { kind: 1, class: 0xabcd, method: 7, index: 1 << 40 };
        let vals = [Value::Boolean(true), Value::Byte(-3), Value::Char(0x8ba2), Value::Short(-2), Value::Int(-1), Value::Long(i64::MIN), Value::Float(1.5), Value::Double(-0.25), Value::Object { tag: tag::STRING, id: 9 }, Value::NULL];
        let mut w = Writer::new(sizes).string("订单").location(&l).class(5).bool(true);
        for v in &vals {
            w = w.value(v);
        }
        assert_eq!(&w.buf[..10], [&[0, 0, 0, 6][..], "订单".as_bytes()].concat());
        let mut r = Reader::new(&w.buf, sizes);
        assert_eq!((r.string().unwrap(), r.location().unwrap(), r.class().unwrap(), r.bool().unwrap()), ("订单".into(), l, 5, true));
        for v in &vals {
            assert_eq!(r.value().unwrap(), *v);
        }
        assert_eq!(r.u8().unwrap_err().code, "jdwp");
        let w = Writer::new(sizes).u8(b'I').int(2).int(1).int(2);
        assert_eq!(Reader::new(&w.buf, sizes).array().unwrap(), [Value::Int(1), Value::Int(2)]);
        let w = Writer::new(sizes).u8(b'L').int(1).value(&Value::Object { tag: tag::STRING, id: 3 });
        assert_eq!(Reader::new(&w.buf, sizes).array().unwrap(), [Value::Object { tag: tag::STRING, id: 3 }]);
    }
}
