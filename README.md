<p align="center">
  <img src="assets/brand/matedive-logo.svg" alt="MateDive" width="316" height="76" />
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
  <strong>Pure Rust, zero Python/JVM.</strong> Instant local commands (<code>&lt;= 25ms</code> p50 target).<br />
  Reuse your logged-in <strong>Claude Code</strong>, <strong>Codex</strong>, or <strong>Gemini CLI</strong> — no extra API key required.<br />
  Or go 100% offline with <strong>Ollama</strong> / <strong>LM Studio</strong>.
</p>

<p align="center">
  <a href="https://github.com/mateaix/matedive/releases/download/v0.1.0/MateDive_0.1.0_aarch64.dmg"><strong>Download for macOS (DMG)</strong></a> ·
  <a href="https://github.com/mateaix/matedive/releases/tag/v0.1.0">Windows &amp; Linux</a> ·
  <a href="#quick-start">Quick Start</a> ·
  <a href="#architecture">Architecture</a> ·
  <a href="#safety--control">Safety</a> ·
  <a href="#license">MIT License</a>
</p>

```bash
curl -fsSL https://raw.githubusercontent.com/mateaix/matedive/main/scripts/install.sh | sh
```

<p align="center">
  <sub>Developer ID signed &amp; notarized (macOS arm64) · Verified against <a href="https://github.com/mateaix/matedive/releases/download/v0.1.0/SHA256SUMS"><code>SHA256SUMS</code></a> · No <code>sudo</code> · Password managers masked before capture · Move mouse or <code>Esc ×2</code> to take over</sub>
</p>

---

## Product Preview

<p align="center">
  <img src="assets/demo/matedive-demo.gif" alt="MateDive 16s real macOS showcase with Codex CLI: multi-turn Transformer paper Figure 1 pointing and Encoder-Decoder circling, 2048 gameplay, bicycle-riding bird sketch, and instant click takeover" width="720" />
</p>

<p align="center">
  <sub>16-second highlight cut from real macOS recordings of MateDive + Codex CLI (idle model waits trimmed). Four live tasks: 3-turn reading of <em>Attention Is All You Need</em> (framing Figure 1, pointing &amp; boxing the architecture diagram, clearing &amp; circling the Encoder-Decoder paragraph), strategic 2048 gameplay, a 7-turn bicycle-riding bird sketch, and instant pause when you click. <a href="docs/public/media/matedive-demo.mp4">Watch the full 66s 720p MP4</a> (embedded natively in the <a href="docs/README.md">online docs site</a>).</sub>
</p>

<details>
<summary>Static desktop UI screenshot</summary>
<p align="center">
  <img src="assets/screenshots/workspace-hud.png" alt="MateDive floating pill and Workspace deck" width="520" />
</p>
<p align="center">
  <sub>Real capture of the built desktop frontend (browser preview without an attached Tauri host).</sub>
</p>
</details>

---

## Why MateDive

**Native speed, nothing extra.**
The execution path runs in Rust with zero JVM and zero external database. Everyday commands like `open`, `scroll`, `zoom`, and `undo` skip the model and target `<= 25ms` p50.

**Works with what you already have.**
Reuse installed `Codex CLI`, `Claude Code CLI`, or `Gemini CLI` logins inside isolated read-only temp sandboxes. Prefer fully local models? Connect `Ollama`, `LM Studio`, or `vLLM`. Or bring an API key for one of 11 cloud presets.

**Present when you ask. Quiet when you don't.**
A compact floating pill stays near the edge of your screen until needed, paired with click-through overlays, an independent AI cursor, and a drag-to-grant permission dock.

**Control is built in, not bolted on.**
Move your mouse or type, and MateDive pauses immediately. Press `Esc ×2` to stop everything. Password fields are masked before frames leave your machine.

---

## How It Works

MateDive runs a continuous, safety-gated loop: observe the screen and UI tree, choose the fastest valid path (local instant command or model/CLI), perform native OS actions, and verify the result on screen before finishing.

<p align="center">
  <img src="assets/diagrams/execution-flow.png" alt="MateDive execution loop: Observe, Understand, Act, Verify" width="100%" />
</p>

<p align="center">
  <sub>Editable source: <a href="assets/diagrams/execution-flow.svg">assets/diagrams/execution-flow.svg</a></sub>
</p>

### Four Operating Modes

| Mode | Acts on OS | Best for |
| :--- | :--- | :--- |
| **Dry-run** | No | Previewing plans and safety decisions without touching your desktop. |
| **Guide** | Never | Pointing, highlighting, and explaining what to click next. |
| **Background** | Target app | Acting through Accessibility and targeted events without stealing focus. |
| **Drive** | Real mouse & keyboard | Full desktop execution under safety gates. Default on desktop startup unless restricted by policy. |

---

## Key Features

- **Floating Pill & Overlay** — Minimal workspace deck, independent AI cursor with centripetal Catmull-Rom smooth trail/ink, non-focus-stealing bottom `SubtitlePlatter` (double-pass redacted & anti-phishing guarded), screen highlights, and a step-by-step `PermissionDock` for macOS privacy permissions.
- **Three Execution Channels** — Deterministic local commands in 5 languages (`<= 25ms` p50 target), live voice and vision sessions (`OpenAI Realtime` / `Gemini Live` with `contextWindowCompression` + `sessionResumption` keepalive), pure-Rust `SpeechGateVad` + loopback local STT auto-discovery, and a multi-turn streaming planner with KV-cache-friendly append-only `ContextMemory` (hysteresis block compaction), in-memory closed-loop visual self-check (red crosshair + mirrored overlays), and live `Type while working` HUD steering (`Automatic` / `Pause`; `Esc` always stops).
- **Bring Any Model or CLI** — Auto-detects local CLIs and local model engines, supports 17 built-in presets, global model speed & cursor settle presets, 1-click task memory reset, session spend limits, and secret-free JSON export/import.
- **Five-Language Desktop UI** — Ships in `en`, `zh-CN`, `ja`, `es`, and `ko` (385 keys kept in parity).
- **Signed Auto-Updates** — Built-in `tauri-plugin-updater` checks `latest.json` silently after startup or from **Settings → Software updates** and the tray menu, verifying Ed25519 signatures and `requireSignedVersion` before installing.
- **MCP Ready** — Built-in 9-tool MCP server (loopback HTTP and cancel-safe, preemptible `stdio`) with one-command setup for `claude-code`, `codex`, `opencode`, `cursor`, and `antigravity`, plus the packaged [`plugin/matedive-computer-use`](plugin/matedive-computer-use/) (`SKILL.md` + `install_plugin.sh`).

---

## Architecture

Four clean layers keep real-time desktop control fast and standalone. Models, CLIs, and enterprise governance plug in from the side as optional capabilities.

<p align="center">
  <img src="assets/diagrams/architecture.png" alt="MateDive four-layer architecture" width="100%" />
</p>

<p align="center">
  <sub>Editable source: <a href="assets/diagrams/architecture.svg">assets/diagrams/architecture.svg</a> · Detailed 16-crate dependency graph: <a href="docs/architecture/overview.md">docs/architecture/overview.md</a></sub>
</p>

---

## Safety & Control

Every action — whether from voice, a local command, a cloud model, a CLI, or MCP — passes through the same fail-closed safety gate.

- **Instant takeover** — Unified cross-platform `InputArbiter` with configurable sensitivity (`Standard` / `Sensitive` / `Assistive`) and `Type while working` HUD steering (`Esc` is never exempted).
- **Emergency stop** — Double-tap `Esc` to halt all actions and release held keys or mouse buttons.
- **Privacy by default** — Password fields are masked before screenshots leave the device. Turning on `keep_local` blocks all cloud egress, including cloud-backed CLIs.
- **Isolated CLI execution** — `Codex`, `Claude Code`, and `Gemini` CLIs run in fresh `0o700` read-only / tool-disabled temp directories with `0o600` JPEGs removed on exit.
- **Signed software updates** — Pinned Ed25519 public key with `requireSignedVersion: true`. Downloads and verifies updates before locking active tasks or stopping local services. Official macOS builds are Developer ID signed, Apple notarized, and stapled.
- **Local-only governance by default** — Audit logs write to rotating `0o600` local JSONL files. Loopback HTTP endpoints (`dive-governance` and `dive-mcp`) enforce `Host`, `Origin`, and `Sec-Fetch-Site` cross-site request guards alongside CSPRNG bearer tokens and HMAC-SHA256 + TTL replay protection. Optional Java/Spring Boot control planes (`MateGovern`, `MateHive`, `MateOne`) communicate over a decoupled SPI that can only tighten rules — never weaken local safety.

---

## Quick Start

### Install v0.1.0

Download prebuilt installers from the [v0.1.0 GitHub Release](https://github.com/mateaix/matedive/releases/tag/v0.1.0) and verify checksums against `SHA256SUMS`:

| Platform | Installer | Notes |
| :--- | :--- | :--- |
| **macOS (Apple Silicon)** | `MateDive_0.1.0_aarch64.dmg` | Developer ID signed, Apple notarized & stapled; in-app updates via `.app.tar.gz`. |
| **Windows (x64)** | `MateDive_0.1.0_x64-setup.exe` / `MateDive_0.1.0_x64_en-US.msi` | NSIS supports passive signed auto-updates; MSI for enterprise rollout. |
| **Linux (x86_64)** | `MateDive_0.1.0_amd64.AppImage` / `MateDive_0.1.0_amd64.deb` | AppImage supports signed auto-updates; `.deb` for Debian/Ubuntu. |

Installed builds check [`latest.json`](https://github.com/mateaix/matedive/releases/latest/download/latest.json) automatically, or manually from **Settings → Software updates** and the tray menu.

### Build from Source

#### Prerequisites

- **Rust** `1.95+` stable toolchain (Edition `2024`, Cargo Resolver `3`)
- **Node.js** `20+` and `npm`
- **macOS 14+** for the runtime-verified desktop app (see [Platform Support](#platform-support) for Windows & Linux)

#### Run & Build

```bash
# Verify frontend, formatting, lints, tests, schemas, CLI smoke/doctor, and cross-checks
./scripts/verify.sh

# Run the desktop app in development
cd apps/desktop && npm install && npx tauri dev

# Build macOS desktop bundles (.app and .dmg)
cd apps/desktop && npx tauri build --bundles app,dmg
```

### First Launch & macOS Permissions

On macOS, open **Workspace → Readiness & Privacy** and click any missing permission to open the drag-to-grant `PermissionDock`:

1. **Screen Recording** — Required to read the screen *(macOS requires relaunching MateDive after granting; formally signed builds preserve permissions across updates)*.
2. **Accessibility** — Required to inspect UI controls and send actions.
3. **Input Monitoring** — Required to detect `Esc ×2` and physical takeover.
4. **Microphone** *(optional)* — Only needed for voice input.

### Configuration Examples

**Desktop app (recommended):**
Open **Settings → Models**. Detected CLIs (such as `Codex CLI`) or local engines (`Ollama`) appear at the top — click **Enable** to start right away.

**CLI with environment variables:**

```bash
# Local Ollama (OpenAI-compatible)
export MATEDIVE_PROVIDER=openai-compat
export MATEDIVE_BASE_URL=http://127.0.0.1:11434/v1
export MATEDIVE_MODEL=qwen2.5vl:7b

# Or a multimodal CLI
export MATEDIVE_PROVIDER=cli
export MATEDIVE_BASE_URL=cli://codex
export MATEDIVE_MODEL=default

# Run diagnostics, an offline smoke test, or a single plan
cargo run -p dive-runtime --bin matedive-cli -- doctor
cargo run -p dive-runtime --bin matedive-cli -- smoke
cargo run -p dive-runtime --bin matedive-cli -- plan --prompt "open Calculator" --fake

# Preview MCP host integration (claude-code | codex | opencode | cursor | antigravity)
cargo run -p dive-runtime --bin matedive-cli -- connect cursor --dry-run --json
```

---

## Platform Support

| Platform | Status | Notes |
| :--- | :--- | :--- |
| **macOS** | **Available** | Runtime-verified locally and in CI (`Quartz`, `SCStream`, Accessibility, transparent click-through `NSWindow`). Official `v0.1.0` notarized `.dmg` & signed auto-updates. |
| **Windows** | **Experimental** | Pure-Rust backend (`windows-sys` GDI, `SendInput`, UIPI gate, UIA). Built and tested in CI (`windows-latest`); official `v0.1.0` `.exe`/`.msi` & signed auto-updates. |
| **Linux (X11)** | **Experimental** | Pure-Rust backend (`x11rb` X11/XTest, `XInput2`, AT-SPI2). Built and tested in CI (`ubuntu-24.04`, incl. Xvfb live X11 E2E); official `v0.1.0` `.AppImage`/`.deb` & signed auto-updates. |
| **Linux (Wayland)** | **Capture-only / Planned** | Screen capture works via `grim`. Pointer and keyboard injection remain fail-closed pending RemoteDesktop/EIS portal consent. |

---

## Model Integrations

MateDive ships with **17 built-in presets**. Credentials are stored in **macOS Keychain** (private local credential file on Windows and Linux) and are never exported in JSON configs.

| Category | Supported | Details |
| :--- | :--- | :--- |
| **Local CLIs** | `Codex CLI`, `Claude Code CLI`, `Gemini CLI` | Auto-detected; isolated `0o700` read-only / tool-disabled temp sandbox; blocked under `keep_local`. |
| **Local Engines** | `Ollama`, `LM Studio`, `vLLM` | Auto-discovered on localhost; screenshots stay on device. |
| **Cloud APIs** | 11 presets (`OpenAI`, `Anthropic`, `Gemini`, `OpenRouter`, `xAI`, `DeepSeek`, `Bailian`, `Zhipu`, `Moonshot`, `Volcengine`, `SiliconFlow`) | Shared credentials across roles, stratified HTTP/WS probes, speed & resolution tuning. |
| **Live Audio** | `OpenAI Realtime`, `Gemini Live` | Full-duplex voice with `EnergyVAD`, barge-in, and safety-gated tool calls. |

<p align="center">
  <img src="assets/screenshots/settings-models.png" alt="MateDive minimalist model and CLI settings" width="520" />
</p>

<p align="center">
  <sub>Minimalist Settings → Models view (real frontend capture; CLI cloud processing is explicitly disclosed inline).</sub>
</p>

---

## FAQ, Known Limitations & Roadmap

**How do automatic updates work?**
MateDive checks the Ed25519-signed [`latest.json`](https://github.com/mateaix/matedive/releases/latest/download/latest.json) manifest from GitHub Releases silently 6 seconds after startup or manually via **Settings → Software updates** / the tray menu. With `requireSignedVersion: true`, signatures are verified before locking active tasks or stopping services — updates never interrupt a running task.

**Does `keep_local` block `Codex`, `Claude Code`, and `Gemini` CLIs?**
Yes. Those CLIs process screenshots through their cloud services, so `keep_local` blocks them fail-closed. Use `Ollama`, `LM Studio`, or `vLLM` for strictly offline operation.

**Why didn't Screen Recording take effect immediately on macOS?**
macOS requires restarting the app after enabling Screen Recording. Use the **Relaunch** button inside the `PermissionDock`.

**Where are API keys stored?**
In macOS Keychain on macOS, or in a private owner-only file on Windows and Linux. Exported JSON configs never include secrets.

**Why won't MateDive click or type on Wayland?**
Wayland blocks unconsented synthetic input by design. MateDive stays fail-closed until RemoteDesktop/EIS portal support lands.

### Known Limitations

- Wayland input injection is not yet available (capture-only).
- macOS Screen Recording requires an app relaunch after initial authorization.
- Windows and Linux native runtime behavior is verified in CI rather than on macOS development machines.

### Roadmap

- **Wayland input** — RemoteDesktop / EIS portal consent flow.
- **Windows & Linux parity** — Installer polish and live desktop runtime verification across common apps.
- **Native `NSPanel` upgrade** — Full non-activating panel subclassing on macOS for zero focus disturbance.
- **Enterprise governance** — Reference Java/Spring Boot control plane integration for `MateGovern`, `MateHive`, and `MateOne`.

---

## Documentation

- [Online Documentation Site (5 Languages)](docs/README.md)
- [System Architecture & Crate DAG](docs/architecture/overview.md)
- [Signing & Auto-Updates Guide](docs/release/signing-and-auto-updates.md)
- [v0.1.0 Release Notes & Checksums](docs/releases/v0.1.0.md)
- [Multi-Platform Roadmap](docs/architecture/multi-platform-roadmap.md)
- [Freefall Parity Matrix](docs/architecture/freefall-parity-matrix.md)
- [Engineering & Safety Standards](docs/harness/engineering-standards.md)
- [Development Ledger](docs/development/LEDGER.md)
- [Java Governance SPI Specification](integrations/java-governance/README.md)

## Contributing

Contributions are welcome. Keep changes minimal, preserve fail-closed safety invariants, and run `./scripts/verify.sh` before opening a pull request. See [Engineering & Safety Standards](docs/harness/engineering-standards.md) for testing and review expectations.

## License

MIT — see [LICENSE](LICENSE) and [NOTICE](NOTICE).
