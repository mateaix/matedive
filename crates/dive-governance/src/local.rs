use crate::spi::{
    ApprovalBroker, AuditSink, DeviceRegistry, GovernanceError, GovernanceEvent, IdentityProvider,
    PolicyEngine, RemoteTaskIngress,
};
use crate::types::{
    ApprovalDecision, ApprovalTicket, AuditEvent, DeviceRegistration, IdentityContext,
    IdentitySource, PolicyBundle, RemoteTaskEnvelope,
};
use async_trait::async_trait;
use chrono::Utc;
use dive_protocol::{Mode, Platform};
use dive_safety::GateConfig;
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::path::PathBuf;
use tokio::io::AsyncWriteExt;
use tokio::sync::broadcast;

/// Monotonically merges a remote `PolicyBundle` onto a local baseline.
///
/// Remote governance may **only tighten** rules:
/// - `allowed_modes`: intersected
/// - `allowed_providers`: `None` = unrestricted; `Some([])` = deny all (never resets to allow-all!)
/// - `extra_deny_substrings`: unioned
/// - `require_confirm_for_all_mutations`: OR'd (`true` wins)
/// - `allow_drive_mode`: AND'd (`false` wins)
/// - `max_actions_per_minute`: minimum (clamped to `>= 1`)
pub fn merge_policy(local: &PolicyBundle, remote: &PolicyBundle) -> PolicyBundle {
    let allowed_modes: Vec<Mode> =
        local.allowed_modes.iter().copied().filter(|m| remote.allowed_modes.contains(m)).collect();

    let allowed_providers: Option<Vec<String>> =
        match (&local.allowed_providers, &remote.allowed_providers) {
            (None, None) => None,
            (Some(l), None) => Some(l.clone()),
            (None, Some(r)) => Some(r.clone()),
            (Some(l), Some(r)) => Some(
                l.iter().filter(|p| r.iter().any(|x| x.eq_ignore_ascii_case(p))).cloned().collect(),
            ),
        };

    let mut extra_deny_substrings = local.extra_deny_substrings.clone();
    for item in &remote.extra_deny_substrings {
        if !extra_deny_substrings.iter().any(|x| x.eq_ignore_ascii_case(item)) {
            extra_deny_substrings.push(item.clone());
        }
    }

    PolicyBundle {
        policy_id: format!("{}+{}", local.policy_id, remote.policy_id),
        version: local.version.max(remote.version).max(1),
        allowed_modes,
        allowed_providers,
        extra_deny_substrings,
        require_confirm_for_all_mutations: local.require_confirm_for_all_mutations
            || remote.require_confirm_for_all_mutations,
        allow_drive_mode: local.allow_drive_mode && remote.allow_drive_mode,
        max_actions_per_minute: local
            .max_actions_per_minute
            .max(1)
            .min(remote.max_actions_per_minute.max(1)),
    }
}

/// Converts a `PolicyBundle` into a `dive_safety::GateConfig` (tightening only).
pub fn apply_policy_to_gate(base: &GateConfig, policy: &PolicyBundle) -> GateConfig {
    let mut extra = base.extra_deny_substrings.clone();
    for s in &policy.extra_deny_substrings {
        if !extra.iter().any(|x| x.eq_ignore_ascii_case(s)) {
            extra.push(s.clone());
        }
    }
    GateConfig {
        confirmations_enabled: base.confirmations_enabled
            || policy.require_confirm_for_all_mutations,
        require_confirm_for_all_mutations: base.require_confirm_for_all_mutations
            || policy.require_confirm_for_all_mutations,
        extra_deny_substrings: extra,
        allow_drive_mode: base.allow_drive_mode && policy.allow_drive_mode,
    }
}

/// Broadcast event bus decoupling the execution plane from control-plane observers.
#[derive(Clone)]
pub struct GovernanceEventBus {
    tx: broadcast::Sender<GovernanceEvent>,
}

impl Default for GovernanceEventBus {
    fn default() -> Self {
        Self::new(128)
    }
}

impl GovernanceEventBus {
    pub fn new(capacity: usize) -> Self {
        let (tx, _) = broadcast::channel(capacity);
        Self { tx }
    }

    pub fn publish(&self, event: GovernanceEvent) {
        let _ = self.tx.send(event);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<GovernanceEvent> {
        self.tx.subscribe()
    }
}

/// Default standalone local-first governance implementation (zero JVM / DB deps).
pub struct LocalGovernance {
    device: Mutex<DeviceRegistration>,
    identity: IdentityContext,
    policy: Mutex<PolicyBundle>,
    events: Mutex<Vec<AuditEvent>>,
    audit_path: Option<PathBuf>,
    bus: GovernanceEventBus,
}

impl Default for LocalGovernance {
    fn default() -> Self {
        Self::new(None)
    }
}

impl LocalGovernance {
    pub fn new(audit_path: Option<PathBuf>) -> Self {
        let hostname = std::env::var("HOSTNAME").unwrap_or_else(|_| "local-host".to_string());
        let device = DeviceRegistration {
            device_id: format!("local-{}", uuid::Uuid::new_v4()),
            hostname,
            os: Platform::current(),
            arch: std::env::consts::ARCH.to_string(),
            agent_version: env!("CARGO_PKG_VERSION").to_string(),
            tenant_id: None,
            labels: BTreeMap::new(),
            registered_at: Utc::now().to_rfc3339(),
        };
        let identity = IdentityContext {
            subject_id: "local-user".to_string(),
            display_name: Some("Local User".to_string()),
            tenant_id: None,
            roles: vec!["owner".to_string()],
            authenticated: true,
            source: IdentitySource::Local,
        };
        let policy = PolicyBundle {
            policy_id: "local-default".to_string(),
            version: 1,
            allowed_modes: vec![Mode::DryRun, Mode::Guide, Mode::Background, Mode::Drive],
            allowed_providers: None,
            extra_deny_substrings: Vec::new(),
            require_confirm_for_all_mutations: false,
            allow_drive_mode: true,
            max_actions_per_minute: 120,
        };
        Self {
            device: Mutex::new(device),
            identity,
            policy: Mutex::new(policy),
            events: Mutex::new(Vec::new()),
            audit_path,
            bus: GovernanceEventBus::default(),
        }
    }

    pub fn bus(&self) -> GovernanceEventBus {
        self.bus.clone()
    }

    pub fn device_id(&self) -> String {
        self.device.lock().device_id.clone()
    }

    pub fn subject_id(&self) -> String {
        self.identity.subject_id.clone()
    }
}

#[async_trait]
impl DeviceRegistry for LocalGovernance {
    async fn register(&self, reg: DeviceRegistration) -> Result<(), GovernanceError> {
        *self.device.lock() = reg.clone();
        self.bus.publish(GovernanceEvent::DeviceRegistered(reg));
        Ok(())
    }

    async fn current(&self) -> Option<DeviceRegistration> {
        Some(self.device.lock().clone())
    }
}

#[async_trait]
impl IdentityProvider for LocalGovernance {
    async fn current_identity(&self) -> IdentityContext {
        self.identity.clone()
    }
}

#[async_trait]
impl PolicyEngine for LocalGovernance {
    async fn effective_policy(&self) -> PolicyBundle {
        self.policy.lock().clone()
    }

    async fn apply_remote_policy(
        &self,
        remote: PolicyBundle,
    ) -> Result<PolicyBundle, GovernanceError> {
        if remote.policy_id.trim().is_empty()
            || remote.version < 1
            || remote.max_actions_per_minute < 1
        {
            return Err(GovernanceError::PolicyDenied(
                "invalid remote policy bundle metadata".to_string(),
            ));
        }
        let merged = {
            let mut p = self.policy.lock();
            let next = merge_policy(&p, &remote);
            *p = next.clone();
            next
        };
        self.bus.publish(GovernanceEvent::PolicyUpdated(merged.clone()));
        Ok(merged)
    }
}

#[async_trait]
impl RemoteTaskIngress for LocalGovernance {
    async fn next_task(&self) -> Option<RemoteTaskEnvelope> {
        None
    }
}

#[async_trait]
impl ApprovalBroker for LocalGovernance {
    async fn request_approval(
        &self,
        ticket: ApprovalTicket,
    ) -> Result<ApprovalDecision, GovernanceError> {
        self.bus.publish(GovernanceEvent::ApprovalRequested(ticket.clone()));
        // Fail closed when no interactive local approver is attached.
        let decision = ApprovalDecision {
            ticket_id: ticket.ticket_id,
            approved: false,
            approver: "local-fail-closed".to_string(),
            reason: Some("interactive approval required".to_string()),
            decided_at: Utc::now().to_rfc3339(),
        };
        self.bus.publish(GovernanceEvent::ApprovalDecided(decision.clone()));
        Ok(decision)
    }
}

#[async_trait]
impl AuditSink for LocalGovernance {
    async fn record(&self, event: AuditEvent) -> Result<(), GovernanceError> {
        self.events.lock().push(event.clone());
        self.bus.publish(GovernanceEvent::AuditRecorded(event.clone()));
        if let Some(path) = &self.audit_path {
            if let Some(parent) = path.parent() {
                tokio::fs::create_dir_all(parent)
                    .await
                    .map_err(|e| GovernanceError::AuditError(e.to_string()))?;
            }
            let mut line = serde_json::to_string(&event)
                .map_err(|e| GovernanceError::AuditError(e.to_string()))?;
            line.push('\n');
            let mut f = tokio::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .await
                .map_err(|e| GovernanceError::AuditError(e.to_string()))?;
            f.write_all(line.as_bytes())
                .await
                .map_err(|e| GovernanceError::AuditError(e.to_string()))?;
        }
        Ok(())
    }

    async fn recent(&self, limit: usize) -> Vec<AuditEvent> {
        let events = self.events.lock();
        let start = events.len().saturating_sub(limit);
        events[start..].to_vec()
    }
}
