//! Decoupled enterprise governance SPI traits, event bus, and local-first default.
//!
//! v0.1.0 requires zero JVM, database, or middleware dependencies. Remote policies
//! merged into `LocalGovernance` are strictly **monotonically tightening only** and
//! can never weaken or bypass `dive-safety`.

pub mod local;
pub mod spi;
pub mod types;

pub use local::{GovernanceEventBus, LocalGovernance, merge_policy};
pub use spi::{
    ApprovalBroker, AuditSink, DeviceRegistry, GovernanceError, GovernanceEvent, IdentityProvider,
    PolicyEngine, RemoteTaskIngress,
};
pub use types::{
    ApprovalDecision, ApprovalTicket, AuditEvent, AuditVerdict, DeviceRegistration,
    IdentityContext, IdentitySource, PolicyBundle, RemoteTaskEnvelope,
};
