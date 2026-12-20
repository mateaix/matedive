//! Decoupled enterprise governance SPI traits, event bus, and local-first default.
//!
//! v0.1.0 requires zero JVM, database, or middleware dependencies. Remote policies
//! merged into `LocalGovernance` are strictly **monotonically tightening only** and
//! can never weaken or bypass `dive-safety`.

pub mod local;
pub mod server;
pub mod spi;
pub mod types;

pub use local::{
    GovernanceEventBus, LocalGovernance, MAX_IN_MEMORY_AUDITS, MAX_REMOTE_TASKS, merge_policy,
};
pub use server::{
    GovernanceServerConfig, HMAC_REPLAY_WINDOW_SECS, MAX_GOV_BODY_BYTES, build_governance_router,
    compute_hmac_signature, spawn_governance_http, verify_hmac_signature,
};
pub use spi::{
    ApprovalBroker, AuditSink, DeviceRegistry, GovernanceError, GovernanceEvent, IdentityProvider,
    PolicyEngine, RemoteTaskIngress,
};
pub use types::{
    ApprovalDecision, ApprovalTicket, AuditEvent, AuditVerdict, DeviceRegistration,
    IdentityContext, IdentitySource, PolicyBundle, RemoteTaskEnvelope,
};
