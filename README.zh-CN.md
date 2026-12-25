<p align="center">
  <img src="assets/brand/matedive-logo.svg" alt="MateDive" width="316" height="76" />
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
  <strong>纯 Rust 原生，零 Python / JVM。</strong>常见本地指令免调大模型（目标 <code>&lt;= 25ms</code> p50）。<br />
  直接复用已登录的 <strong>Claude Code</strong>、<strong>Codex</strong>、<strong>Gemini CLI</strong>，无需另购 API Key；<br />
  也可通过 <strong>Ollama</strong> / <strong>LM Studio</strong> 100% 离线运行。
</p>

<p align="center">
  <a href="https://github.com/mateaix/matedive/releases/download/v0.1.0/MateDive_0.1.0_aarch64.dmg"><strong>下载 macOS 版（DMG）</strong></a> ·
  <a href="https://github.com/mateaix/matedive/releases/tag/v0.1.0">Windows &amp; Linux</a> ·
  <a href="#快速开始">快速开始</a> ·
  <a href="#架构">架构</a> ·
  <a href="#安全与控制">安全</a> ·
  <a href="#开源协议">MIT 协议</a>
</p>

```bash
curl -fsSL https://raw.githubusercontent.com/mateaix/matedive/main/scripts/install.sh | sh
```

<p align="center">
  <sub>macOS arm64 Developer ID 正式签名与公证 · 强制校验 <a href="https://github.com/mateaix/matedive/releases/download/v0.1.0/SHA256SUMS"><code>SHA256SUMS</code></a> · 免 <code>sudo</code> · 密码管理器截屏前遮蔽 · 动鼠标或 <code>Esc ×2</code> 立即接管</sub>
</p>

---

## 产品预览

<p align="center">
  <img src="assets/demo/matedive-demo.gif" alt="MateDive + Codex CLI 16 秒实机精华：多轮阅读 Transformer 论文指出图 1 并圈出重点段落、策略游玩 2048、绘制骑行小鸟与点击即刻接管" width="720" />
</p>

<p align="center">
  <sub>基于 MateDive 桌面端接入 Codex CLI 在 macOS 纯色背景下的真实录屏剪辑（16 秒精华版，裁剪模型等待耗时）。完整呈现 4 项真实任务：3 轮交互阅读《Attention Is All You Need》论文（定位图 1、箭头指向并紧贴框选架构图、清屏并圈出编码器-解码器说明段落）、策略游玩 2048、7 轮绘制骑行小鸟，以及点击屏幕即刻暂停接管。<a href="docs/public/media/matedive-demo.mp4">查看完整 66 秒 720p MP4 视频</a>（<a href="docs/README.md">在线文档站</a>已直接内嵌 MP4 播放）。</sub>
</p>

<details>
<summary>查看桌面前端静态截图</summary>
<p align="center">
  <img src="assets/screenshots/workspace-hud.png" alt="MateDive 悬浮胶囊与工作台" width="520" />
</p>
<p align="center">
  <sub>由真实构建的桌面前端截取（未挂载 Tauri 宿主时的浏览器预览视图）。</sub>
</p>
</details>

---

## 为什么是 MateDive

**原生速度，轻到无负担。**
执行路径由 Rust 原生构建，无 JVM，无外部数据库。`open`、`scroll`、`zoom`、`undo` 等常见指令跳过大模型，目标延迟 `<= 25ms`（p50）。

**直接用你已有的模型。**
自动识别本机已登录的 `Codex CLI`、`Claude Code CLI` 与 `Gemini CLI`，在隔离的只读临时目录中运行。偏好完全离线？直连 `Ollama`、`LM Studio` 或 `vLLM`；也可填写 11 个主流云端预设的 API Key。

**需要时出现，平时安静。**
极简悬浮胶囊停靠在屏幕边缘，配合透明穿透覆盖层、独立 AI 光标与可拖入授权的引导框，尽量不打断当前工作。

**安全是结构，不是补丁。**
一旦移动鼠标或敲击键盘，执行会立刻暂停；双击 `Esc` 紧急停止一切动作。密码输入框在截图离开设备前完成遮蔽。

---

## 工作原理

MateDive 运行一个受安全门禁约束的极简闭环：观察屏幕与控件树，选择最快可用路径（本地即时指令或受隔离的 CLI/模型），执行原生系统操作，并在完成后验证屏幕变化。

<p align="center">
  <img src="assets/diagrams/execution-flow.png" alt="MateDive 执行闭环：Observe、Understand、Act、Verify" width="100%" />
</p>

<p align="center">
  <sub>可编辑源文件：<a href="assets/diagrams/execution-flow.svg">assets/diagrams/execution-flow.svg</a></sub>
</p>

### 四种协作模式

| 模式 | 操作真实系统 | 适用场景 |
| :--- | :--- | :--- |
| **Dry-run（演练）** | 否 | 预览执行计划与安全判定，不触碰真实桌面。 |
| **Guide（引导）** | 否 | 仅用指向、高亮与文字引导下一步操作。 |
| **Background（后台）** | 目标应用 | 通过无障碍树与定向事件操作目标窗口，尽量不抢焦点。 |
| **Drive（接管）** | 真实键鼠 | 在安全门禁保护下驱动真实键鼠。桌面端默认以此模式就绪（仍受策略约束）。 |

---

## 核心特性

- **极简悬浮窗与覆盖层** — 轻量工作台、独立 AI 光标（向心 Catmull-Rom 平滑拖尾与笔迹）、底部不抢焦点 `SubtitlePlatter` 字幕条（双遍脱敏与反钓鱼拦截）、目标高亮，以及分步引导授权的 macOS `PermissionDock`。
- **三条执行通道** — 5 语言确定性本地即时指令（目标 `<= 25ms` p50）、全双工实时语音与视觉（`OpenAI Realtime` / `Gemini Live`，支持 `contextWindowCompression` + `sessionResumption` 长会话保活）、纯 Rust `SpeechGateVad` + 本机环回 STT 自动发现，以及内置 KV-Cache 友好只追加 `ContextMemory`（滞回块压缩）、内存闭环视觉自检（红十字准星 + Overlay 镜像）和运行中打字纠偏（`自动` / `暂停`，`Esc` 始终急停）的多轮流式规划。
- **模型与 CLI 自由切换** — 自动探测本机 CLI 与本地引擎，内置 17 个预设，支持全局模型速度与光标节拍档位、一键清空任务记忆、会话预算上限及无密钥 JSON 导入导出。
- **五语言桌面界面** — 支持 `en`、`zh-CN`、`ja`、`es`、`ko`（385 个 key 全量对齐）。
- **签名自动升级** — 内置 `tauri-plugin-updater`，启动后静默检查或通过 **设置 → 软件更新** / 系统托盘手动检查 `latest.json`，安装前校验 Ed25519 签名与 `requireSignedVersion`。
- **原生 MCP 接入** — 内置 9 工具 MCP 服务（环回 HTTP 与可取消、可抢占 `stdio`），一行命令对接 `claude-code`、`codex`、`opencode`、`cursor` 与 `antigravity`，并提供标准插件包 [`plugin/matedive-computer-use`](plugin/matedive-computer-use/)（`SKILL.md` + `install_plugin.sh`）。

---

## 架构

四层清晰边界让实时桌面控制保持快速、独立与可验证。模型、CLI 与企业治理均作为可选的侧向能力接入。

<p align="center">
  <img src="assets/diagrams/architecture.png" alt="MateDive 四层系统架构" width="100%" />
</p>

<p align="center">
  <sub>可编辑源文件：<a href="assets/diagrams/architecture.svg">assets/diagrams/architecture.svg</a> · 完整 16 个 crate 依赖关系：<a href="docs/architecture/overview.md">docs/architecture/overview.md</a></sub>
</p>

---

## 安全与控制

所有指令——无论来自语音、本地快捷词、云端模型、CLI 还是 MCP——都必须通过同一道默认失败阻断（fail-closed）的安全门禁。

- **随时接管** — 跨平台统一 `InputArbiter`，支持接管灵敏度（标准 / 灵敏 / 防误触）与运行中打字纠偏（`Esc` 永不豁免）。
- **紧急停止** — 双击 `Esc` 停止全部动作，并自动释放按下的按键与鼠标按钮。
- **隐私优先** — 密码框在截图离开设备前完成遮蔽；开启 `keep_local` 后会拦截一切云端外发（包括云端驱动的 CLI）。
- **CLI 沙箱隔离** — `Codex`、`Claude Code`、`Gemini` CLI 在独立的 `0o700` 只读 / 禁工具临时目录运行，临时 `0o600` JPEG 结束即删。
- **签名软件更新** — 固定 Ed25519 公钥并启用 `requireSignedVersion: true`，先下载校验签名再原子锁定任务并停止本地服务；macOS 官方包已完成 Developer ID 正式签名、Apple 公证与 staple。
- **默认纯本地治理** — 审计日志落盘为 `0o600` 滚动本地 JSONL。本地环回 HTTP 服务（`dive-governance` 与 `dive-mcp`）强制校验 `Host`、`Origin` 与 `Sec-Fetch-Site` 跨站请求头及 CSPRNG Bearer Token 与 HMAC-SHA256 + TTL 防重放。可选的 Java/Spring Boot 控制平面（`MateGovern`、`MateHive`、`MateOne`）通过解耦 SPI 接入，只能收紧策略，绝不能削弱本地安全。

---

## 快速开始

### 安装 v0.1.0

从 [v0.1.0 GitHub Release](https://github.com/mateaix/matedive/releases/tag/v0.1.0) 下载预编译安装包，并使用 `SHA256SUMS` 校验完整性：

| 平台 | 安装包 | 说明 |
| :--- | :--- | :--- |
| **macOS（Apple Silicon）** | `MateDive_0.1.0_aarch64.dmg` | Developer ID 正式签名、Apple 公证与 staple；通过 `.app.tar.gz` 支持应用内自动更新。 |
| **Windows（x64）** | `MateDive_0.1.0_x64-setup.exe` / `MateDive_0.1.0_x64_en-US.msi` | NSIS 支持被动式签名自动更新；MSI 适合企业部署。 |
| **Linux（x86_64）** | `MateDive_0.1.0_amd64.AppImage` / `MateDive_0.1.0_amd64.deb` | AppImage 支持签名自动更新；`.deb` 适合 Debian/Ubuntu。 |

已安装版本会自动检查 [`latest.json`](https://github.com/mateaix/matedive/releases/latest/download/latest.json)，也可在 **设置 → 软件更新** 或系统托盘菜单中手动检查。

### 从源码构建

#### 安装前提

- **Rust** `1.95+` stable 工具链（Edition `2024`，Cargo Resolver `3`）
- **Node.js** `20+` 与 `npm`
- **macOS 14+**（用于运行已实测的 macOS 桌面应用；Windows/Linux 状态见[平台支持](#平台支持)）

#### 运行与构建

```bash
# 运行完整校验（前端、fmt、clippy -D warnings、全部测试、schema、smoke、doctor、跨端编译）
./scripts/verify.sh

# 开发模式启动桌面应用
cd apps/desktop && npm install && npx tauri dev

# 构建 macOS 安装包（.app 与 .dmg）
cd apps/desktop && npx tauri build --bundles app,dmg
```

### 首次使用与 macOS 权限

打开 **工作台 → 就绪检查与隐私**，点击未授权项即可唤起可拖入授权的 `PermissionDock`：

1. **屏幕录制** — 用于读取屏幕画面（*授权后需重启 MateDive 生效；正式签名版升级后无需重复授权*）。
2. **辅助功能** — 用于读取界面控件并执行操作。
3. **输入监控** — 用于监听双击 `Esc` 与真实键鼠接管。
4. **麦克风**（*可选*）— 仅语音输入时需要。

### 配置示例

**桌面端（推荐）：**
打开 **设置 → 模型**。本机已检测到的 CLI（如 `Codex CLI`）或本地引擎（如 `Ollama`）会置顶显示，点击 **启用** 即可开始使用。

**命令行环境变量：**

```bash
# 连接本地 Ollama（OpenAI 兼容接口）
export MATEDIVE_PROVIDER=openai-compat
export MATEDIVE_BASE_URL=http://127.0.0.1:11434/v1
export MATEDIVE_MODEL=qwen2.5vl:7b

# 或使用多模态 CLI
export MATEDIVE_PROVIDER=cli
export MATEDIVE_BASE_URL=cli://codex
export MATEDIVE_MODEL=default

# 运行诊断、离线冒烟或单次规划
cargo run -p dive-runtime --bin matedive-cli -- doctor
cargo run -p dive-runtime --bin matedive-cli -- smoke
cargo run -p dive-runtime --bin matedive-cli -- plan --prompt "open Calculator" --fake

# 预览 MCP 宿主接入（claude-code | codex | opencode | cursor | antigravity）
cargo run -p dive-runtime --bin matedive-cli -- connect cursor --dry-run --json
```

---

## 平台支持

| 平台 | 状态 | 说明 |
| :--- | :--- | :--- |
| **macOS** | **已可用** | 已在本地与 CI 完成运行时实测（`Quartz`、`SCStream`、Accessibility、透明穿透 `NSWindow`）；已发布 `v0.1.0` 正式公证 `.dmg` 与签名自动更新。 |
| **Windows** | **实验性** | 纯 Rust 后端（`windows-sys` GDI、`SendInput`、UIPI 门禁、UIA）。CI 原生构建与测试（`windows-latest`）；已发布 `v0.1.0` `.exe`/`.msi` 与签名自动更新。 |
| **Linux (X11)** | **实验性** | 纯 Rust 后端（`x11rb` X11/XTest、`XInput2`、AT-SPI2）。CI 原生构建与测试（`ubuntu-24.04`，含 Xvfb 实时 X11 E2E）；已发布 `v0.1.0` `.AppImage`/`.deb` 与签名自动更新。 |
| **Linux (Wayland)** | **仅采集 / 规划中** | 可通过 `grim` 采集画面；键鼠注入在获得 RemoteDesktop/EIS Portal 授权前保持 fail-closed。 |

---

## 模型接入

内置 **17 个预设**。密钥存储在 **macOS 钥匙串**（Windows 与 Linux 使用私有本地凭证文件），导出 JSON 时绝不包含密钥。

| 类别 | 支持列表 | 说明 |
| :--- | :--- | :--- |
| **本机 CLI** | `Codex CLI`、`Claude Code CLI`、`Gemini CLI` | 自动探测；`0o700` 只读 / 禁工具临时沙箱；开启 `keep_local` 时自动拦截。 |
| **本地引擎** | `Ollama`、`LM Studio`、`vLLM` | 自动发现本机服务；截图全程不离机。 |
| **云端 API** | 11 个预设（`OpenAI`、`Anthropic`、`Gemini`、`OpenRouter`、`xAI`、`DeepSeek`、百炼、智谱、Moonshot、火山引擎、硅基流动） | 凭证跨角色复用，分层 HTTP/WS 测活，支持速度与清晰度调优。 |
| **实时语音** | `OpenAI Realtime`、`Gemini Live` | 全双工语音，`EnergyVAD`、随时打断及受安全门禁保护的工具调用。 |

<p align="center">
  <img src="assets/screenshots/settings-models.png" alt="MateDive 极简模型与 CLI 设置" width="520" />
</p>

<p align="center">
  <sub>极简「设置 → 模型」界面（真实前端截取；CLI 云端处理截图已在界面内明示）。</sub>
</p>

---

## 常见问题、已知限制与 Roadmap

**自动升级如何工作？**
MateDive 启动 6 秒后会静默检查 GitHub Releases 的 Ed25519 签名清单 [`latest.json`](https://github.com/mateaix/matedive/releases/latest/download/latest.json)，也可在 **设置 → 软件更新** 或系统托盘中手动检查。开启 `requireSignedVersion: true`，仅在下载并校验签名通过后才原子锁定任务并安装，绝不会打断运行中的任务。

**开启 `keep_local` 后，`Codex`、`Claude Code`、`Gemini` CLI 会被拦截吗？**
会。这些 CLI 会通过各自云端服务处理截图，因此 `keep_local` 会 fail-closed 拦截。如需严格离线，请使用 `Ollama`、`LM Studio` 或 `vLLM`。

**为什么在 macOS 上开启“屏幕录制”后没有立即生效？**
macOS 机制要求重启应用才能生效。点击 `PermissionDock` 里的 **重启** 按钮即可。

**API Key 保存在哪里？**
macOS 存储在系统钥匙串；Windows 与 Linux 存储在仅当前用户可读写的私有本地文件。导出的 JSON 永不包含密钥。

**为什么 Wayland 下无法点击或输入？**
Wayland 默认禁止未经授权的合成输入。在 RemoteDesktop/EIS Portal 授权流程接入前，MateDive 保持 fail-closed。

### 已知限制

- Wayland 暂不支持键鼠注入（仅支持画面采集）。
- macOS 首次开启“屏幕录制”后需要重启应用。
- Windows 与 Linux 原生运行时验证目前在 CI 中执行，尚未在本地 macOS 开发机覆盖。

### Roadmap

- **Wayland 输入支持** — 接入 RemoteDesktop / EIS Portal 授权流程。
- **Windows 与 Linux 体验对齐** — 完善安装包与真实桌面应用兼容性测试。
- **原生 `NSPanel` 升级** — 在 macOS 上升级为完整的无焦点 `NSPanel` 子类。
- **企业治理对接** — 提供面向 `MateGovern`、`MateHive`、`MateOne` 的 Java/Spring Boot 控制平面参考实现。

---

## 文档

- [在线文档站（5 种语言）](docs/README.md)
- [系统架构与 Crate 依赖图](docs/architecture/overview.md)
- [签名与自动升级指南](docs/release/signing-and-auto-updates.md)
- [v0.1.0 发布说明与校验值](docs/releases/v0.1.0.md)
- [多平台演进路线图](docs/architecture/multi-platform-roadmap.md)
- [Freefall 对标矩阵](docs/architecture/freefall-parity-matrix.md)
- [工程与安全规范](docs/harness/engineering-standards.md)
- [开发演进台账](docs/development/LEDGER.md)
- [Java 治理 SPI 规范](integrations/java-governance/README.md)

## 参与贡献

欢迎提交 PR。请保持改动克制、守住 fail-closed 安全不变量，并在提交前通过 `./scripts/verify.sh`。具体规范见 [工程与安全规范](docs/harness/engineering-standards.md)。

## 开源协议

MIT — 详见 [LICENSE](LICENSE) 与 [NOTICE](NOTICE)。
