<div align="center">
  <img src="docs/images/logo.png" width="112" alt="SlimStudio">
  <h1>SlimStudio</h1>
  <p><sub>Formerly GitLoom</sub></p>
  <p>Git, run, debug and quick edits in one small app — without opening a full IDE.</p>
  <p><b>English</b> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a></p>
</div>

**Love the Git tools and run configurations in IntelliJ IDEA, but not the idea of launching a memory-hungry IDE just to use them?**

These days AI writes much of the code. What's left for you is the part that matters: seeing what changed, starting the services to check that they work, deciding what goes in, and knowing exactly who changed which line, when and why.

You don't need a whole IDE for that. You need its Git window, its Run window and a light editor.

**That's SlimStudio.** The commit graph, line-by-line blame, side-by-side diffs, three-way merge, changelists and interactive rebase you already know, together with run configurations, a Java debugger, a terminal and search. Let AI write the code. Keep the history in your own hands.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/main-en-dark.png">
  <img src="docs/images/main-en-light.png" alt="SlimStudio main window: changes, blame annotations and the commit graph">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/debug-en-dark.png">
  <img src="docs/images/debug-en-light.png" alt="SlimStudio debugging a Java program: breakpoints, call stack and variables">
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
- **Feels familiar**: layout, icons and terms follow IDEA; light and dark themes; English and Simplified Chinese interface

### Run and debug

- **Run configurations**: Java main classes, JARs, Maven, Gradle, npm, Node.js, Python, Go, Cargo, shell commands, and compounds that start several at once. Found automatically, imported from IntelliJ IDEA, VS Code or Claude, or started from the icon beside `main`
- **Java debugger**: conditional, logging and exception breakpoints; stepping, call stacks, variables, watches and evaluate; attach to a running JVM; hot swap
- **Console**: links from stack traces to source, folded framework frames, port readiness, test results, thread dumps, and finding out what is using a port
- **Maven**: lifecycle phases, profiles, skip tests, offline mode and the dependency tree
- **SDKs**: finds the JDKs, Maven, Gradle, Node.js, Python, Go and Rust you have installed, and lets each project choose its versions

### Edit and find

- **Light editor**: syntax highlighting, folding, outline, Markdown preview, a file tree with file operations, and local history
- **Search**: text across files with replace, files by name, and go to a definition by name
- **Terminal and HTTP requests**: a built-in terminal; send requests straight from `.http` files, with environments
- **For AI clients**: an optional local MCP server lets Claude Code and others start your saved configurations, read their output, see changes and search. Off by default

## Download

Get both from the [latest release](https://github.com/paidaxingyo666/slimstudio/releases/latest).

| Platform | File | Notes |
| --- | --- | --- |
| macOS 12 or later, Apple silicon and Intel | `SlimStudio_0.3.0_universal.dmg` | Signed and notarized by Apple. Open it and drag SlimStudio to Applications. |
| Windows, x64 | `SlimStudio_0.3.0_x64-setup.exe` | Not code-signed yet, so SmartScreen may warn you: choose **More info → Run anyway**. Close SlimStudio before upgrading. |

SlimStudio uses the Git installed on your computer. **Git 2.19 or later** is required.

**Upgrading from GitLoom:** SlimStudio installs next to it. On first launch it copies your settings, changelists and shelved changes, and leaves the old data untouched. Uninstall GitLoom when you are ready.

## Build from source

You need Node.js (20.19+ / 22.12+), Rust 1.93 or later, and the [Tauri prerequisites](https://tauri.app/start/prerequisites/) for your system.

```bash
npm install

# Run in development
npm run app:dev

# macOS universal package (needs both Apple Rust targets)
npm run app:mac

# Windows package (uses cargo-xwin)
npm run app:win

# Tests
npm test
cargo test -p slimstudio-core
```

Built with Tauri 2, Rust, React and TypeScript.

## Status

This is an early release (0.3.0). Running, debugging, editing and the terminal are new in this version and have only been tested on Windows 11 (x64) so far, not yet on macOS. Bug reports are welcome in [Issues](https://github.com/paidaxingyo666/slimstudio/issues).

## License

[Apache License 2.0](LICENSE). SlimStudio includes code and icons derived from IntelliJ IDEA Community Edition; see [NOTICE](NOTICE). It is an independent project, not affiliated with or endorsed by JetBrains. IntelliJ IDEA is a trademark of JetBrains s.r.o.
