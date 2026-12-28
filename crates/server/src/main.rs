//! SlimStudio 后端，供同一台机器上的另一个程序（如 DSH 插件）转发使用。
//!
//! 只监听一个 Unix 套接字文件，不开网络端口：能不能访问由文件权限决定，网页与别的用户都碰不到。
//! 登录、来源与命令的检查由转发方负责。标准输入关闭（转发方退出，包括被强行结束）或收到
//! SIGTERM 时，先结束自己启动的程序再退出。目前只支持 Linux 与 macOS。
#[cfg(not(unix))]
fn main() {
    eprintln!("slimstudio-server needs Linux or macOS");
    std::process::exit(2);
}

#[cfg(unix)]
fn main() {
    unix::main();
}

#[cfg(unix)]
mod unix;
