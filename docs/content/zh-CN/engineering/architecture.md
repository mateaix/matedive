# 系统架构

MateDive 让实时 Rust 执行路径保持高速与独立。模型、CLI 与企业治理均作为可选的侧向能力接入。

![MateDive 四层系统架构](../../../public/diagrams/architecture.png)

## 四层边界

1. **User Intent（用户意图）** — 悬浮胶囊、全局快捷键、语音、Live 音频、底部不抢焦点 `SubtitlePlatter` 字幕条、向心 Catmull-Rom 平滑笔迹/轨迹（`dive-overlay`）或 MCP 工具调用。
2. **MateDive Runtime（运行时）** — 模式强制、三条执行通道、流式规划器、会话状态与 `HeldJournal` 崩溃恢复。
3. **Safety & Native Execution（安全与原生执行）** — fail-closed `SafetyGate`、统一 `InputArbiter`、密码遮蔽与纯 Rust 平台适配器（`dive-macos`、`dive-windows`、`dive-linux`）。
4. **Desktop Apps（桌面应用）** — 通过 Accessibility / UIA / AT-SPI2 或真实 HID 事件驱动原生窗口。

## 执行闭环

![MateDive 执行闭环：Observe、Understand、Act、Verify](../../../public/diagrams/execution-flow.png)

每一步都遵循 **Observe → Understand → Act → Verify**，并在所有变更操作前执行安全门禁与接管检测。

## 三条执行通道

1. **通道 1 — 本地即时指令（`dive-runtime::instant`）**：覆盖 5 种语言（`en`、`zh-CN`、`ja`、`es`、`ko`）的确定性无模型语法，支持 Unicode 折叠，目标 `<= 25ms` p50。
2. **通道 2 — Live 多模态会话（`dive-live`）**：`OpenAI Realtime` 与 `Gemini Live` 全双工音频、自适应增量框帧、随时打断、长会话保活（`contextWindowCompression` + `sessionResumption`）与 9 个安全门禁工具。
3. **通道 3 — 流式规划器（`dive-runtime::harness`）**：多轮视觉-动作闭环，内置 `StreamGuard`、投机执行、`SteeringQueue`、`RepeatGuard`、`ProgressGuard`、`BudgetGuard`、KV-Cache 友好的只追加 `ContextMemory`（滞回块压缩）与内存闭环视觉自检（`dive-capture::annotate` 红十字准星 + Overlay 镜像）。

## 平台支持矩阵

| 平台 | 状态 | 后端与验证 |
| :--- | :--- | :--- |
| **macOS** | **已可用** | `Quartz`、`SCStream`、Accessibility、透明 `NSWindow`。本地与 CI（`macos-latest`）实测；发布公证版 `v0.1.0` `.dmg`。 |
| **Windows** | **实验性** | `windows-sys` GDI、`SendInput`、严格 UIPI 门禁、钩子、`windows 0.62` UIA。CI（`windows-latest`）全绿；发布 `v0.1.0` `.exe`/`.msi`。 |
| **Linux (X11)** | **实验性** | `x11rb` X11/XTest、`XInput2`、`zbus` AT-SPI2。CI（`ubuntu-24.04`，含 Xvfb 实时 X11 E2E）全绿；发布 `v0.1.0` `.AppImage`/`.deb`。 |
| **Linux (Wayland)** | **仅采集 / 规划中** | 支持 `grim` 截图；输入注入在获得 RemoteDesktop/EIS Portal 授权前保持 fail-closed。 |

完整 16 个 crate 无环依赖关系详见仓库内 `docs/architecture/overview.md`。
