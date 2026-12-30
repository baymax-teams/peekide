//! 调试用例共用的部分：准备一个项目、启动、等它停下、读取与操作。
use super::*;
use std::time::{Duration, Instant};

pub struct D {
    pub env: TestEnv,
    pub id: String,
    pub dir: PathBuf,
    /// 最近一次启动的配置。
    started: std::sync::Mutex<Value>,
}
pub struct At<'a> {
    pub d: &'a D,
    pub s: String,
    pub seq: u64,
    pub thread: Value,
    pub reason: Value,
    pub frame: usize,
}

impl D {
    pub async fn new(files: &[(&str, &str)]) -> Self {
        let env = TestEnv::new().await;
        let dir = env.root_dir().join("项目 a");
        for (f, text) in files {
            let p = native(dir.clone(), f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        let p = env.eng.register_project(&dir, vec![]);
        Self { env, id: p.id.clone(), dir, started: Default::default() }
    }
    pub fn file(&self, path: &str) -> Value {
        json!({"root": self.dir, "path": path})
    }
    pub fn line(&self, path: &str, mark: &str) -> u64 {
        let text = std::fs::read_to_string(native(self.dir.clone(), path)).unwrap();
        text.lines().position(|l| l.contains(&format!("@{mark}"))).unwrap_or_else(|| panic!("no @{mark}")) as u64
    }
    pub async fn point(&self, path: &str, mark: &str, extra: Value) -> String {
        let mut b = json!({"file": self.file(path), "line": self.line(path, mark)});
        b.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        self.env.ok("debug.setBreakpoint", json!({"project": self.id, "breakpoint": b})).await["id"].as_str().unwrap().into()
    }
    pub async fn remove(&self, id: &str) {
        self.env.ok("debug.removeBreakpoints", json!({"project": self.id, "ids": [id]})).await;
    }
    pub async fn start(&self, mut config: Value) {
        config["env"] = json!({"NO_COLOR": "1"});
        *self.started.lock().unwrap() = config.clone();
        self.env.ok("run.start", json!({"project": self.id, "config": config, "options": {"debug": true}})).await;
    }
    pub async fn session(&self) -> Value {
        let s = self.env.ok("debug.sessions", json!({"project": self.id})).await;
        s.as_array().unwrap().last().cloned().unwrap_or_default()
    }
    pub async fn output(&self) -> String {
        let l = self.env.ok("run.list", json!({"project": self.id})).await;
        let Some(s) = l["sessions"].as_array().unwrap().last().cloned() else { return String::new() };
        let o = self.env.ok("run.read", json!({"session": s["id"], "from": 0})).await;
        format!("{}{}", o["chunks"].as_array().unwrap().iter().map(|c| c["text"].as_str().unwrap()).collect::<String>(), if s["error"].is_null() { String::new() } else { s["error"].to_string() })
    }
    pub async fn wait<T>(&self, what: &str, f: impl AsyncFn() -> Option<T>) -> T {
        // 流水线上第一次启动某个程序，偶尔要等杀毒扫描几十秒。
        let end = Instant::now() + Duration::from_secs(60);
        loop {
            if let Some(v) = f().await {
                return v;
            }
            assert!(Instant::now() < end, "{what}: {} {}", self.session().await, self.output().await);
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    }
    /// debugpy 另起一个辅助进程，写死了只等 30 秒，流水线的 Intel Mac 偶尔起不来那么快。用户的程序还没开始就退出了，再启动一次。
    async fn start_again_if_too_slow(&self) {
        let fresh = async || {
            let s = self.session().await;
            let slow = s["phase"] == "ended" && self.output().await.contains("timed out waiting for adapter to connect");
            (slow || s["stop"]["seq"].is_u64()).then_some(slow)
        };
        if self.wait("stop", fresh).await {
            eprintln!("debugpy was too slow to start, once more");
            let config = self.started.lock().unwrap().clone();
            self.start(config).await;
        }
    }
    /// 等到第 `after` 次之后的停下。
    pub async fn stopped(&self, after: u64) -> At<'_> {
        if after == 0 {
            self.start_again_if_too_slow().await;
        }
        let s = self.wait("stop", async || Some(self.session().await).filter(|s| s["stop"]["seq"].as_u64().is_some_and(|q| q > after))).await;
        At { d: self, s: s["id"].as_str().unwrap().into(), seq: s["stop"]["seq"].as_u64().unwrap(), thread: s["stop"]["thread"].clone(), reason: s["stop"]["reason"].clone(), frame: 0 }
    }
    /// 停在循环里的断点上，换去别的项目：程序要接着跑；换回来断点又管用；真的关掉项目时不能让它停在那里。
    /// 程序每转一圈往 `ticks.txt` 里写一个字。
    pub async fn leave_and_return(&self) {
        let ticks = || std::fs::read_to_string(self.dir.join("ticks.txt")).map_or(0, |t| t.len());
        let runs_on = async |why: &str| {
            let (from, end) = (ticks(), Instant::now() + Duration::from_secs(20));
            while ticks() < from + 5 {
                assert!(Instant::now() < end, "{why}: {from} → {}", ticks());
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let back = || assert_eq!(self.env.eng.register_project(&self.dir, vec![]).id, self.id);
        let a = self.stopped(0).await;
        self.env.ok("project.close", json!({"project": self.id, "keepTerminals": true})).await;
        a.resume().await;
        runs_on("换走之后").await;
        back();
        let b = self.stopped(a.seq).await;
        assert_eq!(b.reason["kind"], "breakpoint");
        self.env.ok("project.close", json!({"project": self.id})).await;
        runs_on("关掉之后").await;
        back();
        self.stopped(b.seq).await;
        assert!(!self.output().await.contains("Unknown project"), "{}", self.output().await);
        let run = self.env.ok("run.list", json!({"project": self.id})).await["sessions"].as_array().unwrap().last().unwrap()["id"].clone();
        self.env.ok("run.stop", json!({"session": run, "force": true})).await;
    }
    pub async fn ended(&self) {
        self.wait("end", async || (self.session().await["phase"] == "ended").then_some(())).await;
    }
}
impl At<'_> {
    pub fn args(&self) -> Value {
        json!({"session": self.s, "stop": self.seq, "thread": self.thread, "frame": self.frame})
    }
    pub fn with(&self, more: Value) -> Value {
        let mut a = self.args();
        a.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        a
    }
    pub async fn vars(&self) -> Vec<Value> {
        self.d.env.ok("debug.variables", self.args()).await.as_array().unwrap().clone()
    }
    pub async fn children(&self, v: &Value) -> Vec<Value> {
        self.d.env.ok("debug.children", self.with(json!({"ref": v["ref"]}))).await.as_array().unwrap().clone()
    }
    pub async fn eval(&self, e: &str) -> String {
        match self.d.env.rpc("debug.evaluate", self.with(json!({"expression": e}))).await {
            Ok(v) => v["value"].as_str().unwrap().into(),
            Err(e) => format!("{}: {}", e.code, e.message),
        }
    }
    /// 看成表格的一页；出错时为“代码: 说明”。
    pub async fn table(&self, e: &str, from: usize, count: usize) -> Value {
        match self.d.env.rpc("debug.table", self.with(json!({"expression": e, "from": from, "count": count}))).await {
            Ok(v) => v,
            Err(e) => json!(format!("{}: {}", e.code, e.message)),
        }
    }
    /// 同一个值的另一页。
    pub async fn page(&self, t: &Value, from: usize, count: usize) -> Value {
        self.d.env.rpc("debug.table", self.with(json!({"ref": t["ref"], "from": from, "count": count}))).await.unwrap_or_else(|e| json!(e.code))
    }
    pub async fn drop_table(&self, t: &Value) {
        self.d.env.ok("debug.dropTable", self.with(json!({"ref": t["ref"]}))).await;
    }
    pub async fn frames(&self) -> Vec<Value> {
        self.d.env.ok("debug.frames", self.args()).await["frames"].as_array().unwrap().clone()
    }
    /// 顶层帧的 (文件, 行)。
    pub async fn place(&self) -> (String, u64) {
        let f = &self.frames().await[0];
        (f["file"]["path"].as_str().unwrap_or_default().into(), f["line"].as_u64().unwrap())
    }
    pub async fn go(&self, cmd: &str, more: Value) {
        let mut a = json!({"session": self.s});
        a.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        self.d.env.ok(cmd, a).await;
    }
    pub async fn resume(&self) {
        self.go("debug.resume", json!({})).await;
    }
    pub async fn step(&self, kind: &str) -> At<'_> {
        self.go("debug.step", json!({"kind": kind})).await;
        self.d.stopped(self.seq).await
    }
}
pub fn var<'a>(v: &'a [Value], name: &str) -> &'a Value {
    v.iter().find(|v| v["name"] == name).unwrap_or_else(|| panic!("no {name} in {v:#?}"))
}

