# Architecture

MateDive keeps the real-time Rust execution path fast and standalone. Models, CLIs, and enterprise governance plug in from the side as optional capabilities.

![MateDive four-layer architecture](../../../public/diagrams/architecture.png)

## Four layers

1. **User Intent** — Floating pill HUD, global shortcuts, voice, Live audio, non-focus-stealing bottom `SubtitlePlatter`, centripetal Catmull-Rom overlay smoothing (`dive-overlay`), or MCP tool calls.
2. **MateDive Runtime** — Mode enforcement, 3 execution channels, streaming harness, session state, and `HeldJournal` crash recovery.
3. **Safety & Native Execution** — Fail-closed `SafetyGate`, unified `InputArbiter`, password masking, and pure-Rust OS adapters (`dive-macos`, `dive-windows`, `dive-linux`).
4. **Desktop Apps** — Real native windows controlled via Accessibility / UIA / AT-SPI2 or physical HID events.

## Execution loop

![MateDive execution loop: Observe, Understand, Act, Verify](../../../public/diagrams/execution-flow.png)

Every step follows **Observe → Understand → Act → Verify**, with safety gates and takeover checks wrapping every mutating action.

## Three execution channels

1. **Channel 1 — Local Instant Commands (`dive-runtime::instant`)**: Deterministic zero-LLM grammar across 5 languages (`en`, `zh-CN`, `ja`, `es`, `ko`) with Unicode folding. Targets `<= 25ms` p50.
2. **Channel 2 — Live Multimodal Session (`dive-live`)**: Full-duplex `OpenAI Realtime` and `Gemini Live` with adaptive delta-box frames, instant barge-in, long-session keepalive (`contextWindowCompression` + `sessionResumption`), and 9 safety-gated tools.
3. **Channel 3 — Streaming Agent Harness (`dive-runtime::harness`)**: Multi-turn vision-action loop with `StreamGuard`, speculative execution, `SteeringQueue`, `RepeatGuard`, `ProgressGuard`, `BudgetGuard`, KV-cache-friendly append-only `ContextMemory` (hysteresis block compaction), and in-memory closed-loop visual self-check (`dive-capture::annotate` red crosshair + mirrored overlays).

## Platform support matrix

| Platform | Status | Backend & verification |
| :--- | :--- | :--- |
| **macOS** | **Available** | `Quartz`, `SCStream`, Accessibility, transparent `NSWindow`. Verified locally and in CI (`macos-latest`); notarized `v0.1.0` `.dmg`. |
| **Windows** | **Experimental** | `windows-sys` GDI, `SendInput`, strict UIPI gate, hooks, `windows 0.62` UIA. Green in CI (`windows-latest`); `v0.1.0` `.exe`/`.msi`. |
| **Linux (X11)** | **Experimental** | `x11rb` X11/XTest, `XInput2`, `zbus` AT-SPI2. Green in CI (`ubuntu-24.04`, incl. Xvfb live X11 E2E); `v0.1.0` `.AppImage`/`.deb`. |
| **Linux (Wayland)** | **Capture-only / Planned** | `grim` screen capture works. Input stays fail-closed pending RemoteDesktop/EIS portal consent. |

The full 16-crate acyclic DAG is documented in `docs/architecture/overview.md` in the repository.
