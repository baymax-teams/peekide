//! 仅 macOS 与 Linux：替应用启动调试器的小进程。
//!
//! 由调试器启动的程序不在控制台的进程组里，停止信号到不了它；这个进程收到信号后转给它。
//! CodeLLDB 不会把自己的输入输出交给程序，只能给出几个文件名，于是用命名管道在中间转接。
//!
//! 参数：放管道的目录（为空表示不用转接）、调试器、它的参数。
use std::ffi::OsString;

/// macOS 会从正式签名的应用（强化运行时）的环境里去掉 `DYLD_` 开头的变量，用户给程序设的也就到不了程序。
/// 换个名字带过来，再由 [`main`] 还原。
const CARRIED: &str = "SLIMSTUDIO_CARRIED_";

pub fn carry(env: &mut [(OsString, OsString)]) {
    for (k, _) in env {
        if k.to_str().is_some_and(|k| k.starts_with("DYLD_")) {
            *k = OsString::from(format!("{CARRIED}{}", k.to_string_lossy()));
        }
    }
}

#[cfg(not(unix))]
pub fn main(_: &[String]) -> i32 {
    2
}

#[cfg(unix)]
pub fn main(args: &[String]) -> i32 {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    let [pipes, program, rest @ ..] = args else { return 2 };
    // 在开线程之前挡住信号，由下面的线程专门接收。子进程不受影响，标准库启动它时会恢复。
    let mut set = unsafe { std::mem::zeroed::<libc::sigset_t>() };
    unsafe {
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGINT);
        libc::sigaddset(&mut set, libc::SIGTERM);
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
    }
    let mut c = Command::new(program);
    // 终端里按 Ctrl+C 会发给前台的整个进程组，不能带上调试器。
    c.args(rest).process_group(0);
    for (k, v) in std::env::vars_os() {
        if let Some(name) = k.to_str().and_then(|k| k.strip_prefix(CARRIED)) {
            c.env(name, v).env_remove(&k);
        }
    }
    let mut copying = vec![];
    if !pipes.is_empty() {
        match prepare(std::path::Path::new(pipes)) {
            Ok(l) => copying = l,
            Err(e) => {
                eprintln!("{e}");
                return 1;
            }
        }
        c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    }
    let mut child = match c.spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{program}: {e}");
            return 1;
        }
    };
    let debugger = child.id();
    std::thread::spawn(move || loop {
        let mut signal = 0;
        if unsafe { libc::sigwait(&set, &mut signal) } != 0 {
            return;
        }
        // 程序还没启动时，停的就是调试器。
        let to = program_of(debugger).unwrap_or(debugger);
        unsafe { libc::kill(to as i32, signal) };
    });
    let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(1);
    // 最后的输出还在管道里。从没启动过程序时，另一头一直没打开，不能无限等。
    let end = std::time::Instant::now() + std::time::Duration::from_secs(1);
    while copying.iter().any(|t| !t.is_finished()) && std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    code
}

/// 真正的程序。macOS 上，以及 LLDB，在它与调试器之间还隔着一层；Delve 还会另开一个自己。
#[cfg(unix)]
fn program_of(debugger: u32) -> Option<u32> {
    use crate::platform::{descendants, process_path};
    let own = process_path(debugger);
    let is = |p: &(u32, String)| !["debugserver", "lldb-server"].contains(&p.1.as_str()) && process_path(p.0) != own;
    descendants(debugger).into_iter().find(is).map(|p| p.0)
}

/// 在终端里运行时三个名字都指向终端；否则建好三个管道并开始转接，返回输出的两个线程。
#[cfg(unix)]
fn prepare(dir: &std::path::Path) -> std::io::Result<Vec<std::thread::JoinHandle<()>>> {
    use std::io::{Error, IsTerminal};
    use std::os::fd::FromRawFd;
    use std::os::unix::ffi::OsStrExt;
    if std::io::stdin().is_terminal() {
        let name = unsafe { libc::ttyname(0) };
        if name.is_null() {
            return Err(Error::last_os_error());
        }
        let tty = std::ffi::OsStr::from_bytes(unsafe { std::ffi::CStr::from_ptr(name) }.to_bytes());
        for n in ["in", "out", "err"] {
            std::os::unix::fs::symlink(tty, dir.join(n))?;
        }
        return Ok(vec![]);
    }
    let paths = ["in", "out", "err"].map(|n| dir.join(n));
    for p in &paths {
        let name = std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(Error::other)?;
        if unsafe { libc::mkfifo(name.as_ptr(), 0o600) } != 0 {
            return Err(Error::last_os_error());
        }
    }
    let [input, out, err] = paths;
    // 打开管道会一直等到另一头也打开，所以各用一个线程。
    let copy = |from: std::path::PathBuf, fd: i32| {
        std::thread::spawn(move || {
            let mut to = std::mem::ManuallyDrop::new(unsafe { std::fs::File::from_raw_fd(fd) });
            if let Ok(mut f) = std::fs::File::open(from) {
                let _ = std::io::copy(&mut f, &mut *to);
            }
        })
    };
    std::thread::spawn(move || {
        if let Ok(mut to) = std::fs::OpenOptions::new().write(true).open(input) {
            let mut from = std::mem::ManuallyDrop::new(unsafe { std::fs::File::from_raw_fd(0) });
            let _ = std::io::copy(&mut *from, &mut to);
        }
    });
    Ok(vec![copy(out, 1), copy(err, 2)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_only_dyld_variables_are_renamed() {
        let mut env: Vec<(OsString, OsString)> = [("DYLD_LIBRARY_PATH", "/a b"), ("PATH", "/bin"), ("MY_DYLD_X", "1")].map(|(k, v)| (k.into(), v.into())).into();
        carry(&mut env);
        assert_eq!(env.iter().map(|(k, _)| k.to_str().unwrap()).collect::<Vec<_>>(), ["SLIMSTUDIO_CARRIED_DYLD_LIBRARY_PATH", "PATH", "MY_DYLD_X"]);
        assert_eq!(env[0].1, "/a b");
    }
}
