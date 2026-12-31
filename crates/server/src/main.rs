//! PeekIDE 后端，供同一台机器上的另一个程序（如 DSH 插件）转发使用。
//!
//! 不开网络端口，只监听一个 Unix 套接字文件，Windows 上是一个命名管道：都只有当前用户连得上，网页与别的用户碰不到。
//! 登录、来源与命令的检查由转发方负责。标准输入关闭（转发方退出，包括被强行结束）或收到
//! SIGTERM 时，先结束自己启动的程序再退出。
mod serve;
#[cfg_attr(unix, path = "unix.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod system;

fn main() {
    serve::main();
}
