# MateDive Protocols

Canonical JSON Schema (Draft 2020-12) definitions shared across Rust crates, the React/Tauri frontend, MCP clients, and future Java/Spring Boot governance services.

- `matedive-protocol.v1.json`: Client <-> Harness wire events, coordinate/AX types, and `>BdI` 13-byte binary media framing (`1=screen_frame`, `2=audio_in`, `3=voice_out`).
- `governance-spi.v1.json`: Enterprise governance control-plane contracts (`DeviceRegistration`, `IdentityContext`, `PolicyBundle`, `RemoteTaskEnvelope`, `ApprovalTicket`, `ApprovalDecision`, `AuditEvent`).

All schemas enforce `"additionalProperties": false` and are verified automatically by Cargo integration tests using `jsonschema`.
