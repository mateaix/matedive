# `matedive-computer-use` MCP Plugin & Skill

Standard MCP server configuration and `SKILL.md` for connecting coding agents (`claude-code`, `codex`, `opencode`, `cursor`, `antigravity`) to MateDive's 9 safety-gated Computer Use tools.

## Install

```bash
# Preview config changes without writing to disk
./plugin/matedive-computer-use/install_plugin.sh codex --dry-run

# Apply configuration for your agent host
./plugin/matedive-computer-use/install_plugin.sh cursor
```

Supported hosts: `claude-code`, `codex`, `opencode`, `cursor`, `antigravity`.
Pass `--disconnect` to cleanly remove only the `matedive` MCP entry.

## Requirements

- `matedive-cli` available on `PATH` (or built via `cargo build -p dive-runtime --bin matedive-cli --release`), or set `MATEDIVE_CLI=/path/to/matedive-cli`.
- OS permissions granted as described in `skills/matedive-computer-use/SKILL.md`.
