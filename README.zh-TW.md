<div align="center">
  <img src="docs/images/logo.png" width="112" alt="SlimStudio">
  <h1>SlimStudio</h1>
  <p><b>AI 負責寫，你負責看一眼。</b></p>
  <p>看變更、跑服務、中斷點偵錯、順手改兩行，一個小應用程式就夠，不必打開整個 IDE。</p>
  <p><a href="README.md">简体中文</a> · <a href="README.en.md">English</a> · <b>繁體中文</b> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a></p>
</div>

**「程式碼都是 AI 寫的，我也就看了一眼。」**

就這一眼，也得看明白：改了什麼、服務能不能跑起來、哪些該進儲存庫，以及哪一行是誰、在什麼時候、為什麼改的。

看這一眼，不必請出大型 IDE 那個吃記憶體的大傢伙，只需要它的 Git 視窗、執行視窗，再加一個輕量的編輯器。

**那就來用 SlimStudio 吧。** 提交圖、逐行追溯、並排比對、三方合併、變更清單、互動式 rebase，都是你熟悉的樣子；再加上執行設定、Java / Node.js / Python / Go / Rust 中斷點偵錯、終端機和搜尋。程式碼讓 AI 去寫，歷史由你說了算。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/main-zh-dark.png">
  <img src="docs/images/main-zh-light.png" alt="SlimStudio 主視窗：變更清單、逐行註解與提交圖">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/debug-zh-dark.png">
  <img src="docs/images/debug-zh-light.png" alt="用 SlimStudio 偵錯它自己的發布腳本：中斷點、行尾的值、呼叫堆疊與變數">
</picture>

## 功能

### Git

- **稽核歷史**：提交圖，可依分支、作者、日期、路徑和文字篩選；檔案、目錄和選取內容的歷史；Git Blame 逐行註解；瀏覽任一修訂版本的整個儲存庫
- **審查變更**：並排與統一兩種差異檢視，標示到單字；比較分支、修訂版本和本機檔案
- **精確提交**：變更清單或暫存區任選；可只提交選取的區塊和行；amend、fixup、squash；提交前檢查；GPG 簽章
- **改寫歷史**：互動式 rebase、修改訊息、squash、刪除提交、cherry-pick、revert、reset、復原提交
- **解決衝突**：三方合併，可自動套用無衝突的變更
- **分支與遠端**：分支選單，支援收藏、比較、清理；worktree 與標籤；fetch、pull、push，以及跨多個儲存庫的「更新專案」
- **暫放工作**：擱置（Shelf）、Stash、修補檔匯出與匯入
- **各個系統上都順手**：介面遵循 Apple 設計規範，在 Windows、macOS、Linux 上一樣乾淨；深淺兩套主題；簡體中文與英文介面

### 執行與偵錯

- **執行設定**：Java 主類別、JAR、Maven、Gradle、npm、Node.js、Python、Go、Cargo、Shell 指令，以及一次啟動多個的複合設定。可自動找出，可從 `.idea`、`.vscode`、`.claude` 匯入，也可點 `main` 旁的圖示直接執行
- **中斷點偵錯**：支援 Java、Node.js（JavaScript 與 TypeScript）、Python、Go 和 Rust；條件、記錄與例外中斷點；逐步執行、呼叫堆疊、變數、監看和求值；npm 指令碼與子行程；附加到執行中的程式；Java 可熱替換
- **主控台**：點堆疊跳到原始碼，摺疊框架堆疊，連接埠就緒提示，測試結果，執行緒傾印，查看連接埠被誰佔用
- **Maven**：生命週期、Profile、略過測試、離線模式、相依樹
- **SDK**：自動找出已安裝的 JDK、Maven、Gradle、Node.js、Python、Go 和 Rust，每個專案可以各選各的版本

### 編輯與尋找

- **輕量編輯器**：語法標示、摺疊、大綱、Markdown 預覽；可新增、移動、刪除檔案的檔案樹；本機歷史
- **搜尋**：全文搜尋與取代，依名稱開啟檔案
- **程式碼理解**：順著原始碼裡的型別跳到對的定義、補全成員。想要完全準確，可以為 Java、TypeScript、Python、Go、Rust 開啟語言伺服器：預設關閉，要用時才安裝，閒置自動停止
- **終端機與 HTTP 請求**：內建終端機；直接送出 `.http` 檔案裡的請求，支援多套環境
- **視窗隨你擺**：工具視窗可以停靠、自動收起、浮動；尋找、執行、終端機、Git、Maven 還能放進獨立視窗，擺到另一塊螢幕上
- **AI 審查**：讓 AI 動手前開始一輪，之後它改過什麼一目了然，提交過的也算；在某一行寫下意見，一次交還給它
- **專案直接帶過來**：在 IDEA、PyCharm、GoLand、WebStorm 等裡開啟過的專案，挑一個就能開啟，SDK、Maven 設定與執行設定一併帶過來
- **從哪裡都能開啟**：系統的「開啟方式」、`slimstudio 檔案:行號` 命令、`slimstudio://` 連結。單個檔案用小視窗開啟，點一下就能換成開啟整個專案
- **給 AI 用**：可選的本機 MCP 服務，讓 Claude Code 等用戶端啟動你儲存的設定、讀取輸出、查看變更、領取你的審查意見、搜尋程式碼。預設關閉

## 下載

安裝檔都在[最新版本](https://github.com/baymax-teams/slimstudio/releases/latest)頁面。

| 平台 | 檔案 | 說明 |
| --- | --- | --- |
| Windows 10 以上，Intel 或 AMD | `SlimStudio_0.6.3_windows-x86_64-setup.exe` | 沒有程式碼簽章，SmartScreen 可能會提示風險：點 **其他資訊 → 仍要執行**。 |
| Windows 11，ARM | `SlimStudio_0.6.3_windows-aarch64-setup.exe` | 同上。 |
| macOS 12 以上，Intel | `SlimStudio_0.6.3_macos-x86_64.dmg` | 已簽章並經 Apple 公證。把 SlimStudio 拖進「應用程式」，直接打開即可。 |
| macOS 12 以上，Apple 晶片 | `SlimStudio_0.6.3_macos-aarch64.dmg` | 同上。 |
| Linux，Intel 或 AMD | `SlimStudio_0.6.3_linux-x86_64.AppImage` | 較新的發行版都能用，加上可執行權限後直接執行。另有 `.deb` 和 `.rpm`。 |

SlimStudio 會檢查新版本並幫你裝好：在說明選單選擇檢查更新。自動檢查可以在設定裡關掉。

SlimStudio 使用你電腦上已安裝的 Git，需要 **Git 2.19 或更新版本**。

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
cargo test -p slimstudio-core
```

以 Tauri 2、Rust、React 和 TypeScript 建置。

## 目前狀態

這是早期版本（0.6.3）。每次變更都會在 Windows、macOS、Linux 上自動測試，Intel 與 ARM 都涵蓋；日常使用目前主要在 Windows 11（x64）上。遇到問題歡迎提 [Issue](https://github.com/baymax-teams/slimstudio/issues)。

## 授權條款

[Apache License 2.0](LICENSE)。用到的第三方程式碼、圖示與字型，來源和授權見 [NOTICE](NOTICE)。
