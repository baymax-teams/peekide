//! macOS 专有处理：让红黄绿按钮与标题栏对齐。
use objc2_app_kit::{NSWindow, NSWindowButton, NSWindowStyleMask};
use std::sync::atomic::{AtomicU32, Ordering};
use tauri::{LogicalPosition, WebviewWindow};

/// 第一个按钮离窗口左边的距离；标题栏 44 高时，按钮中心离左边和上边一样远。
const LEFT: f64 = 15.0;
/// 系统标题栏容器的高度。紧凑模式下也不变，只移动按钮：Tauri 重绘时总会把它设回这个值。
const BAR: f64 = 44.0;
const BUTTON: f64 = 14.0;
/// 界面上标题栏的高度，与 tokens.css 的 `--main-toolbar-height` 一致；紧凑模式下较矮。
static HEIGHT: AtomicU32 = AtomicU32::new(BAR as u32);

/// 建窗口时交给 Tauri 的位置，拖动窗口边缘的过程中由它保持。它的纵坐标其实决定容器高度（纵坐标加按钮高）。
pub fn button_position() -> LogicalPosition<f64> {
    LogicalPosition::new(LEFT, BAR - BUTTON)
}

pub fn set_height(height: u32) {
    HEIGHT.store(height, Ordering::Relaxed);
}

/// 把按钮放到标题栏正中。改标题、换外观、退出全屏时系统会把它们放回默认位置，之后都要再调用。
pub fn align_buttons(window: &WebviewWindow) {
    let w = window.clone();
    let _ = window.run_on_main_thread(move || {
        let Ok(p) = w.ns_window() else { return };
        // SAFETY：窗口还在，且在主线程上。
        let win = unsafe { &*(p as *const NSWindow) };
        if win.styleMask().contains(NSWindowStyleMask::FullScreen) {
            return;
        }
        // 系统的重排是推迟执行的，先让它做完，否则刚放好又被放回去。
        win.layoutIfNeeded();
        let kinds = [NSWindowButton::CloseButton, NSWindowButton::MiniaturizeButton, NSWindowButton::ZoomButton];
        let buttons: Vec<_> = kinds.into_iter().filter_map(|k| win.standardWindowButton(k)).collect();
        let [close, mini, ..] = &buttons[..] else { return };
        let Some(bar) = (unsafe { close.superview().and_then(|v| v.superview()) }) else { return };
        let middle = BAR - f64::from(HEIGHT.load(Ordering::Relaxed)) / 2.0;
        let mut frame = bar.frame();
        frame.origin.y = win.frame().size.height - BAR;
        frame.size.height = BAR;
        bar.setFrame(frame);
        let step = mini.frame().origin.x - close.frame().origin.x;
        for (i, b) in buttons.iter().enumerate() {
            let mut r = b.frame();
            r.origin.x = LEFT + i as f64 * step;
            r.origin.y = middle - r.size.height / 2.0;
            b.setFrameOrigin(r.origin);
        }
    });
}

/// 从 SlimStudio 更新上来时，更新程序只换掉了应用包里的内容，包名还是旧的：改过来，再从新位置打开。
/// 没有权限、或系统正把它放在只读的临时位置运行时改不了，照常运行。
pub fn rename_bundle() {
    let Some(old) = std::env::current_exe().ok().and_then(|e| Some(e.ancestors().nth(3)?.to_path_buf())) else { return };
    let new = old.with_file_name("PeekIDE.app");
    if !old.ends_with("SlimStudio.app") || new.exists() || std::fs::rename(&old, &new).is_err() {
        return;
    }
    let _ = std::process::Command::new("/usr/bin/open").arg("-n").arg(&new).arg("--args").args(std::env::args_os().skip(1)).status();
    std::process::exit(0);
}
