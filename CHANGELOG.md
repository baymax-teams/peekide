# Changelog

Each version has an English part and, after the divider, the same in Chinese. The app shows this text when it offers an update.

## 0.7.2

- Project tree: folders that contain only one folder are shown as one row, and packages read like `com.example.shop`. Can be turned off under View Options in the header of the Project window
- Maven: the refresh button is now Update Dependencies. It checks the repositories for newer snapshots and missing packages, and the next run uses the result. Changes to pom.xml were always picked up on their own
- Tool windows are in a new order: Project, Commit, Structure, AI Review and Find at the top; Run, Debug, Terminal and Git at the bottom. Find now opens on the left, with the preview below the results; make it wider or let it float to have them side by side
- Editors and diffs scroll smoothly on Windows: one notch of the wheel moves three lines instead of about five, with a short transition, also over Remote Desktop, where Windows turns such transitions off. Can be turned off under Editor | Font and Scrolling
- New icons for Maven and Notifications
- Fixed: closing a project tab in the background could replace the whole window with an error page
- Fixed: on Windows, a file or folder too large for the Recycle Bin was deleted for good without a word. It is now kept, with a message. Moving a folder to another disk no longer loses the repositories inside it
- Fixed: with several project tabs, edits could be lost when the same file was open in two of them; the file tree was out of date when returning to a project; a commit message, a search or a new review round could get stuck when switching projects in the middle of it
- Fixed: a program being debugged froze at the next breakpoint once another project was opened in the window. It now runs on, and breakpoints work again when you return. Closing a tool window that is in its own window no longer ends the terminals
- Fixed: running a program again twice in a row killed the old one without letting it finish and started two copies; stopping one member of a group killed the others that were still finishing; a configuration waiting for a service on a busy port waited forever
- Fixed: after returning to a project whose program had printed a long log, the console scrolled through all of it from the beginning. It now shows the latest line at once
- Fixed: change marks beside the text could be drawn twice and then stay out of date
- Faster: when files change outside the app, only those files are read again, and change marks are computed for the tabs you are looking at. With many tabs open this used to start dozens of git processes for every change
- Fixed: after switching branches, or after another program changed files, completion and Go to Definition kept answering from the old contents. Closing a project while its language server was starting no longer leaves the server running
- Debugging: changing one breakpoint no longer makes the program run past the others for a moment, breakpoints in several files are all kept when a branch switch moves them, and starting is fast again in packages with thousands of classes. In the Evaluate window, a value changed from the context menu or with F2 is shown at once. A table opened from a call such as `df.sample(500)` is read in one go
- Evaluate Expression no longer runs selected code by itself: it shows the code first and runs it when you press Enter, so opening the window on something like `deleteAll()` does nothing
- A project tab in the background shows an orange dot while its program is stopped at a breakpoint
- Edit Source (F4) in the log, the shelf, stashes and the push dialog opens the file in the app, as it already did elsewhere. Open in External Editor is in the context menu of files
- Fixed: when a window was closed, programs were stopped before the question about unsaved files, even if you then chose to stay
- Fixed on macOS and Linux: programs started in a terminal with `&` kept running after the terminal was closed
- Fixed: a setting changed right after choosing “Don't ask again” for the same thing could go back to the earlier choice
- Fixed: Local History grew without limit while the app stayed open, for example with log files that change all the time
- Fixed on Windows: files on a mapped network drive opened from the system went to a separate window instead of the project they belong to
- Fixed: starting a program with a port waited 0.6 seconds for nothing on Windows; saving a file that another program was reading could leave it half written; Git could no longer ask for passwords after a single failed connection
- Safer with projects from others: the question whether to trust a repository now also covers unusual ways of writing the settings, settings that would send your passwords elsewhere, and commands left in an unfinished rebase. A Python environment or language server that came with a project is not run before you agree
- Easier to read: gray text in the log, values beside the code while debugging, and Markdown notes in the dark theme. Shortcut hints follow your own key bindings
- Fixed: the settings button sat in the corner of the window when project tabs or a separate main menu are shown
- Fixed: in the folder dialog of the web version, a path typed before the server's folder list arrived was ignored

---

- 文件树：只有一个子目录的各层并成一行，包名显示成 `com.example.shop`。不习惯可以关掉，在“项目”窗口标题栏的“视图选项”里
- Maven：刷新按钮改成了“更新依赖”。它会联网检查有没有更新的快照版本和缺少的包，下次运行就用新的。改了 pom.xml 一直会自动读取，不用点
- 工具窗口换了次序：上面是项目、提交、结构、AI 审查、查找，下面是运行、调试、终端、Git。“查找”改在左边打开，预览在结果下面；拉宽或改成浮动，就是左右两栏
- Windows 上编辑器和差异窗口改为平滑滚动：滚轮一格走三行（以前大约五行），带很短的过渡；远程桌面里也一样，Windows 在那里会关掉这类过渡。可以在“编辑器 › 字体与滚动”里关掉
- Maven 和通知换了新图标
- 修复：关掉后台的项目标签时，整个窗口可能变成出错页面
- 修复：在 Windows 上删除回收站放不下的文件或目录，以前会不声不响地永久删除；现在不删，并说明原因。把目录移到另一块磁盘时，里面的仓库不再丢
- 修复：开着多个项目标签时，同一个文件在两个标签里都开着，编辑可能丢失；换回来的项目文件树是旧的；提交、搜索、开始新一轮审查的途中换项目，会一直卡在那里
- 修复：正在调试时在窗口里打开别的项目，程序走到下一个断点就卡住。现在接着跑，换回来断点照常生效。关掉放在独立窗口里的工具窗口，不再结束终端
- 修复：连点两次“重新运行”，旧的会被强行结束、来不及收尾，新的跑出两份；停掉一组里的一个，其余还在收尾的被强行结束；依赖的服务端口被占时，后面的配置一直等下去
- 修复：程序的日志很长时，换走项目再换回来，控制台会从头滚一遍；现在直接停在最新一行
- 修复：文本旁边的改动标记有时画了两遍，并且不再更新
- 更快：文件在外面变化时，只重读变了的文件，改动标记只给正在看的标签算。以前开着很多标签时，每变一次就要启动几十个 git 进程
- 修复：切换分支后、或者别的程序改了文件之后，补全和“转到定义”还按旧内容回答。语言服务器启动途中关掉项目，不再留下它在后台跑
- 调试：改动一个断点时，程序不会再趁那一瞬间从别的断点溜过去；切换分支让多个文件的断点一起移动时，一个也不丢；一个包里有上千个类时，启动不再变慢。“求值”窗口里用右键菜单或 F2 改了值，马上看到新值。用 `df.sample(500)` 这类调用打开的表格一次取完
- 选中代码打开“求值”窗口时不再自动执行：先显示出来，按回车才执行。选中的是 `deleteAll()` 这类代码时，打开窗口不会有任何影响
- 后台的项目标签里，程序停在断点上时小圆点变成橙色
- 日志、搁置、贮藏、推送窗口里的“编辑源文件”（F4）改为在应用里打开，与别处一致。要用外部编辑器，文件的右键菜单里有“在外部编辑器中打开”
- 修复：关窗时先停了程序，才问没保存的文件怎么办，这时选留下，程序已经停了
- 修复（macOS、Linux）：在终端里用 `&` 放到后台的程序，关掉终端后还一直在跑
- 修复：刚勾过“不再询问”，马上到设置里改同一项，可能又变回原来的选择
- 修复：应用一直开着时，本地历史只增不减，例如有不停变化的日志文件
- 修复（Windows）：从系统打开映射网络盘上的文件，会进单独的窗口，而不是它所属的项目
- 修复：在 Windows 上启动带端口的程序会白等 0.6 秒；保存的文件正被别的程序读取时，可能只写了一半；有一次连接出错之后，Git 就再也不能询问密码
- 打开别人给的项目更安全：是否信任仓库的询问，现在也包括写法反常的设置、会把密码发到别处的设置，以及没做完的变基里剩下的命令。项目里带来的 Python 环境、语言服务器，同意之前不会运行
- 更容易看清：日志里的灰字、调试时代码旁边的变量值、深色主题下 Markdown 的提示块。快捷键提示跟着你改过的键走
- 界面用词统一：Git 的 tag 一律叫“标记”，checkout 叫“签出”，cherry-pick 叫“拣选”
- 修复：显示项目标签或主菜单单独占一行时，设置按钮贴在窗口的角上
- 修复：网页版选目录时，服务器的目录还没列出来就填好路径，按确定没有反应

## 0.7.1

- Project tabs: switching is immediate, without the window going blank. Each project keeps its own panels, files, cursor positions, log and terminals, and programs keep running without a question. The tabs moved to the top row, next to the menu
- Run and Debug are separate: a program started with Debug appears only in the Debug window, including its build output and start-up errors
- Debugging: select code and choose Evaluate Expression from the context menu, or press Alt+F8, to see the result in a window. Objects can be expanded and any part of the result evaluated in turn. Show Execution Point (Alt+F10) goes back to the line where the program stopped
- Data as tables: while debugging Python or JavaScript, open a DataFrame, Series, NumPy array, list of dictionaries, array or Map in a table. Rows are read as you scroll, and the expression can be edited, for example `df[df.qty > 5]`
- Fixed: updating from within the app failed on Fedora 45 and other systems whose rpm refuses packages without an rpm signature. To get this version there, install the .rpm once with `sudo dnf install ./PeekIDE_0.7.1_linux-x86_64.rpm`; later updates work from within the app
- Fixed: a file or folder opened from the system that belongs to a project in another tab now goes to that tab, instead of a separate window
- Linux: when the system runs out of file watches, a notification now says so and gives the command that raises the limit. Until now the app silently checked for changes only once a minute
- Fixed: installing the app changed what double-clicking files does on Windows. .bat, .py, .js and others asked which program to use, and types without a program opened in this app. It is now only offered under “Open with”, for common code, configuration and text files
- New setting under Appearance & Behavior | System: when a window is closed, ask if programs are running, stop them and close, or always ask
- Fixed: Ctrl+F4 and Alt+F4 pressed in the file tree or in search results opened the selected files instead of closing the tab or the window
- Fixed: AI Review and Local History now update when a file that has already changed changes again, without closing and reopening the panel
- Fixed: the file lists in AI Review, Files, Local History and the comparison tabs, and the Maven tree, keep up while files change nonstop, for example during a build or while an AI tool is writing
- Fixed: what you type into the commit message right after opening or switching a project is no longer dropped; a message you had started writing also survives when the last commit changes elsewhere while Amend is on
- Fixed: running a program again no longer stops the old one before asking about missing dependencies or a debugger, and closing a window or project tab that turns out to be impossible no longer closes the open files
- Fixed: breakpoints keep their line when a tab is closed right after an edit; an interrupted refresh no longer leaves an index.lock behind; AI tools reading long program output get its real end
- Fixed: editors and diffs no longer show two vertical scrollbars side by side, and short files no longer get a horizontal one they do not need

---

- 项目标签：切换不再闪白，马上就到。每个项目的面板、文件、光标、日志和终端各自独立，运行中的程序接着跑，不再询问。标签移到了最上面一行，和菜单在一起
- 运行与调试分开：用“调试”启动的程序只出现在调试窗口，编译输出和启动失败的原因也在那里
- 调试：选中代码，右键“求值表达式…”（或按 Alt+F8），在小窗口里看结果。对象可以展开，结果里的任意一项都能接着求值。“显示执行点”（Alt+F10）跳回程序停下的那一行
- 数据看成表格：调试 Python、JavaScript 时，DataFrame、Series、NumPy 数组、字典列表、数组、Map 都能打开成表格，滚到哪里读到哪里；表达式可以直接改，例如 `df[df.qty > 5]`
- 修复：在 Fedora 45 等系统上，rpm 不接受没有 rpm 签名的包，应用内更新会失败。升到这个版本要手动装一次：`sudo dnf install ./PeekIDE_0.7.1_linux-x86_64.rpm`，以后就能在应用里更新了
- 修复：从系统打开的文件或文件夹，如果属于另一个项目标签，会换到那个标签里打开，不再另开窗口
- Linux：系统的文件监视名额用完时，会提示并给出调高的命令。以前是悄悄改成每分钟检查一次
- 修复：在 Windows 上装了本应用后，双击文件的行为被改变：.bat、.py、.js 等会弹窗问用什么打开，没有默认程序的类型直接用本应用打开。现在只出现在右键的“打开方式”里，而且只限常用的代码、配置和文本文件
- 新设置，在“外观与行为 › 系统”：关闭窗口时，可选有程序在运行时询问、停止程序直接关闭、每次都询问
- 修复：焦点在文件树或查找结果上时，按 Ctrl+F4、Alt+F4 会打开选中的文件，而不是关闭标签或窗口
- 修复：已经改过的文件又被改了一次，“AI 审查”的行数和本地历史会跟着更新，不用关掉再打开
- 修复：文件不停在变时（正在编译、AI 正在写文件），“AI 审查”、文件树、本地历史、比较标签页的列表和 Maven 树也会及时更新
- 修复：刚打开或切换项目就在提交消息框里打字，打的内容不再丢失；开着“修正”时最后一次提交在别处变了，自己写到一半的消息也还在
- 修复：重新运行时，先问清缺不缺依赖和调试器再停旧程序；关窗口或项目标签没关成时，开着的文件不再先被关掉
- 修复：刚改完就关标签，断点的行号也记对；刷新被打断不再留下 index.lock；AI 工具读很长的程序输出时，拿到的是真正的末尾
- 修复：编辑器和差异窗口右边不再并排出现两条滚动条；短文件底部不再多出一条用不着的横向滚动条

## 0.7.0

- SlimStudio is now PeekIDE, with a new icon. Updating replaces the old app and carries over your settings, projects and downloaded tools
- After this update, a few things need your hand: pin the app to the taskbar again (Windows); add the command to your AI tools again, from Settings → AI Access; install the command line tool again in Settings (macOS); open the app yourself once (Linux, .deb and .rpm); and if you stored run configurations in a project, rename its `.slimstudio` folder to `.peekide`
- Links now start with `peekide://`, and the command is `peekide`
- Fixed: a slow answer to Go to Definition no longer takes the focus away while you are already typing elsewhere
- Fixed: cancelling the installation of a language server no longer leaves an unfinished download behind

---

- SlimStudio 改名为 PeekIDE，换了新图标。更新后旧程序会被换掉，设置、项目和下载过的工具都会带过来
- 这次更新后有几件事要你动一下手：把应用重新固定到任务栏（Windows）；在“设置 → AI 接入”里复制新命令，重新添加到 AI 工具；在设置里重新安装命令行工具（macOS）；自己打开一次应用（Linux 的 .deb 和 .rpm）；如果把运行配置存进了项目，把项目里的 `.slimstudio` 文件夹改名为 `.peekide`
- 链接改为 `peekide://` 开头，命令改为 `peekide`
- 修复：“跳到定义”的结果来晚了，不再抢走焦点打断正在别处的输入
- 修复：取消安装语言服务器后，不再留下没下完的文件

## 0.6.3

- Import from another IDE: pick a project you have opened in IDEA, PyCharm, GoLand, WebStorm, Rider, Android Studio and others, and it opens with its JDK, Python, Go, Node.js and Maven settings and its run configurations. What cannot be brought along is listed. Find it on the welcome page, in the File menu and in the project list at the top left
- More kinds of run configurations are understood: JUnit, pytest and unittest, Go, Cargo, Django, Flask, FastAPI and Kotlin, together with their interpreters and the tasks before launch
- A project can have its own Maven settings file and local repository, under Settings → SDK
- Switching projects in the same window keeps your files, cursor positions and terminals for when you come back. Files are also reopened after a restart. Settings → System decides whether another project opens in this window or a new one, and can show project tabs
- The main menu can be shown in the toolbar or above it on Windows and Linux: Settings → Appearance
- Settings are arranged anew: opening files, the command line and AI access are together under Tools
- Git: update submodules, clean up worktrees whose folder is gone, delete shelves that have already been applied
- Fixed: the window buttons covered the project name after leaving full screen on macOS
- Fixed: a loading error appeared when changing the log filter after scrolling far down

---

- 从其他 IDE 导入：在 IDEA、PyCharm、GoLand、WebStorm、Rider、Android Studio 等里打开过的项目，挑一个就能打开，JDK、Python、Go、Node.js、Maven 设置和运行配置一起带过来，带不过来的会列明。入口在欢迎页、文件菜单和左上角的项目列表
- 能认出更多种运行配置：JUnit、pytest 与 unittest、Go、Cargo、Django、Flask、FastAPI、Kotlin，连同各自的解释器和启动前任务
- 项目可以有自己的 Maven settings 文件和本地仓库，在 设置 → SDK
- 在同一个窗口里换项目，再换回来时，打开的文件、光标位置和终端都还在；重开应用也会恢复打开的文件。设置 → 系统 里可以定打开另一个项目时用当前窗口还是新窗口，也可以显示项目标签
- Windows 与 Linux 的主菜单可以并进工具栏，或显示在工具栏上方：设置 → 外观
- 设置重新分组：打开方式、命令行、AI 接入都归到“工具”下
- Git：更新子模块、清理目录已不在的工作树、删除已应用的搁置
- 修复：macOS 退出全屏后，窗口按钮盖住项目名
- 修复：日志滚到后面再换过滤条件，会弹加载出错

## 0.6.2

- Open files in SlimStudio from the file manager and from other tools. A file opens in a small window of its own; if it belongs to a project that is already open, it opens there. The window names the project the file belongs to, and one click opens that project instead. Your default programs are not changed
- The `slimstudio` command: `slimstudio file:line`, `slimstudio folder`, `slimstudio --review` for uncommitted changes. On Windows the installation folder is added to your PATH; on macOS install the command under Settings → Appearance. Links such as `slimstudio://open?file=…&line=12` work too
- Connecting AI clients is simpler: they run `slimstudio mcp`, so no address or token has to be copied into their configuration. Existing setups keep working. AI clients can now also show you a file or their changes in SlimStudio
- ChatGPT desktop (Codex): add SlimStudio to its “Open in” menu under Settings → Appearance
- The welcome page is tidier

---

- 可以从文件管理器和其他工具里用 SlimStudio 打开文件。默认用一个小窗口单独打开；文件属于已经打开的工程时，就在那个窗口里打开。小窗口上写明它属于哪个工程，点一下就换成打开整个工程。不会改动你现在的默认程序
- 有了 `slimstudio` 命令：`slimstudio 文件:行号`、`slimstudio 目录`，`slimstudio --review` 看没提交的改动。Windows 会把安装目录加进你的 PATH，macOS 在 设置 → 外观 里安装这个命令。也支持 `slimstudio://open?file=…&line=12` 这样的链接
- AI 接入更省事：让客户端运行 `slimstudio mcp` 就行，不用再把地址和口令抄进它的配置；原来的接法照常能用。AI 还可以把文件或它的改动直接显示在 SlimStudio 里
- ChatGPT 桌面端（Codex）：在 设置 → 外观 里可以把 SlimStudio 加进它的“打开方式”
- 欢迎页更整洁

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
