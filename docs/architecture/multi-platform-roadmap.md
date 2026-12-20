# Multi-Platform Architecture Roadmap (R40–R45)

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
| **R46** | Desktop Wrap-Up & 5-Locale i18n | `lib.rs` OS-gated `windows_backends()`/`linux_backends()`, `HeldJournal` startup attach & stale sweep, `get_platform_capabilities` IPC, `FloatingAssistant.tsx` wiring, **7 `readiness.cap.*` keys × 5 locales** (`191` keys total) | Complete across desktop host, UI, and 5-language i18n. *(Only v0.2 live Win32/UIA/WGC & Linux `zbus`/`x11rb`/`reis` OS bindings remain.)* |

## 3. Completion Status (R40–R46)

- **R40 (`0a7b457`)**: Done & pushed.
- **R41 (`ab2b762`)**: Done & pushed.
- **R42 (`4a4ef49`)**: Done & pushed.
- **R43 (`ddf3ece`)**: Done & pushed.
- **R44 (`836d09d`)**: Done & pushed.
- **R45 (`bb0d521`)**: Done & pushed.
- **R46**: Complete & verified (all R40–R46 foundation & desktop wiring closed).

## 4. Verification Discipline

- Pure decision logic is isolated from OS syscalls so **macOS CI** executes Windows and Linux state-machine unit tests directly via `cargo test --workspace`.
- Unimplemented live OS hooks on non-matching platforms always fail closed with explicit `Err(...)` messages — never stubbed `Ok(...)` success paths.
- Every round runs `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `matedive-cli smoke`, independent adversarial review, `LEDGER.md` update, and immediate `git commit` + `git push origin main`.
