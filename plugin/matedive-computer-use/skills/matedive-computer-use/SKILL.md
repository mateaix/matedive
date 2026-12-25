---
name: matedive-computer-use
description: Operate macOS, Windows 10/11, or Linux X11 via the MateDive Rust MCP server — observe sanitized screen state, run safety-gated desktop actions, locate UI elements via Accessibility/UIA/AT-SPI2, draw overlay highlights, manage tasks, and stop instantly.
---

# MateDive Computer Use

Use the `matedive` MCP server to inspect and operate desktop apps through MateDive's **fail-closed `SafetyGate`**. Every call is audited, password fields are masked before leaving capture buffers, and `Esc ×2` stops all activity immediately.

## Available MCP Tools (9)

- **`matedive_observe`**: Return the current capture metadata, active window identity, mode, and sanitized accessibility element table (secure fields excluded). Always observe before acting.
- **`matedive_act`**: Execute a typed MateDive command line (`click`, `double_click`, `drag`, `scroll`, `type`, `press`, `open`, `wait`) through `SafetyGate`. Returns `allow`, `needs_confirm`, or `deny`.
- **`matedive_find`**: Ground a target UI element by semantic label or ID against the live accessibility tree.
- **`matedive_draw`**: Render non-intrusive transparent screen overlays (`box`, `highlight`, `circle`, `ellipse`, `arrow`, `line`, `step`, `label`, `card`, `clear`). Anti-phishing and link-stripping guards run automatically.
- **`matedive_check`**: Evaluate safety policy / consent state or verify an action without mutating the desktop.
- **`matedive_task`**: Delegate, add, inspect status of, or stop background tasks in the harness task manager.
- **`matedive_point`**: Move the independent MateDive AI cursor indicator to highlight a control without clicking it.
- **`matedive_set_mode`**: Request an operating mode transition (`dry-run`, `guide`, `background`, `drive`). Governance policies can only restrict modes further.
- **`matedive_stop`**: Immediately interrupt active runs, release held inputs, clear overlays, and trip emergency stop.

## Setup

Use `matedive-cli connect` (or run `./install_plugin.sh <host>`) to register `matedive` safely with `toml_edit`, symlink/`O_NOFOLLOW` guards, and atomic writes:

```bash
# Preview without writing
matedive-cli connect codex --dry-run --json

# Supported hosts: claude-code | codex | opencode | cursor | antigravity
matedive-cli connect cursor
```

## Safety Rules

1. **Observe first**: Call `matedive_observe` before issuing pointer or keyboard actions.
2. **Never bypass confirmations**: If a tool returns `needs_confirm` or `deny`, stop and ask the user — never retry disguised variants.
3. **Prefer semantic grounding**: Use `matedive_find` / element references when available instead of guessing pixel coordinates.
4. **Local-first**: Loopback HTTP MCP requires a `>= 32`-char CSPRNG Bearer token and enforces `Host`, `Origin`, and `Sec-Fetch-Site` guards. Prefer `stdio` for local coding agents.

## Platform Permissions

- **macOS**: Grant **Screen Recording**, **Accessibility**, and **Input Monitoring** in *System Settings → Privacy & Security*.
- **Windows 10/11**: Works with GDI / `SendInput` / UIA (strict UIPI gate blocks elevated windows unless consented).
- **Linux (X11)**: Uses X11/XTest, `XInput2`, and AT-SPI2. Wayland input remains fail-closed pending portal consent.
