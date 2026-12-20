# MateDive

[English](README.md) · **简体中文** · [日本語](README.ja.md) · [Español](README.es.md) · [한국어](README.ko.md)

**MateDive** 是一个基于 **Rust（Edition 2024，Cargo Resolver 3）+ Tauri 2 + React 19 + TypeScript + Vite + Tailwind CSS 4** 构建的跨平台、模型无关的实时 Computer Use Agent。

项目坚持本地优先（零 JVM、外部数据库或中间件依赖），参考 OpenAI Skydive 与 Freefall，同时通过 `dive-governance` 与版本化 JSON Schema 为未来的 Java/Spring Boot 企业治理生态（**MateGovern**、**MateHive**、**MateOne**）预留解耦、仅允许收紧策略的扩展接口。

## 当前状态

**v0.1.0 发布就绪**（macOS 优先，预留 Windows/Linux 适配接口）。已交付流式 Agent Harness 与三层 fail-closed 定位器、常驻 `SCStream` 采集与静默流看门狗、多屏悬浮覆盖层、全双工实时多模态（OpenAI Realtime / Gemini Live）、macOS 钥匙串密钥与原子化设置/审计 JSONL 持久化、桌面托管环回 MCP（9 工具）与 HMAC 治理 REST API（`RemoteTaskIngress`）、模块化 React 19 界面（106 键 5 语言）、macOS 原生 `FixtureApp` E2E（`tests/e2e`）及 Criterion 性能基准（`benchmarks/`）。详见 [docs/development/LEDGER.md](docs/development/LEDGER.md)。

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
cargo run -p xtask -- e2e
cargo run -p xtask -- bench
printf '{"jsonrpc":"2.0","id":1,"method":"tools/list"}\n' | cargo run -p dive-runtime --bin matedive-cli -- mcp --stdio
cd apps/desktop && cargo tauri build --bundles app
```

## 开源协议

MIT — 详见 [LICENSE](LICENSE) 与 [NOTICE](NOTICE)。
