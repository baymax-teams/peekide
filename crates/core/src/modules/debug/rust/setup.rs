//! CodeLLDB：自带 LLDB 的调试适配器，从它的发布页下载，装进应用的数据目录。
use crate::engine::Engine;
use crate::error::{Result, RpcError};
use crate::util;
use std::path::{Path, PathBuf};

/// 固定版本：里面的 Python 部分要配合 `peekide_lldb.py`，换版本要重新核对。
const VERSION: &str = "1.12.3";
/// (系统, 架构, 文件名里的写法, SHA-256)
const FILES: [(&str, &str, &str, &str); 5] = [
    ("windows", "x86_64", "win32-x64", "a916e509308dac817732f63ca604a8b93ed29cd16f38a2fa9f0b64ed58e8f51a"),
    ("macos", "x86_64", "darwin-x64", "e25cc716b94c62c07fec268ff2785d2b797245b160502baef8b9c970a0c4d8e8"),
    ("macos", "aarch64", "darwin-arm64", "2f114a990e1b368dd1dbd33c80c0e719767af2d228391ec0df0571c957f9ac91"),
    ("linux", "x86_64", "linux-x64", "1cd7f386598022b51a5b93b9ffa23e812b23f519cfe1833384ec4bef4bfd1be1"),
    ("linux", "aarch64", "linux-arm64", "0887f67d440554617894266f80706b700907c36b95e6e49d23b95a0e05318101"),
];

fn home(eng: &Engine) -> PathBuf {
    eng.data_dir.join("tools").join("codelldb").join(VERSION)
}
fn adapter(home: &Path) -> PathBuf {
    home.join("extension").join("adapter").join(format!("codelldb{}", std::env::consts::EXE_SUFFIX))
}
/// 装好的适配器。
pub fn find(eng: &Engine) -> Option<PathBuf> {
    Some(adapter(&home(eng))).filter(|p| p.is_file())
}

/// 要下载的文件：(地址, SHA-256)。
pub fn package() -> Result<(String, &'static str)> {
    let f = FILES.iter().find(|f| (f.0, f.1) == (std::env::consts::OS, std::env::consts::ARCH));
    let f = f.ok_or_else(|| RpcError::new("noDebugger", "There is no Rust debugger for this system and processor"))?;
    Ok((format!("https://github.com/vadimcn/codelldb/releases/download/v{VERSION}/codelldb-{}.vsix", f.2), f.3))
}

/// 核对下载的文件，解开放到正式的位置。
pub async fn install(eng: &Engine, file: PathBuf) -> Result<PathBuf> {
    let (_, want) = package()?;
    let (to, tmp) = (home(eng), home(eng).with_file_name(format!("{VERSION}.tmp")));
    tokio::task::spawn_blocking(move || {
        use sha2::Digest;
        let b = std::fs::read(&file)?;
        let got: String = sha2::Sha256::digest(&b).iter().map(|b| format!("{b:02x}")).collect();
        if got != want {
            return Err(RpcError::new("installFailed", "The downloaded file is damaged; try again"));
        }
        let _ = std::fs::remove_dir_all(&tmp);
        // 其余的是给 VS Code 用的界面部分。
        util::unzip(&b, &tmp, |n| ["extension/adapter/", "extension/lldb/", "extension/lang_support/"].iter().any(|d| n.starts_with(d)))?;
        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_dir_all(&to);
        crate::util::replace_file(&tmp, &to)?;
        Some(adapter(&to)).filter(|p| p.is_file()).ok_or_else(|| RpcError::new("debuggerMissing", "CodeLLDB was not installed"))
    })
    .await
    .map_err(|e| RpcError::internal(e.to_string()))?
}

/// 要加载进适配器的脚本。
pub fn script(eng: &Engine) -> Result<PathBuf> {
    let file = home(eng).join("peekide_lldb.py");
    let text = include_bytes!("peekide_lldb.py");
    if !std::fs::read(&file).is_ok_and(|b| b == text) {
        util::write_atomic(&file, text)?;
    }
    Ok(file)
}
