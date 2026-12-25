# MateDive Docs

A pure Rust desktop agent with zero Python/JVM, local instant commands (`<= 25ms` p50 target), and direct reuse of your existing `Claude Code`, `Codex`, and `Gemini` CLI logins — no extra API key required.

## Start here

- [Install MateDive](install.md) — Download signed `v0.1.0` installers for macOS, Windows, and Linux, or build from source.
- [Permissions & Readiness](permissions.md) — Set up macOS Screen Recording, Accessibility, Input Monitoring, and Microphone via `PermissionDock`.
- [Modes & Controls](../guide/modes.md) — Switch between `Dry-run`, `Guide`, `Background`, and `Drive`, and tune takeover sensitivity.
- [Models, CLIs & Voice](../guide/models.md) — Reuse `Codex`, `Claude Code`, or `Gemini` CLIs, connect local engines, or configure cloud APIs.
- [MCP & CLI](../guide/mcp.md) — Connect editors and agents through the 9-tool MCP server and `matedive-cli`.
- [Architecture](../engineering/architecture.md) — Four-layer overview, three execution channels, and 16-crate acyclic DAG.
- [Safety & Privacy](../engineering/safety.md) — Fail-closed gates, password masking, `keep_local`, and monotonic governance.
- [Signed Auto-Updates](../engineering/updates.md) — Pinned Ed25519 verification, `requireSignedVersion`, and Apple notarization.
- [Changelog](../changelog/index.md) — Per-version release history, verified SHA-256 checksums, notarization IDs, FAQ, and roadmap.
