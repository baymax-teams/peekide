use axum::{
    extract::State,
    http::StatusCode,
    response::{sse::{Event, KeepAlive}, IntoResponse, Response, Sse},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use peekide_core::{events::AppEvent, Engine, EngineOptions};
use std::{convert::Infallible, os::unix::fs::PermissionsExt, path::PathBuf, sync::Arc, time::Duration};
use tokio::{io::AsyncReadExt, signal::unix::{signal, SignalKind}, sync::broadcast};
use tokio_stream::{wrappers::BroadcastStream, StreamExt};

#[derive(Clone)]
struct App {
    /// 每次启动都不同：页面据此知道后端重启过。
    id: Arc<String>,
    eng: Arc<Engine>,
    tx: broadcast::Sender<AppEvent>,
}

#[derive(Deserialize)]
struct Call {
    cmd: String,
    #[serde(default)]
    args: Value,
}

async fn call(State(app): State<App>, body: String) -> Response {
    let Ok(c) = serde_json::from_str::<Call>(&body) else { return StatusCode::BAD_REQUEST.into_response() };
    // 与桌面版一致：页面断开不应中断正在执行的 git 操作。
    let res = tokio::spawn(async move { peekide_core::rpc::rpc(&app.eng, &c.cmd, c.args).await }).await;
    match res {
        Ok(Ok(v)) => Json(json!({"ok": v})).into_response(),
        Ok(Err(e)) => Json(json!({"err": e})).into_response(),
        Err(e) => Json(json!({"err": {"code": "panic", "message": e.to_string()}})).into_response(),
    }
}

async fn events(State(app): State<App>) -> Response {
    let hello = json!({"name": "server.hello", "payload": {"id": *app.id}});
    // 跟不上时丢掉的事件不再补发；告诉页面重新读一遍，免得它停在旧的状态上。
    let news = BroadcastStream::new(app.tx.subscribe()).map(|e| {
        match e {
            Ok(e) => serde_json::to_value(&e).unwrap_or(Value::Null),
            Err(_) => json!({"name": "server.missed", "payload": null}),
        }
    });
    let s = tokio_stream::once(hello).chain(news).map(|v| Ok::<_, Infallible>(Event::default().data(v.to_string())));
    // 作为消息而不是注释发出：页面才分得清是没有动静，还是连接已经断了。
    let here = KeepAlive::new().interval(Duration::from_secs(15)).event(Event::default().data(r#"{"name":"server.here","payload":null}"#));
    Sse::new(s).keep_alive(here).into_response()
}

async fn asked_to_stop() {
    let mut term = signal(SignalKind::terminate()).expect("signal");
    let mut int = signal(SignalKind::interrupt()).expect("signal");
    let parent_gone = async {
        let (mut stdin, mut buf) = (tokio::io::stdin(), [0u8; 64]);
        while matches!(stdin.read(&mut buf).await, Ok(n) if n > 0) {}
    };
    tokio::select! { _ = term.recv() => {}, _ = int.recv() => {}, _ = parent_gone => {} }
}

#[tokio::main]
pub async fn main() {
    peekide_core::helper::maybe_run_helper();
    let mut a = std::env::args_os().skip(1).map(PathBuf::from);
    let (Some(socket), Some(data_dir)) = (a.next(), a.next()) else {
        eprintln!("usage: peekide-server <socket file> <data folder>");
        std::process::exit(2);
    };
    let (tx, _) = broadcast::channel(4096);
    let sink = tx.clone();
    let eng = Engine::new(EngineOptions {
        data_dir,
        helper_exe: std::env::current_exe().expect("own path"),
        sink: Arc::new(move |e| {
            let _ = sink.send(e);
        }),
    })
    .await
    .expect("engine");
    // 只给测试用：不往真正的回收站里放东西。
    if let Some(dir) = std::env::var_os("PEEKIDE_TRASH") {
        *eng.state.get::<peekide_core::modules::changes::trash::TrashOverride>().0.write() = Some(dir.into());
    }
    let app = App { id: Arc::new(peekide_core::util::random_id()), eng: eng.clone(), tx };
    let router = Router::new()
        .route("/rpc", post(call))
        .route("/events", get(events))
        .layer(axum::extract::DefaultBodyLimit::max(64 * 1024 * 1024))
        .with_state(app);
    let _ = std::fs::remove_file(&socket);
    let l = listen(&socket).expect("bind");
    println!("ready");
    tokio::select! {
        r = async { axum::serve(l, router).await } => r.expect("serve"),
        _ = asked_to_stop() => {}
    }
    let _ = std::fs::remove_file(&socket);
    let _ = tokio::time::timeout(Duration::from_secs(15), eng.shutdown()).await;
    // 读标准输入的线程收不回来，直接退出。
    std::process::exit(0);
}

/// 套接字刚建好时是默认权限，再收紧就晚了一步：先建在只有自己进得去的目录里，收紧之后再挪到位。
fn listen(socket: &std::path::Path) -> std::io::Result<tokio::net::UnixListener> {
    use std::os::unix::fs::DirBuilderExt;
    let private = socket.with_file_name(format!(".{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&private);
    std::fs::DirBuilder::new().mode(0o700).create(&private)?;
    let made = private.join("s");
    let l = tokio::net::UnixListener::bind(&made).and_then(|l| {
        std::fs::set_permissions(&made, std::fs::Permissions::from_mode(0o600))?;
        std::fs::rename(&made, socket)?;
        Ok(l)
    });
    let _ = std::fs::remove_dir_all(&private);
    l
}
