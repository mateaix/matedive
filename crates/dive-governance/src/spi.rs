use crate::types::{
    ApprovalDecision, ApprovalTicket, AuditEvent, DeviceRegistration, IdentityContext,
    PolicyBundle, RemoteTaskEnvelope,
};
use async_trait::async_trait;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum GovernanceError {
    #[error("governance policy denied operation: {0}")]
    PolicyDenied(String),
    #[error("approval rejected or expired: {0}")]
    ApprovalRejected(String),
    #[error("audit sink error: {0}")]
    AuditError(String),
    #[error("governance transport error: {0}")]
    Transport(String),
}

#[derive(Debug, Clone)]
pub enum GovernanceEvent {
    DeviceRegistered(DeviceRegistration),
    PolicyUpdated(PolicyBundle),
    AuditRecorded(AuditEvent),
    ApprovalRequested(ApprovalTicket),
    ApprovalDecided(ApprovalDecision),
    RemoteTaskReceived(RemoteTaskEnvelope),
}

#[async_trait]
pub trait DeviceRegistry: Send + Sync {
    async fn register(&self, reg: DeviceRegistration) -> Result<(), GovernanceError>;
    async fn current(&self) -> Option<DeviceRegistration>;
}

#[async_trait]
pub trait IdentityProvider: Send + Sync {
    async fn current_identity(&self) -> IdentityContext;
}

#[async_trait]
pub trait PolicyEngine: Send + Sync {
    async fn effective_policy(&self) -> PolicyBundle;
    async fn apply_remote_policy(
        &self,
        remote: PolicyBundle,
    ) -> Result<PolicyBundle, GovernanceError>;
}

#[async_trait]
pub trait RemoteTaskIngress: Send + Sync {
    async fn next_task(&self) -> Option<RemoteTaskEnvelope>;
}

#[async_trait]
pub trait ApprovalBroker: Send + Sync {
    async fn request_approval(
        &self,
        ticket: ApprovalTicket,
    ) -> Result<ApprovalDecision, GovernanceError>;
}

#[async_trait]
pub trait AuditSink: Send + Sync {
    async fn record(&self, event: AuditEvent) -> Result<(), GovernanceError>;
    async fn recent(&self, limit: usize) -> Vec<AuditEvent>;
}
