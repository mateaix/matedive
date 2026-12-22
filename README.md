<p align="center">
  <img src="assets/brand/matedive-logo.svg" alt="MateDive" width="332" height="80" />
</p>

<p align="center">
  <strong>English</strong> ·
  <a href="README.zh-CN.md">简体中文</a> ·
  <a href="README.zh-TW.md">繁體中文</a> ·
  <a href="README.ja.md">日本語</a> ·
  <a href="README.es.md">Español</a> ·
  <a href="README.ko.md">한국어</a>
</p>

<h2 align="center">Intent. In motion.</h2>

<p align="center">
  A Rust-native, local-first desktop agent that sees your screen, acts inside real apps, and leaves you in control.<br />
  No JVM. No external database. MIT licensed.
</p>

<p align="center">
  <code>v0.1.0</code> ·
  <code>Rust 2024</code> ·
  <code>Tauri 2 + React 19</code> ·
  <code>macOS / Windows / Linux</code> ·
  <code>MIT</code>
</p>

<p align="center">
  <img src="assets/screenshots/workspace-hud.png" alt="MateDive Workspace HUD" width="48%" />
  &nbsp;
  <img src="assets/screenshots/settings-models.png" alt="MateDive Minimalist Model Settings" width="48%" />
</p>

<p align="center">
  <sub>Real screenshots from the built desktop frontend (browser preview mode without a Tauri host attached).</sub>
</p>

---

## Why MateDive

**Native speed. Zero bloat.**
The execution plane is written in Rust (`Edition 2024`, Cargo Resolver `3`). Simple commands (`open`, `scroll`, `zoom`, `undo`) take a deterministic local path (target `<= 25ms` p50) without calling a model.

**Use the models you already have.**
Auto-detects installed `Codex CLI`, `Claude Code CLI`, and `Gemini CLI` — each isolated in an `0o700` read-only / tool-disabled temp sandbox with `0o600` redacted JPEGs cleaned up on drop. Also supports local engines (`Ollama`, `LM Studio`, `vLLM`) and 11 global and China API presets (17 built-in presets total), with macOS Keychain storage (private local file on Windows/Linux) and secret-free JSON export/import.

**Quiet until you need it.**
A floating pill HUD stays out of your way. Per-display click-through overlay windows draw an independent AI cursor, highlights, and a drag-to-grant `PermissionDock`. The desktop UI ships in 5 languages (`en`, `zh-CN`, `ja`, `es`, `ko` — 333 keys × 5).

**Safety that cannot be talked around.**
Moving your mouse or typing pauses execution immediately. `Esc ×2` stops everything. Password fields are masked before frames leave the device. `keep_local` blocks all cloud egress, including cloud-backed CLIs. Optional enterprise governance (`MateGovern`, `MateHive`, `MateOne`) communicates over a decoupled SPI that can only tighten rules — never weaken `dive-safety`.

---

## How It Works

<p align="center">
  <img src="assets/diagrams/execution-flow.png" alt="MateDive Real-Time Execution Pipeline" width="100%" />
</p>

<p align="center">
  <sub>Vector source: <a href="assets/diagrams/execution-flow.svg">assets/diagrams/execution-flow.svg</a></sub>
</p>

### Operating Modes

| Mode | Acts on OS | Behavior |
| :--- | :--- | :--- |
| **Dry-run** | No | Plans and audits actions without posting OS events. |
| **Guide** | Never | Points, highlights, and explains using non-mutating verbs only. |
| **Background** | Target app | Acts via Accessibility and targeted events without stealing focus. |
| **Drive** | Real HID | Drives mouse and keyboard under safety gates. Default on desktop startup unless restricted by governance policy. |

---

## Architecture

<p align="center">
  <img src="assets/diagrams/architecture.png" alt="MateDive System Architecture" width="100%" />
</p>

<p align="center">
  <sub>Vector source: <a href="assets/diagrams/architecture.svg">assets/diagrams/architecture.svg</a></sub>
</p>

### Workspace Layout

| Path | Responsibility |
| :--- | :--- |
| `apps/desktop/` | Tauri 2 (`src-tauri`) + React 19 + TypeScript + Vite + Tailwind CSS 4 desktop app and 5-language UI. |
| `crates/dive-protocol`, `dive-safety`, `dive-governance` | Wire v1 protocol, typed `Command` AST, fail-closed `SafetyGate`, `keep_local` egress, `LocalGovernance` SPI, and rotating `0o600` audit JSONL. |
| `crates/dive-runtime`, `dive-model`, `dive-live`, `dive-voice` | Agent Harness, instant channel, `StreamGuard`, multimodal CLI/local/cloud adapters, live audio (`OpenAI Realtime` / `Gemini Live`), and `EnergyVAD`. |
| `crates/dive-capture`, `dive-vision`, `dive-grounding`, `dive-action`, `dive-overlay` | Delta-gated capture, Accessibility table & 3-tier resolver, coordinate mapping, action execution, and platform-agnostic overlay math/state. |
| `crates/dive-macos`, `dive-windows`, `dive-linux`, `dive-mcp` | Native OS adapters and 9-tool typed MCP server (loopback HTTP & cancel-safe, preemptible `stdio`). |
| `protocols/`, `integrations/java-governance/`, `tests/e2e/`, `benchmarks/`, `xtask/` | JSON Schema v1 contracts, optional Java/Spring Boot SPI spec, 5 E2E tests, 11 Criterion benchmarks, and verification tasks. |

### Platform Support

| Platform | Implementation | Status |
| :--- | :--- | :--- |
| **macOS** | Quartz, `SCStream`, Accessibility API, transparent click-through `NSWindow` | Runtime-verified locally & in CI |
| **Windows** | Pure Rust `windows-sys` GDI, `SendInput`, UIPI gate, low-level hooks, `windows 0.62` UIA | Cross-compiled locally; built & tested on CI (`windows-latest`) |
| **Linux (X11)** | `x11rb` X11/RandR/XTest, `XInput2` takeover monitor, `zbus 6.8` AT-SPI2 | Cross-compiled locally; built & tested on CI (`ubuntu-24.04`) |
| **Linux (Wayland)** | `grim` screen capture | Capture-only; input injection fail-closed pending RemoteDesktop/EIS portal consent |

---

## Quick Start

```bash
# Run full verification (frontend, fmt, clippy -D warnings, tests, schemas, smoke, doctor, cross-checks)
./scripts/verify.sh

# Run the desktop app in development
cd apps/desktop && npm install && npx tauri dev

# Build macOS desktop bundles (.app / .dmg)
cd apps/desktop && npx tauri build --bundles app,dmg

# CLI diagnostics, instant safety replay, and MCP host wiring
cargo run -p dive-runtime --bin matedive-cli -- smoke
cargo run -p dive-runtime --bin matedive-cli -- doctor
cargo run -p dive-runtime --bin matedive-cli -- connect cursor --dry-run --json
printf '{"jsonrpc":"2.0","id":1,"method":"tools/list"}\n' | cargo run -p dive-runtime --bin matedive-cli -- mcp --stdio
```

---

## Documentation

- [System Architecture](docs/architecture/overview.md)
- [Freefall Parity Matrix](docs/architecture/freefall-parity-matrix.md)
- [Engineering Standards](docs/harness/engineering-standards.md)
- [Development Ledger](docs/development/LEDGER.md)
- [Java Governance Integration Spec](integrations/java-governance/README.md)

## License

MIT — see [LICENSE](LICENSE) and [NOTICE](NOTICE).
