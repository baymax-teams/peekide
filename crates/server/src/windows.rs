//! Windows：监听一个命名管道（`\\.\pipe\名字`）。
use std::{ffi::OsString, io, path::Path, ptr::null_mut, time::Duration};
use tokio::{net::windows::named_pipe::{NamedPipeServer, ServerOptions}, signal::windows};
use windows_sys::{
    core::PWSTR,
    Win32::{
        Foundation::{CloseHandle, LocalFree, HANDLE},
        Security::{
            Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1},
            GetTokenInformation, TokenUser, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
        },
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    },
};

pub struct Pipe {
    name: OsString,
    only_me: Descriptor,
    /// 已经建好、等着下一个连接的。总要留一个，不然对方会以为没有人在听。
    next: NamedPipeServer,
}

pub fn listen(name: &Path) -> io::Result<Pipe> {
    let (name, only_me) = (name.as_os_str().to_owned(), Descriptor::only_me()?);
    // 名字已经被别的程序占用时要失败，不能加入它。
    let next = open(&name, &only_me, true)?;
    Ok(Pipe { name, only_me, next })
}

/// 管道随进程一起消失。
pub fn unlisten(_: &Path) {}

fn open(name: &OsString, only_me: &Descriptor, first: bool) -> io::Result<NamedPipeServer> {
    let mut a = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: only_me.0, bInheritHandle: 0 };
    // 别的电脑默认就连不进来（reject_remote_clients）。
    unsafe { ServerOptions::new().first_pipe_instance(first).create_with_security_attributes_raw(name, (&raw mut a).cast()) }
}

impl axum::serve::Listener for Pipe {
    type Io = NamedPipeServer;
    type Addr = ();

    async fn accept(&mut self) -> (NamedPipeServer, ()) {
        loop {
            let came = self.next.connect().await;
            let next = loop {
                match open(&self.name, &self.only_me, false) {
                    Ok(p) => break p,
                    Err(_) => tokio::time::sleep(Duration::from_millis(200)).await,
                }
            };
            let this = std::mem::replace(&mut self.next, next);
            // 对方连上又立刻走了：等下一个。
            if came.is_ok() {
                return (this, ());
            }
        }
    }

    fn local_addr(&self) -> io::Result<()> {
        Ok(())
    }
}

/// 只给当前用户的权限。默认的权限让同一台电脑上的所有人都能读。
struct Descriptor(*mut core::ffi::c_void);
// 建好以后只读，直到释放。
unsafe impl Send for Descriptor {}
unsafe impl Sync for Descriptor {}

impl Descriptor {
    fn only_me() -> io::Result<Descriptor> {
        let text: Vec<u16> = format!("D:P(A;;GA;;;{})", my_sid()?).encode_utf16().chain([0]).collect();
        let mut d = null_mut();
        check(unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(text.as_ptr(), SDDL_REVISION_1, &mut d, null_mut()) })?;
        Ok(Descriptor(d))
    }
}

impl Drop for Descriptor {
    fn drop(&mut self) {
        unsafe { LocalFree(self.0) };
    }
}

fn my_sid() -> io::Result<String> {
    struct Token(HANDLE);
    impl Drop for Token {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.0) };
        }
    }
    unsafe {
        let mut token = Token(null_mut());
        check(OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token.0))?;
        // 按 u64 分配，结构里有指针，要对齐。
        let (mut buf, mut len) = ([0u64; 32], 0);
        check(GetTokenInformation(token.0, TokenUser, buf.as_mut_ptr().cast(), size_of_val(&buf) as u32, &mut len))?;
        let mut text: PWSTR = null_mut();
        check(ConvertSidToStringSidW((*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut text))?;
        let n = (0..).take_while(|&i| *text.add(i) != 0).count();
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, n));
        LocalFree(text.cast());
        Ok(sid)
    }
}

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// 没有 SIGTERM：转发方关掉标准输入就是要它停。这里只管控制台里的 Ctrl+C、关窗口和注销关机。
pub async fn asked_to_stop() {
    let (mut c, mut b) = (windows::ctrl_c().expect("ctrl-c"), windows::ctrl_break().expect("ctrl-break"));
    let (mut close, mut off, mut out) = (windows::ctrl_close().expect("close"), windows::ctrl_shutdown().expect("shutdown"), windows::ctrl_logoff().expect("logoff"));
    tokio::select! { _ = c.recv() => {}, _ = b.recv() => {}, _ = close.recv() => {}, _ = off.recv() => {}, _ = out.recv() => {} }
}
