# Changelog

Each version has an English part and, after the divider, the same in Chinese. The app shows this text when it offers an update.

## 0.4.0

- Debug Node.js and Python as well as Java: JavaScript, TypeScript through source maps, npm scripts, tests and child processes. Python uses debugpy, downloaded only after you agree
- Go to Definition follows types instead of names, and a list of members appears after a dot
- Optional language servers for Java, TypeScript, Python, Go and Rust: exact results including libraries, automatic imports, documentation on hover and precise usages. Off by default; they stop when idle
- Files can be saved while a commit hook or a pull is running
- Committing thousands of files at once is about three times faster
- Getting an old version of a file keeps its executable flag and symbolic links
- Closing several tabs asks about all of them before closing any
- Moving or renaming a folder always keeps its local history
- A breakpoint set from the keyboard shows in the gutter at once, and stopping no longer takes the focus away while you type an expression
- Error messages are translated in the Chinese interface

---

- 断点调试不再只有 Java，也支持 Node.js 和 Python：JavaScript、经 source map 的 TypeScript、npm 脚本、测试与子进程。Python 用 debugpy，经你同意后才下载
- 跳到定义按类型找准，不再只看名字；点号后面会列出成员
- 可选的语言服务器，支持 Java、TypeScript、Python、Go、Rust：连第三方库也准确，补全时自动导入，悬停看说明，按含义查用法。默认关闭，闲置自动停掉
- 提交钩子或拉取正在运行时，照样可以保存文件
- 一次提交几千个文件，速度约为原来的三倍
- 获取文件的旧版本时保留可执行位和符号链接
- 一次关闭多个标签时，先全部问完再关
- 移动或重命名目录后，本地历史总能接上
- 用键盘加的断点立即显示在行号旁；正在输入表达式时，程序停下不再抢走焦点
- 中文界面里的错误说明也是中文

## 0.3.0

First public release.

- Git: commit, branches, merge, interactive rebase, conflicts, log, shelf and stash
- Run and debug: Java, Maven, Gradle, Node.js, Python, Go, Rust and shell programs; breakpoints for Java
- Edit and search: file tree, search and replace, go to definition by name, Markdown preview, local history
- Terminal, HTTP requests, SDK management, and an optional MCP server for AI clients
- Review what an AI changed: every file touched in a round is listed, committed or not; leave comments and send them back
- Installers for Windows, macOS and Linux, with in-app updates

---

第一个公开版本。

- Git：提交、分支、合并、交互式变基、冲突、日志、搁置和贮藏
- 运行和调试：Java、Maven、Gradle、Node.js、Python、Go、Rust 和 Shell 程序；Java 支持断点
- 编辑和查找：文件树、搜索替换、按名字跳到定义、Markdown 预览、本地历史
- 终端、HTTP 请求、SDK 管理，以及可选的 MCP 服务，供 AI 客户端使用
- 审查 AI 改了什么：一轮里改过的文件都列出来，提交过的也算；写下意见再交回给它
- 提供 Windows、macOS、Linux 安装包，可在应用内更新
