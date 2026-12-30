//! 本机监听中的 TCP 端口，以及是谁占着。
use parking_lot::Mutex;
use serde::Serialize;
use std::collections::BTreeSet;
#[cfg(not(windows))]
use std::net::IpAddr;
use std::net::{SocketAddr, TcpStream};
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

/// 本机能连上。程序可能只监听 IPv4 或 IPv6 之一。
#[cfg(windows)]
pub fn is_open(port: u16) -> bool {
    // 没人监听时，Windows 要反复试 0.3 秒以上才说连不上；查监听列表不用等。
    table().iter().any(|l| l.port == port && ["127.0.0.1", "0.0.0.0", "::1", "::"].contains(&l.address.as_str()))
}
#[cfg(not(windows))]
pub fn is_open(port: u16) -> bool {
    ["127.0.0.1", "::1"].iter().any(|a| TcpStream::connect_timeout(&SocketAddr::new(a.parse::<IpAddr>().unwrap(), port), Duration::from_millis(300)).is_ok())
}

/// 程序就绪了没有。监听列表里没有的再连一下：WSL 与本机共用网络时，它里面的程序连得上，却不在列表里。
pub fn answers(port: u16) -> bool {
    is_open(port) || cfg!(windows) && connects(port)
}
fn connects(port: u16) -> bool {
    TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_millis(300)).is_ok()
}

static HELD: Mutex<BTreeSet<u16>> = Mutex::new(BTreeSet::new());

/// 已经分给某个程序、但它可能还没开始监听的端口。放掉之前不会再分给别人。
pub struct Held(u16);
impl Held {
    pub fn port(&self) -> u16 {
        self.0
    }
}
impl Drop for Held {
    fn drop(&mut self) {
        HELD.lock().remove(&self.0);
    }
}

/// 没人占用这个地址。只绑定、不监听：在所有网卡上监听哪怕一瞬间，Windows 防火墙也会弹窗询问用户。
fn can_bind(ip: [u8; 4], port: u16) -> bool {
    tokio::net::TcpSocket::new_v4().is_ok_and(|s| {
        // 与程序监听时的做法一致，刚关闭的连接不算占用。
        #[cfg(unix)]
        let _ = s.set_reuseaddr(true);
        s.bind((ip, port).into()).is_ok()
    })
}

fn free_in(from: u16, held: &BTreeSet<u16>) -> Option<u16> {
    (from..=from.saturating_add(500)).find(|p| !held.contains(p) && [[127, 0, 0, 1], [0, 0, 0, 0]].into_iter().all(|ip| can_bind(ip, *p)) && !is_open(*p))
}

/// `from` 起第一个没人占用的端口。
pub fn free_from(from: u16) -> Option<u16> {
    free_in(from, &HELD.lock().clone())
}

/// 同上，并留住它。
pub fn hold_from(from: u16) -> Option<Held> {
    let mut held = HELD.lock();
    let p = free_in(from, &held)?;
    held.insert(p);
    Some(Held(p))
}

/// 只要这一个端口；已被占用或分出去时返回 None。
pub fn hold(port: u16) -> Option<Held> {
    let mut held = HELD.lock();
    // 不能用 then_some：条件不成立时它也会造出一个 Held，随即析构，再去要同一把锁。
    (!is_open(port) && held.insert(port)).then(|| Held(port))
}

pub fn owner(port: u16) -> Option<Listener> {
    listeners().into_iter().find(|l| l.port == port)
}

#[cfg(windows)]
pub fn listeners() -> Vec<Listener> {
    let mut out = table();
    let mut names = std::collections::HashMap::new();
    for l in &mut out {
        l.program = names.entry(l.pid).or_insert_with(|| crate::platform::process_path(l.pid).unwrap_or_default()).clone();
    }
    tidy(out)
}

/// 系统的监听列表，没有程序名。
#[cfg(windows)]
fn table() -> Vec<Listener> {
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
    out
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
    use std::net::TcpListener;

    #[test]
    fn own_listener_is_found() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        assert!(is_open(port));
        // 没人监听时也要马上知道：每次启动带端口的程序都先查。
        let t = std::time::Instant::now();
        assert!(!is_open(1));
        assert!(t.elapsed() < Duration::from_millis(200), "{:?}", t.elapsed());
        let o = owner(port).unwrap();
        assert_eq!(o.pid, std::process::id());
        assert!(!o.program.is_empty());
        assert!(free_from(port).is_some_and(|p| p > port));
        // 分出去还没用上的端口不能再分一次。
        let (a, b) = (hold_from(port).unwrap(), hold_from(port).unwrap());
        assert!(a.port() != b.port() && hold(a.port()).is_none() && free_from(a.port()) != Some(a.port()));
        let p = a.port();
        drop(a);
        assert!(hold(p).is_some());
        drop(l);
        // 有连上却没被接收的连接时，系统要过一会儿才真正关掉。
        assert!((0..60).any(|_| !is_open(port) || (std::thread::sleep(Duration::from_millis(50)), false).1));
    }
}
