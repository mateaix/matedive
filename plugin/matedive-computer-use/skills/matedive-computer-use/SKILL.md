---
name: matedive-computer-use
description: Operate macOS, Windows 10/11, or Linux X11 via the MateDive Rust MCP server — observe sanitized screen state, run safety-gated desktop actions, locate UI elements via Accessibility/UIA/AT-SPI2, draw overlay highlights, manage tasks, and stop instantly.
---

# MateDive Computer Use

Use the `matedive` MCP server to inspect and operate desktop apps through MateDive's **fail-closed `SafetyGate`**. Every call is audited, password fields are masked before leaving capture buffers, and `Esc ×2` stops all activity immediately.

## Available MCP Tools (9)

- **`matedive_observe`**: Return the latest screen frame metadata and session state (secure fields excluded). Always observe before acting.
- **`matedive_run_task`**: Start a tracked task (`prompt`); instant commands execute through `SafetyGate`.
- **`matedive_task_status`**: Query status and outcome of a tracked task (`task_id`).
- **`matedive_tasks`**: List all tracked tasks in the current session.
- **`matedive_act`**: Parse and execute validated command lines (`lines`) strictly through `SafetyGate`. Returns `allow`, `needs_confirm`, or `deny`.
- **`matedive_point`**: Point to coordinates (`x`, `y`, optional `element`) via the overlay indicator (subject to `SafetyGate`).
- **`matedive_decide`**: Evaluate decision questions (`text`, `questions`) using the configured Decider (egress-checked).
- **`matedive_stop`**: Emergency stop active tasks, trigger kill switch, and release held inputs.
- **`matedive_set_mode`**: Switch operating mode (`dry-run`, `guide`, `background`, `drive`) while idle (subject to Drive consent and policy).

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
3. **Prefer semantic grounding**: Use `@"label"` / `#N` inside `matedive_act` or `element` in `matedive_point` when available instead of guessing pixel coordinates.
4. **Local-first**: Loopback HTTP MCP requires a `>= 32`-char CSPRNG Bearer token and enforces `Host`, `Origin`, and `Sec-Fetch-Site` guards. Prefer `stdio` for local coding agents.

## Platform Permissions

- **macOS**: Grant **Screen Recording**, **Accessibility**, and **Input Monitoring** in *System Settings → Privacy & Security*.
- **Windows 10/11**: Works with GDI / `SendInput` / UIA (strict UIPI gate blocks elevated windows unless consented).
- **Linux (X11)**: Uses X11/XTest, `XInput2`, and AT-SPI2. Wayland input remains fail-closed pending portal consent.
