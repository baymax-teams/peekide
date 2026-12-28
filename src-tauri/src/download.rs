//! 断线续传的下载：边下边写进临时文件，连接断开后从断点接着来。
//!
//! 内容对不对由调用方核对签名，这里只保证每个字节接在正确的位置上。
use std::path::{Path, PathBuf};
use std::time::Duration;
use tauri_plugin_updater::Update;
use tokio::fs::{File, OpenOptions};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};
use reqwest::{header, Client, StatusCode};

/// 下载慢不要紧，这么久没有一个字节才算断了。
const STALLED: Duration = Duration::from_secs(30);
/// 接连这么多次一个字节都没拿到才放弃；每次有进展都重新计数。
const TRIES: u32 = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Progress {
    pub received: u64,
    pub total: Option<u64>,
    /// 连接断了，正等着重试。
    pub waiting: bool,
}

enum Stop {
    /// 线路问题，稍后从断点再来。
    Retry(String),
    /// 再试也没用：文件不存在、磁盘写不进去。
    Fatal(String),
}

/// 每一份更新包对应一个文件名。取自签名，同一版本重新打包后不会接到旧的那份后面。
pub fn part_file(dir: &Path, update: &Update) -> PathBuf {
    dir.join(format!("{}-{}.part", update.version, &slimstudio_core::util::sha1_hex(update.signature.as_bytes())[..16]))
}

/// 只留下 `keep`，其余是以前版本没下完或已经装过的。
pub fn clean(dir: &Path, keep: Option<&Path>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "part") && Some(p.as_path()) != keep {
            let _ = std::fs::remove_file(p);
        }
    }
}

fn wait(failures: u32) -> Duration {
    // 测试里不必真等。
    if cfg!(test) { Duration::from_millis(2) } else { Duration::from_secs([1, 2, 4, 8, 15, 30][failures.min(6) as usize - 1]) }
}

/// 下载到 `part`，已有的部分不重复下载。返回时文件是完整的，但还没有核对签名。
pub async fn fetch(client: &Client, url: &str, part: &Path, mut on: impl FnMut(Progress)) -> Result<(), String> {
    if let Some(d) = part.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let mut file = OpenOptions::new().create(true).truncate(false).write(true).open(part).await.map_err(|e| e.to_string())?;
    let mut at = Progress { received: file.metadata().await.map_err(|e| e.to_string())?.len(), total: None, waiting: false };
    on(at);
    let mut failures = 0;
    loop {
        let before = at.received;
        match attempt(client, url, &mut file, &mut at, &mut on).await {
            Ok(()) => return file.sync_all().await.map_err(|e| e.to_string()),
            Err(Stop::Fatal(e)) => return Err(e),
            Err(Stop::Retry(e)) => {
                failures = if at.received > before { 1 } else { failures + 1 };
                if failures > TRIES {
                    return Err(e);
                }
                at.waiting = true;
                on(at);
                tokio::time::sleep(wait(failures)).await;
                at.waiting = false;
            }
        }
    }
}

/// 从头再来：服务器不支持从中间开始，或者手里的这份对不上。
async fn restart(file: &mut File, at: &mut Progress) -> Result<(), Stop> {
    let disk = |e: std::io::Error| Stop::Fatal(e.to_string());
    file.set_len(0).await.map_err(disk)?;
    file.seek(std::io::SeekFrom::Start(0)).await.map_err(disk)?;
    at.received = 0;
    Ok(())
}

/// `bytes 100-199/200` 中的起点与总长。
fn content_range(v: &str) -> Option<(u64, u64)> {
    let (range, total) = v.strip_prefix("bytes ")?.split_once('/')?;
    Some((range.split_once('-')?.0.trim().parse().ok()?, total.trim().parse().ok()?))
}

async fn attempt(client: &Client, url: &str, file: &mut File, at: &mut Progress, on: &mut impl FnMut(Progress)) -> Result<(), Stop> {
    // reqwest 的说明只有笼统的一句，真正的原因在里层。
    let network = |e: reqwest::Error| {
        let mut s = &e as &dyn std::error::Error;
        while let Some(x) = s.source() {
            s = x;
        }
        Stop::Retry(s.to_string())
    };
    let stalled = |_| Stop::Retry("the connection stalled".into());
    let mut req = client.get(url).header(header::ACCEPT, "application/octet-stream");
    if at.received > 0 {
        req = req.header(header::RANGE, format!("bytes={}-", at.received));
    }
    let mut res = tokio::time::timeout(STALLED, req.send()).await.map_err(stalled)?.map_err(network)?;
    let head = |name| res.headers().get(name).and_then(|v| v.to_str().ok());
    match res.status() {
        StatusCode::PARTIAL_CONTENT => match head(header::CONTENT_RANGE).and_then(content_range) {
            Some((start, total)) if start == at.received => at.total = Some(total),
            _ => {
                restart(file, at).await?;
                return Err(Stop::Retry("unexpected range in the reply".into()));
            }
        },
        StatusCode::OK => {
            at.total = head(header::CONTENT_LENGTH).and_then(|v| v.parse().ok());
            restart(file, at).await?;
        }
        // 上次其实已经下完，或者手里的比服务器上的还长。
        StatusCode::RANGE_NOT_SATISFIABLE => {
            if head(header::CONTENT_RANGE).and_then(|v| v.strip_prefix("bytes */")?.parse::<u64>().ok()) == Some(at.received) {
                return Ok(());
            }
            restart(file, at).await?;
            return Err(Stop::Retry("unexpected range in the reply".into()));
        }
        s if s.is_server_error() || matches!(s, StatusCode::REQUEST_TIMEOUT | StatusCode::TOO_MANY_REQUESTS) => return Err(Stop::Retry(format!("the server replied {s}"))),
        s => return Err(Stop::Fatal(format!("the server replied {s}"))),
    }
    let disk = |e: std::io::Error| Stop::Fatal(e.to_string());
    file.seek(std::io::SeekFrom::Start(at.received)).await.map_err(disk)?;
    on(*at);
    while let Some(chunk) = tokio::time::timeout(STALLED, res.chunk()).await.map_err(stalled)?.map_err(network)? {
        file.write_all(&chunk).await.map_err(disk)?;
        at.received += chunk.len() as u64;
        on(*at);
    }
    file.flush().await.map_err(disk)?;
    match at.total {
        Some(t) if at.received < t => Err(Stop::Retry("the connection was closed early".into())),
        Some(t) if at.received > t => {
            restart(file, at).await?;
            Err(Stop::Retry("the reply was longer than announced".into()))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::io::AsyncReadExt;
    use tokio::net::TcpListener;

    /// 服务器对每次请求怎么做。
    #[derive(Clone, Copy)]
    enum Act {
        /// 照常回答，但发出这么多字节后断开；None 为发完。
        Send(Option<usize>),
        /// 不理会 Range，从头发。
        Whole,
        Status(&'static str),
        /// 接受连接后立刻断开。
        Drop,
    }

    fn data() -> Vec<u8> {
        (0..200_000u32).map(|i| (i * 7 % 251) as u8).collect()
    }

    /// 依次按 `acts` 回答，最后一个反复使用；返回地址与收到的 Range 起点。
    async fn serve(acts: Vec<Act>) -> (String, Arc<Mutex<Vec<Option<u64>>>>) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/x", l.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(vec![]));
        let log = seen.clone();
        tokio::spawn(async move {
            for n in 0.. {
                let (mut s, _) = l.accept().await.unwrap();
                let act = acts[n.min(acts.len() - 1)];
                let mut buf = vec![0; 4096];
                let k = s.read(&mut buf).await.unwrap();
                let from = String::from_utf8_lossy(&buf[..k]).to_lowercase().split("range: bytes=").nth(1).and_then(|r| r.split('-').next()?.parse::<u64>().ok());
                log.lock().unwrap().push(from);
                let all = data();
                let (head, body) = match act {
                    Act::Drop => continue,
                    Act::Status(s) => (format!("HTTP/1.1 {s}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"), vec![]),
                    Act::Send(_) if from.is_some_and(|f| f >= all.len() as u64) => (format!("HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", all.len()), vec![]),
                    Act::Send(cut) if from.is_some() => {
                        let f = from.unwrap() as usize;
                        let rest = &all[f..];
                        (format!("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {f}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", all.len() - 1, all.len(), rest.len()), rest[..cut.unwrap_or(rest.len()).min(rest.len())].to_vec())
                    }
                    Act::Send(cut) => (format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", all.len()), all[..cut.unwrap_or(all.len())].to_vec()),
                    Act::Whole => (format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", all.len()), all),
                };
                let _ = s.write_all(head.as_bytes()).await;
                let _ = s.write_all(&body).await;
                let _ = s.shutdown().await;
            }
        });
        (url, seen)
    }

    async fn run(acts: Vec<Act>, existing: Option<&[u8]>) -> (Result<Vec<u8>, String>, Vec<Option<u64>>, Vec<Progress>) {
        #[allow(deprecated)] // 与更新插件用同一个。
        let _ = rustls::crypto::ring::default_provider().install_default();
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("updates").join("a.part");
        if let Some(b) = existing {
            std::fs::create_dir_all(part.parent().unwrap()).unwrap();
            std::fs::write(&part, b).unwrap();
        }
        let (url, seen) = serve(acts).await;
        let mut steps = vec![];
        let client = Client::builder().no_proxy().build().unwrap();
        let r = fetch(&client, &url, &part, |p| steps.push(p)).await;
        let seen = seen.lock().unwrap().clone();
        (r.map(|_| std::fs::read(&part).unwrap()), seen, steps)
    }

    #[tokio::test]
    async fn plain_download() {
        let (r, seen, steps) = run(vec![Act::Send(None)], None).await;
        assert_eq!(r.unwrap(), data());
        assert_eq!(seen, [None]);
        assert_eq!(steps.last().unwrap(), &Progress { received: 200_000, total: Some(200_000), waiting: false });
    }

    #[tokio::test]
    async fn resumes_where_the_connection_broke() {
        let (r, seen, steps) = run(vec![Act::Send(Some(50_000)), Act::Drop, Act::Send(Some(30_000)), Act::Status("503 Service Unavailable"), Act::Send(None)], None).await;
        assert_eq!(r.unwrap(), data());
        assert_eq!(seen, [None, Some(50_000), Some(50_000), Some(80_000), Some(80_000)]);
        assert!(steps.iter().any(|p| p.waiting && p.received == 50_000));
        // 进度只会往前走。
        assert!(steps.windows(2).all(|w| w[0].received <= w[1].received));
    }

    #[tokio::test]
    async fn many_short_connections_still_finish() {
        let (r, seen, _) = run(vec![Act::Send(Some(9_000))], None).await;
        assert_eq!(r.unwrap(), data());
        assert!(seen.len() > TRIES as usize * 2, "{}", seen.len());
    }

    #[tokio::test]
    async fn continues_a_file_left_by_an_earlier_run() {
        let (r, seen, _) = run(vec![Act::Send(None)], Some(&data()[..120_000])).await;
        assert_eq!(r.unwrap(), data());
        assert_eq!(seen, [Some(120_000)]);
        // 上次已经下完，只是没来得及安装。
        let (r, seen, _) = run(vec![Act::Send(None)], Some(&data())).await;
        assert_eq!(r.unwrap(), data());
        assert_eq!(seen, [Some(200_000)]);
        // 比服务器上的还长，只能重来。
        let (r, seen, _) = run(vec![Act::Send(None)], Some(&[0; 200_001])).await;
        assert_eq!(r.unwrap(), data());
        assert_eq!(seen, [Some(200_001), None]);
    }

    #[tokio::test]
    async fn starts_over_when_ranges_are_not_supported() {
        let (r, seen, _) = run(vec![Act::Send(Some(50_000)), Act::Whole], None).await;
        assert_eq!(r.unwrap(), data());
        assert_eq!(seen, [None, Some(50_000)]);
    }

    #[tokio::test]
    async fn gives_up_and_keeps_what_it_has() {
        let (r, seen, steps) = run(vec![Act::Send(Some(50_000)), Act::Drop], None).await;
        assert!(r.is_err());
        assert_eq!(seen.len(), 1 + TRIES as usize);
        assert_eq!(steps.last().unwrap().received, 50_000);
        // 文件不存在时不必重试。
        let (r, seen, _) = run(vec![Act::Status("404 Not Found")], None).await;
        assert_eq!((r.unwrap_err().as_str(), seen.len()), ("the server replied 404 Not Found", 1));
    }

    #[test]
    fn cleaning_keeps_only_the_current_one() {
        let d = tempfile::tempdir().unwrap();
        for n in ["a.part", "b.part", "c.txt"] {
            std::fs::write(d.path().join(n), "x").unwrap();
        }
        clean(d.path(), Some(&d.path().join("a.part")));
        assert!(d.path().join("a.part").exists() && !d.path().join("b.part").exists() && d.path().join("c.txt").exists());
        clean(&d.path().join("none"), None);
    }
}
