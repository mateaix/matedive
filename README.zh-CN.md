# MateDive

<p><img src="assets/brand/matedive-logo.svg" alt="MateDive" width="332" height="80" /></p>

[English](README.md) · **简体中文** · [日本語](README.ja.md) · [Español](README.es.md) · [한국어](README.ko.md)

**MateDive** 是一个基于 **Rust（Edition 2024，Cargo Resolver 3）+ Tauri 2 + React 19 + TypeScript + Vite + Tailwind CSS 4** 构建的跨平台、模型无关的实时 Computer Use Agent。

项目坚持本地优先（零 JVM、外部数据库或中间件依赖），参考 OpenAI Skydive 与 Freefall，同时通过 `dive-governance` 与版本化 JSON Schema 为未来的 Java/Spring Boot 企业治理生态（**MateGovern**、**MateHive**、**MateOne**）预留解耦、仅允许收紧策略的扩展接口。

## 当前状态

**v0.1.0 发布就绪**（已演进至 **R57**）。macOS 原生后端已完成本地与 CI 运行时实测；纯 Rust Windows 后端（`windows-sys` GDI 采集、`SendInput`、严格 UIPI 门禁、`WH_MOUSE_LL`/`WH_KEYBOARD_LL` 钩子、`windows 0.62` STA COM UIA、`bundle.windows`）与 Linux 后端（`x11rb` X11/RandR/XTest、`XInput2TakeoverMonitor`、`/proc`+`btime` 探针、`grim` Wayland 只采模式、`zbus 6.8` AT-SPI2 工作线程、`tests/x11_xvfb.rs`）已在 macOS 上完成跨目标编译校验，并接入三端 GitHub Actions CI/Release 工作流（`macos-latest`、`windows-latest`、`ubuntu-24.04`）。Wayland 键鼠注入在获得 RemoteDesktop/EIS Portal 授权前保持 fail-closed。已交付流式 Agent Harness（推测式首行执行、`SteeringQueue`、`TaskManager`/`TaskDelegator`、审批 TOCTOU `recheck_frame_drift`、`RepeatGuard`、`ProgressGuard`、饱和 `BudgetGuard` / 持久化会话预算 UI、`AppNotesStore`、脱敏 `RunHistoryStore`、跨应用别名解析、三层 fail-closed 定位）、常驻 `SCStream` 采集、有界 macOS `NSPasteboard` 读取、对抗性去混淆安全门禁、多屏悬浮覆盖层、全双工实时多模态（OpenAI Realtime 与 Gemini Live，**9 个安全工具**）、`EarlyTranscriber` 推测式语音转写、钥匙串与原子化 `0o600` 设置/滚动审计 JSONL、桌面托管环回 MCP（9 工具）与 HMAC 治理 REST API、`matedive-cli connect` 一键接入 5 大 MCP 宿主（`claude-code`、`codex`、`opencode`、`cursor`、`antigravity`）及可抢占异步 `mcp --stdio`、极简悬浮胶囊 HUD（含 **模型中心**：14 个国际/国内/本地预设、30 秒快速配置卡、单 Key 复用与一键原子路由的 `Brain`/`Live`/`STT`/`Decider`、分层 HTTP 与零媒体 Live WS 握手测活、视觉/实时能力过滤、三档速度与成本调优 `TuningProfile` + `vision_max_edge` 缩放与提示词缓存、无密钥 JSON 导入导出、Ollama/LM Studio 自动发现及跨端凭证存储；含本地化 `ReadinessPanel` 能力徽标与 **266 键 × 5 语言** 一致性）、5 项 E2E 及 11 项 Criterion `0.8.2` 性能基准。详见 [docs/development/LEDGER.md](docs/development/LEDGER.md)。

## 工程结构

- `apps/desktop/`：Tauri 2（`src-tauri`）+ React 19 + TypeScript + Vite + Tailwind CSS 4 桌面应用（支持 5 种界面语言）。
- `crates/`：16 个 Rust 模块化 crate（`dive-protocol`、`dive-safety`、`dive-governance`、`dive-capture`、`dive-vision`、`dive-grounding`、`dive-action`、`dive-model`、`dive-voice`、`dive-live`、`dive-overlay`、`dive-runtime`、`dive-macos`、`dive-windows`、`dive-linux`、`dive-mcp`）。
- `protocols/`：JSON Schema Draft 2020-12 通信与治理契约。
- `integrations/java-governance/`：面向 Java/Spring Boot 控制平面的解耦集成规范。

## 快速开始

```bash
cd apps/desktop && npm install && npm test && npm run build && cd ../..
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p dive-runtime --bin matedive-cli -- connect cursor --dry-run --json
cargo run -p dive-runtime --bin matedive-cli -- smoke
cargo run -p dive-runtime --bin matedive-cli -- doctor
printf 'scroll 640 400 0 -120\ndone "ok"\n' | cargo run -p dive-runtime --bin matedive-cli -- replay --mode dry-run --json
cargo run -p xtask -- e2e
cargo run -p xtask -- bench
printf '{"jsonrpc":"2.0","id":1,"method":"tools/list"}\n' | cargo run -p dive-runtime --bin matedive-cli -- mcp --stdio
cd apps/desktop && cargo tauri build --bundles app,dmg
```

## 开源协议

MIT — 详见 [LICENSE](LICENSE) 与 [NOTICE](NOTICE)。
