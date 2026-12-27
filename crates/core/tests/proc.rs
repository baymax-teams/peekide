//! 长驻进程层：真实启动系统自带的程序。
mod common;
use slimstudio_core::proc::{environment, prepend_path, spawn, Exit, Output, Proc, Spec, Stream};
use std::ffi::OsString;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

const LONG: &str = if cfg!(windows) { "ping -n 60 127.0.0.1" } else { "sleep 60" };

fn shell(script: &str) -> (OsString, Vec<OsString>) {
    if cfg!(windows) { ("cmd".into(), vec!["/d".into(), "/c".into(), script.into()]) } else { ("sh".into(), vec!["-c".into(), script.into()]) }
}
fn spec(script: &str, dir: &Path) -> Spec {
    let (program, args) = shell(script);
    Spec { program, args, cwd: dir.into(), env: environment(true, [("SLIM_X".into(), "值 1".into())]), encoding: Some(encoding_rs::UTF_8), pty: None, deep: false }
}
fn start(s: Spec) -> (Arc<Proc>, Arc<Output>) {
    // 引擎启动时会做；否则“忽略 Ctrl+C”会从运行测试的外壳继承下来。
    slimstudio_core::platform::allow_interrupt();
    let out = Arc::new(Output::default());
    (spawn(s, out.clone(), &common::helper_exe()).unwrap(), out)
}
async fn wait(p: &Proc) -> Exit {
    tokio::time::timeout(Duration::from_secs(20), p.wait()).await.expect("process hangs")
}
async fn until(out: &Output, text: &str) {
    let end = Instant::now() + Duration::from_secs(20);
    while !out.text().contains(text) {
        assert!(Instant::now() < end, "no {text:?} in {:?}", out.text());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
/// 命令行里带有该标记的进程数。
fn count(mark: &str) -> usize {
    let o = if cfg!(windows) {
        std::process::Command::new("powershell").args(["-NoProfile", "-Command", &format!("@(Get-CimInstance Win32_Process | Where-Object {{ $_.CommandLine -like '*{mark}*' -and $_.Name -ne 'powershell.exe' }}).Count")]).output()
    } else {
        std::process::Command::new("sh").args(["-c", &format!("ps -axo command | grep -v grep | grep -c -- '{mark}'")]).output()
    };
    String::from_utf8_lossy(&o.unwrap().stdout).trim().parse().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn output_streams_and_exit_code() {
    let d = tempfile::tempdir().unwrap();
    let (p, out) = start(spec("echo out&& echo err 1>&2&& exit 3", d.path()));
    assert_eq!(wait(&p).await, Exit { code: Some(3) });
    let page = out.read(0);
    let of = |s: Stream| page.chunks.iter().filter(|c| c.stream == s).map(|c| c.text.trim().to_string()).collect::<String>();
    assert_eq!((of(Stream::Out).as_str(), of(Stream::Err).as_str()), ("out", "err"));
    // 等待已经读完的位置会一直等到超时，除非状态变化。
    let t = Instant::now();
    assert!(out.wait(page.next, Duration::from_millis(200), || false).await.chunks.is_empty() && t.elapsed() >= Duration::from_millis(190));
    assert!(out.wait(page.next, Duration::from_secs(9), || true).await.chunks.is_empty() && t.elapsed() < Duration::from_secs(2));
}

#[tokio::test(flavor = "multi_thread")]
async fn old_encodings_input_and_errors() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("gbk.txt"), encoding_rs::GBK.encode("中文输出\n").0).unwrap();
    let mut s = spec(if cfg!(windows) { "type gbk.txt" } else { "cat gbk.txt" }, d.path());
    s.encoding = Some(encoding_rs::GBK);
    let (p, out) = start(s);
    wait(&p).await;
    assert_eq!(out.text().trim(), "中文输出");

    let (p, out) = start(spec(if cfg!(windows) { "findstr x" } else { "grep x" }, d.path()));
    p.write(b"one\nxyz\n");
    p.close_input();
    assert_eq!(wait(&p).await.code, Some(0));
    assert_eq!(out.text().trim(), "xyz");

    let fail = |s: Spec| spawn(s, Default::default(), &common::helper_exe()).err().unwrap().code;
    assert_eq!(fail(Spec { program: "no-such-program".into(), ..spec("", d.path()) }), "programNotFound");
    assert_eq!(fail(Spec { cwd: d.path().join("nope"), ..spec("", d.path()) }), "noDirectory");
}

/// 程序在子进程自己的 PATH 里查找；Windows 上 `tool` 能找到 `tool.cmd`，参数原样传到。
#[tokio::test(flavor = "multi_thread")]
async fn programs_come_from_the_given_path() {
    let d = tempfile::tempdir().unwrap();
    let bin = d.path().join("bin 目录");
    std::fs::create_dir_all(&bin).unwrap();
    if cfg!(windows) {
        std::fs::write(bin.join("tool.cmd"), "@echo [%1][%2]\r\n").unwrap();
    } else {
        std::fs::write(bin.join("tool"), "#!/bin/sh\necho \"[$1][$2]\"\n").unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(bin.join("tool"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        // 别的用例恰好在启动子进程时，子进程会短暂继承刚才的写句柄，Linux 就不让执行（ETXTBSY）。
        #[cfg(unix)]
        while std::process::Command::new(bin.join("tool")).output().is_err_and(|e| e.raw_os_error() == Some(26)) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let mut env = environment(true, []);
    prepend_path(&mut env, &[bin]);
    let (p, out) = start(Spec { program: "tool".into(), args: vec!["a b".into(), "x&y".into()], cwd: d.path().into(), env, encoding: Some(encoding_rs::UTF_8), pty: None, deep: false });
    assert_eq!(wait(&p).await.code, Some(0));
    assert_eq!(out.text().trim(), if cfg!(windows) { "[\"a b\"][\"x&y\"]" } else { "[a b][x&y]" });
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_ends_the_whole_tree() {
    let d = tempfile::tempdir().unwrap();
    // 外壳之下再套一层，停止时都要结束。
    let long = LONG.replace("60", "61");
    let nested = if cfg!(windows) { format!("cmd /d /c {long}") } else { format!("sh -c '{long}; true'") };
    for force in [false, true] {
        let (p, _) = start(spec(&nested, d.path()));
        for _ in 0..100 {
            if count(&long) > 0 {
                break;
            }
        }
        let t = Instant::now();
        if force { p.kill() } else { p.stop(Duration::from_secs(10)) }
        wait(&p).await;
        assert!(t.elapsed() < Duration::from_secs(8), "graceful stop took {:?}", t.elapsed());
        assert_eq!(count(&long), 0);
    }
}

/// 应用被强行结束时，它启动的进程不能留下来占着端口。
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn processes_die_with_the_application() {
    const MARK: &str = "SLIMSTUDIO_TEST_CRASH";
    let long = LONG.replace("60", "62");
    if std::env::var_os(MARK).is_some() {
        let (_p, _) = start(spec(&format!("cmd /d /c {long}"), &std::env::temp_dir()));
        for _ in 0..100 {
            if count(&long) > 0 {
                break;
            }
        }
        println!("started {}", count(&long));
        // 不做任何清理，等同于崩溃。
        unsafe { windows_sys::Win32::System::Threading::TerminateProcess(windows_sys::Win32::System::Threading::GetCurrentProcess(), 1) };
    }
    let o = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", "processes_die_with_the_application", "--nocapture"]).env(MARK, "1").output().unwrap();
    let text = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(text.contains("started") && !text.contains("started 0"), "{text}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(count(&long), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn pseudo_terminal() {
    let d = tempfile::tempdir().unwrap();
    let mut s = spec("", d.path());
    (s.program, s.args) = if cfg!(windows) { ("cmd".into(), vec!["/d".into(), "/q".into()]) } else { ("sh".into(), vec![]) };
    s.pty = Some((80, 24));
    let (p, out) = start(s);
    p.resize(100, 30);
    p.write(if cfg!(windows) { b"echo a%SLIM_X%b\r" } else { b"echo a${SLIM_X}b\r" });
    until(&out, "a值 1b").await;
    p.write(b"exit 5\r");
    assert_eq!(wait(&p).await.code, Some(5));

    let mut s = spec(LONG, d.path());
    s.pty = Some((80, 24));
    let (p, _) = start(s);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let t = Instant::now();
    p.stop(Duration::from_secs(5));
    wait(&p).await;
    assert!(t.elapsed() < Duration::from_secs(10));
}
