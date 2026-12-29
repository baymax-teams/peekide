<div align="center">
  <img src="docs/images/logo.png" width="112" alt="SlimStudio">
  <h1>SlimStudio</h1>
  <p>Git, run, debug and quick edits in one small app — without opening a full IDE.</p>
  <p><b>English</b> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a></p>
</div>

**Love the Git tools and run configurations of a full IDE, but not the idea of launching something that memory-hungry just to use them?**

These days AI writes much of the code. What's left for you is the part that matters: seeing what changed, starting the services to check that they work, deciding what goes in, and knowing exactly who changed which line, when and why.

You don't need a whole IDE for that. You need its Git window, its Run window and a light editor.

**That's SlimStudio.** The commit graph, line-by-line blame, side-by-side diffs, three-way merge, changelists and interactive rebase you already know, together with run configurations, a debugger for Java, Node.js, Python, Go and Rust, a terminal and search. Let AI write the code. Keep the history in your own hands.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/main-en-dark.png">
  <img src="docs/images/main-en-light.png" alt="SlimStudio main window: changes, blame annotations and the commit graph">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/debug-en-dark.png">
  <img src="docs/images/debug-en-light.png" alt="SlimStudio debugging its own release script: a breakpoint, values at the end of each line, the call stack and variables">
</picture>

## Features

### Git

- **Audit history**: commit graph with filters by branch, author, date, path and text; file, directory and selection history; Annotate with Git Blame; browse the repository at any revision
- **Review changes**: side-by-side and unified diffs with word-level highlighting; compare branches, revisions and local files
- **Commit precisely**: changelists or the staging area; commit selected chunks and lines; amend, fixup and squash; pre-commit checks; GPG signing
- **Rewrite history**: interactive rebase, reword, squash, drop, cherry-pick, revert, reset and undo commit
- **Resolve conflicts**: three-way merge that can apply non-conflicting changes for you
- **Branches and remotes**: branch popup with favorites, compare, cleanup, worktrees, tags; fetch, pull, push and Update Project across several repositories
- **Set work aside**: shelf, stash, and patch export and import
- **At home on every system**: a calm interface that follows the Apple design guidelines on Windows, macOS and Linux alike; light and dark themes; English and Simplified Chinese

### Run and debug

- **Run configurations**: Java main classes, JARs, Maven, Gradle, npm, Node.js, Python, Go, Cargo, shell commands, and compounds that start several at once. Found automatically, imported from `.idea`, `.vscode` or `.claude`, or started from the icon beside `main`
- **Debugger** for Java, Node.js (JavaScript and TypeScript), Python, Go and Rust: conditional, logging and exception breakpoints; stepping, call stacks, variables, watches and evaluate; npm scripts and child processes; attach to a running program; hot swap for Java
- **Console**: links from stack traces to source, folded framework frames, port readiness, test results, thread dumps, and finding out what is using a port
- **Maven**: lifecycle phases, profiles, skip tests, offline mode and the dependency tree
- **SDKs**: finds the JDKs, Maven, Gradle, Node.js, Python, Go and Rust you have installed, and lets each project choose its versions

### Edit and find

- **Light editor**: syntax highlighting, folding, outline, Markdown preview, a file tree with file operations, and local history
- **Search**: text across files with replace, files by name
- **Code intelligence**: go to the right definition and complete members by following types in your source files. For full precision, turn on a language server for Java, TypeScript, Python, Go or Rust; they are off by default, installed only when you ask, and stop when idle
- **Terminal and HTTP requests**: a built-in terminal; send requests straight from `.http` files, with environments
- **Arrange it your way**: dock tool windows, let them hide or float, or give Find, Run, Terminal, Git and Maven a window of their own on another screen
- **AI review**: start a round before you let the AI work, then see everything it changed since, committed or not. Leave comments on lines and hand them back in one go
- **Bring your projects along**: pick a project you have opened in IDEA, PyCharm, GoLand, WebStorm and others, and it opens with its SDKs, Maven settings and run configurations
- **Opens from anywhere**: pick SlimStudio under “Open with”, run `slimstudio file:line`, or follow a `slimstudio://` link. A single file opens in a small window, and one click opens its project
- **For AI clients**: an optional local MCP server lets Claude Code and others start your saved configurations, read their output, see changes, pick up your review comments and search. Off by default

## Download

Get them from the [latest release](https://github.com/baymax-teams/slimstudio/releases/latest).

| Platform | File | Notes |
| --- | --- | --- |
| Windows 10 or later, Intel or AMD | `SlimStudio_0.6.3_windows-x86_64-setup.exe` | Not code-signed, so SmartScreen may warn you: choose **More info → Run anyway**. |
| Windows 11, ARM | `SlimStudio_0.6.3_windows-aarch64-setup.exe` | Same as above. |
| macOS 12 or later, Intel | `SlimStudio_0.6.3_macos-x86_64.dmg` | Signed and notarized by Apple. Drag SlimStudio to Applications and open it. |
| macOS 12 or later, Apple silicon | `SlimStudio_0.6.3_macos-aarch64.dmg` | Same as above. |
| Linux, Intel or AMD | `SlimStudio_0.6.3_linux-x86_64.AppImage` | Works on any recent distribution. Make it executable, then run it. `.deb` and `.rpm` packages are there too. |

SlimStudio checks for new versions and can install them for you: **Help → Check for Updates**. You can turn the automatic check off in Settings.

SlimStudio uses the Git installed on your computer. **Git 2.19 or later** is required.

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
cargo test -p slimstudio-core
```

Built with Tauri 2, Rust, React and TypeScript.

## Status

This is an early release (0.6.3). Every change is tested automatically on Windows, macOS and Linux, on Intel and ARM. Everyday use so far has been mostly on Windows 11 (x64). Bug reports are welcome in [Issues](https://github.com/baymax-teams/slimstudio/issues).

## License

[Apache License 2.0](LICENSE). Third-party code, icons and fonts, with their origins and licences, are listed in [NOTICE](NOTICE).
