# Multi-Platform Architecture Roadmap (R40–R52)

Clean-room MIT multi-platform hardening roadmap informed by an architectural comparison against Vercel Labs' `agent-desktop` (Apache-2.0, read-only reference) and Freefall (MIT, read-only reference).

> **Licensing & Clean-Room Invariant**: Zero code is copied from `agent-desktop` (Apache-2.0). Both `/Users/mate/Codes/Open-Source/ai/freefall` and `/Users/mate/Codes/Open-Source/ai/agent-desktop` remain strictly read-only. Every primitive below is designed and implemented independently in MateDive under the MIT License.

## 1. Crate DAG Placement

MateDive preserves its strict acyclic DAG across all platforms:

- `dive-protocol` (leaf): zero `dive-*` dependencies.
- `dive-safety`: hosts cross-platform `private_fs` (depends only on `dive-protocol` + `std`/`libc`).
- `dive-action`: hosts `PlatformCapabilities`, `DeliveryPhase`, `DeliveryOutcome`, `judge_text_write_effect`, and `InputBackend::physical_pointer_refusal` (among `dive-*` crates, depends ONLY on `dive-protocol`, `dive-capture`, `dive-grounding`, plus utility crates `bytes`, `parking_lot`, `serde`).
- `dive-runtime`: hosts `HeldJournal` (depends on `dive-action` + `dive-safety::private_fs`) and enforces pre-flight capability refusals; **never** imports `dive-macos`, `dive-windows`, or `dive-linux`.
- `dive-macos` / `dive-windows` / `dive-linux`: platform adapters depending on `dive-protocol`, `dive-capture`, `dive-action`, `dive-safety` (and `dive-grounding` / `dive-vision` where implemented).
- `apps/desktop/src-tauri`: platform host wiring the active OS crate via `#[cfg(target_os = ...)]` and surfacing truthful capabilities to React 19 `ReadinessPanel`.

## 2. Architectural Gaps Addressed (R40–R45)

| Round | Focus | Key Primitive / Design | Cross-Platform Payoff |
| :--- | :--- | :--- | :--- |
| **R40** | Core Contracts | `PlatformCapabilities`, `InputBackend::physical_pointer_refusal()`, `DeliveryPhase` (`BeforeSend`/`InFlight`), `DeliveryOutcome`, `judge_text_write_effect` | Zero wasted wait/grounding budget on restricted sessions (e.g. unconsented Wayland); unified secure-safe write verification model across AX/UIA/AT-SPI2. |
| **R41** | Private Storage | `dive-safety::private_fs` (`ensure_private_dir`, `write_atomic_private`, `read_bounded_private`, `should_retry_atomic_replace`, `validate_private_owner`) | Unifies `AppNotesStore`, `RunHistoryStore`, and desktop settings persistence; adds cross-platform retry policy and eliminates Unix-only duplication. |
| **R42** | Crash Recovery & Chromium AX | `dive-runtime::HeldJournal` + `dive-macos` `classify_renderer_ax_activation` | Crash-safe `(pid, start_time_us)` modifier/drag-origin recovery across restarts; handles macOS Chromium `kAXErrorNotImplemented` + readback debounce on `AXEnhancedUserInterface`. |
| **R43** | Windows Readiness | `dive-windows`: full `VK_*` table, UIPI integrity gate (`elevation.rs`), Effective DPI enumeration (`display.rs`), WGC/GDI 200ms fallback planner (`capture.rs`), UIA security/role classifier & `WindowsBackends` | 100% cross-host testable pure state machines ready for Win32/UIA/WGC bindings without touching `dive-runtime`. |
| **R44** | Linux Readiness | `dive-linux`: full X11 keysym + evdev table, `LinuxSessionEnv` (X11/Wayland/Portal consent/compositor grab guard), AT-SPI2 multi-toolkit verifier (GTK4 role-61, Qt `READ_ONLY`, `NoReply` in-flight semantics) & `LinuxBackends` | 100% cross-host testable pure state machines ready for `zbus`/`x11rb`/`reis` bindings without touching `dive-runtime`. |
| **R45** | Desktop Wiring & A11y | `dive-windows`/`dive-linux` target deps in `src-tauri/Cargo.toml`, `storage::held_journal_dir()`, `diagnostics::private_fs_and_delivery`, `PlatformCapabilities` UI helpers + `ReadinessPanel` capability badges, R39 a11y fixes in `HotkeysPanel` & `HistoryAndNotesPanel` | Complete zero-conflict foundation (`bb0d521`). |
| **R46** | Desktop Wrap-Up & 5-Locale i18n | `lib.rs` OS-gated `windows_backends()`/`linux_backends()`, `HeldJournal` startup attach & stale sweep, `get_platform_capabilities` IPC, `FloatingAssistant.tsx` wiring, **7 `readiness.cap.*` keys × 5 locales** (`191` keys total) | Complete across desktop host, UI, and 5-language i18n. |
| **R47** | Runtime Guards & MCP Connect | `recheck_frame_drift` (TOCTOU approval guard), `RepeatGuard`, `ProgressGuard`, `BudgetGuard` (`MATEDIVE_MAX_BUDGET_MICRO_USD`), cancel-safe preemptible `mcp --stdio`, `matedive-cli connect <claude-code\|codex\|opencode\|cursor\|antigravity>` (`toml_edit`, deepest-ancestor symlink & `O_NOFOLLOW` checks) | Fail-closed loop/budget guards across all OS backends plus one-command MCP host onboarding. |
| **R48** | 3-OS CI/Release & Win Capture | `.github/workflows/{ci,release}.yml` (`macos-latest`, `windows-latest`, `ubuntu-24.04`), pure-Rust `windows-sys` GDI capture (`win_capture.rs`, Effective DPI, RAII DCs, `exclude_hwnd_from_capture` wired into `src-tauri`) | Automated 3-OS build/test/bundle pipelines and live Windows screen capture backend. |
| **R49** | Windows Input, UIPI & Hooks | Pure-Rust `win_input.rs` (`SendInput`, `WINDOWS_EVENT_TAG`, strict UIPI `WindowFromPoint` / `UnknownBestEffort` gate, NFKC `ShellExecuteW`, `GlobalSize`-bounded clipboard, `WaitForSingleObject` liveness) and `win_hooks.rs` (`WH_MOUSE_LL`/`WH_KEYBOARD_LL`, 1000ms double-Esc, `catch_unwind`) | Complete Windows physical injection safety and hardware takeover hooks wired into `src-tauri`. |
| **R50** | Windows UIA & Installer Config | Pure-Rust `windows 0.62` STA COM UIA worker (`win_uia.rs`, HiDPI `window_dpi_scale`, `MAX_ELEMENTS = 150`, live drift/read-only/security verification, shared `secure_rects`) and `tauri.conf.json` `bundle.windows` (`downloadBootstrapper`, WiX/NSIS) | Live Windows semantic grounding and capture masking with installer packaging config. |
| **R51** | Linux X11/XI2 & Wayland `grim` | Pure-Rust `x11rb` X11 capture/input/RandR + `XInput2TakeoverMonitor` (`XIQueryVersion(2, 2)`, per-device XTEST `sourceid` filter), `/proc/<pid>/stat` + `btime` probe, and `grim` Wayland capture (`wayland_capture.rs`, fail-closed input) | Live X11 capture/input/takeover wired into `src-tauri` and bounded Wayland capture-only path. |
| **R52** | Linux AT-SPI2, Xvfb CI & Docs | Pure-Rust `zbus 6.8` AT-SPI2 worker (`linux_atspi.rs`, sync worker thread, official `AtspiStateType`/`AtspiRole` constants, `GetConnectionUnixProcessID`, `GetAttributes` password check, live re-verify, `NoReply` `InFlight` semantics), `tests/x11_xvfb.rs` in Ubuntu CI, docs & 5-README sync | Complete 3-OS pure-Rust backend suite; Wayland input remains fail-closed pending Portal/EIS. |

## 3. Completion Status (R40–R52)

- **R40 (`0a7b457`)**: Done & pushed.
- **R41 (`ab2b762`)**: Done & pushed.
- **R42 (`4a4ef49`)**: Done & pushed.
- **R43 (`ddf3ece`)**: Done & pushed.
- **R44 (`836d09d`)**: Done & pushed.
- **R45 (`bb0d521`)**: Done & pushed.
- **R46 (`9c11e4b`)**: Done & pushed.
- **R47 (`8e6f754`)**: Done & pushed.
- **R48 (`deefc65`)**: Done & pushed.
- **R49 (`d28ed44`)**: Done & pushed.
- **R50 (`93b18e7`)**: Done & pushed.
- **R51 (`18f2db5`)**: Done & pushed.
- **R52 (`f653b2b` / `v0.1.0`)**: Done & verified across 3-OS CI (`macos-latest`, `windows-latest`, `ubuntu-24.04` incl. Xvfb live X11 E2E).

## 4. Post-R52 (`v0.1.0` Release & Auto-Updater)

- **Official `v0.1.0` Release (`f653b2b`)**: Native installers built and published via GitHub Actions Release run `51545281434` for macOS (`aarch64` — replaced with locally Developer ID signed, Apple notarized & stapled `.dmg` and `.app.tar.gz`), Windows (`x64` NSIS + MSI), and Linux (`x86_64` AppImage + `.deb`).
- **Signed In-App Auto-Updater**: Integrated `tauri-plugin-updater` `2.14.1` with pinned Ed25519 pubkey, `requireSignedVersion: true`, download-before-teardown safety, and published `latest.json` across `darwin-aarch64`, `windows-x86_64`, and `linux-x86_64`. See [Signing & Auto-Updates](../release/signing-and-auto-updates.md) and [v0.1.0 Release Notes](../releases/v0.1.0.md).
- **CI Fixes**: Resolved Rust `1.100.0` Clippy lints (`as_chunks`, platform-gated imports/fields, `win_input` visibility), Windows LF checkouts (`.gitattributes` + `core.autocrlf false`), platform escape keycode test in `dive-safety`, and Ubuntu 24.04 Xvfb `-noreset` (`xvfb-run -a -s "-screen 0 1280x800x24 -noreset"`).

## 5. Verification Discipline

- **macOS (`aarch64-apple-darwin`)**: live native runtime-verified locally and in CI (`cargo test --workspace`, E2E incl. Cocoa `FixtureApp`, `matedive-cli smoke`/`doctor`, formal Developer ID signing, Apple notarization & Gatekeeper `accepted`).
- **Windows (`x86_64-pc-windows-msvc`) & Linux (`x86_64-unknown-linux-gnu`)**: pure-Rust OS backends are built, linted (`clippy -D warnings`), and tested natively in GitHub Actions 3-OS CI run `51542727627` (`windows-latest`, `ubuntu-24.04` incl. `xvfb-run -a -s "-screen 0 1280x800x24 -noreset" cargo test -p dive-linux --test x11_xvfb`).
- Wayland pointer/keyboard injection remains fail-closed until RemoteDesktop/EIS Portal consent is implemented.
- Every round runs `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `matedive-cli smoke`, independent adversarial review, `LEDGER.md` update, and immediate `git commit` + `git push origin main`.
