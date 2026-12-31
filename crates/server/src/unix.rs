//! Linux 与 macOS：监听一个套接字文件。
use std::{io, os::unix::fs::{DirBuilderExt, PermissionsExt}, path::Path};
use tokio::{net::UnixListener, signal::unix::{signal, SignalKind}};

/// 套接字刚建好时是默认权限，再收紧就晚了一步：先建在只有自己进得去的目录里，收紧之后再挪到位。
pub fn listen(socket: &Path) -> io::Result<UnixListener> {
    let _ = std::fs::remove_file(socket);
    let private = socket.with_file_name(format!(".{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&private);
    std::fs::DirBuilder::new().mode(0o700).create(&private)?;
    let made = private.join("s");
    let l = UnixListener::bind(&made).and_then(|l| {
        std::fs::set_permissions(&made, std::fs::Permissions::from_mode(0o600))?;
        std::fs::rename(&made, socket)?;
        Ok(l)
    });
    let _ = std::fs::remove_dir_all(&private);
    l
}

pub fn unlisten(socket: &Path) {
    let _ = std::fs::remove_file(socket);
}

pub async fn asked_to_stop() {
    let mut term = signal(SignalKind::terminate()).expect("signal");
    let mut int = signal(SignalKind::interrupt()).expect("signal");
    tokio::select! { _ = term.recv() => {}, _ = int.recv() => {} }
}
