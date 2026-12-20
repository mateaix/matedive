# AGENTS.md — MateDive Engineering Guide

This file defines non-negotiable engineering rules for all coding and review agents working on MateDive.

## 1. Project Invariants

- **Reference Repo Read-Only**: Never modify `/Users/mate/Codes/Open-Source/ai/freefall`.
- **License**: MIT. Preserve copyright and attribution notices in `LICENSE` and `NOTICE`.
- **Rust Toolchain**: Edition `2024`, Cargo Workspace Resolver `3`, latest stable crate versions.
- **Desktop Stack**: **Tauri 2 (`apps/desktop/src-tauri`) + React 19 + TypeScript + Vite + Tailwind CSS 4**. Do **not** introduce Vue anywhere in this repository.
- **5-Language i18n (`mateone` Standard)**: Support `en` (primary), `zh-CN`, `ja`, `es`, and `ko` across protocol (`dive_protocol::Locale`), desktop UI (`apps/desktop/src/i18n/`), and root READMEs. Maintain 100% key parity across all 5 locale JSON bundles (enforced by Vitest).
- **Zero Fake Implementations**: No stubbed-out "success" paths, no hardcoded demo outputs masquerading as live results, no skipped/falsified tests. Any test not actually executed must never be reported as passing.
- **Local-First & Governance Decoupling**: `v0.1.0` must run completely standalone with zero JVM, external database, or middleware dependencies. Remote governance policies in `dive-governance` are **monotonically tightening only** — they may add deny rules or extra confirmations, and may **never** bypass or weaken `dive-safety`.
- **Fail-Closed Safety & Privacy**: On malformed model/decider output, ambiguous focus, timeout, or secure field detection failure, fail closed (hold frame, deny action, or ask the user). Never log raw typed text, secrets, API keys, or password field contents.

## 2. Crate Dependency Boundaries (Acyclic DAG)

- `dive-protocol` is the leaf shared crate (no dependency on other `dive-*` crates).
- `dive-safety`, `dive-capture`, `dive-vision`, `dive-grounding`, `dive-overlay`, `dive-macos`, `dive-windows`, `dive-linux`, `dive-voice`, `dive-live`, `dive-mcp` depend only on `dive-protocol` (and strictly lower-level peers where documented).
- `dive-action` depends on `dive-protocol`, `dive-capture`, `dive-grounding`.
- `dive-model` depends on `dive-protocol`, `dive-capture`, `dive-safety`.
- `dive-governance` depends on `dive-protocol` and `dive-safety` (to enforce monotonic policy merging).
- `dive-runtime` orchestrates the harness using trait objects (`Backends`, `Provider`, `Decider`, `Governance`) and **must not** directly import `dive-macos`, `dive-windows`, or `dive-linux`.
- `apps/desktop/src-tauri` is the platform host that wires `dive-runtime` and platform crates into Tauri 2 + React.
- Drop Freefall's `pycompat` layer entirely: write native, linear-time Rust parsers, normalizers, and typed `enum Command` ASTs.

## 3. Mandatory Per-Round Loop

1. **Source Analysis** -> verify exact behavior in Freefall reference source before implementing.
2. **Design** -> update architecture docs / ADRs if interfaces change.
3. **Implementation** -> clean, minimal, idiomatic Rust 2024 & React 19 / TypeScript.
4. **Build & Test**:
   - `cd apps/desktop && npm run build`
   - `cargo fmt --all -- --check`
   - `cargo clippy --workspace --all-targets -- -D warnings`
   - `cargo test --workspace`
   - `cargo run -p dive-runtime --bin matedive-cli -- smoke`
5. **Real Verification** -> run real commands/smoke/desktop checks and capture output.
6. **Independent Adversarial Review** -> spawn a separate review agent (never self-approve) to inspect safety, correctness, architecture, and test authenticity.
7. **Fix & Regress** -> fix all P0/P1 findings and re-run affected checks.
8. **Ledger & Commit** -> update `docs/development/LEDGER.md` with exact evidence, then commit cleanly.

## 4. Key Documents

- Architecture & Diagrams: [docs/architecture/overview.md](docs/architecture/overview.md)
- Freefall Parity Matrix: [docs/architecture/freefall-parity-matrix.md](docs/architecture/freefall-parity-matrix.md)
- Harness Engineering Standards: [docs/harness/engineering-standards.md](docs/harness/engineering-standards.md)
- Persistent Multi-Round Ledger: [docs/development/LEDGER.md](docs/development/LEDGER.md)
- Java Governance Integration: [integrations/java-governance/README.md](integrations/java-governance/README.md)
