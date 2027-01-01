<div align="center">
  <img src="docs/images/logo.png" width="112" alt="PeekIDE">
  <h1>PeekIDE</h1>
  <p><b>AI 負責寫，你負責看一眼。</b></p>
  <p>看變更、跑服務、中斷點偵錯、順手改兩行，一個小應用程式就夠，不必打開整個 IDE。</p>
  <p><a href="README.md">简体中文</a> · <a href="README.en.md">English</a> · <b>繁體中文</b> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a></p>
</div>

**「程式碼都是 AI 寫的，我也就看了一眼。」**

就這一眼，也得看明白：改了什麼、服務能不能跑起來、哪些該進儲存庫，以及哪一行是誰、在什麼時候、為什麼改的。

看這一眼，不必請出大型 IDE 那個吃記憶體的大傢伙，只需要它的 Git 視窗、執行視窗，再加一個輕量的編輯器。

**那就來用 PeekIDE 吧。** AI 動手前開始一輪，之後它改過什麼都列給你看。提交圖、逐行追溯、並排比對、三方合併、變更清單、互動式 rebase，都是你熟悉的樣子；再加上執行設定、Java / Node.js / Python / Go / Rust 中斷點偵錯、終端機和搜尋。程式碼讓 AI 去寫，歷史由你說了算。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/main-zh-dark.png">
  <img src="docs/images/main-zh-light.png" alt="PeekIDE 主視窗：變更清單、逐行註解與提交圖">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/review-zh-dark.png">
  <img src="docs/images/review-zh-light.png" alt="AI 審查：這一輪改了哪些檔案，寫給 AI 的意見，以及它的答覆">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/debug-zh-dark.png">
  <img src="docs/images/debug-zh-light.png" alt="用 PeekIDE 偵錯它自己的發布腳本：中斷點、行尾的值、呼叫堆疊與變數">
</picture>

## 功能

### 看 AI 改了什麼

- **一輪一輪地看**：讓 AI 動手前開始一輪，之後它改過什麼一目了然，中途提交過的也算。不碰你的暫存區、分支和提交歷史
- **寫意見，交還給它**：在編輯器或差異裡以右鍵點某一行寫下意見，一次全部複製給 AI。接上 MCP 之後，AI 可以自己來領，改完逐條說明做了什麼
- **給 AI 用的 MCP 服務**：讓 Claude Code、Codex 等啟動你儲存過的設定，讀取輸出和測試結果，查看變更，搜尋程式碼，或者把某個檔案打開給你看。只在本機，預設關閉；它不能寫入檔案，也只能啟動你同意過的設定
- **從 AI 工具跳過來**：可以加進 Codex 的「在…中開啟」選單；`peekide --review` 直接停在還沒提交的變更上

### Git

- **稽核歷史**：提交圖，可依分支、作者、日期、路徑和文字篩選；檔案、目錄和選取內容的歷史；Git Blame 逐行註解；瀏覽任一修訂版本的整個儲存庫
- **審查變更**：並排與統一兩種差異檢視，標示到單字，看的時候就能改；比較分支、修訂版本和本機檔案
- **精確提交**：變更清單或暫存區任選；可只提交選取的區塊和行；amend、fixup、squash；提交前檢查；GPG 簽章
- **改寫歷史**：互動式 rebase、修改訊息、squash、刪除提交、cherry-pick、revert、reset、復原提交
- **解決衝突**：三方合併，可自動套用無衝突的變更
- **分支與遠端**：分支選單，支援收藏、比較、合併、rebase、清理；worktree、標籤與子模組；fetch、pull、push，以及跨多個儲存庫的「更新專案」。強制推送之前，先列出遠端上會消失的提交
- **暫放工作**：擱置（Shelf）、Stash、修補檔匯出與匯入
- **看得見命令**：主控台裡列著替你執行的 Git 命令和它們的結果

### 執行與偵錯

- **執行設定**：Java 主類別、JAR、Maven、Gradle、npm（含 yarn、pnpm、bun）、Node.js、Python、Go、Cargo、Flutter、Shell 指令，以及一次啟動多個的複合設定。可自動找出，可從 `.idea`、`.vscode`、`.claude` 匯入，也可點 `main` 或測試旁的圖示直接執行
- **中斷點偵錯**：支援 Java、Node.js（JavaScript 與 TypeScript）、Python、Go、Rust 和 Flutter；條件、記錄與例外中斷點；逐步執行、呼叫堆疊、變數、監看和求值；npm 指令碼與子行程。Java 可熱替換；除 Rust 和 Flutter 外都能附加到執行中的程式
- **資料看成表格**：偵錯 Python、JavaScript 時，DataFrame、陣列、字典清單可以打開成表格
- **主控台**：點堆疊跳到原始碼，摺疊框架堆疊，連接埠就緒提示，Maven 與 Gradle 的測試結果，執行緒傾印，查看連接埠被誰佔用
- **Maven**：生命週期、Profile、略過測試、離線模式、更新相依套件、相依樹
- **Flutter**：執行、熱重載、熱重啟、中斷點偵錯和測試，選好的裝置會記住；認得 FVM，每個專案用自己的版本
- **SDK**：自動找出已安裝的 JDK、Maven、Gradle、Node.js、Python、Go、Rust 和 Flutter，每個專案可以各選各的版本；用不到的語言可以關掉

### 編輯與尋找

- **輕量編輯器**：語法標示、摺疊、大綱、Markdown 預覽、自動儲存；可新增、移動、刪除檔案的檔案樹
- **本機歷史**：沒提交的版本也會留 10 天，改錯了、刪錯了可以找回來
- **搜尋**：全文搜尋與取代；依名稱開啟檔案、類別和方法
- **程式碼理解**：順著原始碼裡的型別跳到對的定義、查用法、補全成員。想要完全準確，可以為 Java、TypeScript、Python、Go、Rust、Dart 開啟語言伺服器：預設關閉，要用時才安裝，閒置自動停止
- **終端機與 HTTP 請求**：內建終端機；直接送出 `.http` 檔案裡的請求，支援多套環境

### 用著順手

- **專案直接帶過來**：在 IDEA、PyCharm、GoLand、WebStorm 等裡開啟過的專案，挑一個就能開啟，SDK、Maven 設定與執行設定一併帶過來
- **幾個專案一起開**：各開各的視窗，或者放在一個視窗裡用分頁切換。換走以後程式接著跑，開啟的檔案、游標和終端機都留著
- **視窗隨你擺**：工具視窗可以停靠、自動收起、浮動，也能放大到佔滿中間；尋找、執行、終端機、Git、Maven 還能放進獨立視窗，擺到另一塊螢幕上
- **從哪裡都能開啟**：系統的「開啟方式」、`peekide 檔案:行號` 命令、`peekide://` 連結。單個檔案用小視窗開啟，點一下就能換成開啟整個專案
- **各個系統上都順手**：介面遵循 Apple 設計規範，在 Windows、macOS、Linux 上一樣乾淨；深淺兩套主題；簡體中文與英文介面；快速鍵可以自己改

### 小，也放心

- **小**：Windows 與 macOS 的安裝檔不到 20 MB。偵錯器和語言伺服器不隨附，要用到時先問你，同意了才下載
- **不蒐集資料**：沒有帳號，沒有統計。你的程式碼留在本機
- **先問再執行**：打開別人的儲存庫時，如果它自帶的設定或 hook 會執行命令，先問你信不信任；專案自帶的執行設定，第一次執行前把內容給你看

## 下載

安裝檔都在[最新版本](https://github.com/baymax-teams/peekide/releases/latest)頁面。

| 平台 | 檔案 | 說明 |
| --- | --- | --- |
| Windows 10 以上，Intel 或 AMD | `…windows-x86_64-setup.exe` | 沒有程式碼簽章，SmartScreen 可能會提示風險：點 **其他資訊 → 仍要執行**。 |
| Windows 11，ARM | `…windows-aarch64-setup.exe` | 同上。 |
| macOS 12 以上，Intel | `…macos-x86_64.dmg` | 已簽章並經 Apple 公證。把 PeekIDE 拖進「應用程式」，直接打開即可。 |
| macOS 12 以上，Apple 晶片 | `…macos-aarch64.dmg` | 同上。 |
| Linux，Intel 或 AMD | `…linux-x86_64.AppImage` | 較新的發行版都能用，加上可執行權限後直接執行。另有 `.deb` 和 `.rpm`。 |

PeekIDE 會檢查新版本並幫你裝好：在說明選單選擇檢查更新。自動檢查可以在設定裡關掉。

PeekIDE 使用你電腦上已安裝的 Git，需要 **Git 2.19 或更新版本**。

## 從原始碼建置

需要 Node.js（20.19+ / 22.12+）、Rust 1.93 或更新版本，以及所在系統的 [Tauri 相依套件](https://tauri.app/start/prerequisites/)。

```bash
npm install

# 開發模式執行
npm run app:dev

# 建置目前系統的安裝檔
npm run app:build

# 測試
npm test
cargo test -p peekide-core
```

以 Tauri 2、Rust、React 和 TypeScript 建置。

## 目前狀態

這是早期版本（0.7.5）。每次變更都會在 Windows、macOS、Linux 上自動測試，Intel 與 ARM 都涵蓋；日常使用目前主要在 Windows 11（x64）上。Windows ARM 上還不能偵錯 Rust。遇到問題歡迎提 [Issue](https://github.com/baymax-teams/peekide/issues)。

## 授權條款

[Apache License 2.0](LICENSE)。用到的第三方程式碼、圖示與字型，來源和授權見 [NOTICE](NOTICE)。
