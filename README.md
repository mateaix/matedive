# MateDive

<p><img src="assets/brand/matedive-logo.svg" alt="MateDive" width="332" height="80" /></p>

**English** · [简体中文](README.zh-CN.md) · [日本語](README.ja.md) · [Español](README.es.md) · [한국어](README.ko.md)

**MateDive** is a Rust-native, cross-platform, model-agnostic real-time Computer Use Agent built with **Rust (Edition 2024, Cargo Resolver 3) + Tauri 2 + React 19 + TypeScript + Vite + Tailwind CSS 4**.

It delivers a local-first execution plane inspired by OpenAI Skydive and Freefall, while reserving clean, non-blocking SPI/protocol seams for future Java/Spring Boot enterprise governance (**MateGovern**, **MateHive**, **MateOne**).

## Status

**v0.1.0 Release Ready** (macOS-first, Windows/Linux adapter traits reserved, hardened through **R39**). Includes the real HTTP/SSE Agent Harness with speculative streaming execution, mid-flight `SteeringQueue`, `TaskManager`/`TaskDelegator`, bounded `AppNotesStore` (`<UNTRUSTED_APP_NOTES>`), redacted `RunHistoryStore`, cross-app alias resolver, 3-tier fail-closed AX/semantic/visual grounding (sanitized `ancestor`/`dialog` context, `AXValue` readback verification, sensitive-field `AXValue` skip, `-25206` fallback, bounded `Drive` recovery), persistent `SCStream` capture with own-window exclusion & target-app `sourceRect` cropping, approval-gated bounded macOS `NSPasteboard` readback (`<UNTRUSTED_CLIPBOARD>`), adversarial de-obfuscation (`merge_held_modifiers`, `ElementFocus` & `Copy` guards, standalone PEM/KV redaction), multi-display overlays with live key-chord toast pill, tutoring `Step`/`Answer` TTL auto-fade, `prefers-reduced-motion` parity, stationary Stop pill & takeover pause/resume UX, full-duplex Live Multimodal (OpenAI Realtime & Gemini Live, **9 safety-gated tools**, atomic bbox-tagged delta-box video & dynamic rebase eviction on both backends), `EarlyTranscriber` speculative STT with multi-clause VAD trim, live RMS mic-level metering & loopback-tested cancellation, macOS Keychain secret storage & atomic `0o600` settings/rotating audit JSONL persistence (with task TTL expiry & policy rollback rejection), desktop-hosted loopback MCP (9 tools) & HMAC-signed governance REST API (`RemoteTaskIngress`), minimalist top-center floating pill HUD with first-run `ReadinessPanel`, customizable global hotkeys (`e.code` rollback), History/Notes drawer & **150-key × 5-language i18n** (key + `{placeholder}` parity), `matedive-cli` (`smoke`, `doctor`, `plan`, offline `replay`, `mcp`), 5-test E2E suite incl. real macOS Cocoa `FixtureApp` (`tests/e2e`), and 11 Criterion `0.8.2` benchmarks (`benchmarks/`). See [docs/development/LEDGER.md](docs/development/LEDGER.md) for exact test evidence and benchmark timings (`protocol_parse_line`: `647.62 ns`, `safety_gate_evaluate_and_deny`: `12.428 µs`, `voice_vad_trim_3s_pcm`: `36.352 µs`, `vision_diff_box_crop_1280x800`: `2.3083 ms`).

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

# 3. Run offline smoke, diagnostics, replay safety audit, E2E suite, MCP stdio, and benchmarks
cargo run -p dive-runtime --bin matedive-cli -- smoke
cargo run -p dive-runtime --bin matedive-cli -- doctor
printf 'scroll 640 400 0 -120\ndone "ok"\n' | cargo run -p dive-runtime --bin matedive-cli -- replay --mode dry-run --json
cargo run -p xtask -- e2e
cargo run -p xtask -- bench
printf '{"jsonrpc":"2.0","id":1,"method":"tools/list"}\n' | cargo run -p dive-runtime --bin matedive-cli -- mcp --stdio

# 4. Build macOS desktop .app and .dmg bundles
cd apps/desktop && cargo tauri build --bundles app,dmg
```

## License

MIT — see [LICENSE](LICENSE) and [NOTICE](NOTICE).
