//! 平台差异集中处：进程窗口、进程树终止、git 可执行文件探测、数据目录。
use once_cell::sync::OnceCell;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::process::{Child, Command};

#[cfg(windows)]
pub fn hide_console(c: &mut Command) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    c.creation_flags(CREATE_NO_WINDOW);
}
/// 与 [`hide_console`] 相同，但先挂起，由 [`ProcessTree::owned`] 放行。
pub fn start_held(c: &mut Command) {
    #[cfg(windows)]
    c.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW | windows_sys::Win32::System::Threading::CREATE_SUSPENDED);
    #[cfg(not(windows))]
    hide_console(c);
}

#[cfg(not(windows))]
pub fn hide_console(c: &mut Command) {
    // 独立进程组，取消时能连同 ssh / hook 子进程一起结束。
    c.process_group(0);
}

/// 没有声明编码的旧程序所用的编码。
pub fn ansi_encoding() -> &'static encoding_rs::Encoding {
    #[cfg(windows)]
    {
        // 新装的系统可能把它设成 UTF-8，此时按最常见的西欧编码兜底，保证总能显示。
        let label = match unsafe { windows_sys::Win32::Globalization::GetACP() } {
            936 | 54936 => "gbk",
            950 => "big5",
            932 => "shift_jis",
            949 => "euc-kr",
            874 => "windows-874",
            n @ 1250..=1258 => return encoding_rs::Encoding::for_label(format!("windows-{n}").as_bytes()).unwrap_or(encoding_rs::WINDOWS_1252),
            _ => "windows-1252",
        };
        encoding_rs::Encoding::for_label(label.as_bytes()).unwrap_or(encoding_rs::WINDOWS_1252)
    }
    #[cfg(not(windows))]
    encoding_rs::WINDOWS_1252
}

/// 给 git 自行收尾（删除 index.lock、临时文件）的时间，超过后强杀。
const GRACE: Duration = Duration::from_secs(3);

/// 一条命令及其全部后代（ssh、钩子、过滤器……）。
///
/// 取消分两步：先发中断信号让 git 自己清理，超时再强杀整棵树。强杀来不及清理锁文件，
/// 残留的 index.lock 会让之后所有写操作失败，因此强杀前先查明哪些锁正由这棵树打开着，
/// 确认进程都已结束后只删除这些。仅凭锁文件存在不能断定归属，它可能属于终端里的另一个 git。
pub struct ProcessTree {
    pid: Option<u32>,
    /// 强制结束时连同不在同一个进程组里的后代。
    #[cfg(unix)]
    deep: bool,
    #[cfg(windows)]
    job: Option<win::Job>,
}

/// 调用方中途放弃等待（请求被取消、超时）时结束整棵树。
/// 标准库只会结束直接启动的那个进程；Windows 上它通常只是 git.exe 的包装器，真正的 git 会继续跑完。
pub struct KillOnDrop {
    tree: ProcessTree,
    armed: bool,
}

impl KillOnDrop {
    pub fn new(tree: ProcessTree, armed: bool) -> Self {
        Self { tree, armed }
    }
    pub fn tree(&self) -> &ProcessTree {
        &self.tree
    }
    /// 命令已经结束：钩子留下的后台进程不受影响。
    pub fn release(mut self) {
        self.armed = false;
    }
}
impl Drop for KillOnDrop {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        #[cfg(windows)]
        if let Some(j) = &self.tree.job {
            j.terminate();
        }
        #[cfg(unix)]
        if let Some(pid) = self.tree.pid {
            let _ = std::process::Command::new("/bin/kill").args(["-KILL", "--", &format!("-{pid}")]).stderr(std::process::Stdio::null()).status();
        }
    }
}

impl ProcessTree {
    /// 紧跟在启动之后调用。
    pub fn of(child: &Child) -> Self {
        Self {
            pid: child.id(),
            #[cfg(unix)]
            deep: false,
            #[cfg(windows)]
            job: child.raw_handle().and_then(win::Job::with),
        }
    }

    /// 归应用所有的长驻进程：应用无论怎样退出，系统都会一并结束它们。须配合 [`start_held`] 启动。
    pub fn owned(child: &Child) -> Self {
        #[cfg(windows)]
        {
            let job = child.raw_handle().and_then(win::Job::owning);
            // 放进作业对象之后才放行，它启动的子进程一个也不会漏。
            if let Some(pid) = child.id() {
                win::resume(pid);
            }
            Self { pid: child.id(), job }
        }
        #[cfg(not(windows))]
        Self::of(child)
    }

    /// 由其他库启动的进程（伪终端）。
    pub fn attached(pid: u32) -> Self {
        Self {
            pid: Some(pid),
            #[cfg(unix)]
            deep: false,
            #[cfg(windows)]
            job: win::Job::owning_pid(pid),
        }
    }

    /// 调试器与它启动的程序各在自己的进程组里；Windows 的作业对象本来就包含全部后代。
    pub fn deep(mut self, on: bool) -> Self {
        #[cfg(unix)]
        {
            self.deep = on;
        }
        #[cfg(windows)]
        let _ = (&mut self, on);
        self
    }

    /// `helper` 是应用自身的可执行文件；`locks` 为该命令可能创建的锁文件。
    pub async fn terminate(&self, child: &mut Child, helper: &Path, locks: &[PathBuf]) {
        // 取消与正常结束几乎同时发生时，进程可能已被回收，编号不再可靠。
        if child.id().is_none() {
            return;
        }
        if self.interrupt(helper).await && tokio::time::timeout(GRACE, self.exited(child)).await.is_ok() {
            return;
        }
        let mut held = vec![];
        for l in locks.iter().filter(|l| l.exists()) {
            if self.holds(l).await {
                held.push(l);
            }
        }
        if child.id().is_some() {
            self.kill().await;
        } else {
            self.kill_rest();
        }
        let _ = child.kill().await;
        if !held.is_empty() && tokio::time::timeout(GRACE, self.gone()).await.is_ok() {
            for l in held {
                let _ = std::fs::remove_file(l);
            }
        }
    }
}

/// 反复查看时的间隔：起先很勤，久了放宽到一秒一次。留在后台的程序可能一连跑好几天。
struct Pause(Duration);
impl Default for Pause {
    fn default() -> Self {
        Self(Duration::from_millis(25))
    }
}
impl Pause {
    async fn wait(&mut self) {
        tokio::time::sleep(self.0).await;
        // 一分钟左右放宽到头。
        self.0 = (self.0 + self.0 / 64).min(Duration::from_secs(1));
    }
}

#[cfg(unix)]
impl ProcessTree {
    /// 发给整个进程组；组里没有进程了就返回 false。
    fn signal(&self, signal: i32) -> bool {
        // SAFETY：只是发信号。编号为空或 0 时不能发，那会发给自己所在的组。
        self.pid.filter(|p| *p > 1).is_some_and(|p| unsafe { libc::kill(-(p as i32), signal) == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM) })
    }
    pub async fn interrupt(&self, _: &Path) -> bool {
        self.signal(libc::SIGINT)
    }
    async fn exited(&self, child: &mut Child) {
        let _ = child.wait().await;
    }
    pub async fn kill(&self) {
        if self.deep {
            // 终端里用 `&` 放到后台的各有各的进程组，要在上级还在时先认全。先请它们自己退出。
            let all: Vec<u32> = descendants(self.pid.unwrap_or_default()).into_iter().map(|x| x.0).chain(self.pid).filter(|p| *p > 1).collect();
            let send = |signal| all.iter().for_each(|p| _ = unsafe { libc::kill(*p as i32, signal) });
            send(libc::SIGHUP);
            tokio::time::sleep(Duration::from_millis(150)).await;
            send(libc::SIGKILL);
        }
        self.kill_rest();
    }
    /// 主进程已经退出，只结束它留下的。它的编号可能已经是别的程序的了，不能再按编号找。
    pub fn kill_rest(&self) {
        self.signal(libc::SIGKILL);
    }
    pub async fn gone(&self) {
        let mut pause = Pause::default();
        while self.signal(0) {
            pause.wait().await;
        }
    }
    /// 本进程组中是否有进程打开着该文件。
    async fn holds(&self, file: &Path) -> bool {
        let Some(pid) = self.pid else { return false };
        let exe = ["/usr/sbin/lsof", "/usr/bin/lsof"].into_iter().find(|p| Path::new(p).is_file()).unwrap_or("lsof");
        let mut c = Command::new(exe);
        c.args(["-w", "-t", "-a", "-g", &pid.to_string(), "--"]).arg(file).kill_on_drop(true);
        matches!(tokio::time::timeout(Duration::from_secs(5), c.output()).await, Ok(Ok(o)) if !o.stdout.trim_ascii().is_empty())
    }
}

#[cfg(windows)]
impl ProcessTree {
    /// 本程序是没有控制台的 GUI 进程，不能直接向子进程的隐藏控制台发事件；借助另一个自身实例附加过去再发。
    pub async fn interrupt(&self, helper: &Path) -> bool {
        let Some(pid) = self.pid else { return false };
        let mut c = Command::new(helper);
        c.args([crate::helper::INTERRUPT_FLAG, &pid.to_string()]).kill_on_drop(true);
        c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        hide_console(&mut c);
        matches!(tokio::time::timeout(Duration::from_secs(2), c.status()).await, Ok(Ok(s)) if s.success())
    }
    async fn exited(&self, child: &mut Child) {
        let _ = child.wait().await;
        // PATH 里的 git.exe 通常只是包装器，它退出不代表真正的 git 已经收尾。
        if self.job.is_some() {
            self.gone().await;
        }
    }
    pub async fn kill(&self) {
        // 作业对象在进程启动之后才附加，极短时间内创建的子进程可能漏掉，所以两种办法都用。
        if let Some(pid) = self.pid {
            let mut k = Command::new("taskkill");
            k.args(["/T", "/F", "/PID", &pid.to_string()]);
            hide_console(&mut k);
            let _ = k.output().await;
        }
        self.kill_rest();
    }
    /// 主进程已经退出，只结束它留下的。它的编号可能已经是别的程序的了，不能再按编号找。
    pub fn kill_rest(&self) {
        if let Some(j) = &self.job {
            j.terminate();
        }
    }
    pub async fn gone(&self) {
        // 没有作业对象就无法确认，保持等待直到调用处超时。
        let mut pause = Pause::default();
        while self.job.as_ref().is_none_or(|j| !j.is_empty()) {
            pause.wait().await;
        }
    }
    async fn holds(&self, file: &Path) -> bool {
        self.job.as_ref().is_some_and(|j| win::users_of(file).into_iter().any(|p| j.contains(p)))
    }
}

/// 向 `pid` 所在控制台的全部进程发送 Ctrl+C。只在独立的 helper 进程里调用，它会改变自身的控制台。
///
/// 用 Ctrl+C 而不是 Ctrl+Break：git 只为 SIGINT 等信号注册了清理函数，Ctrl+Break 对应的 SIGBREAK
/// 没有处理函数，进程会被直接结束并留下锁。每条命令都有自己的隐藏控制台（CREATE_NO_WINDOW），不会波及其他命令；
/// 也因此不能给子进程加 CREATE_NEW_PROCESS_GROUP，那会使它忽略 Ctrl+C。
#[cfg(windows)]
pub fn interrupt_console(pid: u32) -> bool {
    use windows_sys::Win32::System::Console::*;
    unsafe {
        FreeConsole();
        if AttachConsole(pid) == 0 {
            return false;
        }
        SetConsoleCtrlHandler(None, 1);
        let sent = GenerateConsoleCtrlEvent(CTRL_C_EVENT, 0) != 0;
        // 事件是异步投递的，附加期间保持控制台存活。
        std::thread::sleep(Duration::from_millis(100));
        sent
    }
}
#[cfg(not(windows))]
pub fn interrupt_console(_: u32) -> bool {
    false
}

/// 某个进程的全部后代：(进程号, 程序名)，父进程在前。
#[cfg(unix)]
pub fn descendants(pid: u32) -> Vec<(u32, String)> {
    // (进程号, 父进程号, 程序名)
    let all: Vec<(u32, u32, String)> = if cfg!(target_os = "linux") {
        let stat = |p: u32| {
            let t = std::fs::read_to_string(format!("/proc/{p}/stat")).ok()?;
            // 程序名在括号里，本身也可能有空格与括号。
            let (head, rest) = (t.get(t.find('(')? + 1..t.rfind(')')?)?, t.get(t.rfind(')')? + 2..)?);
            Some((p, rest.split(' ').nth(1)?.parse().ok()?, head.to_string()))
        };
        std::fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|e| stat(e.file_name().to_str()?.parse().ok()?)).collect()
    } else {
        let o = std::process::Command::new("/bin/ps").args(["-A", "-o", "pid=,ppid=,comm="]).output().map(|o| o.stdout).unwrap_or_default();
        let line = |l: &str| {
            let (p, l) = l.trim_start().split_once(' ')?;
            let (pp, name) = l.trim_start().split_once(' ')?;
            Some((p.parse().ok()?, pp.parse().ok()?, name.trim().rsplit('/').next()?.to_string()))
        };
        String::from_utf8_lossy(&o).lines().filter_map(line).collect()
    };
    let mut out: Vec<(u32, String)> = vec![];
    let mut next = vec![pid];
    while let Some(p) = next.pop() {
        for x in all.iter().filter(|x| x.1 == p && x.0 != p) {
            out.push((x.0, x.2.clone()));
            next.push(x.0);
        }
    }
    out
}

/// 进程的程序路径；权限不足或进程已结束时返回 None。
#[cfg(windows)]
pub fn process_path(pid: u32) -> Option<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::*;
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut n) != 0;
        CloseHandle(h);
        ok.then(|| String::from_utf16_lossy(&buf[..n as usize]))
    }
}
#[cfg(target_os = "macos")]
pub fn process_path(pid: u32) -> Option<String> {
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let n = unsafe { libc::proc_pidpath(pid as i32, buf.as_mut_ptr().cast(), buf.len() as u32) };
    (n > 0).then(|| String::from_utf8_lossy(&buf[..n as usize]).into_owned())
}
#[cfg(all(unix, not(target_os = "macos")))]
pub fn process_path(pid: u32) -> Option<String> {
    Some(std::fs::read_link(format!("/proc/{pid}/exe")).ok()?.to_string_lossy().into_owned())
}

/// 启动本进程的那个程序。
pub fn parent_path() -> Option<PathBuf> {
    #[cfg(unix)]
    let pid = std::os::unix::process::parent_id();
    #[cfg(windows)]
    let pid = parent_id(std::process::id())?;
    process_path(pid).map(PathBuf::from)
}
#[cfg(windows)]
fn parent_id(pid: u32) -> Option<u32> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
            return None;
        }
        let snap = OwnedHandle::from_raw_handle(snap);
        let mut p: PROCESSENTRY32W = std::mem::zeroed();
        p.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snap.as_raw_handle(), &mut p);
        while more != 0 {
            if p.th32ProcessID == pid {
                return Some(p.th32ParentProcessID);
            }
            more = Process32NextW(snap.as_raw_handle(), &mut p);
        }
        None
    }
}

/// 进程占用的物理内存，字节。
#[cfg(windows)]
pub fn process_memory(pid: u32) -> Option<u64> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::*;
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut c: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        c.cb = std::mem::size_of_val(&c) as u32;
        let ok = K32GetProcessMemoryInfo(h, &mut c, c.cb) != 0;
        CloseHandle(h);
        ok.then_some(c.WorkingSetSize as u64)
    }
}
#[cfg(not(windows))]
pub fn process_memory(pid: u32) -> Option<u64> {
    let o = std::process::Command::new("ps").args(["-o", "rss=", "-p", &pid.to_string()]).output().ok()?;
    Some(String::from_utf8_lossy(&o.stdout).trim().parse::<u64>().ok()? * 1024)
}

/// “忽略 Ctrl+C”会从启动本程序的进程继承而来，并继续传给 git，使取消只能强杀；启动时恢复默认。
pub fn allow_interrupt() {
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::System::Console::SetConsoleCtrlHandler(None, 0);
    }
}

#[cfg(windows)]
mod win {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
    use std::path::Path;
    use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS};
    use windows_sys::Win32::System::JobObjects::*;
    use windows_sys::Win32::System::RestartManager::*;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
    use windows_sys::Win32::System::Threading::{OpenProcess, OpenThread, ResumeThread, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA, PROCESS_TERMINATE, THREAD_SUSPEND_RESUME};

    /// 放行以挂起方式创建的进程。标准库不给出主线程的句柄，只能按进程号查找；此时它只有这一个线程。
    pub fn resume(pid: u32) {
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
            if snap == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
                return;
            }
            let snap = OwnedHandle::from_raw_handle(snap);
            let mut t: THREADENTRY32 = std::mem::zeroed();
            t.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
            let mut more = Thread32First(snap.as_raw_handle(), &mut t);
            while more != 0 {
                if t.th32OwnerProcessID == pid {
                    let h = OpenThread(THREAD_SUSPEND_RESUME, 0, t.th32ThreadID);
                    if !h.is_null() {
                        let h = OwnedHandle::from_raw_handle(h);
                        ResumeThread(h.as_raw_handle());
                    }
                }
                more = Thread32Next(snap.as_raw_handle(), &mut t);
            }
        }
    }

    /// 只用来跟踪后代；没有设置随句柄关闭而结束，钩子启动的后台进程不受影响。
    pub struct Job(OwnedHandle);

    impl Job {
        pub fn with(process: RawHandle) -> Option<Self> {
            unsafe {
                let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if h.is_null() {
                    return None;
                }
                let job = Self(OwnedHandle::from_raw_handle(h));
                (AssignProcessToJobObject(h, process) != 0).then_some(job)
            }
        }
        /// 句柄关闭（包括应用崩溃）时其中的进程全部结束。
        pub fn owning(process: RawHandle) -> Option<Self> {
            let job = Self::with(process)?;
            unsafe {
                let mut i: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                i.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                SetInformationJobObject(job.0.as_raw_handle(), JobObjectExtendedLimitInformation, (&raw const i).cast(), std::mem::size_of_val(&i) as u32);
            }
            Some(job)
        }
        pub fn owning_pid(pid: u32) -> Option<Self> {
            unsafe {
                let h = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
                if h.is_null() {
                    return None;
                }
                let p = OwnedHandle::from_raw_handle(h);
                Self::owning(p.as_raw_handle())
            }
        }
        pub fn terminate(&self) {
            unsafe {
                TerminateJobObject(self.0.as_raw_handle(), 1);
            }
        }
        pub fn is_empty(&self) -> bool {
            unsafe {
                let mut i: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = std::mem::zeroed();
                let size = std::mem::size_of_val(&i) as u32;
                let ok = QueryInformationJobObject(self.0.as_raw_handle(), JobObjectBasicAccountingInformation, (&raw mut i).cast(), size, std::ptr::null_mut());
                ok != 0 && i.ActiveProcesses == 0
            }
        }
        pub fn contains(&self, pid: u32) -> bool {
            unsafe {
                let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                if h.is_null() {
                    return false;
                }
                let p = OwnedHandle::from_raw_handle(h);
                let mut inside = 0;
                IsProcessInJob(p.as_raw_handle(), self.0.as_raw_handle(), &mut inside) != 0 && inside != 0
            }
        }
    }

    /// 正打开着该文件的进程（重启管理器）。
    pub fn users_of(file: &Path) -> Vec<u32> {
        let name: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
        let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
        let mut session = 0;
        let mut out: Vec<RM_PROCESS_INFO> = vec![];
        unsafe {
            if RmStartSession(&mut session, 0, key.as_mut_ptr()) != ERROR_SUCCESS {
                return vec![];
            }
            if RmRegisterResources(session, 1, &name.as_ptr(), 0, std::ptr::null(), 0, std::ptr::null()) == ERROR_SUCCESS {
                // 首次调用只为得到数量；期间数量可能变化，最多重试几次。
                for _ in 0..4 {
                    let (mut needed, mut count, mut reasons) = (0, out.len() as u32, 0);
                    match RmGetList(session, &mut needed, &mut count, out.as_mut_ptr(), &mut reasons) {
                        ERROR_MORE_DATA => out = vec![std::mem::zeroed(); needed as usize + 4],
                        ERROR_SUCCESS => {
                            out.truncate(count as usize);
                            break;
                        }
                        _ => {
                            out.clear();
                            break;
                        }
                    }
                }
            }
            RmEndSession(session);
        }
        out.iter().map(|p| p.Process.dwProcessId).collect()
    }
}

type ShellEnv = Vec<(OsString, OsString)>;
static SHELL_ENV: OnceCell<ShellEnv> = OnceCell::new();

/// 登录 shell 的环境；尚未载入或不需要时为 None。
pub fn shell_env() -> Option<&'static ShellEnv> {
    SHELL_ENV.get()
}

/// 从访达启动时进程没有用户在 shell 配置里设置的变量（PATH、SSH_AUTH_SOCK、代理等），
/// 钩子、gpg、git-lfs 会因此失败。读取一次登录 shell 的环境供 git 子进程使用。
#[cfg(target_os = "macos")]
pub async fn load_shell_env() {
    // 从终端启动时已经继承了完整环境。
    if std::env::var_os("TERM").is_some() || SHELL_ENV.get().is_some() {
        return;
    }
    let shell = std::env::var_os("SHELL").filter(|s| Path::new(s).is_file()).unwrap_or_else(|| "/bin/zsh".into());
    let mut c = Command::new(shell);
    // 标记之前可能有 shell 启动脚本自己打印的内容。
    c.args(["-l", "-i", "-c", &format!("printf '%s\\0' {ENV_MARK}; /usr/bin/env -0")]);
    if let Some(h) = dirs::home_dir() {
        c.current_dir(h);
    }
    c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).kill_on_drop(true);
    hide_console(&mut c);
    if let Ok(Ok(o)) = tokio::time::timeout(Duration::from_secs(10), c.output()).await {
        if let Some(vars) = parse_shell_env(&o.stdout) {
            let _ = SHELL_ENV.set(vars);
        }
    }
}

/// 系统语言对应的 UTF-8 语言环境。
#[cfg(target_os = "macos")]
pub fn utf8_locale() -> &'static str {
    static LOCALE: OnceCell<String> = OnceCell::new();
    LOCALE.get_or_init(|| {
        let o = std::process::Command::new("/usr/bin/defaults").args(["read", "-g", "AppleLocale"]).output();
        // 形如 zh-Hans_CN@calendar=gregorian；语言与地区的组合不一定存在，如 en_CN。
        let id = o.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
        let (lang, region) = id.split('@').next().unwrap_or_default().split_once('_').unwrap_or_default();
        let name = format!("{}_{region}.UTF-8", lang.split('-').next().unwrap_or_default());
        if !region.is_empty() && Path::new("/usr/share/locale").join(&name).is_dir() { name } else { "en_US.UTF-8".into() }
    })
}
#[cfg(all(unix, not(target_os = "macos")))]
pub fn utf8_locale() -> &'static str {
    "C.UTF-8"
}

#[cfg(unix)]
const ENV_MARK: &str = "__PEEKIDE_ENV__";

#[cfg(unix)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_shell_env(out: &[u8]) -> Option<ShellEnv> {
    use std::os::unix::ffi::OsStrExt;
    let mark = [ENV_MARK.as_bytes(), b"\0"].concat();
    let at = out.windows(mark.len()).position(|w| w == mark)? + mark.len();
    let vars: ShellEnv = out[at..]
        .split(|b| *b == 0)
        .filter_map(|e| {
            let i = e.iter().position(|b| *b == b'=')?;
            let (k, v) = (&e[..i], &e[i + 1..]);
            // 描述 shell 进程自身的变量没有意义。
            let own = matches!(k, b"PWD" | b"OLDPWD" | b"SHLVL" | b"_" | b"TERM") || k.is_empty();
            (!own).then(|| (std::ffi::OsStr::from_bytes(k).into(), std::ffi::OsStr::from_bytes(v).into()))
        })
        .collect();
    vars.iter().any(|(k, _)| k == "PATH").then_some(vars)
}

fn path_var() -> Option<OsString> {
    let shell = shell_env().and_then(|e| e.iter().find(|(k, _)| k == "PATH")).map(|(_, v)| v.clone());
    shell.or_else(|| std::env::var_os("PATH"))
}

fn in_path(name: &str) -> Option<PathBuf> {
    let paths = path_var()?;
    std::env::split_paths(&paths).map(|p| p.join(name)).find(|p| p.is_file())
}

/// 自动探测 git。返回可直接执行的路径；都找不到时退回裸命令名。
#[cfg(windows)]
pub fn detect_git() -> PathBuf {
    if let Some(p) = in_path("git.exe") {
        return p;
    }
    let mut roots: Vec<PathBuf> = vec![];
    for hive in [winreg::enums::HKEY_LOCAL_MACHINE, winreg::enums::HKEY_CURRENT_USER] {
        if let Ok(k) = winreg::RegKey::predef(hive).open_subkey("SOFTWARE\\GitForWindows") {
            if let Ok(p) = k.get_value::<String, _>("InstallPath") {
                roots.push(PathBuf::from(p));
            }
        }
    }
    for v in ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"] {
        if let Some(p) = std::env::var_os(v) {
            roots.push(Path::new(&p).join("Git"));
        }
    }
    if let Some(p) = std::env::var_os("LOCALAPPDATA") {
        roots.push(Path::new(&p).join("Programs").join("Git"));
    }
    for r in roots {
        for sub in ["cmd\\git.exe", "bin\\git.exe"] {
            let p = r.join(sub);
            if p.is_file() {
                return p;
            }
        }
    }
    PathBuf::from("git.exe")
}
#[cfg(not(windows))]
pub fn detect_git() -> PathBuf {
    // 从 Finder 启动时 PATH 只有系统目录，因此显式检查常见位置。
    for p in ["/usr/local/bin/git", "/opt/homebrew/bin/git", "/opt/local/bin/git"] {
        if Path::new(p).is_file() {
            return p.into();
        }
    }
    if let Some(p) = in_path("git") {
        return p;
    }
    PathBuf::from("/usr/bin/git")
}

/// Windows 上用户常误选终端启动器，也有人只填安装目录；换成同一安装里真正的 git。
pub fn resolve_git(exe: &Path) -> PathBuf {
    let name = exe.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    if matches!(name.as_str(), "git-cmd.exe" | "git-bash.exe") {
        if let Some(d) = exe.parent() {
            return d.join("bin").join("git.exe");
        }
    }
    if exe.is_dir() {
        return exe.join(if cfg!(windows) { "git.exe" } else { "git" });
    }
    exe.to_path_buf()
}

/// 从 GUI 启动时补全 PATH，否则 hook / gpg / git-lfs 找不到。
pub fn augmented_path() -> Option<OsString> {
    if cfg!(windows) {
        return None;
    }
    let cur = path_var().unwrap_or_default();
    let mut list: Vec<PathBuf> = std::env::split_paths(&cur).collect();
    let mut extra: Vec<PathBuf> = ["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"].iter().map(PathBuf::from).collect();
    if let Some(h) = dirs::home_dir() {
        extra.push(h.join(".local/bin"));
        extra.push(h.join(".cargo/bin"));
    }
    for e in extra {
        if !list.contains(&e) && e.is_dir() {
            list.push(e);
        }
    }
    std::env::join_paths(list).ok()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn shell_env_is_parsed() {
        let out = b"welcome!\n__PEEKIDE_ENV__\0PATH=/a:/b\0MULTI=x\ny=1\0PWD=/x\0_=/usr/bin/env\0";
        let vars = parse_shell_env(out).unwrap();
        assert_eq!(vars, [("PATH".into(), "/a:/b".into()), ("MULTI".into(), OsString::from("x\ny=1"))]);
        assert!(parse_shell_env(b"exec: not found").is_none());
    }
}

#[cfg(test)]
mod git_path_tests {
    use super::*;

    #[test]
    fn launcher_is_replaced() {
        assert_eq!(resolve_git(Path::new("/G/git-bash.exe")), Path::new("/G/bin/git.exe"));
        assert_eq!(resolve_git(Path::new("/G/bin/git.exe")), Path::new("/G/bin/git.exe"));
    }
}
