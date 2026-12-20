# MateDive

<p><img src="assets/brand/matedive-logo.svg" alt="MateDive" width="332" height="80" /></p>

[English](README.md) · **简体中文** · [日本語](README.ja.md) · [Español](README.es.md) · [한국어](README.ko.md)

**MateDive** 是一个基于 **Rust（Edition 2024，Cargo Resolver 3）+ Tauri 2 + React 19 + TypeScript + Vite + Tailwind CSS 4** 构建的跨平台、模型无关的实时 Computer Use Agent。

项目坚持本地优先（零 JVM、外部数据库或中间件依赖），参考 OpenAI Skydive 与 Freefall，同时通过 `dive-governance` 与版本化 JSON Schema 为未来的 Java/Spring Boot 企业治理生态（**MateGovern**、**MateHive**、**MateOne**）预留解耦、仅允许收紧策略的扩展接口。

## 当前状态

**v0.1.0 发布就绪**（macOS 优先，预留 Windows/Linux 适配接口，已完成至 **R39** 对抗演进）。已交付流式 Agent Harness（推测式首行执行、运行中 `SteeringQueue` 动态转向、`TaskManager`/`TaskDelegator`、`AppNotesStore` 应用记忆、脱敏 `RunHistoryStore`、跨应用别名解析、三层 fail-closed 定位、AX `ancestor`/`dialog` 上下文、`AXValue` 回读校验与 `Drive` 有界恢复、敏感字段跳过 `AXValue` 读取）、常驻 `SCStream` 采集（自身窗口排除、目标窗口 `sourceRect` 裁剪与静默流看门狗）、需审批的有界 macOS `NSPasteboard` 读取（`<UNTRUSTED_CLIPBOARD>`）、对抗性去混淆安全门禁（`merge_held_modifiers`、`ElementFocus`/`Copy` 门禁与 PEM/KV 脱敏）、多屏悬浮覆盖层（快捷键提示胶囊、`Step`/`Answer` 教学标注 TTL 自动淡出、减弱动态效果适配、固定停止胶囊与接管暂停/恢复横幅）、全双工实时多模态（OpenAI Realtime 与 Gemini Live 均支持 **9 个安全工具** 与带 bbox 的增量视频及动态重基准淘汰）、`EarlyTranscriber` 推测式语音转写与环回取消测试、macOS 钥匙串密钥与原子化 `0o600` 设置/滚动审计 JSONL（支持任务 TTL 过期与策略版本回滚拒绝）、桌面托管环回 MCP（9 工具）与 HMAC 治理 REST API、极简顶部悬浮胶囊 HUD（首次启动 `ReadinessPanel`、自定义全局快捷键、历史/记忆面板与 **150 键 × 5 语言** 键及占位符一致性）、`matedive-cli`（`smoke`、`doctor`、`plan`、离线 `replay`、`mcp`）、5 项 E2E（含 macOS 原生 `FixtureApp`）及 11 项 Criterion `0.8.2` 性能基准（`protocol_parse_line`: `647.62 ns`，`safety_gate_evaluate_and_deny`: `12.428 µs`，`voice_vad_trim_3s_pcm`: `36.352 µs`，`vision_diff_box_crop_1280x800`: `2.3083 ms`）。详见 [docs/development/LEDGER.md](docs/development/LEDGER.md)。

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
