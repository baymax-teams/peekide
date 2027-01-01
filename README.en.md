<div align="center">
  <img src="docs/images/logo.png" width="112" alt="PeekIDE">
  <h1>PeekIDE</h1>
  <p><b>AI writes the code. You take a peek.</b></p>
  <p>Git, run, debug and quick edits in one small app — without opening a full IDE.</p>
  <p><a href="README.md">简体中文</a> · <b>English</b> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a></p>
</div>

**“The code was all AI. I just took a peek.”**

That one peek still has to tell you what matters: what changed, whether the services work, what should go in, and exactly who changed which line, when and why.

You don't need to launch a whole memory-hungry IDE for that. You need its Git window, its Run window and a light editor.

**That's PeekIDE.** Start a round before the AI gets to work, and everything it changes is listed for you. You also get the commit graph, line-by-line blame, side-by-side diffs, three-way merge, changelists and interactive rebase you already know, together with run configurations, a debugger for Java, Node.js, Python, Go and Rust, a terminal and search. Let AI write the code. Keep the history in your own hands.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/main-en-dark.png">
  <img src="docs/images/main-en-light.png" alt="PeekIDE main window: changes, blame annotations and the commit graph">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/review-en-dark.png">
  <img src="docs/images/review-en-light.png" alt="AI Review: the files changed in this round, comments for the AI and its answer">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/debug-en-dark.png">
  <img src="docs/images/debug-en-light.png" alt="PeekIDE debugging its own release script: a breakpoint, values at the end of each line, the call stack and variables">
</picture>

## Features

### See what the AI changed

- **Round by round**: start a round before you let the AI work, then see everything it changed since, committed or not. Your index, branches and history are left alone
- **Comment and hand it back**: right-click a line in the editor or in a diff, write what you think, and copy all comments for the AI in one go. Connected through MCP, the AI can pick them up itself and note what it did about each one
- **An MCP server for AI clients**: Claude Code, Codex and others can start your saved configurations, read output and test results, look at changes, search the code, or open a file for you. Local only and off by default. It cannot write files, and it only starts configurations you have approved
- **Jump in from AI tools**: add PeekIDE to the “Open in” menu of Codex; `peekide --review` goes straight to your uncommitted changes

### Git

- **Audit history**: commit graph with filters by branch, author, date, path and text; file, directory and selection history; Annotate with Git Blame; browse the repository at any revision
- **Review changes**: side-by-side and unified diffs with word-level highlighting, editable as you read; compare branches, revisions and local files
- **Commit precisely**: changelists or the staging area; commit selected chunks and lines; amend, fixup and squash; pre-commit checks; GPG signing
- **Rewrite history**: interactive rebase, reword, squash, drop, cherry-pick, revert, reset and undo commit
- **Resolve conflicts**: three-way merge that can apply non-conflicting changes for you
- **Branches and remotes**: branch popup with favorites, compare, merge, rebase and cleanup; worktrees, tags and submodules; fetch, pull, push and Update Project across several repositories. Before a force push, you see which commits will disappear from the remote
- **Set work aside**: shelf, stash, and patch export and import
- **Commands in plain sight**: the console lists the Git commands run for you and how they went

### Run and debug

- **Run configurations**: Java main classes, JARs, Maven, Gradle, npm (also yarn, pnpm and bun), Node.js, Python, Go, Cargo, Flutter, shell commands, and compounds that start several at once. Found automatically, imported from `.idea`, `.vscode` or `.claude`, or started from the icon beside `main` or a test
- **Debugger** for Java, Node.js (JavaScript and TypeScript), Python, Go, Rust and Flutter: conditional, logging and exception breakpoints; stepping, call stacks, variables, watches and evaluate; npm scripts and child processes. Hot swap for Java, and attach to a running program in every language except Rust and Flutter
- **Data as tables**: while debugging Python or JavaScript, open data frames, arrays and lists of records as tables
- **Console**: links from stack traces to source, folded framework frames, port readiness, Maven and Gradle test results, thread dumps, and finding out what is using a port
- **Maven**: lifecycle phases, profiles, skip tests, offline mode, updating dependencies and the dependency tree
- **Flutter**: run, hot reload, hot restart, debug and test, with the chosen device remembered. Works with FVM, so each project uses its own version
- **SDKs**: finds the JDKs, Maven, Gradle, Node.js, Python, Go, Rust and Flutter you have installed, and lets each project choose its versions. Languages you do not use can be turned off

### Edit and find

- **Light editor**: syntax highlighting, folding, outline, Markdown preview, auto-save, and a file tree with file operations
- **Local history**: uncommitted versions are kept for 10 days, so a bad edit or a deleted file can be brought back
- **Search**: text across files with replace; files, classes and methods by name
- **Code intelligence**: go to the right definition, find usages and complete members by following types in your source files. For full precision, turn on a language server for Java, TypeScript, Python, Go, Rust or Dart; they are off by default, installed only when you ask, and stop when idle
- **Terminal and HTTP requests**: a built-in terminal; send requests straight from `.http` files, with environments

### Feels like home

- **Bring your projects along**: pick a project you have opened in IDEA, PyCharm, GoLand, WebStorm and others, and it opens with its SDKs, Maven settings and run configurations
- **Several projects at once**: in windows of their own, or as tabs in one window. Programs keep running while you are elsewhere, and your files, cursor positions and terminals are there when you return
- **Arrange it your way**: dock tool windows, let them hide or float, maximize them over the editor, or give Find, Run, Terminal, Git and Maven a window of their own on another screen
- **Opens from anywhere**: pick PeekIDE under “Open with”, run `peekide file:line`, or follow a `peekide://` link. A single file opens in a small window, and one click opens its project
- **At home on every system**: a calm interface that follows the Apple design guidelines on Windows, macOS and Linux alike; light and dark themes; English and Simplified Chinese; a keymap you can change

### Small, and careful

- **Small**: the Windows and macOS installers are under 20 MB. Debuggers and language servers are not bundled; you are asked before one is downloaded
- **No data collection**: no account, no telemetry. Your code stays on your computer
- **Asks before it runs anything**: if a repository from someone else brings settings or hooks that would execute commands, you decide whether to trust it first. A run configuration that came with a project is shown to you before its first run

## Download

Get them from the [latest release](https://github.com/baymax-teams/peekide/releases/latest).

| Platform | File | Notes |
| --- | --- | --- |
| Windows 10 or later, Intel or AMD | `…windows-x86_64-setup.exe` | Not code-signed, so SmartScreen may warn you: choose **More info → Run anyway**. |
| Windows 11, ARM | `…windows-aarch64-setup.exe` | Same as above. |
| macOS 12 or later, Intel | `…macos-x86_64.dmg` | Signed and notarized by Apple. Drag PeekIDE to Applications and open it. |
| macOS 12 or later, Apple silicon | `…macos-aarch64.dmg` | Same as above. |
| Linux, Intel or AMD | `…linux-x86_64.AppImage` | Works on any recent distribution. Make it executable, then run it. `.deb` and `.rpm` packages are there too. |

PeekIDE checks for new versions and can install them for you: **Help → Check for Updates**. You can turn the automatic check off in Settings.

PeekIDE uses the Git installed on your computer. **Git 2.19 or later** is required.

## Build from source

You need Node.js (20.19+ / 22.12+), Rust 1.93 or later, and the [Tauri prerequisites](https://tauri.app/start/prerequisites/) for your system.

```bash
npm install

# Run in development
npm run app:dev

# Installer for the system you are on
npm run app:build

# Tests
npm test
cargo test -p peekide-core
```

Built with Tauri 2, Rust, React and TypeScript.

## Status

This is an early release (0.7.5). Every change is tested automatically on Windows, macOS and Linux, on Intel and ARM. Everyday use so far has been mostly on Windows 11 (x64). Rust cannot be debugged on Windows for ARM yet. Bug reports are welcome in [Issues](https://github.com/baymax-teams/peekide/issues).

## License

[Apache License 2.0](LICENSE). Third-party code, icons and fonts, with their origins and licences, are listed in [NOTICE](NOTICE).
