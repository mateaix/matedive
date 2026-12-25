# MateDive v0.1.0 — System Architecture Overview

## 1. High-Level Execution Plane vs Governance Control Plane

MateDive enforces strict decoupling between the real-time **Rust Execution Plane** (local-first, sub-50ms overhead, zero JVM/DB dependency) and the optional future **Java Enterprise Governance Control Plane** (`MateGovern`, `MateHive`, `MateOne`).

```mermaid
flowchart TD
    UI["Desktop Shell (Tauri 2 + React 19 + TS + Vite)"]
    OVERLAY["Overlay Layer (Per-display NSPanel + React Canvas, SubtitlePlatter, Catmull-Rom)"]
    RUNTIME["dive-runtime (Agent Harness, ContextMemory, Session, 4 Modes, Instant Channel)"]
    PROTO["dive-protocol (Wire v1, Typed Command AST, LineParser, Mapping)"]
    SAFETY["dive-safety (Fail-Closed SafetyGate, Deny, Risk, KillSwitch, Redact)"]
    GOV["dive-governance (SPI Traits + LocalGovernance + Broadcast Bus + Sec-Fetch-Site)"]
    MODEL["dive-model (Provider/Decider Traits, StreamGuard, LocalDecider)"]
    LIVE["dive-live (LiveBackend, Barge-in, Compression/Resumption, PCM16 Resampler)"]
    VOICE["dive-voice (EnergyVAD, SpeechGateVad, Local STT Discovery, EarlyTranscriber, is_stop)"]
    CAP["dive-capture & dive-vision (ChangeGate, FrameRing, Mask, FrameGuard, annotate)"]
    GND["dive-grounding (ElementTableStore, 3-Tier Resolver)"]
    ACT["dive-action (EventPlanner, HeldState, ActionExecutor)"]
    OS["Platform Adapters (dive-macos / dive-windows / dive-linux)"]
    MCP["dive-mcp (9-Tool Registry, Loopback Auth + Sec-Fetch-Site, plugin/matedive-computer-use)"]
    JAVA["Future Java/Spring Boot Plane (MateGovern / MateHive / MateOne)"]

    UI --> RUNTIME
    OVERLAY --> UI
    RUNTIME --> PROTO
    RUNTIME --> SAFETY
    RUNTIME --> GOV
    RUNTIME --> MODEL
    RUNTIME --> LIVE
    RUNTIME --> VOICE
    RUNTIME --> CAP
    RUNTIME --> GND
    RUNTIME --> ACT
    MCP --> RUNTIME
    GOV --> SAFETY
    ACT --> CAP
    ACT --> GND
    MODEL --> SAFETY
    UI --> OS
    OS --> CAP
    OS --> ACT
    JAVA -. "Optional Async SPI / JSON Schema v1 (tighten-only)" .-> GOV
```

## 2. Three Execution Channels

1. **Channel 1 — Local Instant Commands (`dive-runtime::instant`)**:
   Deterministic zero-LLM grammar across 5 languages (`en`, `zh-CN`, `ja`, `es`, `ko`: `open`, `scroll`, `again`, `next/prev tab`, `zoom`, `undo`, `press`, `click`, `type`) with Unicode folding. Routes through `SafetyGate`, `Governance` audit hooks, and `ActionExecutor`. Target overhead: <= 25 ms.
2. **Channel 2 — Live Multimodal Session (`dive-live`)**:
   Always-on full-duplex audio (24 kHz wire / 16 kHz Gemini & Qwen) + adaptive change-gated frames, with `Gemini Live` `contextWindowCompression` + `sessionResumption` long-session keepalive. Forces semantic `@target` / `@tN` resolution via `dive-grounding`, never raw ungrounded coordinates. Supports instant barge-in and spoken stop.
3. **Channel 3 — Complex Task Planner (`dive-runtime::harness`)**:
   Multi-turn streaming vision-action loop: `Provider::stream` -> `StreamGuard` (dedup/reorder/divergence halt) -> `LineParser` -> speculative `SafetyGate::evaluate` -> `Governance::audit` -> `ActionExecutor::execute` -> settle & verification -> repeat/stall guard. Uses KV-cache-friendly append-only `ContextMemory` (hysteresis block compaction) and in-memory closed-loop visual self-check (`dive-capture::annotate` red crosshair + mirrored overlays), paired with `dive-voice` (`SpeechGateVad` + loopback `discover_local_stt`), `dive-overlay` (`SubtitlePlatter` + `smooth_catmull_rom`), loopback `Sec-Fetch-Site` guards, and the packaged [`plugin/matedive-computer-use`](../../plugin/matedive-computer-use/) skill.

## 3. Four Operating Modes

| Mode | Acts on OS? | Acting Lock | Safety Gate | Semantics |
| :--- | :--- | :--- | :--- | :--- |
| `DryRun` | No | No | `live = false` (records would-ask) | Default safe mode in CLI/core; plans and logs commands without posting OS events. |
| `Guide` | Never | No | Enforced (`live = true`) | Only non-mutating verbs (`say`, `done`, `note`, `task`, `wait`, `inspect`, `point`, `draw`). |
| `Background` | Yes (target PID) | Yes | Always enforced | AX-first + `CGEventPostToPid` (with window fields 91/92) without stealing focus or moving real cursor. Blocks global combos. |
| `Drive` | Yes (real HID) | Yes | Always enforced | Default on desktop startup unless restricted by policy (`allow_drive_mode`). Requires explicit consent where gated. Any client refusal halts immediately. Private Drive blocks screenshot combos. |

## 4. Tauri 2 + React + macOS `NSPanel` Overlay Design (R2/R3)

- **Per-Display Non-Activating Panels**: One transparent borderless `NSPanel` per `NSScreen` (`level = screenSaver` for companion/pills, `screenSaver - 1` for annotations), `styleMask = borderless | nonactivatingPanel`, `hidesOnDeactivate = false`, `collectionBehavior = canJoinAllSpaces | stationary | fullScreenAuxiliary | ignoresCycle`.
- **Dynamic Click-Through**: `set_ignore_cursor_events(true)` everywhere except when cursor hovers interactive pills, cards, or 12pt stroked annotation bands.
- **Anti-Self-Approval**: Subclass/filter `sendEvent:` to drop events tagged with `EVENT_TAG`, enforce `500 ms` settle guard in `ConfirmGuard`, and never bind `Return` to Approve.
- **Known macOS Pitfalls to Guard Against**:
  1. **Carbon TIS off main thread** crashes macOS 14+; always cache layout on main thread.
  2. **Missing `CGEvent` fields 91 & 92** on `CGEventPostToPid` silently drops background clicks in AppKit apps.
  3. **ScreenCaptureKit quiet-display stall** on static external monitors; always pair `SCStream` with `SCScreenshotManager` watchdog.
  4. **CoreAudio discrete multi-channel mic** produces silence unless channel 0 is explicitly selected.
  5. **Tauri WebView stealing focus** breaks Background/Guide modes; always use non-activating `NSPanel`.
  6. **Own-process AX scan deadlock**; never scan own PID's AX tree from a background thread while main thread blocks.

## 5. Internationalization (5-Language `mateone` Standard)

MateDive supports the exact 5 locales standardized in `mateone`: `en` (`English`, primary), `zh-CN` (`简体中文`), `ja` (`日本語`), `es` (`Español`), and `ko` (`한국어`).

- Protocol layer: `dive_protocol::Locale` with prefix normalization (`zh`/`ja`/`ko`/`es`/`en`).
- Desktop UI layer: `apps/desktop/src/i18n/` (`translate.ts`, `index.tsx`, `locales/*.json`), `385` keys synced to Rust via `set_locale` and tested for 100% key and `{placeholder}` parity in Vitest.
- Docs: 6 root READMEs (`README.md`, `README.zh-CN.md`, `README.zh-TW.md`, `README.ja.md`, `README.es.md`, `README.ko.md`).

## 6. Signed In-App Auto-Updates (`updater.rs` + `tauri-plugin-updater`)

- **Pinned Ed25519 verification**: `apps/desktop/src-tauri/tauri.conf.json` pins `plugins.updater.pubkey` (matching `~/.tauri/matedive.key.pub`), enables `"requireSignedVersion": true`, queries `https://github.com/mateaix/matedive/releases/latest/download/latest.json`, and configures `"windows": { "installMode": "passive" }`.
- **No direct webview bypass**: `capabilities/default.json` intentionally omits `"updater:default"` so scripts in the webview cannot invoke `plugin:updater|*` directly and bypass Rust guards.
- **Window-restricted, fail-closed install flow**: Both `check_desktop_update` and `install_desktop_update` enforce `require_window(&window, "main")?`. Installs download and cryptographically verify the signed payload **before** acquiring `dive_runtime::BusyGuard` on `agent_busy`, clearing `TalkGuard`, stopping voice/live/overlay confirmations and local MCP/governance servers, and calling `update.install(bytes)`. `run_agent_prompt` fast-fails while `updater_busy` is active.
- **Sanitized output**: Release notes and updater errors are stripped of control, bidi, and invisible Unicode characters (`sanitize_release_notes`, `sanitize_error_text`).

## 7. Desktop identity and intent controls

Approved Dive Core concept 03, native Dock visibility state, sharp SVG/Retina assets,
componentized intent controls, safety precedence, and reproduction instructions:
[Desktop identity and intent controls](desktop-identity-and-controls.md).
