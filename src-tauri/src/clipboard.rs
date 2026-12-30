//! 剪贴板，只管文字。现成的插件连图片一起管，带进整套图片编解码，这里用不着。
use std::sync::Mutex;
use tauri::State;

/// Linux 上内容由写入的程序自己保管，所以对象要一直留着，退出前再放掉（交给剪贴板管理器）。
#[derive(Default)]
pub struct Clipboard(Mutex<Option<arboard::Clipboard>>);

impl Clipboard {
    fn with<T>(&self, f: impl FnOnce(&mut arboard::Clipboard) -> Result<T, arboard::Error>) -> Result<T, String> {
        let mut c = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if c.is_none() {
            *c = Some(arboard::Clipboard::new().map_err(|e| e.to_string())?);
        }
        f(c.as_mut().unwrap()).map_err(|e| e.to_string())
    }
    pub fn release(&self) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).take();
    }
}

// 不能在主线程上读：Linux 上读本应用自己复制的内容时会互相等待。
/// 为空或不是文字时出错。
#[tauri::command(async)]
pub fn clipboard_read(clipboard: State<'_, Clipboard>) -> Result<String, String> {
    clipboard.with(|c| c.get_text())
}
#[tauri::command(async)]
pub fn clipboard_write(clipboard: State<'_, Clipboard>, text: String) -> Result<(), String> {
    clipboard.with(|c| c.set_text(text))
}
