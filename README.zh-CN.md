<p align="center">
  <img src="assets/brand/matedive-logo.svg" alt="MateDive" width="332" height="80" />
</p>

<p align="center">
  <a href="README.md">English</a> ·
  <strong>简体中文</strong> ·
  <a href="README.zh-TW.md">繁體中文</a> ·
  <a href="README.ja.md">日本語</a> ·
  <a href="README.es.md">Español</a> ·
  <a href="README.ko.md">한국어</a>
</p>

<h2 align="center">意图，即行动。</h2>

<p align="center">
  一个基于 Rust 的本地优先桌面智能体：看见你的屏幕，在真实应用中完成操作，并始终把控制权留在你手里。<br />
  无 JVM，无外部数据库，MIT 开源。
</p>

<p align="center">
  <code>v0.1.0</code> ·
  <code>Rust 2024</code> ·
  <code>Tauri 2 + React 19</code> ·
  <code>macOS / Windows / Linux</code> ·
  <code>MIT</code>
</p>

<p align="center">
  <img src="assets/screenshots/workspace-hud.png" alt="MateDive 工作台悬浮窗" width="48%" />
  &nbsp;
  <img src="assets/screenshots/settings-models.png" alt="MateDive 极简模型设置" width="48%" />
</p>

<p align="center">
  <sub>由真实构建的桌面前端截取（未挂载 Tauri 宿主时的浏览器预览视图）。</sub>
</p>

---

## 为什么是 MateDive

**原生速度，零冗余负担。**
执行平面完全由 Rust（`Edition 2024`，Cargo Resolver `3`）编写。常见指令（`open`、`scroll`、`zoom`、`undo`）走本地确定性通道，无需调用大模型，目标延迟 `<= 25ms`（p50）。

**直接用你已有的模型。**
自动探测本机 `Codex CLI`、`Claude Code CLI` 与 `Gemini CLI`——每次调用都在独立的 `0o700` 只读 / 禁工具临时目录中运行，脱敏截图以 `0o600` 权限写入并在结束时立即清理。同时支持本地引擎（`Ollama`、`LM Studio`、`vLLM`）及 11 个国际/国内 API 预设（共 17 个内置预设），密钥存入 macOS 钥匙串（Windows/Linux 使用私有本地凭证文件），配置支持无密钥 JSON 导入导出。

**需要时出现，平时安静。**
极简悬浮胶囊贴合桌面边缘，尽量不打断当前工作；多屏穿透覆盖层提供独立 AI 光标、目标高亮及可拖入授权的 `PermissionDock`。桌面界面支持 5 种语言（`en`、`zh-CN`、`ja`、`es`、`ko` — **333 个 key × 5**）。

**安全默认失败阻断，控制权始终归你。**
你移动鼠标或敲击键盘，执行会立刻暂停；双击 `Esc` 立即停止所有操作。密码框在截图离开设备前完成遮蔽；开启 `keep_local` 会拦截一切云端外发（包括云端驱动的 CLI）。可选的 Java/Spring Boot 企业治理接口（`MateGovern`、`MateHive`、`MateOne`）只允许收紧策略，绝不能削弱本地 `dive-safety`。

---

## 工作原理

<p align="center">
  <img src="assets/diagrams/execution-flow.png" alt="MateDive 实时执行流水线" width="100%" />
</p>

<p align="center">
  <sub>矢量源文件：<a href="assets/diagrams/execution-flow.svg">assets/diagrams/execution-flow.svg</a></sub>
</p>

### 四种协作模式

| 模式 | 操作真实系统 | 行为说明 |
| :--- | :--- | :--- |
| **Dry-run（演练）** | 否 | 只规划并记录审计，不发送任何系统事件。 |
| **Guide（引导）** | 否 | 只用无副作用指令做指向、高亮与说明。 |
| **Background（后台）** | 目标应用 | 通过无障碍树与定向事件操作目标窗口，不抢焦点。 |
| **Drive（接管）** | 真实键鼠 | 在安全门禁保护下驱动真实键鼠。桌面端默认以此模式就绪（仍受治理策略约束）。 |

---

## 系统架构

<p align="center">
  <img src="assets/diagrams/architecture.png" alt="MateDive 系统架构图" width="100%" />
</p>

<p align="center">
  <sub>矢量源文件：<a href="assets/diagrams/architecture.svg">assets/diagrams/architecture.svg</a></sub>
</p>

### 工程结构

| 目录 | 职责 |
| :--- | :--- |
| `apps/desktop/` | Tauri 2（`src-tauri`）+ React 19 + TypeScript + Vite + Tailwind CSS 4 桌面应用与五语言界面。 |
| `crates/dive-protocol`, `dive-safety`, `dive-governance` | Wire v1 协议、类型化 `Command` AST、fail-closed `SafetyGate`、`keep_local` 外发控制、`LocalGovernance` SPI 与 `0o600` 滚动审计 JSONL。 |
| `crates/dive-runtime`, `dive-model`, `dive-live`, `dive-voice` | Agent Harness、本地即时通道、`StreamGuard`、多模态 CLI/本地/云端适配器、实时语音（`OpenAI Realtime` / `Gemini Live`）与 `EnergyVAD`。 |
| `crates/dive-capture`, `dive-vision`, `dive-grounding`, `dive-action`, `dive-overlay` | 变化门控采集、无障碍控件表与三层定位、坐标映射、动作执行与跨平台覆盖层状态/动画逻辑。 |
| `crates/dive-macos`, `dive-windows`, `dive-linux`, `dive-mcp` | 三端原生适配 crate 与 9 工具类型化 MCP 服务（环回 HTTP 与可取消、可抢占 `stdio`）。 |
| `protocols/`, `integrations/java-governance/`, `tests/e2e/`, `benchmarks/`, `xtask/` | JSON Schema v1 契约、可选 Java/Spring Boot 治理规范、5 项 E2E 测试、11 项 Criterion 基准与校验脚本。 |

### 多端支持状态

| 平台 | 实现方式 | 当前状态 |
| :--- | :--- | :--- |
| **macOS** | Quartz、`SCStream`、Accessibility API、透明穿透 `NSWindow` | 已在本地与 CI 完成运行时实测 |
| **Windows** | 纯 Rust `windows-sys` GDI、`SendInput`、UIPI 门禁、低级钩子、`windows 0.62` UIA | 本地已跨目标编译；CI 原生构建与测试（`windows-latest`） |
| **Linux (X11)** | `x11rb` X11/RandR/XTest、`XInput2` 接管监听、`zbus 6.8` AT-SPI2 | 本地已跨目标编译；CI 原生构建与测试（`ubuntu-24.04`） |
| **Linux (Wayland)** | `grim` 屏幕采集 | 仅采集；键鼠注入在获得 RemoteDesktop/EIS Portal 授权前保持 fail-closed |

---

## 快速开始

```bash
# 运行全量校验（前端、fmt、clippy -D warnings、全部测试、schema、smoke、doctor、跨端编译）
./scripts/verify.sh

# 开发模式启动桌面应用
cd apps/desktop && npm install && npx tauri dev

# 构建 macOS 安装包（.app / .dmg）
cd apps/desktop && npx tauri build --bundles app,dmg

# CLI 诊断、安全回放与 MCP 宿主接入
cargo run -p dive-runtime --bin matedive-cli -- smoke
cargo run -p dive-runtime --bin matedive-cli -- doctor
cargo run -p dive-runtime --bin matedive-cli -- connect cursor --dry-run --json
printf '{"jsonrpc":"2.0","id":1,"method":"tools/list"}\n' | cargo run -p dive-runtime --bin matedive-cli -- mcp --stdio
```

---

## 相关文档

- [系统架构说明](docs/architecture/overview.md)
- [Freefall 对标矩阵](docs/architecture/freefall-parity-matrix.md)
- [工程与安全规范](docs/harness/engineering-standards.md)
- [开发演进台账](docs/development/LEDGER.md)
- [Java 企业治理集成规范](integrations/java-governance/README.md)

## 开源协议

MIT — 详见 [LICENSE](LICENSE) 与 [NOTICE](NOTICE)。
