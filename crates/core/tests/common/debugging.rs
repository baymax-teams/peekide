//! 调试用例共用的部分：准备一个项目、启动、等它停下、读取与操作。
use super::*;
use std::time::{Duration, Instant};

pub struct D {
    pub env: TestEnv,
    pub id: String,
    pub dir: PathBuf,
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
        Self { env, id: p.id.clone(), dir }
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
    /// 等到第 `after` 次之后的停下。
    pub async fn stopped(&self, after: u64) -> At<'_> {
        let s = self.wait("stop", async || Some(self.session().await).filter(|s| s["stop"]["seq"].as_u64().is_some_and(|q| q > after))).await;
        At { d: self, s: s["id"].as_str().unwrap().into(), seq: s["stop"]["seq"].as_u64().unwrap(), thread: s["stop"]["thread"].clone(), reason: s["stop"]["reason"].clone(), frame: 0 }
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

