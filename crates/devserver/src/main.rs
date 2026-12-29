//! 开发/自动化测试用桥接：把 slimstudio_core 的 rpc 暴露到 127.0.0.1，供浏览器里的前端调用。
//! 不随正式应用分发。所有请求都必须携带启动时打印的令牌。
use axum::{
    extract::{Query, State},
    http::{HeaderMap, Method, StatusCode},
    response::{sse::Event, IntoResponse, Response, Sse},
    routing::{get, post},
    Json, Router,
};
use slimstudio_core::{events::AppEvent, Engine, EngineOptions};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::HashMap, convert::Infallible, path::PathBuf, sync::Arc};
use tokio::sync::broadcast;
use tokio_stream::{wrappers::BroadcastStream, StreamExt};

#[derive(Clone)]
struct App {
    eng: Arc<Engine>,
    tx: broadcast::Sender<AppEvent>,
    token: Arc<String>,
}

#[derive(Deserialize)]
struct Call {
    cmd: String,
    #[serde(default)]
    args: Value,
}

fn cors(mut r: Response) -> Response {
    let h = r.headers_mut();
    h.insert("access-control-allow-origin", "*".parse().unwrap());
    h.insert("access-control-allow-headers", "content-type,x-token".parse().unwrap());
    h.insert("access-control-allow-methods", "GET,POST,OPTIONS".parse().unwrap());
    r
}

async fn call(State(app): State<App>, method: Method, headers: HeaderMap, body: String) -> Response {
    if method == Method::OPTIONS {
        return cors(StatusCode::NO_CONTENT.into_response());
    }
    if headers.get("x-token").and_then(|v| v.to_str().ok()) != Some(app.token.as_str()) {
        return cors(StatusCode::FORBIDDEN.into_response());
    }
    let Ok(c) = serde_json::from_str::<Call>(&body) else {
        return cors(StatusCode::BAD_REQUEST.into_response());
    };
    let eng = app.eng.clone();
    // 与桌面壳一致：浏览器断开不应中断正在执行的 git 操作。
    let res = tokio::spawn(async move { slimstudio_core::rpc::rpc(&eng, &c.cmd, c.args).await }).await;
    cors(match res {
        Ok(Ok(v)) => Json(json!({"ok": v})).into_response(),
        Ok(Err(e)) => Json(json!({"err": e})).into_response(),
        Err(e) => Json(json!({"err": {"code": "panic", "message": e.to_string()}})).into_response(),
    })
}

async fn events(State(app): State<App>, Query(q): Query<HashMap<String, String>>) -> Response {
    if q.get("token") != Some(&*app.token) {
        return cors(StatusCode::FORBIDDEN.into_response());
    }
    let s = BroadcastStream::new(app.tx.subscribe())
        .filter_map(|e| e.ok())
        .map(|e| Ok::<_, Infallible>(Event::default().data(serde_json::to_string(&e).unwrap())));
    cors(Sse::new(s).keep_alive(Default::default()).into_response())
}

#[tokio::main]
async fn main() {
    slimstudio_core::helper::maybe_run_helper();
    let var = |k: &str| std::env::var(k).ok();
    let port: Option<u16> = var("SLIMSTUDIO_DEV_PORT").and_then(|p| p.parse().ok());
    let token = var("SLIMSTUDIO_DEV_TOKEN").unwrap_or_else(slimstudio_core::util::random_id);
    let data_dir = var("SLIMSTUDIO_DATA_DIR").map(PathBuf::from).unwrap_or_else(|| std::env::temp_dir().join("slimstudio-dev"));
    let (tx, _) = broadcast::channel(4096);
    let sink_tx = tx.clone();
    let eng = Engine::new(EngineOptions {
        data_dir,
        helper_exe: std::env::current_exe().unwrap(),
        sink: Arc::new(move |e| {
            let _ = sink_tx.send(e);
        }),
    })
    .await
    .expect("engine");
    // 测试时不往真正的回收站里放东西。
    if let Some(dir) = var("SLIMSTUDIO_TRASH") {
        *eng.state.get::<slimstudio_core::modules::changes::trash::TrashOverride>().0.write() = Some(dir.into());
    }
    // 测试不读这台电脑上其他 IDE 真正的配置。
    if let Some(dir) = var("SLIMSTUDIO_IDE_CONFIG") {
        *eng.state.get::<slimstudio_core::modules::ide::Override>().0.write() = Some(dir.into());
    }
    let app = App { eng, tx, token: Arc::new(token.clone()) };
    let router = Router::new()
        .route("/rpc", post(call).options(call))
        .route("/events", get(events))
        .layer(axum::extract::DefaultBodyLimit::max(256 * 1024 * 1024))
        .with_state(app);
    let bind = |p| tokio::net::TcpListener::bind(("127.0.0.1", p));
    // 指定了端口就只用它；没指定时先试页面默认连的那个，被占用就随便换一个，地址看下面打印的。
    let l = match (port, bind(port.unwrap_or(4517)).await) {
        (None, Err(_)) => bind(0).await,
        (_, r) => r,
    }
    .expect("bind");
    println!("slimstudio devserver http://{} token={token}", l.local_addr().unwrap());
    axum::serve(l, router).await.unwrap();
}
