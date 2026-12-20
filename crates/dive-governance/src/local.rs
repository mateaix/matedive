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
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use tokio::io::AsyncWriteExt;
use tokio::sync::broadcast;

pub const MAX_IN_MEMORY_AUDITS: usize = 5_000;
pub const MAX_REMOTE_TASKS: usize = 64;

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

    let policy_id = {
        let base = local.policy_id.split('+').next().unwrap_or(&local.policy_id);
        let base_trunc: String = base.chars().take(60).collect();
        let rem_trunc: String = remote.policy_id.chars().take(60).collect();
        format!("{base_trunc}+{rem_trunc}")
    };

    PolicyBundle {
        policy_id,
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
    remote_tasks: Mutex<VecDeque<RemoteTaskEnvelope>>,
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
            remote_tasks: Mutex::new(VecDeque::new()),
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

    /// Clears all queued remote control-plane tasks (called on emergency stop).
    pub fn clear_queued_tasks(&self) {
        self.remote_tasks.lock().clear();
    }

    /// Enqueues a remote control-plane task into a bounded FIFO queue.
    pub fn enqueue_task(&self, task: RemoteTaskEnvelope) -> Result<(), GovernanceError> {
        if task.task_id.trim().is_empty()
            || task.task_id.len() > 128
            || task.issuer.trim().is_empty()
            || task.issuer.len() > 128
            || task.correlation_id.as_ref().is_some_and(|c| c.len() > 128)
            || task.prompt.trim().is_empty()
            || task.prompt.len() > 8_192
        {
            return Err(GovernanceError::PolicyDenied("invalid remote task envelope".to_string()));
        }
        let mut q = self.remote_tasks.lock();
        if q.len() >= MAX_REMOTE_TASKS {
            return Err(GovernanceError::PolicyDenied("remote task queue full".to_string()));
        }
        q.push_back(task.clone());
        self.bus.publish(GovernanceEvent::RemoteTaskReceived(task));
        Ok(())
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
            || remote.policy_id.len() > 128
            || remote.version < 1
            || remote.max_actions_per_minute < 1
            || remote.extra_deny_substrings.len() > 256
            || remote.extra_deny_substrings.iter().any(|s| s.len() > 256)
            || remote
                .allowed_providers
                .as_ref()
                .is_some_and(|ps| ps.len() > 64 || ps.iter().any(|p| p.len() > 128))
        {
            return Err(GovernanceError::PolicyDenied(
                "invalid remote policy bundle metadata".to_string(),
            ));
        }
        let merged = {
            let mut p = self.policy.lock();
            let next = merge_policy(&p, &remote);
            if next.extra_deny_substrings.len() > 512 {
                return Err(GovernanceError::PolicyDenied(
                    "merged deny substring limit exceeded".to_string(),
                ));
            }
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
        self.remote_tasks.lock().pop_front()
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
        {
            let mut events = self.events.lock();
            if events.len() >= MAX_IN_MEMORY_AUDITS {
                let drop_n = events.len() + 1 - MAX_IN_MEMORY_AUDITS;
                events.drain(..drop_n);
            }
            events.push(event.clone());
        }
        self.bus.publish(GovernanceEvent::AuditRecorded(event.clone()));
        if let Some(path) = &self.audit_path {
            if let Some(parent) = path.parent()
                && !parent.as_os_str().is_empty()
            {
                #[cfg(unix)]
                if let Ok(meta) = tokio::fs::symlink_metadata(parent).await
                    && (meta.file_type().is_symlink() || !meta.is_dir())
                {
                    return Err(GovernanceError::AuditError(
                        "refusing to use symlink or non-directory audit log parent".to_string(),
                    ));
                }
                tokio::fs::create_dir_all(parent)
                    .await
                    .map_err(|e| GovernanceError::AuditError(e.to_string()))?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let meta = tokio::fs::symlink_metadata(parent)
                        .await
                        .map_err(|e| GovernanceError::AuditError(e.to_string()))?;
                    if meta.file_type().is_symlink() || !meta.is_dir() {
                        return Err(GovernanceError::AuditError(
                            "refusing to use symlink or non-directory audit log parent".to_string(),
                        ));
                    }
                    let mode = meta.permissions().mode() & 0o777;
                    if mode != 0o700 {
                        tokio::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))
                            .await
                            .map_err(|e| GovernanceError::AuditError(e.to_string()))?;
                    }
                }
            }
            #[cfg(unix)]
            if let Ok(meta) = tokio::fs::symlink_metadata(path).await
                && (meta.file_type().is_symlink() || !meta.file_type().is_file())
            {
                return Err(GovernanceError::AuditError(
                    "refusing to append audit log to symlink or non-regular file".to_string(),
                ));
            }
            let mut line = serde_json::to_string(&event)
                .map_err(|e| GovernanceError::AuditError(e.to_string()))?;
            line.push('\n');
            let mut opts = tokio::fs::OpenOptions::new();
            opts.create(true).append(true);
            #[cfg(unix)]
            {
                opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
            }
            let mut f =
                opts.open(path).await.map_err(|e| GovernanceError::AuditError(e.to_string()))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let meta =
                    f.metadata().await.map_err(|e| GovernanceError::AuditError(e.to_string()))?;
                if !meta.file_type().is_file() {
                    return Err(GovernanceError::AuditError(
                        "refusing to append audit log to non-regular file".to_string(),
                    ));
                }
                if meta.permissions().mode() & 0o777 != 0o600 {
                    f.set_permissions(std::fs::Permissions::from_mode(0o600))
                        .await
                        .map_err(|e| GovernanceError::AuditError(e.to_string()))?;
                }
            }
            f.write_all(line.as_bytes())
                .await
                .map_err(|e| GovernanceError::AuditError(e.to_string()))?;
            f.flush().await.map_err(|e| GovernanceError::AuditError(e.to_string()))?;
        }
        Ok(())
    }

    async fn recent(&self, limit: usize) -> Vec<AuditEvent> {
        let events = self.events.lock();
        let start = events.len().saturating_sub(limit);
        events[start..].to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn persists_audit_jsonl_with_0600_and_clears_remote_tasks() {
        let dir = std::env::temp_dir().join(format!("matedive-audit-{}", uuid::Uuid::new_v4()));
        let path = dir.join("audit.jsonl");
        let gov = LocalGovernance::new(Some(path.clone()));

        let ev = AuditEvent {
            event_id: "e1".into(),
            timestamp: Utc::now().to_rfc3339(),
            device_id: gov.device_id(),
            subject_id: gov.subject_id(),
            event_type: "command.evaluated".into(),
            mode: Mode::DryRun,
            verdict: crate::types::AuditVerdict::Allow,
            summary: "scroll down".into(),
            correlation_id: None,
        };
        gov.record(ev).await.unwrap();
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains("\"scroll down\""));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        gov.enqueue_task(RemoteTaskEnvelope {
            task_id: "t1".into(),
            prompt: "hello".into(),
            requested_mode: Mode::DryRun,
            issuer: "test".into(),
            created_at: Utc::now().to_rfc3339(),
            correlation_id: None,
        })
        .unwrap();
        gov.clear_queued_tasks();
        assert!(gov.next_task().await.is_none());

        // Symlink audit target must fail closed.
        let sym = dir.join("sym.jsonl");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&path, &sym).unwrap();
            let sym_gov = LocalGovernance::new(Some(sym));
            let ev2 = AuditEvent {
                event_id: "e2".into(),
                timestamp: Utc::now().to_rfc3339(),
                device_id: sym_gov.device_id(),
                subject_id: sym_gov.subject_id(),
                event_type: "command.evaluated".into(),
                mode: Mode::DryRun,
                verdict: crate::types::AuditVerdict::Allow,
                summary: "blocked".into(),
                correlation_id: None,
            };
            assert!(sym_gov.record(ev2).await.is_err());
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
