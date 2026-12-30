//! 桌面壳：窗口、以及把 peekide_core 的 rpc / 事件接到 WebView。菜单由前端按动作表构建。
use peekide_core::{Engine, EngineOptions, RpcError};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};

mod clipboard;
mod codex;
#[cfg(any(windows, target_os = "macos"))]
mod command_line;
mod download;
mod logfile;
#[cfg(target_os = "macos")]
mod macos_ext;
mod open;
mod update;
#[cfg(windows)]
mod shell_menu;
#[cfg(windows)]
mod windows_ext;

struct Core(Arc<Engine>);

#[cfg(target_os = "macos")]
static EARLY: Mutex<open::Request> = Mutex::new(open::Request { directory: None, files: Vec::new() });

#[derive(Clone, Deserialize)]
struct OpenProject {
    id: String,
    path: String,
    name: String,
}

/// 窗口标签 → 其中打开的项目；窗口销毁时据此释放后端资源。
#[derive(Default)]
struct Windows {
    projects: Mutex<HashMap<String, OpenProject>>,
    /// 用项目标签时，窗口里留在后台的那些。
    parked: Mutex<HashMap<String, Vec<OpenProject>>>,
    /// 放着单个工具窗口的独立窗口 → 它所属的主窗口。
    panels: Mutex<HashMap<String, String>>,
    /// 单文件窗口的标签；零散文件都放进它，不另开。换成打开项目之后就不再是了。
    loose: Mutex<Option<String>>,
    /// 等各窗口来取的文件。
    files: Mutex<HashMap<String, Vec<open::FileAt>>>,
    /// 用户选择了退出：最后一个窗口关闭后结束进程（macOS 平时会留在程序坞）。
    quitting: AtomicBool,
}

/// 测试与测量用：换一套数据目录，和用户正在用的那一份互不影响；界面就绪时写出一个文件。
struct Isolated {
    data_dir: Option<std::path::PathBuf>,
    ready_file: Option<std::path::PathBuf>,
    /// 进程开始的时刻（毫秒时间戳）与后端准备好花的时间。
    started: f64,
    setup_ms: AtomicU64,
}
impl Isolated {
    fn from_env() -> Self {
        let take = |k: &str| {
            let v = std::env::var_os(k).filter(|v| !v.is_empty()).map(Into::into);
            // 不能传给本程序启动的 git、终端等。
            std::env::remove_var(k);
            v
        };
        Self { data_dir: take("PEEKIDE_DATA_DIR"), ready_file: take("PEEKIDE_READY_FILE"), started: now(), setup_ms: Default::default() }
    }
}

#[derive(Serialize)]
struct WindowInfo {
    label: String,
    path: Option<String>,
    name: Option<String>,
    current: bool,
    parked: Vec<String>,
}

#[tauri::command]
async fn rpc(core: State<'_, Core>, cmd: String, args: Value) -> Result<Value, RpcError> {
    let eng = core.0.clone();
    // 独立任务：窗口关闭时不要在半途中断写操作。
    let name = cmd.clone();
    let r = tauri::async_runtime::spawn(async move { peekide_core::rpc::rpc(&eng, &cmd, args).await }).await.unwrap_or_else(|e| Err(RpcError::internal(e.to_string())));
    // 只记程序自身的问题；用户操作的正常失败（冲突、网络）界面上已经说明。
    if let Some(e) = r.as_ref().err().filter(|e| e.code == "internal") {
        logfile::write(&format!("{name}: {}", e.message));
    }
    r
}

/// 界面里没有接住的错误。
#[tauri::command]
fn log_error(message: String) {
    logfile::write(&format!("ui {}", message.chars().take(4000).collect::<String>()));
}

/// 新开窗口；`path` 为空时显示欢迎页，否则直接打开该项目（已打开则切换过去）。
#[tauri::command]
async fn open_window(app: AppHandle, path: Option<String>) -> Result<(), String> {
    show_project(&app, path, true).map(drop).map_err(|e| e.to_string())
}

/// 工具窗口的独立窗口，标签都以此开头。它们不算“项目窗口”，随主窗口一起关掉。
const PANEL: &str = "panel-";

fn main_windows(app: &AppHandle) -> HashMap<String, WebviewWindow> {
    app.webview_windows().into_iter().filter(|(l, _)| !l.starts_with(PANEL)).collect()
}

/// 主窗口换了项目或关掉：它的独立窗口也没有意义了。
fn close_panels(app: &AppHandle, owner: &str) {
    let mine: Vec<String> = app.state::<Windows>().panels.lock().unwrap().iter().filter(|(_, o)| *o == owner).map(|(l, _)| l.clone()).collect();
    for w in mine.iter().filter_map(|l| app.get_webview_window(l)) {
        let _ = w.destroy();
    }
}

#[derive(Deserialize)]
struct Bounds {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

/// 放回上次的位置；那里可能是一块已经拔掉的屏幕，这时居中。
fn placed<'a>(app: &AppHandle, b: WebviewWindowBuilder<'a, tauri::Wry, AppHandle>, bounds: Option<Bounds>) -> WebviewWindowBuilder<'a, tauri::Wry, AppHandle> {
    let monitors = app.available_monitors().unwrap_or_default();
    let visible = |r: &Bounds| {
        monitors.iter().any(|m| {
            let (p, s) = (m.position().to_logical::<f64>(m.scale_factor()), m.size().to_logical::<f64>(m.scale_factor()));
            r.x + r.w > p.x + 80.0 && r.x < p.x + s.width - 80.0 && r.y >= p.y - 10.0 && r.y < p.y + s.height - 60.0
        })
    };
    match bounds.filter(visible) {
        Some(r) => b.inner_size(r.w, r.h).position(r.x, r.y),
        None => b.center(),
    }
}

/// 把一个工具窗口放进独立的系统窗口；已经开着就激活它。
#[tauri::command]
async fn open_panel(window: WebviewWindow, state: State<'_, Windows>, panel: String, project: OpenProject, title: String, bounds: Option<Bounds>) -> Result<(), String> {
    let app = window.app_handle().clone();
    if !panel.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err("bad panel".into());
    }
    let label = format!("{PANEL}{panel}-{}", project.id);
    if let Some(w) = app.get_webview_window(&label) {
        focus(&w);
        return Ok(());
    }
    let url = format!("index.html?project={}&panel={panel}", percent(&project.path));
    let b = WebviewWindowBuilder::new(&app, &label, WebviewUrl::App(url.into())).title(&title).inner_size(900.0, 560.0).min_inner_size(360.0, 220.0).prevent_overflow();
    let b = placed(&app, b, bounds);
    state.panels.lock().unwrap().insert(label.clone(), window.label().into());
    // 窗口销毁时据此释放它那一份项目。
    state.projects.lock().unwrap().insert(label.clone(), project);
    if let Err(e) = finish_window(&app, b) {
        state.panels.lock().unwrap().remove(&label);
        state.projects.lock().unwrap().remove(&label);
        return Err(e.to_string());
    }
    Ok(())
}

#[tauri::command]
fn set_window_project(window: WebviewWindow, state: State<'_, Windows>, project: Option<OpenProject>, parked: Vec<OpenProject>) {
    let changed = state.projects.lock().unwrap().get(window.label()).map(|p| p.id.clone()) != project.as_ref().map(|p| p.id.clone());
    if changed {
        close_panels(window.app_handle(), window.label());
    }
    if project.is_some() {
        state.loose.lock().unwrap().take_if(|l| l == window.label());
    }
    let _ = window.set_title(project.as_ref().map_or("PeekIDE", |p| &p.name));
    #[cfg(target_os = "macos")]
    macos_ext::align_buttons(&window);
    {
        let mut map = state.projects.lock().unwrap();
        match project {
            Some(p) => map.insert(window.label().into(), p),
            None => map.remove(window.label()),
        };
    }
    state.parked.lock().unwrap().insert(window.label().into(), parked);
    let _ = window.app_handle().emit("windows-changed", ());
}

/// 标题栏变高变矮后，macOS 的红黄绿按钮跟着居中。其他平台的按钮由界面自己画。
#[tauri::command]
fn set_window_title(window: WebviewWindow, title: String) {
    let _ = window.set_title(&title);
    // 改标题后系统会把红黄绿按钮放回默认位置。
    #[cfg(target_os = "macos")]
    macos_ext::align_buttons(&window);
}

#[tauri::command]
fn set_titlebar_height(app: AppHandle, height: u32) {
    #[cfg(target_os = "macos")]
    {
        macos_ext::set_height(height);
        app.webview_windows().values().for_each(macos_ext::align_buttons);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (app, height);
}

#[tauri::command]
fn list_windows(window: WebviewWindow, state: State<'_, Windows>) -> Vec<WindowInfo> {
    let map = state.projects.lock().unwrap();
    let parked = state.parked.lock().unwrap();
    let mut list: Vec<_> = main_windows(window.app_handle())
        .into_keys()
        .map(|label| {
            let p = map.get(&label);
            WindowInfo { path: p.map(|p| p.path.clone()), name: p.map(|p| p.name.clone()), current: label == window.label(), parked: parked.get(&label).into_iter().flatten().map(|p| p.path.clone()).collect(), label }
        })
        .collect();
    // 固定顺序，“下一个窗口”才能依次经过每一个。
    list.sort_by(|a, b| a.label.cmp(&b.label));
    list
}

/// project：它留在那个窗口的后台，叫到前面后换到它。
#[tauri::command]
fn focus_window(app: AppHandle, label: String, project: Option<String>) {
    if let Some(w) = app.get_webview_window(&label) {
        focus(&w);
        if let Some(p) = project {
            let _ = app.emit_to(&label, "show-project", p);
        }
    }
}

#[tauri::command]
fn quit_app(app: AppHandle, state: State<'_, Windows>) {
    quit(&app, &state);
}

/// 逐个请求关闭窗口，让每个窗口有机会处理未保存的内容。
fn quit(app: &AppHandle, state: &Windows) {
    state.quitting.store(true, Ordering::SeqCst);
    // 独立窗口随它的主窗口一起关，不必单独问。
    let windows = main_windows(app);
    if windows.is_empty() {
        app.exit(0);
    }
    for w in windows.values() {
        let _ = w.close();
    }
}

#[tauri::command]
fn cancel_quit(state: State<'_, Windows>, updates: State<'_, update::Updates>) {
    state.quitting.store(false, Ordering::SeqCst);
    updates.cancel_install();
}

/// 系统能不能给窗口铺上取自桌面的材质。Windows 从 11 起才有。
#[tauri::command]
fn has_material() -> bool {
    #[cfg(windows)]
    return windows_version::OsVersion::current().build >= 22000;
    #[cfg(not(windows))]
    cfg!(target_os = "macos")
}

#[cfg(any(windows, target_os = "macos"))]
fn material() -> tauri::utils::config::WindowEffectsConfig {
    use tauri::window::{Effect, EffectState, EffectsBuilder};
    // 退到后台的窗口由系统换回普通底色。
    EffectsBuilder::new().effect(if cfg!(windows) { Effect::Mica } else { Effect::Sidebar }).state(EffectState::FollowsWindowActiveState).build()
}

/// 前端启动完成并画出第一帧之后调用。
#[tauri::command]
fn window_ready(window: WebviewWindow, isolated: State<'_, Isolated>, origin: f64, marks: Value) {
    if let Some(p) = &isolated.ready_file {
        // origin 是页面开始加载的时刻；marks 是之后各步完成时的毫秒数。
        let report = json!({"window": window.label(), "setup": isolated.setup_ms.load(Ordering::Relaxed), "page": (origin - isolated.started).round(), "marks": marks});
        // 先写好再改名，等在外面的人不会读到半份。
        let tmp = p.with_extension("tmp");
        let _ = std::fs::write(&tmp, report.to_string()).and_then(|_| std::fs::rename(&tmp, p));
    }
}

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs_f64() * 1000.0
}

#[tauri::command]
fn show_system_menu(window: WebviewWindow, x: f64, y: f64) {
    #[cfg(windows)]
    windows_ext::show_system_menu(&window, x, y);
    #[cfg(not(windows))]
    let _ = (window, x, y);
}

fn focus(w: &WebviewWindow) {
    let _ = w.unminimize();
    let _ = w.show();
    let _ = w.set_focus();
}

fn same_path(a: &str, b: &str) -> bool {
    let norm = |p: &str| {
        let p = p.trim_end_matches(['/', '\\']);
        if cfg!(windows) { p.replace('/', "\\").to_lowercase() } else { p.to_string() }
    };
    norm(a) == norm(b)
}

/// 返回打开它的那个窗口的标签。
fn show_project(app: &AppHandle, path: Option<String>, welcome: bool) -> tauri::Result<String> {
    if let Some(p) = &path {
        let label = app.state::<Windows>().projects.lock().unwrap().iter().find(|(l, o)| !l.starts_with(PANEL) && same_path(&o.path, p)).map(|(l, _)| l.clone());
        if let Some(w) = label.and_then(|l| app.get_webview_window(&l)) {
            focus(&w);
            return Ok(w.label().into());
        }
        // 留在某个窗口的后台：换过去，不要再开一遍。
        let label = app.state::<Windows>().parked.lock().unwrap().iter().find(|(_, l)| l.iter().any(|o| same_path(&o.path, p))).map(|(l, _)| l.clone());
        if let Some(l) = label.filter(|l| app.get_webview_window(l).is_some()) {
            focus_window(app.clone(), l.clone(), Some(p.clone()));
            return Ok(l);
        }
    }
    create_window(app, path, welcome)
}

fn percent(s: &str) -> String {
    s.bytes().map(|b| format!("%{b:02X}")).collect()
}

/// `welcome` 为真时不恢复上次的项目，直接停在欢迎页。
fn create_window(app: &AppHandle, path: Option<String>, welcome: bool) -> tauri::Result<String> {
    let windows = main_windows(app);
    let label = if windows.contains_key("main") { format!("w{}", peekide_core::util::random_id()) } else { "main".to_string() };
    let url = match path {
        Some(p) => format!("index.html?project={}", percent(&p)),
        None if welcome => "index.html?welcome=1".into(),
        None => "index.html".into(),
    };
    // 保持 Tauri 的拖放处理器开启：只有它能给出拖入目录的绝对路径。
    let mut b = WebviewWindowBuilder::new(app, &label, WebviewUrl::App(url.into())).title("PeekIDE").inner_size(1360.0, 860.0).min_inner_size(820.0, 520.0);
    // 笔记本的可用区域常常只有 1280×672，放不下就缩小，免得底部的按钮落到任务栏后面。
    b = b.prevent_overflow().center();
    // 新窗口相对当前窗口错开，避免完全重叠。
    if let Some((w, pos, scale)) = windows
        .values()
        .find(|w| w.is_focused().unwrap_or(false))
        .and_then(|w| Some((w, w.outer_position().ok()?, w.scale_factor().ok()?)))
        .filter(|(w, ..)| !w.is_maximized().unwrap_or(false) && !w.is_fullscreen().unwrap_or(false))
    {
        let p = pos.to_logical::<f64>(scale);
        b = b.position(p.x + 28.0, p.y + 28.0);
        if let Ok(size) = w.inner_size() {
            let s = size.to_logical::<f64>(scale);
            b = b.inner_size(s.width, s.height);
        }
    }
    finish_window(app, b)?;
    Ok(label)
}

/// 单文件窗口：只有编辑器，比项目窗口小。位置和大小由前端记在设置里。
fn create_loose_window(app: &AppHandle, label: &str) -> tauri::Result<()> {
    let saved = app.state::<Core>().0.settings.get().ui.get("layout.window.files").cloned();
    let b = WebviewWindowBuilder::new(app, label, WebviewUrl::App("index.html?files=1".into())).title("PeekIDE").inner_size(900.0, 680.0).min_inner_size(420.0, 260.0).prevent_overflow();
    let b = placed(app, b, saved.and_then(|v| serde_json::from_value(v).ok()));
    finish_window(app, b)
}

/// 所有窗口共用的外观：自绘标题栏、系统材质、隔离的数据目录。
fn finish_window<'a>(app: &'a AppHandle, b: WebviewWindowBuilder<'a, tauri::Wry, AppHandle>) -> tauri::Result<()> {
    #[cfg(target_os = "macos")]
    let b = b.title_bar_style(tauri::TitleBarStyle::Overlay).hidden_title(true).traffic_light_position(macos_ext::button_position());
    #[cfg(not(target_os = "macos"))]
    let b = b.decorations(false);
    // 窗口透明，由系统材质填底；界面只让外框透出来，内容区仍是实底。
    #[cfg(any(windows, target_os = "macos"))]
    let b = if has_material() { b.transparent(true).effects(material()) } else { b };
    // macOS 的 WebView 不支持指定目录。
    #[cfg(not(target_os = "macos"))]
    let b = match &app.state::<Isolated>().data_dir {
        Some(d) => b.data_directory(d.join("webview")),
        None => b,
    };
    let w = b.build()?;
    #[cfg(windows)]
    windows_ext::disable_browser_keys(&w);
    #[cfg(target_os = "macos")]
    macos_ext::align_buttons(&w);
    let _ = w.app_handle().emit("windows-changed", ());
    Ok(())
}

/// 窗口消失后释放它打开的项目：WebView 已销毁，前端来不及自己关闭。
fn on_destroyed(app: &AppHandle, label: &str) {
    close_panels(app, label);
    let state = app.state::<Windows>();
    state.panels.lock().unwrap().remove(label);
    state.files.lock().unwrap().remove(label);
    state.loose.lock().unwrap().take_if(|l| l == label);
    let gone = state.projects.lock().unwrap().remove(label).into_iter().chain(state.parked.lock().unwrap().remove(label).into_iter().flatten()).collect::<Vec<_>>();
    let panel = label.starts_with(PANEL);
    for p in gone {
        let eng = app.state::<Core>().0.clone();
        tauri::async_runtime::spawn(async move {
            let _ = peekide_core::rpc::rpc(&eng, "project.close", json!({ "project": p.id, "panel": panel })).await;
        });
    }
    let _ = app.emit("windows-changed", ());
}

/// 设置里改了“打开方式”或文件夹右键之后调用。
#[tauri::command]
fn sync_shell_menu(app: AppHandle) {
    register_shell_menu(&app);
}

/// 打开系统的“默认应用”设置，由用户决定要不要把某类文件交给我们。
#[tauri::command]
fn default_apps() {
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer").arg("ms-settings:defaultapps?registeredAppUser=PeekIDE").spawn();
}

/// macOS：命令行里能不能直接用 `peekide`；`install` 时放一个链接。
#[tauri::command(async)]
fn command_line_link(install: bool) -> Result<bool, String> {
    #[cfg(target_os = "macos")]
    {
        if install {
            command_line::install()?;
        }
        return Ok(command_line::installed());
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = install;
        Ok(true)
    }
}

#[derive(Serialize)]
struct OpenInTool {
    id: &'static str,
    name: &'static str,
    on: bool,
    file: &'static str,
}

/// 有自己“在…中打开”名单、又允许用户登记的工具。没装的不列。以后支持新的，在这里加一项。
fn tools_with_a_list(home: &std::path::Path) -> Vec<OpenInTool> {
    let codex = codex::status(home).map(|on| OpenInTool { id: "codex", name: "ChatGPT / Codex", on, file: "~/.codex/config.toml" });
    codex.into_iter().collect()
}

#[tauri::command(async)]
fn open_in_tools(app: AppHandle) -> Result<Vec<OpenInTool>, String> {
    Ok(tools_with_a_list(&app.path().home_dir().map_err(|e| e.to_string())?))
}

#[tauri::command(async)]
fn set_open_in_tool(app: AppHandle, id: String, on: bool) -> Result<Vec<OpenInTool>, String> {
    let home = app.path().home_dir().map_err(|e| e.to_string())?;
    let exe = peekide_core::util::own_exe();
    let icon = app.state::<Core>().0.data_dir.join("peekide.png");
    if on {
        std::fs::write(&icon, include_bytes!("../icons/128x128.png")).map_err(|e| e.to_string())?;
    }
    match id.as_str() {
        "codex" => codex::set(&home, on.then_some((&exe, &icon)))?,
        _ => return Err(format!("unknown tool {id}")),
    }
    Ok(tools_with_a_list(&home))
}

/// 安装的正式版才登记：开发版与测试用的隔离实例不能把自己写进用户的系统。
fn register_shell_menu(app: &AppHandle) {
    if cfg!(debug_assertions) || app.state::<Isolated>().data_dir.is_some() {
        return;
    }
    #[cfg(windows)]
    {
        let a = app.state::<Core>().0.settings.get().appearance;
        std::thread::spawn(move || {
            let Ok(exe) = std::env::current_exe() else { return };
            for r in [shell_menu::sync(&exe, a.open_with, a.folder_menu), command_line::sync(&exe, a.command_line)] {
                if let Err(e) = r {
                    logfile::write(&format!("shell menu: {e}"));
                }
            }
        });
    }
}

pub fn run() {
    // 卸载程序调用：清掉登记过的一切，不打开窗口。
    #[cfg(windows)]
    if std::env::args().nth(1).as_deref() == Some("--unregister-shell") {
        let _ = std::env::current_exe().and_then(|e| {
            let _ = command_line::sync(&e, false);
            shell_menu::sync(&e, false, false)
        });
        return;
    }
    let isolated = Isolated::from_env();
    let context = tauri::generate_context!();
    // 由 AI 工具启动，与它用标准输入输出说话。
    if std::env::args().nth(1).as_deref() == Some("mcp") {
        return peekide_core::modules::mcp::bridge::main(isolated.data_dir, &context.config().identifier);
    }
    #[cfg(target_os = "macos")]
    macos_ext::rename_bundle();
    let mut builder = tauri::Builder::default();
    if isolated.data_dir.is_none() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            // 再次启动：打开它带来的目录或文件；什么都没带就激活已有窗口。
            let request = open::parse(&args, std::path::Path::new(&cwd));
            let existing = main_windows(app).into_values().next();
            match (request.is_empty(), existing) {
                (true, Some(w)) => focus(&w),
                (empty, _) => {
                    // 本回调在主线程的窗口过程里执行；Windows 上在其中创建 WebView 会死锁，须由其他线程发起。
                    let app = app.clone();
                    std::thread::spawn(move || {
                        let _ = if empty { create_window(&app, None, false).map(drop) } else { open::run(&app, request) };
                    });
                }
            }
        }));
        builder = builder.plugin(
            tauri_plugin_window_state::Builder::default()
                // 标题栏样式由代码决定，不随旧状态恢复。
                .with_state_flags(tauri_plugin_window_state::StateFlags::all() & !tauri_plugin_window_state::StateFlags::DECORATIONS & !tauri_plugin_window_state::StateFlags::VISIBLE)
                .with_filter(|label| label == "main")
                .build(),
        );
    }
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(Windows::default())
        .manage(clipboard::Clipboard::default())
        .manage(update::Updates::new())
        .manage(isolated)
        .setup(|app| {
            #[cfg(target_os = "macos")]
            tauri::async_runtime::spawn(peekide_core::platform::load_shell_env());
            let handle = app.handle().clone();
            let own = app.state::<Isolated>().data_dir.clone();
            let data_dir = match &own {
                Some(d) => d.clone(),
                None => app.path().app_data_dir()?,
            };
            logfile::init(&data_dir);
            // 复制失败不能妨碍启动；旧目录还在，下次会再试。
            if let Some(Err(e)) = own.is_none().then(|| peekide_core::migrate::adopt_data_dir(&data_dir)) {
                logfile::write(&format!("cannot copy the data of SlimStudio: {e}"));
            }
            let sink = {
                let h = handle.clone();
                Arc::new(move |e: peekide_core::events::AppEvent| {
                    // AI 要给用户看东西：开窗口是外壳的事。
                    if e.name == "outside.open" {
                        let (h, r) = (h.clone(), open::from_mcp(&e.payload));
                        std::thread::spawn(move || drop(open::run(&h, r)));
                        return;
                    }
                    let _ = h.emit("app-event", e);
                })
            };
            let eng = tauri::async_runtime::block_on(Engine::new(EngineOptions {
                data_dir,
                helper_exe: std::env::current_exe()?,
                sink,
            }))
            .map_err(|e| e.to_string())?;
            app.manage(Core(eng));
            register_shell_menu(&handle);
            let args: Vec<String> = std::env::args().collect();
            let isolated = app.state::<Isolated>();
            isolated.setup_ms.store((now() - isolated.started) as u64, Ordering::Relaxed);
            let request = open::parse(&args, &std::env::current_dir().unwrap_or_default());
            #[cfg(target_os = "macos")]
            let request = if request.is_empty() { std::mem::take(&mut *EARLY.lock().unwrap()) } else { request };
            // 只是来看一个文件的，不必把上次的项目也打开。
            if request.is_empty() { create_window(&handle, None, false).map(drop)? } else { open::run(&handle, request)? }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![sync_shell_menu, default_apps, command_line_link, open_in_tools, set_open_in_tool, rpc, open_window, open_panel, open::take_files, open::open_files, set_window_project, set_window_title, set_titlebar_height, list_windows, focus_window, has_material, window_ready, log_error, quit_app, cancel_quit, show_system_menu, clipboard::clipboard_read, clipboard::clipboard_write, update::update_status, update::update_check, update::update_download, update::update_cancel, update::update_install])
        .build(context)
        .expect("error while running PeekIDE")
        .run(|app, event| match event {
            RunEvent::WindowEvent { label, event: WindowEvent::Destroyed, .. } => on_destroyed(app, &label),
            #[cfg(target_os = "macos")]
            RunEvent::WindowEvent { label, event: WindowEvent::Resized(_) | WindowEvent::Focused(_) | WindowEvent::ThemeChanged(_), .. } => {
                if let Some(w) = app.get_webview_window(&label) {
                    macos_ext::align_buttons(&w);
                }
            }
            // 从访达打开文件、点链接。启动时可能比初始化还早送到，先记着。
            #[cfg(target_os = "macos")]
            RunEvent::Opened { urls } => {
                let request = open::urls(&urls);
                if app.try_state::<Core>().is_none() {
                    *EARLY.lock().unwrap() = request;
                } else if !request.is_empty() {
                    let _ = open::run(app, request);
                }
            }
            // macOS：关掉最后一个窗口后应用留在程序坞；code 有值表示主动退出。
            #[cfg(target_os = "macos")]
            RunEvent::ExitRequested { api, code: None, .. } if !app.state::<Windows>().quitting.load(Ordering::SeqCst) => api.prevent_exit(),
            #[cfg(target_os = "macos")]
            RunEvent::Reopen { has_visible_windows: false, .. } => {
                if let Some(w) = main_windows(app).into_values().next() {
                    focus(&w);
                } else {
                    let _ = create_window(app, None, true);
                }
            }
            RunEvent::Exit => {
                app.state::<clipboard::Clipboard>().release();
                tauri::async_runtime::block_on(app.state::<Core>().0.shutdown());
                update::finish(app);
            }
            _ => {}
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_comparison_ignores_trailing_separator() {
        assert!(same_path("/a/b/", "/a/b"));
        assert!(!same_path("/a/b", "/a/c"));
    }
}
