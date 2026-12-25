# Safety & Privacy

Every action — from voice, local instant commands, cloud models, CLIs, or MCP — passes through the same fail-closed `SafetyGate`.

## Fail-closed invariants

- **Deny first, confirm second, allow last** — Malformed model/decider output, ambiguous targets, timeouts, or secure-field detection failures never silently execute.
- **Typed commands only** — No raw shell strings bypass parsing; all channels produce `dive_protocol::Command` AST nodes evaluated by `SafetyGate`.
- **Linear-time deny rules** — Uses Rust `regex` plus deterministic bash/PowerShell de-obfuscation (no backtracking engines) tested against 2,000+ character adversarial payloads.
- **Process identity binding** — Private capture and Background execution bind to `(pid, start_time)`, never PID alone.
- **Safe release guarantee** — On cancel, error, or drop, `HeldState` releases mouse buttons back at the drag origin and releases held keys in reverse order.

## Takeover & emergency stop

- **Unified `InputArbiter`** — Runs across macOS (`CGEventTap`), Windows (`WH_MOUSE_LL`/`WH_KEYBOARD_LL`), and Linux X11 (`XInput2`) with `Standard`, `Sensitive`, and `Assistive` thresholds.
- **Type while working** — `Automatic` mode exempts HUD self-interactions so you can steer live; **`Esc` is never exempted**.
- **Emergency stop (`Esc ×2`)** — Trips `KillSwitch`, clears queued tasks, halts voice/Live immediately, and releases held inputs.

## Privacy & redaction

- **Password masking** — Secure text fields are masked in BGRA buffers before frames leave the device.
- **Zero secret logging** — Errors, logs, and audit events pass through `dive_safety::redact` and strip control/bidi/invisible characters.
- **`keep_local` egress gate** — Blocks all cloud APIs and cloud-backed CLIs (`Codex`, `Claude Code`, `Gemini`).
- **Owner-only storage** — Local settings and rotating audit JSONL files enforce `0o600` file modes (directories `0o700`) with symlink/hardlink rejection.

## Monotonic governance SPI

`v0.1.0` runs 100% standalone with zero JVM or database. Optional enterprise control planes (`MateGovern`, `MateHive`, `MateOne`) connect via `dive-governance` using HMAC-SHA256 + TTL replay protection and **can only tighten rules** — never weaken local safety or bypass user confirmations. Loopback local HTTP servers (`dive-governance` and `dive-mcp`) enforce `Host`, `Origin`, and `Sec-Fetch-Site` cross-site request guards alongside CSPRNG bearer tokens.
