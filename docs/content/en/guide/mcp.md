# MCP & CLI

MateDive ships a strongly typed 9-tool MCP server and a standalone `matedive-cli` binary for offline verification, diagnostics, planning, and editor integration.

## 9-tool MCP server

Disabled by default (local-first). Enable loopback HTTP from **Settings → Local Control Plane** or run `stdio` directly:

- Every tool call routes through the same `SafetyGate` and governance audit hooks as the desktop HUD.
- Loopback HTTP enforces `Host`, `Origin`, and `Sec-Fetch-Site` anti-CSRF / DNS-rebinding guards alongside a CSPRNG bearer token (`>= 32` ASCII characters, constant-time comparison).
- `stdio` transport is cancel-safe and preemptible.

## Connect coding agents

Preview or apply MCP configuration for `claude-code`, `codex`, `opencode`, `cursor`, and `antigravity`:

```bash
# Preview changes without modifying any files
cargo run -p dive-runtime --bin matedive-cli -- connect cursor --dry-run --json

# Other supported targets: claude-code | codex | opencode | cursor | antigravity
cargo run -p dive-runtime --bin matedive-cli -- connect codex --dry-run

# Or use the packaged plugin & SKILL.md wrapper
./plugin/matedive-computer-use/install_plugin.sh codex --dry-run
```

File writes use `toml_edit` for TOML configs, symlink and `O_NOFOLLOW` guards, and atomic replacement.

## Essential CLI commands

```bash
# Offline end-to-end smoke check
cargo run -p dive-runtime --bin matedive-cli -- smoke

# Redacted self-diagnostics (text or JSON)
cargo run -p dive-runtime --bin matedive-cli -- doctor
cargo run -p dive-runtime --bin matedive-cli -- doctor --json

# Single offline plan preview with fake model (also available: replay, mcp)
cargo run -p dive-runtime --bin matedive-cli -- plan --prompt "open Calculator" --fake
```
