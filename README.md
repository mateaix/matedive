# MateDive

<p><img src="assets/brand/matedive-logo.svg" alt="MateDive" width="332" height="80" /></p>

**English** · [简体中文](README.zh-CN.md) · [日本語](README.ja.md) · [Español](README.es.md) · [한국어](README.ko.md)

**MateDive** is a Rust-native, cross-platform, model-agnostic real-time Computer Use Agent built with **Rust (Edition 2024, Cargo Resolver 3) + Tauri 2 + React 19 + TypeScript + Vite + Tailwind CSS 4**.

It delivers a local-first execution plane inspired by OpenAI Skydive and Freefall, while reserving clean, non-blocking SPI/protocol seams for future Java/Spring Boot enterprise governance (**MateGovern**, **MateHive**, **MateOne**).

## Status

**v0.1.0 Release Ready** (hardened through **R57**). Live native macOS backend is runtime-verified locally & in CI; pure-Rust Windows (`windows-sys` GDI capture, `SendInput`, strict UIPI gate, `WH_MOUSE_LL`/`WH_KEYBOARD_LL` hooks, `windows 0.62` STA COM UIA, `bundle.windows`) and Linux (`x11rb` X11/RandR/XTest, `XInput2TakeoverMonitor`, `/proc`+`btime` probe, `grim` Wayland capture-only, `zbus 6.8` AT-SPI2 worker, `tests/x11_xvfb.rs`) backends are cross-target compiled on macOS and wired into the 3-OS GitHub Actions CI/Release matrix (`macos-latest`, `windows-latest`, `ubuntu-24.04`). Wayland pointer/keyboard injection remains fail-closed pending RemoteDesktop/EIS portal consent. Includes the real HTTP/SSE Agent Harness with speculative streaming execution, mid-flight `SteeringQueue`, `TaskManager`/`TaskDelegator`, TOCTOU approval `recheck_frame_drift`, `RepeatGuard`, `ProgressGuard`, saturating `BudgetGuard` (`MATEDIVE_MAX_BUDGET_MICRO_USD` & persisted desktop UI), bounded `AppNotesStore` (`<UNTRUSTED_APP_NOTES>`), redacted `RunHistoryStore`, cross-app alias resolver, 3-tier fail-closed grounding, persistent `SCStream` capture, approval-gated bounded macOS `NSPasteboard` readback, adversarial de-obfuscation, multi-display overlays, full-duplex Live Multimodal (OpenAI Realtime & Gemini Live, **9 safety-gated tools**), `EarlyTranscriber` speculative STT, OS Keychain & atomic `0o600` settings/rotating audit JSONL, loopback MCP (9 tools) & HMAC-signed governance REST API, `matedive-cli connect` for 5 MCP hosts (`claude-code`, `codex`, `opencode`, `cursor`, `antigravity`) with cancel-safe preemptible `mcp --stdio`, floating pill HUD with **Model Hub** (14 Global/China/Local presets, 30s Quick Setup Card, shared-key `Brain`/`Live`/`STT`/`Decider` role routing with atomic 1-click auto-wire, stratified HTTP & zero-media Live WS handshake probes, capability filtering, Speed/Cost `TuningProfile` with `vision_max_edge` downscaling & Prompt Caching, secret-free JSON Export/Import, local Ollama/LM Studio discovery, cross-platform `PrivateCredentialFile` / Keychain), localized `ReadinessPanel` capability badges & **266-key × 5-language i18n** (key + `{placeholder}` parity), 5-test E2E suite incl. real macOS Cocoa `FixtureApp` (`tests/e2e`), and 11 Criterion `0.8.2` benchmarks (`benchmarks/`). See [docs/development/LEDGER.md](docs/development/LEDGER.md) for exact test evidence and benchmark timings.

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
cd apps/desktop && npm install && npm test && npm run build && cd ../..

# 2. Verify formatting, lints, Info.plist parity, schemas, and tests
cargo run -p xtask -- check
cargo run -p xtask -- verify-schemas
cargo test --workspace

# 3. Connect an MCP host (claude-code | codex | opencode | cursor | antigravity)
cargo run -p dive-runtime --bin matedive-cli -- connect cursor --dry-run --json

# 4. Run offline smoke, diagnostics, replay safety audit, E2E suite, MCP stdio, and benchmarks
cargo run -p dive-runtime --bin matedive-cli -- smoke
cargo run -p dive-runtime --bin matedive-cli -- doctor
printf 'scroll 640 400 0 -120\ndone "ok"\n' | cargo run -p dive-runtime --bin matedive-cli -- replay --mode dry-run --json
cargo run -p xtask -- e2e
cargo run -p xtask -- bench
printf '{"jsonrpc":"2.0","id":1,"method":"tools/list"}\n' | cargo run -p dive-runtime --bin matedive-cli -- mcp --stdio

# 5. Build macOS desktop .app and .dmg bundles (Windows/Linux bundles via GitHub Actions release.yml)
cd apps/desktop && cargo tauri build --bundles app,dmg
```

## License

MIT — see [LICENSE](LICENSE) and [NOTICE](NOTICE).
