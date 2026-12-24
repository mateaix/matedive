# MateDive Harness Engineering Standards

## 1. Fail-Closed Safety & Privacy Invariants

1. **Deny First, Confirm Second, Allow Last**: Any malformed decider response, missing answer, NaN/out-of-range score, or ambiguous target must fail closed (`Confirm` or `Deny`, never silent `Allow`).
2. **Typed Commands Only**: All channels (Instant, Live, Planner, MCP) parse into `dive_protocol::command::Command` and pass through the exact same `SafetyGate` before execution.
3. **Linear-Time Regex & Deterministic De-Obfuscation**: Deny rules must use `regex` (guaranteed linear time) plus explicit state-machine normalizers. No backtracking regex engines (`fancy-regex`) in the safety path. Every deny pattern is tested against 2,000+ character adversarial inputs.
4. **Zero Secret Leakage**: Logs, errors, audit events, and UI strings must pass through `dive_safety::redact` before emission. Never log raw typed text, API keys, passwords, or `AXSecureTextField` contents.
5. **Process Identity Binding**: Private capture and Background execution bind to `(pid, start_time)`, never PID alone, and permanently latch `FrameGuard` if PID reuse or foreign frame pixels appear.
6. **Monotonic Governance Policy**: Remote policies from `dive-governance` can only tighten constraints (extra deny patterns, narrower allowed modes/providers, mandatory approvals). They can **never** weaken `dive-safety` or bypass local user confirmation/kill-switch.
7. **Safe Release Guarantee**: On interrupt, cancel, error, or `Drop`, `HeldState` releases mouse buttons back at the drag origin before posting `mouse_up`, then releases held keys in reverse order.
8. **Signed & Fail-Closed Software Updates**: `tauri-plugin-updater` pins the Ed25519 public key and enables `requireSignedVersion: true`. `capabilities/default.json` must omit `updater:default` so webview scripts cannot bypass Rust checks. Updates download and verify signatures **before** atomically locking `agent_busy`, clearing `TalkGuard`, stopping active voice/live/overlay/local-server sessions, and installing. Release notes and updater errors must strip control, bidi, and invisible Unicode characters.

## 2. Testing & Verification Standards

- **100% Offline Deterministic Unit & Integration CI**: No live API keys or network traffic required for `cargo test --workspace`.
- **Schema Parity**: Every wire protocol and governance SPI payload is validated against `protocols/*.v1.json` using `jsonschema`.
- **Adversarial Coverage**: Safety, privacy, homoglyph, invisible Unicode, split-command `TypedLine`, self-spawn flags, and phishing overlay tests are mandatory.
- **No Fake Passes**: Never mark an unexecuted test or unimplemented OS interaction as passing. Document real command outputs and counts in `docs/development/LEDGER.md`.
- **Independent Adversarial Review**: Every round concludes with a separate reviewer agent auditing code, safety invariants, and test authenticity.

## 3. Target Latency Budgets (Aligned to Freefall Benchmarks)

| Metric | Target | Reference (Freefall) |
| :--- | :--- | :--- |
| Instant command overhead (zero-LLM) | `<= 25 ms` p50 | `23 ms` p50 |
| Harness + wire overhead (stub model) | `<= 50 ms` p50 | `45-46 ms` p50 |
| Speculative target feedback overlap | Emit on `safety.started` | `-405 ms` perceived latency |
| Hands-free VAD hangover | `500 ms` | `501-542 ms` p50 |
| Steady-fan noise-escape endpoint | `<= 850 ms` (750ms steady) | `820 ms` p50 (0/30 hangs) |
| Confirmation settle guard | `500 ms` | `500 ms` |
| Kill switch double-Esc window | `1000 ms` | `1000 ms` |
