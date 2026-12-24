# Permissions & Readiness

MateDive asks only for the OS capabilities required to observe the screen, send safe actions, and detect human takeover.

## macOS permissions

Open **Workspace → Readiness & Privacy** and click any missing item to open the drag-to-grant `PermissionDock`:

| Permission | Purpose | Relaunch required? |
| :--- | :--- | :--- |
| **Screen Recording** | Capture frames so MateDive can understand what is on screen. | Yes — click **Relaunch** in `PermissionDock`. |
| **Accessibility** | Inspect UI controls and perform targeted background actions. | No |
| **Input Monitoring** | Detect physical takeover and double-tap `Esc` emergency stop. | Recommended |
| **Microphone** *(optional)* | Voice input and live audio sessions only. | No |

> Because official `v0.1.0` macOS releases are formally Developer ID signed, Apple notarized, and stapled, TCC permissions stay intact across in-app updates.

## Windows & Linux readiness

- **Windows (Experimental)**: Pure-Rust backend (`windows-sys` GDI capture with `WDA_EXCLUDEFROMCAPTURE`, `SendInput`, strict UIPI integrity gate, low-level hooks, and `windows 0.62` STA COM UIA). Built and tested natively in CI (`windows-latest`).
- **Linux X11 (Experimental)**: Pure-Rust backend (`x11rb` X11/RandR/XTest, `XInput2` takeover monitor, and `zbus` AT-SPI2 worker). Built and tested natively in CI (`ubuntu-24.04` including Xvfb live X11 E2E).
- **Linux Wayland (Capture-only)**: Screen capture works through `grim`. Pointer and keyboard injection remain fail-closed until RemoteDesktop/EIS portal consent lands.

## Diagnostics

Run self-checks anytime from the terminal or inside **Settings**:

```bash
cargo run -p dive-runtime --bin matedive-cli -- doctor
cargo run -p dive-runtime --bin matedive-cli -- doctor --json
```

All diagnostic output is redacted and never prints API keys, typed text, or password contents.
