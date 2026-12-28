# Changelog

Each version has an English part and, after the divider, the same in Chinese. The app shows this text when it offers an update.

## 0.6.1

- Tool windows have view modes: dock pinned, dock unpinned, undock over the editor, float, and a window of their own that can sit on another screen. Choose one under View Mode in the options menu of the tool window. Find, Run, Terminal, Git and Maven can have a window of their own; programs in the terminal keep running while it moves
- Updates resume where the connection broke and retry by themselves, also after the app is reopened
- Running something straight from a file leaves a run configuration in the top right corner, so it can be started again from there
- Starting Java shows which JDK is used and why, and it can be changed on the spot. Maven and Gradle show their progress while dependencies are downloaded for the first time instead of staying silent
- Go: `DYLD_` variables set in a configuration reach the program when debugging on macOS
- New built-in editor font: Geist Mono. The origins of third-party code, icons and fonts are listed under About → Open-source notices

---

- 工具窗口有了视图模式：停靠固定、停靠不固定、浮在内容上、浮动，以及可以放到另一块屏幕上的独立窗口。在工具窗口的选项菜单 → 视图模式 里选。查找、运行、终端、Git、Maven 可以放进独立窗口；移动终端时里面的程序不会中断
- 更新下载断线后会自动重试并从断点接着下，重开应用后也能接上
- 从文件里直接运行的内容会在右上角留下一份运行配置，下次直接点就行
- 启动 Java 时写明用的是哪个 JDK、为什么选它，可以当场换。Maven、Gradle 第一次下载依赖时照常显示过程，不再一声不响
- Go：在 macOS 上调试时，配置里设的 `DYLD_` 变量能传到程序
- 内置编辑器字体换成 Geist Mono。第三方代码、图标与字体的来源见 关于 → 开源说明

## 0.6.0

- On macOS the app is signed and notarized by Apple: it opens without going to System Settings first
- Installed copies update to the signed version as usual

---

- macOS 上的应用已签名并经 Apple 公证，不用再到系统设置里手动放行
- 已经装好的可以照常更新到签名的版本

## 0.5.0

- Debug Go and Rust programs and single tests: conditions, hit counts, logging breakpoints, stepping, variables, changing values, and stopping at a panic. Attaching to a running Delve works too
- Go uses Delve, built with your own Go; Rust uses CodeLLDB, about 50 MB. Neither comes with the app: you are asked the first time, and a suitable Delve you already have is used as is
- On Windows for ARM, Go can be debugged but functions cannot be called while evaluating, and there is no Rust debugger yet because CodeLLDB does not offer one
- Known limit: on Windows, when several threads of a Rust program reach the same breakpoint within a few milliseconds, some stops can be missed. This comes from LLDB; Linux is not affected
- Run configurations for Go can run tests
- Run to Cursor also works on a line that has a breakpoint
- Removing a breakpoint and resuming right away no longer stops there once more
- A long message in the debug toolbar no longer pushes the Debugger tab out of view

---

- 可以断点调试 Go 与 Rust，程序和单个测试都行：条件、次数、日志断点，单步，看变量，改值，panic 时停下。也能附加到已经开着的 Delve
- Go 用 Delve，由你自己的 Go 编译；Rust 用 CodeLLDB，约 50 MB。都不随应用自带，第一次用到时先问你；本机已有合适的 Delve 就直接用
- Windows ARM 上可以调试 Go，但求值时不能调用函数；还不能调试 Rust，因为 CodeLLDB 没有提供这个版本
- 已知限制：Windows 上，Rust 程序的几个线程在几毫秒内先后到达同一个断点时，可能漏停一部分。这是 LLDB 的问题，Linux 上没有
- Go 的运行配置可以运行测试
- “运行到光标处”在有断点的行上也能用
- 刚删掉断点就按继续，不会又停在同一处
- 调试工具栏里的说明太长时，不再把“调试器”标签挤掉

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
