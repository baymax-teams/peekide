//! 从启动到退出走一遍：只有自己能连、能调用命令、父程序退出后跟着退出并收走套接字文件。
#![cfg(unix)]
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::{fs::PermissionsExt, net::UnixStream};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn post(socket: &std::path::Path, body: &str) -> String {
    let mut s = UnixStream::connect(socket).unwrap();
    write!(s, "POST /rpc HTTP/1.1\r\nHost: x\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    let mut t = String::new();
    s.read_to_string(&mut t).unwrap();
    t
}

#[test]
fn serves_on_a_private_socket_and_ends_with_its_parent() {
    // 套接字路径有长度上限（macOS 约 104 字节），系统的临时目录太深。
    let dir = tempfile::Builder::new().prefix("sl").tempdir_in("/tmp").unwrap();
    let socket = dir.path().join("s");
    let mut p = Command::new(env!("CARGO_BIN_EXE_peekide-server")).arg(&socket).arg(dir.path().join("data")).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut line = String::new();
    BufReader::new(p.stdout.take().unwrap()).read_line(&mut line).unwrap();
    assert_eq!(line, "ready\n");
    assert_eq!(std::fs::metadata(&socket).unwrap().permissions().mode() & 0o777, 0o600);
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
    assert!(!socket.exists());
}
