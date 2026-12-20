# Java Enterprise Governance Integration Guide

MateDive **v0.1.0** runs completely standalone with zero JVM, external database, or message-broker dependencies. This directory documents the reserved integration seam for future Java/Spring Boot enterprise control planes:

- **MateGovern**: Policy distribution, RBAC/ABAC identity context, approval workflows, centralized audit log ingestion.
- **MateHive**: Fleet device registration, health/heartbeat tracking, remote task dispatch.
- **MateOne**: Unified identity SSO/OIDC portal and organization-level permissions.

## Architectural Principle: Decoupled & Tighten-Only

1. **Non-Blocking Control Plane**: The Rust execution plane (`dive-runtime`) never blocks real-time cursor, capture, or voice loops waiting on enterprise network calls. Audit events flow through an async `GovernanceEventBus` (`tokio::sync::broadcast`) and `AuditSink`.
2. **Monotonic Policy Tightening**: Remote `PolicyBundle` payloads conforming to [`protocols/governance-spi.v1.json`](../../protocols/governance-spi.v1.json) are merged with local defaults via `dive_governance::local::merge_policy`:
   - `allowed_modes` is **intersected** (remote cannot enable a mode disabled locally).
   - `allowed_providers` is **intersected**.
   - `extra_deny_substrings` is **unioned** (remote can only add blocks).
   - `require_confirm_for_all_mutations` is **OR-ed** (`true` wins).
   - `allow_drive_mode` is **AND-ed** (`false` wins).
   - `max_actions_per_minute` takes the **minimum**.
3. **Local Safety Gate Is Supreme**: Remote approvals or tasks **never** bypass `dive-safety` hard-deny rules, local `KillSwitch` (double-Esc), `ActingLock`, or explicit local `drive_consent`.

## SPI Trait Mapping (`crates/dive-governance`)

| Rust Trait | Future Spring Boot Endpoint / Channel |
| :--- | :--- |
| `DeviceRegistry` | `POST /api/v1/devices/register`, heartbeat |
| `IdentityProvider` | OIDC / mTLS identity resolution |
| `PolicyEngine` | `GET /api/v1/policies/effective` (signed bundle) |
| `RemoteTaskIngress` | Pull queue / WebSocket / SSE task stream |
| `ApprovalBroker` | Human-in-the-loop approval ticket webhook |
| `AuditSink` | Async batched `POST /api/v1/audit/events` |
