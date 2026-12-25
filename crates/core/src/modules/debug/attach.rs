//! 本机正在运行的 Java 程序，以及它们有没有开调试端口。
use crate::engine::{Engine, Project};
use crate::error::Result;
use crate::modules::sdk::{self, Kind};
use serde::Serialize;
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Serialize, PartialEq)]
pub struct Process {
    pub pid: u32,
    /// 主类或 JAR。
    pub name: String,
    /// 调试端口；没有开时为空，附加不上。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
}

pub async fn list(eng: &Arc<Engine>, p: &Project) -> Result<Vec<Process>> {
    let jps = if cfg!(windows) { "jps.exe" } else { "jps" };
    let mut homes = vec![];
    if let Some(s) = sdk::resolve(eng, p, &p.path, Kind::Java, None).await?.sdk {
        homes.push(s.home);
    }
    homes.extend(sdk::known(eng).await?.into_iter().filter(|s| s.kind == Kind::Java).map(|s| s.home));
    // JRE 里没有 jps。
    let Some(tool) = homes.iter().map(|h| h.join("bin").join(jps)).find(|f| f.is_file()) else { return Ok(vec![]) };
    let mut c = tokio::process::Command::new(tool);
    c.arg("-lv").stdin(std::process::Stdio::null()).kill_on_drop(true);
    crate::platform::hide_console(&mut c);
    let Ok(Ok(o)) = tokio::time::timeout(Duration::from_secs(15), c.output()).await else { return Ok(vec![]) };
    Ok(parse(&crate::util::decode_text(&o.stdout).text))
}

fn parse(text: &str) -> Vec<Process> {
    text.lines()
        .filter_map(|l| {
            let (pid, rest) = l.trim().split_once(' ')?;
            let (name, args) = rest.split_once(' ').unwrap_or((rest, ""));
            let name = name.trim();
            // jps 自己，以及已经读不到信息的进程。
            if name.is_empty() || name == "--" || name.ends_with("tools.jps.Jps") {
                return None;
            }
            let port = args.split_whitespace().find(|a| a.starts_with("-agentlib:jdwp=") || a.starts_with("-Xrunjdwp:")).filter(|a| a.contains("server=y")).and_then(|a| a.split("address=").nth(1)?.split(',').next()?.rsplit(':').next()?.parse().ok());
            Some(Process { pid: pid.parse().ok()?, name: name.into(), port })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_jps_output() {
        let t = "123 demo.Main -agentlib:jdwp=transport=dt_socket,server=y,suspend=n,address=127.0.0.1:5005 -Xmx1g\n9 jdk.jcmd/sun.tools.jps.Jps -Dx=1\n45 C:\\a\\app.jar -Xrunjdwp:transport=dt_socket,server=y,address=8000\n7 -- process information unavailable\n88 org.Boot -Dk=v\n";
        let p = |pid, name: &str, port| Process { pid, name: name.into(), port };
        assert_eq!(parse(t), [p(123, "demo.Main", Some(5005)), p(45, "C:\\a\\app.jar", Some(8000)), p(88, "org.Boot", None)]);
    }
}
