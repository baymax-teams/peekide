//! 应用自己的日志：启动信息、崩溃和内部错误。只在本机，不含文件内容；超过 1 MB 换一份，旧的留一份。
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const LIMIT: u64 = 1 << 20;
static FILE: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn init(data_dir: &Path) {
    let dir = data_dir.join("logs");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    *FILE.lock().unwrap() = Some(dir.join("slimstudio.log"));
    write(&format!("start {} {} {}", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH));
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        write(&format!("panic {info}\n{}", std::backtrace::Backtrace::force_capture()));
        default(info);
    }));
}

pub fn write(line: &str) {
    // 崩溃时可能正持有锁，写不了就算了，不能再卡住。
    let Ok(g) = FILE.try_lock() else { return };
    let Some(p) = g.as_ref() else { return };
    if std::fs::metadata(p).is_ok_and(|m| m.len() > LIMIT) {
        let _ = std::fs::rename(p, p.with_extension("old.log"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
        let _ = writeln!(f, "{} {}", utc(t), line.trim_end());
    }
}

/// 年月日时分秒（UTC）。算法见 Howard Hinnant 的 civil_from_days。
fn utc(t: i64) -> String {
    let (days, s) = (t.div_euclid(86_400), t.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    format!("{:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", yoe + era * 400 + i64::from(m <= 2), s / 3600, s / 60 % 60, s % 60)
}

#[cfg(test)]
mod tests {
    #[test]
    fn dates() {
        assert_eq!(super::utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(super::utc(951_827_696), "2000-02-29T12:34:56Z");
        assert_eq!(super::utc(1_798_285_425), "2026-12-26T11:43:45Z");
    }

    #[test]
    fn rotates_and_survives_a_missing_directory() {
        super::write("not initialised");
        let d = std::env::temp_dir().join(format!("slimstudio-log-{}", std::process::id()));
        super::init(&d);
        let p = d.join("logs/slimstudio.log");
        assert!(std::fs::read_to_string(&p).unwrap().contains(" start "));
        std::fs::write(&p, vec![b'x'; super::LIMIT as usize + 1]).unwrap();
        super::write("after");
        assert!(std::fs::read_to_string(&p).unwrap().ends_with("after\n"));
        assert!(p.with_extension("old.log").exists());
        let _ = std::fs::remove_dir_all(d);
    }
}
