# MateDive

**English** · [简体中文](README.zh-CN.md) · [日本語](README.ja.md) · [Español](README.es.md) · [한국어](README.ko.md)

**MateDive** is a Rust-native, cross-platform, model-agnostic real-time Computer Use Agent built with **Rust (Edition 2024, Cargo Resolver 3) + Tauri 2 + React 19 + TypeScript + Vite + Tailwind CSS 4**.

It delivers a local-first execution plane inspired by OpenAI Skydive and Freefall, while reserving clean, non-blocking SPI/protocol seams for future Java/Spring Boot enterprise governance (**MateGovern**, **MateHive**, **MateOne**).

## Status

Active multi-round development targeting **v0.1.0** (macOS-first, Windows/Linux adapter traits reserved). See [docs/development/LEDGER.md](docs/development/LEDGER.md) for current progress and test evidence.

## Architecture

- `apps/desktop/`: Tauri 2 (`src-tauri`) + React 19 + TypeScript + Vite + Tailwind CSS 4 desktop shell.
- `crates/`:
  - `dive-protocol`: Canonical wire protocol v1, `>BdI` media codec, typed `Command` AST, streaming `LineParser`, `KeyCombo`, URL validator, coordinate `Mapping`.
  - `dive-safety`: Fail-closed `SafetyGate`, Unix/Windows de-obfuscating deny rules, `TypedLine` cross-command guard, multilingual NFKC/homoglyph risk check, `KillSwitch`, `InputArbiter`, credential redactor, `ActingLock`, `EgressPolicy`.
  - `dive-governance`: Decoupled enterprise SPI traits, broadcast event bus, and `LocalGovernance` default (zero JVM/DB dependencies; monotonic policy tightening only).
  - `dive-capture`, `dive-vision`, `dive-grounding`, `dive-action`: Perception, delta gating, Accessibility table/matching, event planning, and safe execution abstractions.
  - `dive-model`, `dive-voice`, `dive-live`: Model/Decider traits, `StreamGuard`, `EnergyVAD` with noise-escape endpointing, early transcription, and live multimodal abstractions.
  - `dive-overlay`: Cursor Bézier flight math, damped spring physics, `DrawBoard`/`DrawBudget`, anti-phishing filter, and `ConfirmGuard`.
  - `dive-runtime`: Agent Harness (`Session`, `Brain`, 4 modes, instant channel, `matedive-cli`).
  - `dive-macos`, `dive-windows`, `dive-linux`: Platform adapter crates with cross-tested key tables and OS capability hooks.
  - `dive-mcp`: Typed MCP tool registry (9 tools) and constant-time bearer token validation.
- `protocols/`: JSON Schema draft 2020-12 contracts (`matedive-protocol.v1.json`, `governance-spi.v1.json`).
- `integrations/java-governance/`: Integration specification for future Java/Spring Boot control planes.
- `xtask/`: Build, verification, schema check, and smoke CLI helpers.

## Quick Start

```bash
# 1. Build React frontend
cd apps/desktop && npm install && npm run build && cd ../..

# 2. Verify formatting, lints, and tests
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# 3. Run the end-to-end offline harness smoke test
cargo run -p dive-runtime --bin matedive-cli -- smoke
```

## License

MIT — see [LICENSE](LICENSE) and [NOTICE](NOTICE).
