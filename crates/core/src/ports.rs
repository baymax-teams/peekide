//! 本机监听中的 TCP 端口，以及是谁占着。
use serde::Serialize;
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listener {
    pub port: u16,
    pub address: String,
    pub pid: u32,
    /// 程序路径；权限不足时为空。
    pub program: String,
}

/// 能连上。程序可能只监听 IPv4 或 IPv6 之一。
pub fn is_open(port: u16) -> bool {
    ["127.0.0.1", "::1"].iter().any(|a| TcpStream::connect_timeout(&SocketAddr::new(a.parse::<IpAddr>().unwrap(), port), Duration::from_millis(300)).is_ok())
}

/// `from` 起第一个没人占用的端口。
pub fn free_from(from: u16) -> Option<u16> {
    (from..=from.saturating_add(500)).find(|p| ["127.0.0.1", "0.0.0.0"].iter().all(|a| TcpListener::bind((*a, *p)).is_ok()) && !is_open(*p))
}

pub fn owner(port: u16) -> Option<Listener> {
    listeners().into_iter().find(|l| l.port == port)
}

#[cfg(windows)]
pub fn listeners() -> Vec<Listener> {
    use windows_sys::Win32::NetworkManagement::IpHelper::*;
    use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};
    let table = |family: u16| -> Vec<u32> {
        let mut size = 0u32;
        let mut buf: Vec<u32> = vec![];
        for _ in 0..4 {
            let r = unsafe { GetExtendedTcpTable(if buf.is_empty() { std::ptr::null_mut() } else { buf.as_mut_ptr().cast() }, &mut size, 1, family as u32, TCP_TABLE_OWNER_PID_LISTENER, 0) };
            if r == 0 && !buf.is_empty() {
                return buf;
            }
            buf = vec![0; size as usize / 4 + 16];
            size = (buf.len() * 4) as u32;
        }
        vec![]
    };
    let mut out: Vec<Listener> = vec![];
    // 端口按网络字节序存放在低 16 位。
    let port = |p: u32| u16::from_be(p as u16);
    let v4 = table(AF_INET);
    if let Some(n) = v4.first() {
        let rows = unsafe { std::slice::from_raw_parts(v4.as_ptr().add(1).cast::<MIB_TCPROW_OWNER_PID>(), *n as usize) };
        out.extend(rows.iter().map(|r| Listener { port: port(r.dwLocalPort), address: std::net::Ipv4Addr::from(r.dwLocalAddr.to_ne_bytes()).to_string(), pid: r.dwOwningPid, program: String::new() }));
    }
    let v6 = table(AF_INET6);
    if let Some(n) = v6.first() {
        let rows = unsafe { std::slice::from_raw_parts(v6.as_ptr().add(1).cast::<MIB_TCP6ROW_OWNER_PID>(), *n as usize) };
        out.extend(rows.iter().map(|r| Listener { port: port(r.dwLocalPort), address: std::net::Ipv6Addr::from(r.ucLocalAddr).to_string(), pid: r.dwOwningPid, program: String::new() }));
    }
    let mut names = std::collections::HashMap::new();
    for l in &mut out {
        l.program = names.entry(l.pid).or_insert_with(|| crate::platform::process_path(l.pid).unwrap_or_default()).clone();
    }
    tidy(out)
}

#[cfg(not(windows))]
pub fn listeners() -> Vec<Listener> {
    let exe = ["/usr/sbin/lsof", "/usr/bin/lsof"].into_iter().find(|p| std::path::Path::new(p).is_file()).unwrap_or("lsof");
    let Ok(o) = std::process::Command::new(exe).args(["-nP", "-iTCP", "-sTCP:LISTEN", "-Fpcn"]).output() else { return vec![] };
    let (mut pid, mut name, mut out) = (0, String::new(), vec![]);
    for l in String::from_utf8_lossy(&o.stdout).lines() {
        match l.split_at(l.len().min(1)) {
            ("p", v) => pid = v.parse().unwrap_or(0),
            ("c", v) => name = v.to_string(),
            ("n", v) => {
                if let Some((a, p)) = v.rsplit_once(':').and_then(|(a, p)| Some((a, p.parse().ok()?))) {
                    out.push(Listener { port: p, address: a.trim_matches(['[', ']']).to_string(), pid, program: name.clone() });
                }
            }
            _ => {}
        }
    }
    tidy(out)
}

/// 同一进程同时监听 IPv4 与 IPv6 时只留一行。
fn tidy(mut v: Vec<Listener>) -> Vec<Listener> {
    v.sort_by(|a, b| (a.port, a.pid).cmp(&(b.port, b.pid)));
    v.dedup_by(|b, a| a.port == b.port && a.pid == b.pid);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_listener_is_found() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        assert!(is_open(port));
        let o = owner(port).unwrap();
        assert_eq!(o.pid, std::process::id());
        assert!(!o.program.is_empty());
        assert!(free_from(port).is_some_and(|p| p > port));
        drop(l);
        assert!(!is_open(port));
    }
}
