//! 从启动到退出走一遍：只有自己能连、能调用命令、父程序退出后跟着退出并收走套接字文件（Windows 上是管道）。
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[cfg(unix)]
fn connect(socket: &Path) -> std::os::unix::net::UnixStream {
    std::os::unix::net::UnixStream::connect(socket).unwrap()
}

/// 两次连接之间，下一个管道可能还没建好。
#[cfg(windows)]
fn connect(pipe: &Path) -> std::fs::File {
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        match std::fs::OpenOptions::new().read(true).write(true).open(pipe) {
            Ok(f) => return f,
            Err(e) => assert!(Instant::now() < end, "{e}"),
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn address(_dir: &Path) -> PathBuf {
    #[cfg(unix)]
    return _dir.join("s");
    #[cfg(windows)]
    return format!(r"\\.\pipe\peekide-test-{}", std::process::id()).into();
}

#[cfg(unix)]
fn only_for_me(socket: &Path) {
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(socket).unwrap().permissions().mode() & 0o777, 0o600);
}

/// 权限里只有一条，给的是当前用户。
#[cfg(windows)]
fn only_for_me(pipe: &Path) {
    use std::{ffi::c_void, os::windows::io::AsRawHandle, ptr::null_mut};
    use windows_sys::Win32::Security::{Authorization::*, DACL_SECURITY_INFORMATION};
    let text = |d: *mut c_void| unsafe {
        let (mut s, mut n) = (null_mut(), 0);
        assert_ne!(ConvertSecurityDescriptorToStringSecurityDescriptorW(d, SDDL_REVISION_1, DACL_SECURITY_INFORMATION, &mut s, &mut n), 0);
        String::from_utf16_lossy(std::slice::from_raw_parts(s, n as usize)).trim_end_matches('\0').to_owned()
    };
    let f = connect(pipe);
    let mut real = null_mut();
    assert_eq!(unsafe { GetSecurityInfo(f.as_raw_handle(), SE_KERNEL_OBJECT, DACL_SECURITY_INFORMATION, null_mut(), null_mut(), null_mut(), null_mut(), &mut real) }, 0);
    let me = Command::new("whoami").args(["/user", "/fo", "csv", "/nh"]).output().unwrap().stdout;
    let me = String::from_utf8_lossy(&me).trim().rsplit('"').nth(1).unwrap().to_owned();
    // 有的账号会显示成缩写（自带的管理员是 LA），期望的也照系统的写法转一遍再比。
    let mut wanted = null_mut();
    let sddl: Vec<u16> = format!("D:P(A;;FA;;;{me})").encode_utf16().chain([0]).collect();
    assert_ne!(unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut wanted, null_mut()) }, 0);
    assert_eq!(text(real), text(wanted));
}

fn post(socket: &Path, body: &str) -> String {
    let mut s = connect(socket);
    write!(s, "POST /rpc HTTP/1.1\r\nHost: x\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    let mut t = String::new();
    s.read_to_string(&mut t).unwrap();
    t
}

#[test]
fn serves_on_a_private_socket_and_ends_with_its_parent() {
    // 套接字路径有长度上限（macOS 约 104 字节），系统的临时目录太深。
    let dir = tempfile::Builder::new().prefix("sl").tempdir_in(if cfg!(unix) { "/tmp".into() } else { std::env::temp_dir() }).unwrap();
    let socket = address(dir.path());
    let mut p = Command::new(env!("CARGO_BIN_EXE_peekide-server")).arg(&socket).arg(dir.path().join("data")).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut line = String::new();
    BufReader::new(p.stdout.take().unwrap()).read_line(&mut line).unwrap();
    assert_eq!(line, "ready\n");
    only_for_me(&socket);
    let left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().flatten().map(|e| e.file_name()).filter(|n| n.to_string_lossy().starts_with('.')).collect();
    assert!(left.is_empty(), "{left:?}");
    let t = post(&socket, r#"{"cmd": "app.info"}"#);
    assert!(t.starts_with("HTTP/1.1 200") && t.contains("\"ok\""), "{t}");
    assert!(post(&socket, r#"{"cmd": "nope"}"#).contains("\"err\""));
    assert!(post(&socket, "not json").starts_with("HTTP/1.1 400"));
    drop(p.stdin.take());
    let end = Instant::now() + Duration::from_secs(20);
    while p.try_wait().unwrap().is_none() {
        assert!(Instant::now() < end, "没有跟着退出");
        std::thread::sleep(Duration::from_millis(50));
    }
    #[cfg(unix)]
    assert!(!socket.exists());
    #[cfg(windows)]
    assert!(std::fs::OpenOptions::new().read(true).write(true).open(&socket).is_err());
}
