<p align="center">
  <img src="assets/brand/matedive-logo.svg" alt="MateDive" width="316" height="76" />
</p>

<p align="center">
  <a href="README.md">English</a> ·
  <a href="README.zh-CN.md">简体中文</a> ·
  <strong>繁體中文</strong> ·
  <a href="README.ja.md">日本語</a> ·
  <a href="README.es.md">Español</a> ·
  <a href="README.ko.md">한국어</a>
</p>

<h2 align="center">意圖，即行動。</h2>

<p align="center">
  <strong>純 Rust 原生，零 Python / JVM。</strong>常見本機指令免調用大模型（目標 <code>&lt;= 25ms</code> p50）。<br />
  直接複用已登入的 <strong>Claude Code</strong>、<strong>Codex</strong>、<strong>Gemini CLI</strong>，無需另購 API Key；<br />
  亦可透過 <strong>Ollama</strong> / <strong>LM Studio</strong> 100% 離線執行。
</p>

<p align="center">
  <a href="https://github.com/mateaix/matedive/releases/download/v0.1.0/MateDive_0.1.0_aarch64.dmg"><strong>下載 macOS 版（DMG）</strong></a> ·
  <a href="https://github.com/mateaix/matedive/releases/tag/v0.1.0">Windows &amp; Linux</a> ·
  <a href="#快速開始">快速開始</a> ·
  <a href="#架構">架構</a> ·
  <a href="#安全與控制">安全</a> ·
  <a href="#開源授權">MIT 授權</a>
</p>

```bash
curl -fsSL https://raw.githubusercontent.com/mateaix/matedive/main/scripts/install.sh | sh
```

<p align="center">
  <sub>macOS arm64 Developer ID 正式簽章與公證 · 強制校驗 <a href="https://github.com/mateaix/matedive/releases/download/v0.1.0/SHA256SUMS"><code>SHA256SUMS</code></a> · 免 <code>sudo</code> · 密碼管理器截圖前遮蔽 · 動滑鼠或 <code>Esc ×2</code> 立即接管</sub>
</p>

---

## 產品預覽

<p align="center">
  <img src="assets/demo/matedive-demo.gif" alt="MateDive + Codex CLI 16 秒實機精華：多輪閱讀 Transformer 論文指出圖 1 並圈出重點段落、策略遊玩 2048、繪製騎行小鳥與點擊即時接管" width="720" />
</p>

<p align="center">
  <sub>基於 MateDive 桌面端接入 Codex CLI 於 macOS 純色背景下的真實錄影剪輯（16 秒精華版，精簡模型等待耗時）。完整呈現 4 項真實任務：3 輪互動閱讀《Attention Is All You Need》論文（定位圖 1、箭頭指向並緊貼框選架構圖、清屏並圈出編碼器-解碼器說明段落）、策略遊玩 2048、7 輪繪製騎行小鳥，以及點擊畫面即刻暫停接管。<a href="docs/public/media/matedive-demo.mp4">檢視完整 66 秒 720p MP4 影片</a>（<a href="docs/README.md">線上文件站</a>已直接內嵌 MP4 播放）。</sub>
</p>

<details>
<summary>檢視桌面前端靜態截圖</summary>
<p align="center">
  <img src="assets/screenshots/workspace-hud.png" alt="MateDive 懸浮膠囊與工作台" width="520" />
</p>
<p align="center">
  <sub>由真實建置的桌面前端擷取（未掛載 Tauri 宿主時的瀏覽器預覽畫面）。</sub>
</p>
</details>

---

## 為什麼是 MateDive

**原生速度，零多餘負擔。**
執行路徑由 Rust 原生建置，無 JVM，無外部資料庫。`open`、`scroll`、`zoom`、`undo` 等常見指令跳過大型模型，目標延遲 `<= 25ms`（p50）。

**直接使用你已有的模型。**
自動偵測本機已登入的 `Codex CLI`、`Claude Code CLI` 與 `Gemini CLI`，並在隔離的唯讀暫存目錄中執行。偏好完全離線？直連 `Ollama`、`LM Studio` 或 `vLLM`；也可填入 11 個主流雲端預設的 API Key。

**需要時出現，平時安靜。**
極簡懸浮膠囊停靠於螢幕邊緣，搭配透明穿透覆蓋層、獨立 AI 游標與可拖入授權的引導框，盡量不干擾目前工作。

**安全是結構，不是補丁。**
一旦移動滑鼠或鍵入文字，執行會立刻暫停；連按兩下 `Esc` 緊急停止所有動作。密碼欄位在截圖離開裝置前即完成遮蔽。

---

## 運作方式

MateDive 執行一個受安全閘門約束的極簡閉環：觀察螢幕與元件樹，選擇最快可用路徑（本機即時指令或受隔離的 CLI/模型），執行原生系統操作，並在完成後驗證螢幕變化。

<p align="center">
  <img src="assets/diagrams/execution-flow.png" alt="MateDive 執行閉環：Observe、Understand、Act、Verify" width="100%" />
</p>

<p align="center">
  <sub>可編輯原始檔：<a href="assets/diagrams/execution-flow.svg">assets/diagrams/execution-flow.svg</a></sub>
</p>

### 四種協作模式

| 模式 | 操作真實系統 | 適用情境 |
| :--- | :--- | :--- |
| **Dry-run（演練）** | 否 | 預覽執行計畫與安全判定，不觸碰真實桌面。 |
| **Guide（引導）** | 否 | 僅用指向、醒目提示與文字引導下一步操作。 |
| **Background（背景）** | 目標應用 | 透過無障礙樹與定向事件操作目標視窗，盡量不搶焦點。 |
| **Drive（接管）** | 真實鍵鼠 | 在安全閘門保護下驅動真實鍵鼠。桌面端預設以此模式就緒（仍受策略限制）。 |

---

## 核心特色

- **極簡懸浮窗與覆蓋層** — 輕量工作台、獨立 AI 游標（向心 Catmull-Rom 平滑拖尾與筆跡）、底部不搶焦點 `SubtitlePlatter` 字幕列（雙遍去識別化與反釣魚攔截）、目標醒目提示，以及分步引導授權的 macOS `PermissionDock`。
- **三條執行通道** — 5 語言確定性本機即時指令（目標 `<= 25ms` p50）、全雙工即時語音與視覺（`OpenAI Realtime` / `Gemini Live`，支援 `contextWindowCompression` + `sessionResumption` 長工作階段保活）、純 Rust `SpeechGateVad` + 本機迴路 STT 自動偵測，以及內建 KV-Cache 友善只追加 `ContextMemory`（遲滯區塊壓縮）、記憶體閉環視覺自檢（紅十字準星 + Overlay 鏡像）與執行中打字修正（`自動` / `暫停`，`Esc` 始終急停）的多輪串流規劃。
- **模型與 CLI 自由切換** — 自動偵測本機 CLI 與本機引擎，內建 17 個預設，支援全域模型速度與游標節拍檔位、一鍵清空任務記憶、工作階段預算上限與無金鑰 JSON 匯出匯入。
- **五語言桌面介面** — 支援 `en`、`zh-CN`、`ja`、`es`、`ko`（385 個 key 完整對齊）。
- **簽章自動升級** — 內建 `tauri-plugin-updater`，啟動後靜默檢查或透過 **設定 → 軟體更新** / 系統匣手動檢查 `latest.json`，安裝前驗證 Ed25519 簽章與 `requireSignedVersion`。
- **原生 MCP 接入** — 內建 9 工具 MCP 服務（迴路 HTTP 與可取消、可搶佔 `stdio`），一行指令對接 `claude-code`、`codex`、`opencode`、`cursor` 與 `antigravity`，並提供標準外掛套件 [`plugin/matedive-computer-use`](plugin/matedive-computer-use/)（`SKILL.md` + `install_plugin.sh`）。

---

## 架構

四層清晰邊界讓即時桌面控制維持快速、獨立與可驗證。模型、CLI 與企業治理皆作為選用的側向能力接入。

<p align="center">
  <img src="assets/diagrams/architecture.png" alt="MateDive 四層系統架構" width="100%" />
</p>

<p align="center">
  <sub>可編輯原始檔：<a href="assets/diagrams/architecture.svg">assets/diagrams/architecture.svg</a> · 完整 16 個 crate 相依圖：<a href="docs/architecture/overview.md">docs/architecture/overview.md</a></sub>
</p>

---

## 安全與控制

所有指令——無論來自語音、本機快捷詞、雲端模型、CLI 或 MCP——都必須通過同一道預設失敗阻斷（fail-closed）的安全閘門。

- **隨時接管** — 跨平台統一 `InputArbiter`，支援接管靈敏度（標準 / 靈敏 / 防誤觸）與執行中打字修正（`Esc` 永不豁免）。
- **緊急停止** — 連按兩下 `Esc` 停止所有動作，並自動釋放按住的按鍵與滑鼠按鈕。
- **隱私優先** — 密碼欄位在截圖離開裝置前完成遮蔽；開啟 `keep_local` 後會攔截一切雲端外傳（包含雲端驅動的 CLI）。
- **CLI 沙箱隔離** — `Codex`、`Claude Code`、`Gemini` CLI 在獨立的 `0o700` 唯讀 / 停用工具暫存目錄執行，暫存 `0o600` JPEG 結束即刪。
- **簽章軟體更新** — 固定 Ed25519 公鑰並啟用 `requireSignedVersion: true`，先下載驗證簽章再原子鎖定任務並停止本機服務；macOS 官方安裝檔已完成 Developer ID 正式簽章、Apple 公證與 staple。
- **預設純本機治理** — 稽核紀錄寫入 `0o600` 輪替本機 JSONL。本機迴路 HTTP 服務（`dive-governance` 與 `dive-mcp`）強制驗證 `Host`、`Origin` 與 `Sec-Fetch-Site` 跨站防護標頭以及 CSPRNG Bearer Token 與 HMAC-SHA256 + TTL 防重放。選用的 Java/Spring Boot 控制平面（`MateGovern`、`MateHive`、`MateOne`）透過解耦 SPI 接入，只能收緊規則，絕不能削弱本機安全。

---

## 快速開始

### 安裝 v0.1.0

從 [v0.1.0 GitHub Release](https://github.com/mateaix/matedive/releases/tag/v0.1.0) 下載預編譯安裝檔，並以 `SHA256SUMS` 驗證完整性：

| 平台 | 安裝檔 | 說明 |
| :--- | :--- | :--- |
| **macOS（Apple Silicon）** | `MateDive_0.1.0_aarch64.dmg` | Developer ID 正式簽章、Apple 公證與 staple；透過 `.app.tar.gz` 支援應用內自動更新。 |
| **Windows（x64）** | `MateDive_0.1.0_x64-setup.exe` / `MateDive_0.1.0_x64_en-US.msi` | NSIS 支援被動式簽章自動更新；MSI 適合企業部署。 |
| **Linux（x86_64）** | `MateDive_0.1.0_amd64.AppImage` / `MateDive_0.1.0_amd64.deb` | AppImage 支援簽章自動更新；`.deb` 適合 Debian/Ubuntu。 |

已安裝版本會自動檢查 [`latest.json`](https://github.com/mateaix/matedive/releases/latest/download/latest.json)，也可於 **設定 → 軟體更新** 或系統匣選單手動檢查。

### 從原始碼建置

#### 安裝前提

- **Rust** `1.95+` stable 工具鏈（Edition `2024`，Cargo Resolver `3`）
- **Node.js** `20+` 與 `npm`
- **macOS 14+**（用於執行已實測的 macOS 桌面應用；Windows/Linux 狀態見[平台支援](#平台支援)）

#### 執行與建置

```bash
# 執行完整驗證（前端、fmt、clippy -D warnings、全部測試、schema、smoke、doctor、跨端編譯）
./scripts/verify.sh

# 開發模式啟動桌面應用
cd apps/desktop && npm install && npx tauri dev

# 建置 macOS 安裝檔（.app 與 .dmg）
cd apps/desktop && npx tauri build --bundles app,dmg
```

### 首次使用與 macOS 權限

開啟 **工作台 → 就緒檢查與隱私**，點擊未授權項目即可喚起可拖入授權的 `PermissionDock`：

1. **螢幕錄製** — 用於讀取螢幕畫面（*授權後需重新啟動 MateDive 才會生效；正式簽章版升級後無需重複授權*）。
2. **輔助使用** — 用於讀取介面元件並執行操作。
3. **輸入監控** — 用於監聽連按兩下 `Esc` 與真實鍵鼠接管。
4. **麥克風**（*選用*）— 僅語音輸入時需要。

### 設定範例

**桌面端（推薦）：**
開啟 **設定 → 模型**。本機已偵測到的 CLI（如 `Codex CLI`）或本機引擎（如 `Ollama`）會置頂顯示，點擊 **啟用** 即可開始使用。

**命令列環境變數：**

```bash
# 連線本機 Ollama（OpenAI 相容介面）
export MATEDIVE_PROVIDER=openai-compat
export MATEDIVE_BASE_URL=http://127.0.0.1:11434/v1
export MATEDIVE_MODEL=qwen2.5vl:7b

# 或使用多模態 CLI
export MATEDIVE_PROVIDER=cli
export MATEDIVE_BASE_URL=cli://codex
export MATEDIVE_MODEL=default

# 執行診斷、離線冒煙或單次規劃
cargo run -p dive-runtime --bin matedive-cli -- doctor
cargo run -p dive-runtime --bin matedive-cli -- smoke
cargo run -p dive-runtime --bin matedive-cli -- plan --prompt "open Calculator" --fake

# 預覽 MCP 宿主接入（claude-code | codex | opencode | cursor | antigravity）
cargo run -p dive-runtime --bin matedive-cli -- connect cursor --dry-run --json
```

---

## 平台支援

| 平台 | 狀態 | 說明 |
| :--- | :--- | :--- |
| **macOS** | **已可用** | 已於本機與 CI 完成執行期實測（`Quartz`、`SCStream`、Accessibility、透明穿透 `NSWindow`）；已發布 `v0.1.0` 正式公證 `.dmg` 與簽章自動更新。 |
| **Windows** | **實驗性** | 純 Rust 後端（`windows-sys` GDI、`SendInput`、UIPI 閘門、UIA）。CI 原生建置與測試（`windows-latest`）；已發布 `v0.1.0` `.exe`/`.msi` 與簽章自動更新。 |
| **Linux (X11)** | **實驗性** | 純 Rust 後端（`x11rb` X11/XTest、`XInput2`、AT-SPI2）。CI 原生建置與測試（`ubuntu-24.04`，含 Xvfb 即時 X11 E2E）；已發布 `v0.1.0` `.AppImage`/`.deb` 與簽章自動更新。 |
| **Linux (Wayland)** | **僅擷取 / 規劃中** | 可透過 `grim` 擷取畫面；鍵鼠注入在取得 RemoteDesktop/EIS Portal 授權前保持 fail-closed。 |

---

## 模型整合

內建 **17 個預設**。金鑰儲存於 **macOS 鑰匙圈**（Windows 與 Linux 使用私有本機憑證檔），匯出 JSON 時絕不包含金鑰。

| 類別 | 支援清單 | 說明 |
| :--- | :--- | :--- |
| **本機 CLI** | `Codex CLI`、`Claude Code CLI`、`Gemini CLI` | 自動偵測；`0o700` 唯讀 / 停用工具暫存沙箱；開啟 `keep_local` 時自動攔截。 |
| **本機引擎** | `Ollama`、`LM Studio`、`vLLM` | 自動發現本機服務；截圖全程不離機。 |
| **雲端 API** | 11 個預設（`OpenAI`、`Anthropic`、`Gemini`、`OpenRouter`、`xAI`、`DeepSeek`、百煉、智譜、Moonshot、火山引擎、矽基流動） | 憑證跨角色共用，分層 HTTP/WS 測試，支援速度與清晰度調校。 |
| **即時語音** | `OpenAI Realtime`、`Gemini Live` | 全雙工語音，`EnergyVAD`、隨時打斷與受安全閘門保護的工具呼叫。 |

<p align="center">
  <img src="assets/screenshots/settings-models.png" alt="MateDive 極簡模型與 CLI 設定" width="520" />
</p>

<p align="center">
  <sub>極簡「設定 → 模型」介面（真實前端擷取；CLI 雲端處理截圖已於介面內明確揭露）。</sub>
</p>

---

## 常見問題、已知限制與 Roadmap

**自動升級如何運作？**
MateDive 啟動 6 秒後會靜默檢查 GitHub Releases 的 Ed25519 簽章清單 [`latest.json`](https://github.com/mateaix/matedive/releases/latest/download/latest.json)，也可於 **設定 → 軟體更新** 或系統匣選單手動檢查。啟用 `requireSignedVersion: true`，僅在下載並驗證簽章通過後才原子鎖定任務並安裝，絕不中斷執行中的任務。

**開啟 `keep_local` 後，`Codex`、`Claude Code`、`Gemini` CLI 會被攔截嗎？**
會。這些 CLI 會透過各自雲端服務處理截圖，因此 `keep_local` 會 fail-closed 攔截。如需嚴格離線，請使用 `Ollama`、`LM Studio` 或 `vLLM`。

**為什麼在 macOS 上開啟「螢幕錄製」後沒有立即生效？**
macOS 機制要求重新啟動應用才會生效。點擊 `PermissionDock` 裡的 **重新啟動** 按鈕即可。

**API Key 儲存在哪裡？**
macOS 儲存於系統鑰匙圈；Windows 與 Linux 儲存於僅目前使用者可讀寫的私有本機檔案。匯出的 JSON 永不包含金鑰。

**為什麼 Wayland 下無法點擊或輸入？**
Wayland 預設禁止未經授權的合成輸入。在 RemoteDesktop/EIS Portal 授權流程接入前，MateDive 保持 fail-closed。

### 已知限制

- Wayland 暫不支援鍵鼠注入（僅支援畫面擷取）。
- macOS 首次開啟「螢幕錄製」後需要重新啟動應用。
- Windows 與 Linux 原生執行期驗證目前在 CI 中執行，尚未於本機 macOS 開發機覆蓋。

### Roadmap

- **Wayland 輸入支援** — 接入 RemoteDesktop / EIS Portal 授權流程。
- **Windows 與 Linux 體驗對齊** — 完善安裝檔與真實桌面應用相容性測試。
- **原生 `NSPanel` 升級** — 在 macOS 上升級為完整的無焦點 `NSPanel` 子類。
- **企業治理對接** — 提供面向 `MateGovern`、`MateHive`、`MateOne` 的 Java/Spring Boot 控制平面參考實作。

---

## 文件

- [線上文件站（5 種語言）](docs/README.md)
- [系統架構與 Crate 相依圖](docs/architecture/overview.md)
- [簽章與自動升級指南](docs/release/signing-and-auto-updates.md)
- [v0.1.0 發布說明與校驗值](docs/releases/v0.1.0.md)
- [多平台演進路線圖](docs/architecture/multi-platform-roadmap.md)
- [Freefall 對標矩陣](docs/architecture/freefall-parity-matrix.md)
- [工程與安全規範](docs/harness/engineering-standards.md)
- [開發演進紀錄](docs/development/LEDGER.md)
- [Java 治理 SPI 規範](integrations/java-governance/README.md)

## 參與貢獻

歡迎提交 PR。請保持改動克制、守住 fail-closed 安全不變量，並在提交前通過 `./scripts/verify.sh`。詳細規範請參閱 [工程與安全規範](docs/harness/engineering-standards.md)。

## 開源授權

MIT — 詳見 [LICENSE](LICENSE) 與 [NOTICE](NOTICE)。
