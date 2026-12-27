# 由 SlimStudio 在调试 Rust 程序时加载进 CodeLLDB。
import logging
import sys

import lldb
from codelldb import interface, value

# 日志会混进程序的控制台。
logging.disable(logging.CRITICAL)


def find(frame, name):
    """按名字找变量。CodeLLDB 找不到时会改用 LLDB 的 C++ 求值器，它在 Windows 上遇到 Rust 程序会整个崩溃。"""
    v = frame.FindVariable(name)
    for kind in (lldb.eValueTypeVariableGlobal, lldb.eValueTypeVariableStatic):
        if v.IsValid():
            break
        v = frame.FindValue(name, kind)
    if not v.IsValid():
        v = frame.GetValueForVariablePath(name)
    if not v.IsValid():
        raise NameError("cannot find value `%s` in this scope" % name)
    return value.Value(v)


interface.nat_eval = find

BASIC = {
    "bool": lldb.eBasicTypeBool,
    "char": lldb.eBasicTypeChar32,
    "f32": lldb.eBasicTypeFloat,
    "f64": lldb.eBasicTypeDouble,
    "i8": lldb.eBasicTypeSignedChar,
    "i16": lldb.eBasicTypeShort,
    "i32": lldb.eBasicTypeInt,
    "i64": lldb.eBasicTypeLongLong,
    "i128": lldb.eBasicTypeInt128,
    "isize": lldb.eBasicTypeLongLong,
    "u8": lldb.eBasicTypeUnsignedChar,
    "u16": lldb.eBasicTypeUnsignedShort,
    "u32": lldb.eBasicTypeUnsignedInt,
    "u64": lldb.eBasicTypeUnsignedLongLong,
    "u128": lldb.eBasicTypeUnsignedInt128,
    "usize": lldb.eBasicTypeUnsignedLongLong,
}


def ready():
    """Rust 自带的显示脚本加载之后调用：Windows 上它认不出基本类型，`Vec<u8>` 之类显示不出来。"""
    m = sys.modules.get("lldb_providers")
    old = getattr(m, "resolve_msvc_template_arg", None)
    if not old:
        return

    def resolve(name, target):
        t = old(name, target)
        return target.GetBasicType(BASIC[name]) if name in BASIC and not t.IsValid() else t

    m.resolve_msvc_template_arg = resolve


def single():
    """宏所在的一行会对应好几处代码，每处都停就成了一次执行停几次。每个函数里只留最前面的一处。"""
    for b in lldb.debugger.GetSelectedTarget().breakpoint_iter():
        first = {}
        for loc in b:
            a = loc.GetAddress()
            start = a.GetFunction().GetStartAddress()
            if not start.IsValid():
                start = a.GetSymbol().GetStartAddress()
            key = (str(a.GetModule().GetFileSpec()), start.GetFileAddress())
            old = first.get(key)
            if old is None or a.GetFileAddress() < old.GetAddress().GetFileAddress():
                first[key] = loc
        keep = {loc.GetID() for loc in first.values()}
        for loc in b:
            if loc.IsEnabled() != (loc.GetID() in keep):
                loc.SetEnabled(loc.GetID() in keep)
