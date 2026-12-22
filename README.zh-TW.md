<p align="center">
  <img src="assets/brand/matedive-logo.svg" alt="MateDive" width="332" height="80" />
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
  一個基於 Rust 的本機優先桌面 AI 代理人：看見你的螢幕，在真實應用中完成操作，並始終將控制權留在你手中。<br />
  無 JVM，無外部資料庫，MIT 開源。
</p>

<p align="center">
  <code>v0.1.0</code> ·
  <code>Rust 2024</code> ·
  <code>Tauri 2 + React 19</code> ·
  <code>macOS / Windows / Linux</code> ·
  <code>MIT</code>
</p>

<p align="center">
  <img src="assets/screenshots/workspace-hud.png" alt="MateDive 工作台懸浮窗" width="48%" />
  &nbsp;
  <img src="assets/screenshots/settings-models.png" alt="MateDive 極簡模型設定" width="48%" />
</p>

<p align="center">
  <sub>由真實建置的桌面前端擷取（未掛載 Tauri 宿主時的瀏覽器預覽畫面）。</sub>
</p>

---

## 為什麼是 MateDive

**原生速度，零冗餘負擔。**
執行平面完全由 Rust（`Edition 2024`，Cargo Resolver `3`）撰寫。常見指令（`open`、`scroll`、`zoom`、`undo`）走本機確定性通道，無需呼叫大型模型，目標延遲 `<= 25ms`（p50）。

**直接使用你已有的模型。**
自動偵測本機 `Codex CLI`、`Claude Code CLI` 與 `Gemini CLI`——每次呼叫皆在獨立的 `0o700` 唯讀 / 停用工具暫存目錄中執行，遮罩截圖以 `0o600` 權限寫入並在結束時立即清理。同時支援本機引擎（`Ollama`、`LM Studio`、`vLLM`）以及 11 個國際/中國 API 預設（共 17 個內建預設），金鑰存於 macOS 鑰匙圈（Windows/Linux 使用私有本機憑證檔），設定支援無金鑰 JSON 匯出匯入。

**需要時出現，平時安靜。**
極簡懸浮膠囊貼合桌面邊緣，盡量不干擾目前工作；多螢幕穿透覆蓋層提供獨立 AI 游標、目標醒目提示及可拖入授權的 `PermissionDock`。桌面介面支援 5 種語言（`en`、`zh-CN`、`ja`、`es`、`ko` — **333 個 key × 5**）。

**安全預設失敗阻斷，控制權始終歸你。**
當你移動滑鼠或鍵入文字時，執行會立刻暫停；連按兩下 `Esc` 立即停止所有動作。密碼欄位在截圖離開裝置前即完成遮蔽；開啟 `keep_local` 會攔截所有雲端外傳（包含雲端驅動的 CLI）。選用的 Java/Spring Boot 企業治理介面（`MateGovern`、`MateHive`、`MateOne`）只允許收緊規則，絕不能削弱本機 `dive-safety`。

---

## 運作方式

<p align="center">
  <img src="assets/diagrams/execution-flow.png" alt="MateDive 即時執行管線" width="100%" />
</p>

<p align="center">
  <sub>向量原始檔：<a href="assets/diagrams/execution-flow.svg">assets/diagrams/execution-flow.svg</a></sub>
</p>

### 四種協作模式

| 模式 | 操作真實系統 | 行為說明 |
| :--- | :--- | :--- |
| **Dry-run（演練）** | 否 | 僅規劃並記錄稽核，不發送任何系統事件。 |
| **Guide（引導）** | 否 | 僅使用無副作用指令進行指向、醒目提示與說明。 |
| **Background（背景）** | 目標應用 | 透過無障礙樹與定向事件操作目標視窗，不搶焦點。 |
| **Drive（接管）** | 真實鍵鼠 | 在安全閘門保護下驅動真實鍵鼠。桌面端預設以此模式就緒（仍受治理策略限制）。 |

---

## 系統架構

<p align="center">
  <img src="assets/diagrams/architecture.png" alt="MateDive 系統架構圖" width="100%" />
</p>

<p align="center">
  <sub>向量原始檔：<a href="assets/diagrams/architecture.svg">assets/diagrams/architecture.svg</a></sub>
</p>

### 專案結構

| 目錄 | 職責 |
| :--- | :--- |
| `apps/desktop/` | Tauri 2（`src-tauri`）+ React 19 + TypeScript + Vite + Tailwind CSS 4 桌面應用與五語言介面。 |
| `crates/dive-protocol`, `dive-safety`, `dive-governance` | Wire v1 協定、型別化 `Command` AST、fail-closed `SafetyGate`、`keep_local` 外傳控制、`LocalGovernance` SPI 與 `0o600` 輪替稽核 JSONL。 |
| `crates/dive-runtime`, `dive-model`, `dive-live`, `dive-voice` | Agent Harness、本機即時通道、`StreamGuard`、多模態 CLI/本機/雲端轉接器、即時語音（`OpenAI Realtime` / `Gemini Live`）與 `EnergyVAD`。 |
| `crates/dive-capture`, `dive-vision`, `dive-grounding`, `dive-action`, `dive-overlay` | 變化閘控擷取、無障礙元件表與三層定位、座標映射、動作執行與跨平台覆蓋層狀態/動畫邏輯。 |
| `crates/dive-macos`, `dive-windows`, `dive-linux`, `dive-mcp` | 三端原生轉接器 crate 與 9 工具型別化 MCP 服務（迴路 HTTP 與可取消、可搶佔 `stdio`）。 |
| `protocols/`, `integrations/java-governance/`, `tests/e2e/`, `benchmarks/`, `xtask/` | JSON Schema v1 契約、選用 Java/Spring Boot 治理規範、5 項 E2E 測試、11 項 Criterion 基準與驗證工具。 |

### 多平台支援狀態

| 平台 | 實作方式 | 目前狀態 |
| :--- | :--- | :--- |
| **macOS** | Quartz、`SCStream`、Accessibility API、透明穿透 `NSWindow` | 已於本機與 CI 完成執行期實測 |
| **Windows** | 純 Rust `windows-sys` GDI、`SendInput`、UIPI 閘門、低階鉤子、`windows 0.62` UIA | 本機已跨目標編譯；CI 原生建置與測試（`windows-latest`） |
| **Linux (X11)** | `x11rb` X11/RandR/XTest、`XInput2` 接管監聽、`zbus 6.8` AT-SPI2 | 本機已跨目標編譯；CI 原生建置與測試（`ubuntu-24.04`） |
| **Linux (Wayland)** | `grim` 螢幕擷取 | 僅擷取；鍵鼠注入在取得 RemoteDesktop/EIS Portal 授權前保持 fail-closed |

---

## 快速開始

```bash
# 執行全量驗證（前端、fmt、clippy -D warnings、全部測試、schema、smoke、doctor、跨端編譯）
./scripts/verify.sh

# 開發模式啟動桌面應用
cd apps/desktop && npm install && npx tauri dev

# 建置 macOS 安裝檔（.app / .dmg）
cd apps/desktop && npx tauri build --bundles app,dmg

# CLI 診斷、安全重放與 MCP 宿主接入
cargo run -p dive-runtime --bin matedive-cli -- smoke
cargo run -p dive-runtime --bin matedive-cli -- doctor
cargo run -p dive-runtime --bin matedive-cli -- connect cursor --dry-run --json
printf '{"jsonrpc":"2.0","id":1,"method":"tools/list"}\n' | cargo run -p dive-runtime --bin matedive-cli -- mcp --stdio
```

---

## 相關文件

- [系統架構說明](docs/architecture/overview.md)
- [Freefall 對標矩陣](docs/architecture/freefall-parity-matrix.md)
- [工程與安全規範](docs/harness/engineering-standards.md)
- [開發演進紀錄](docs/development/LEDGER.md)
- [Java 企業治理整合規範](integrations/java-governance/README.md)

## 開源授權

MIT — 詳見 [LICENSE](LICENSE) 與 [NOTICE](NOTICE)。
