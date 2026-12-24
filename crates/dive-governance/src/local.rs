use crate::spi::{
    ApprovalBroker, AuditSink, DeviceRegistry, GovernanceError, GovernanceEvent, IdentityProvider,
    PolicyEngine, RemoteTaskIngress,
};
use crate::types::{
    ApprovalDecision, ApprovalTicket, AuditEvent, DeviceRegistration, IdentityContext,
    IdentitySource, PolicyBundle, RemoteTaskEnvelope,
};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use dive_protocol::{Mode, Platform};
use dive_safety::GateConfig;
use parking_lot::Mutex;
use std::collections::{BTreeMap, VecDeque};
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use tokio::sync::broadcast;

pub const MAX_IN_MEMORY_AUDITS: usize = 5_000;
pub const MAX_REMOTE_TASKS: usize = 64;
pub const MAX_REMOTE_TASK_TTL_SECS: i64 = 86_400;
pub const DEFAULT_MAX_AUDIT_BYTES: u64 = 5 * 1024 * 1024;

fn parse_rfc3339_strict(raw: &str, field: &str) -> Result<DateTime<Utc>, GovernanceError> {
    if raw.is_empty()
        || raw.len() > 64
        || raw.trim() != raw
        || raw.chars().any(char::is_control)
        || raw.len() < 20
        || !matches!(raw.as_bytes().get(10), Some(b'T' | b't'))
        || (raw.as_bytes().get(16) == Some(&b':') && raw.as_bytes().get(17..19) == Some(b"60"))
    {
        return Err(GovernanceError::PolicyDenied(format!("invalid remote task {field}")));
    }
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|_| GovernanceError::PolicyDenied(format!("invalid remote task {field}")))
}

/// Returns `true` when `task.expires_at` is present and either malformed or `<= now`.
pub fn is_task_expired(task: &RemoteTaskEnvelope, now: DateTime<Utc>) -> bool {
    match task.expires_at.as_deref() {
        None => false,
        Some(raw) => !parse_rfc3339_strict(raw, "expires_at").is_ok_and(|exp| exp > now),
    }
}

fn rotated_audit_path(path: &Path) -> Result<PathBuf, GovernanceError> {
    let file_name = path.file_name().filter(|n| !n.is_empty()).ok_or_else(|| {
        GovernanceError::AuditError("audit log path missing filename".to_string())
    })?;
    let mut name: OsString = file_name.to_os_string();
    name.push(".1");
    if name.len() > 255 {
        return Err(GovernanceError::AuditError(
            "rotated audit log filename exceeds platform limit".to_string(),
        ));
    }
    Ok(match path.parent() {
        Some(parent) => parent.join(name),
        None => PathBuf::from(name),
    })
}

fn truncate_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn persist_audit_line(path: &Path, line: &[u8], max_bytes: u64) -> Result<(), GovernanceError> {
    let parent_opt = path.parent().filter(|p| !p.as_os_str().is_empty());
    #[cfg(unix)]
    let parent_dir_file: Option<std::fs::File>;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
        // SAFETY: geteuid takes no arguments and cannot fail or cause UB.
        let euid = unsafe { libc::geteuid() };
        parent_dir_file = if let Some(parent) = parent_opt {
            match std::fs::symlink_metadata(parent) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() || !meta.is_dir() {
                        return Err(GovernanceError::AuditError(
                            "refusing to use symlink or non-directory audit log parent".to_string(),
                        ));
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| GovernanceError::AuditError(e.to_string()))?;
                }
                Err(e) => return Err(GovernanceError::AuditError(e.to_string())),
            }
            let dir_f = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(parent)
                .map_err(|e| GovernanceError::AuditError(e.to_string()))?;
            let meta = dir_f.metadata().map_err(|e| GovernanceError::AuditError(e.to_string()))?;
            if !meta.is_dir() {
                return Err(GovernanceError::AuditError(
                    "refusing to use non-directory audit log parent".to_string(),
                ));
            }
            if meta.uid() != euid {
                return Err(GovernanceError::AuditError(
                    "refusing to use audit log parent owned by another user".to_string(),
                ));
            }
            if meta.permissions().mode() & 0o777 != 0o700 {
                dir_f
                    .set_permissions(std::fs::Permissions::from_mode(0o700))
                    .map_err(|e| GovernanceError::AuditError(e.to_string()))?;
            }
            Some(dir_f)
        } else {
            None
        };
    }
    #[cfg(not(unix))]
    if let Some(parent) = parent_opt {
        std::fs::create_dir_all(parent).map_err(|e| GovernanceError::AuditError(e.to_string()))?;
    }

    let existing_len = match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                return Err(GovernanceError::AuditError(
                    "refusing to append audit log to symlink or non-regular file".to_string(),
                ));
            }
            Some(meta.len())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(GovernanceError::AuditError(e.to_string())),
    };

    if let Some(len) = existing_len
        && len > 0
        && len.saturating_add(line.len() as u64) > max_bytes
    {
        let backup = rotated_audit_path(path)?;
        match std::fs::symlink_metadata(&backup) {
            Ok(bmeta) => {
                if bmeta.file_type().is_symlink() || !bmeta.file_type().is_file() {
                    return Err(GovernanceError::AuditError(
                        "refusing to rotate audit log over symlink or non-regular backup"
                            .to_string(),
                    ));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(GovernanceError::AuditError(e.to_string())),
        }
        #[cfg(unix)]
        let _cur_guard = {
            use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
            // SAFETY: geteuid takes no arguments and cannot fail or cause UB.
            let euid = unsafe { libc::geteuid() };
            let cur = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(path)
                .map_err(|e| GovernanceError::AuditError(e.to_string()))?;
            let cur_meta =
                cur.metadata().map_err(|e| GovernanceError::AuditError(e.to_string()))?;
            if !cur_meta.file_type().is_file() {
                return Err(GovernanceError::AuditError(
                    "refusing to rotate non-regular audit log file".to_string(),
                ));
            }
            if cur_meta.nlink() != 1 {
                return Err(GovernanceError::AuditError(
                    "refusing to rotate hardlinked audit log file".to_string(),
                ));
            }
            if cur_meta.uid() != euid {
                return Err(GovernanceError::AuditError(
                    "refusing to rotate audit log file owned by another user".to_string(),
                ));
            }
            if cur_meta.permissions().mode() & 0o777 != 0o600 {
                cur.set_permissions(std::fs::Permissions::from_mode(0o600))
                    .map_err(|e| GovernanceError::AuditError(e.to_string()))?;
            }
            cur
        };
        std::fs::rename(path, &backup).map_err(|e| GovernanceError::AuditError(e.to_string()))?;
        #[cfg(unix)]
        if let Some(ref dir_f) = parent_dir_file {
            let _ = dir_f.sync_all();
        }
    }

    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let mut f = opts.open(path).map_err(|e| GovernanceError::AuditError(e.to_string()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        // SAFETY: geteuid takes no arguments and cannot fail or cause UB.
        let euid = unsafe { libc::geteuid() };
        let meta = f.metadata().map_err(|e| GovernanceError::AuditError(e.to_string()))?;
        if !meta.file_type().is_file() {
            return Err(GovernanceError::AuditError(
                "refusing to append audit log to non-regular file".to_string(),
            ));
        }
        if meta.nlink() != 1 {
            return Err(GovernanceError::AuditError(
                "refusing to append audit log to hardlinked file".to_string(),
            ));
        }
        if meta.uid() != euid {
            return Err(GovernanceError::AuditError(
                "refusing to append audit log file owned by another user".to_string(),
            ));
        }
        if meta.permissions().mode() & 0o777 != 0o600 {
            f.set_permissions(std::fs::Permissions::from_mode(0o600))
                .map_err(|e| GovernanceError::AuditError(e.to_string()))?;
        }
    }
    f.write_all(line).map_err(|e| GovernanceError::AuditError(e.to_string()))?;
    f.flush().map_err(|e| GovernanceError::AuditError(e.to_string()))?;
    f.sync_data().map_err(|e| GovernanceError::AuditError(e.to_string()))?;
    Ok(())
}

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
    let mut allowed_modes: Vec<Mode> = Vec::new();
    for &m in &local.allowed_modes {
        if remote.allowed_modes.contains(&m) && !allowed_modes.contains(&m) {
            allowed_modes.push(m);
        }
    }

    let allowed_providers: Option<Vec<String>> =
        match (&local.allowed_providers, &remote.allowed_providers) {
            (None, None) => None,
            (Some(l), None) => Some(l.clone()),
            (None, Some(r)) => Some(r.clone()),
            (Some(l), Some(r)) => Some(
                l.iter().filter(|p| r.iter().any(|x| x.eq_ignore_ascii_case(p))).cloned().collect(),
            ),
        };

    let mut extra_deny_substrings = Vec::new();
    for item in local.extra_deny_substrings.iter().chain(remote.extra_deny_substrings.iter()) {
        let trimmed = item.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !extra_deny_substrings.iter().any(|x: &String| x.eq_ignore_ascii_case(trimmed)) {
            extra_deny_substrings.push(trimmed.to_string());
        }
    }

    let policy_id = {
        let base = local.policy_id.split('+').next().unwrap_or(&local.policy_id);
        let base_trunc = truncate_utf8(base, 60);
        let rem_trunc = truncate_utf8(&remote.policy_id, 60);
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
    max_audit_bytes: u64,
    audit_file_lock: tokio::sync::Mutex<()>,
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
            max_audit_bytes: DEFAULT_MAX_AUDIT_BYTES,
            audit_file_lock: tokio::sync::Mutex::new(()),
            bus: GovernanceEventBus::default(),
        }
    }

    pub fn with_max_audit_bytes(mut self, max_bytes: u64) -> Self {
        self.max_audit_bytes = max_bytes.max(1);
        self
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
        let now = Utc::now();
        let created_at = parse_rfc3339_strict(&task.created_at, "created_at")?;
        if let Some(ref raw_exp) = task.expires_at {
            let exp = parse_rfc3339_strict(raw_exp, "expires_at")?;
            if exp <= now {
                return Err(GovernanceError::PolicyDenied("remote task expired".to_string()));
            }
            if exp <= created_at {
                return Err(GovernanceError::PolicyDenied(
                    "remote task expires_at must be after created_at".to_string(),
                ));
            }
            if exp > now + chrono::Duration::seconds(MAX_REMOTE_TASK_TTL_SECS) {
                return Err(GovernanceError::PolicyDenied(
                    "remote task TTL exceeds maximum allowed window".to_string(),
                ));
            }
        }
        let mut q = self.remote_tasks.lock();
        q.retain(|t| !is_task_expired(t, now));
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
            || remote.allowed_modes.len() > 16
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
        let (merged, changed) = {
            let mut p = self.policy.lock();
            if remote.version < p.version {
                return Err(GovernanceError::PolicyDenied(
                    "policy version rollback rejected".to_string(),
                ));
            }
            let next = merge_policy(&p, &remote);
            if next.extra_deny_substrings.len() > 512 {
                return Err(GovernanceError::PolicyDenied(
                    "merged deny substring limit exceeded".to_string(),
                ));
            }
            let effective_changed = next.version != p.version
                || next.allowed_modes != p.allowed_modes
                || next.allowed_providers != p.allowed_providers
                || next.extra_deny_substrings != p.extra_deny_substrings
                || next.require_confirm_for_all_mutations != p.require_confirm_for_all_mutations
                || next.allow_drive_mode != p.allow_drive_mode
                || next.max_actions_per_minute != p.max_actions_per_minute;
            if effective_changed {
                *p = next.clone();
                (next, true)
            } else {
                (p.clone(), false)
            }
        };
        if changed {
            self.bus.publish(GovernanceEvent::PolicyUpdated(merged.clone()));
        }
        Ok(merged)
    }
}

#[async_trait]
impl RemoteTaskIngress for LocalGovernance {
    async fn next_task(&self) -> Option<RemoteTaskEnvelope> {
        let now = Utc::now();
        let mut q = self.remote_tasks.lock();
        while let Some(task) = q.pop_front() {
            if is_task_expired(&task, now) {
                continue;
            }
            return Some(task);
        }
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
        let _file_guard = self.audit_file_lock.lock().await;
        if let Some(path) = self.audit_path.clone() {
            let mut line = serde_json::to_string(&event)
                .map_err(|e| GovernanceError::AuditError(e.to_string()))?;
            line.push('\n');
            let max_bytes = self.max_audit_bytes;
            tokio::task::spawn_blocking(move || {
                persist_audit_line(&path, line.as_bytes(), max_bytes)
            })
            .await
            .map_err(|e| GovernanceError::AuditError(e.to_string()))??;
        }
        {
            let mut events = self.events.lock();
            if events.len() >= MAX_IN_MEMORY_AUDITS {
                let drop_n = events.len() + 1 - MAX_IN_MEMORY_AUDITS;
                events.drain(..drop_n);
            }
            events.push(event.clone());
        }
        self.bus.publish(GovernanceEvent::AuditRecorded(event));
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
            expires_at: None,
        })
        .unwrap();
        gov.clear_queued_tasks();
        assert!(gov.next_task().await.is_none());

        // Symlink audit target must fail closed.
        #[cfg(unix)]
        {
            let sym = dir.join("sym.jsonl");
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

    fn make_audit_event(gov: &LocalGovernance, id: &str, summary: &str) -> AuditEvent {
        AuditEvent {
            event_id: id.into(),
            timestamp: Utc::now().to_rfc3339(),
            device_id: gov.device_id(),
            subject_id: gov.subject_id(),
            event_type: "command.evaluated".into(),
            mode: Mode::DryRun,
            verdict: crate::types::AuditVerdict::Allow,
            summary: summary.into(),
            correlation_id: None,
        }
    }

    #[tokio::test]
    async fn audit_log_rotates_with_0600_and_rejects_symlink_backup() {
        let dir = std::env::temp_dir().join(format!("matedive-audit-rot-{}", uuid::Uuid::new_v4()));
        let path = dir.join("audit.jsonl");
        let backup = rotated_audit_path(&path).unwrap();
        let gov = LocalGovernance::new(Some(path.clone())).with_max_audit_bytes(220);

        gov.record(make_audit_event(&gov, "e1", "first event summary payload")).await.unwrap();
        assert!(path.exists());
        assert!(!backup.exists());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // Deliberately loosen permissions to verify rotation tightens back to 0o600.
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        }

        // Second event exceeds 220 bytes and must rotate e1 -> audit.jsonl.1.
        gov.record(make_audit_event(&gov, "e2", "second event summary payload")).await.unwrap();
        assert!(backup.exists());
        assert!(std::fs::read_to_string(&backup).unwrap().contains("\"e1\""));
        assert!(std::fs::read_to_string(&path).unwrap().contains("\"e2\""));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(std::fs::metadata(&backup).unwrap().permissions().mode() & 0o777, 0o600);
        }

        // Replace backup with symlink — rotation must fail closed without polluting recent().
        #[cfg(unix)]
        {
            let target = dir.join("victim.txt");
            std::fs::write(&target, "preserve-me").unwrap();
            std::fs::remove_file(&backup).unwrap();
            std::os::unix::fs::symlink(&target, &backup).unwrap();
            let before = gov.recent(10).await.len();
            assert!(gov.record(make_audit_event(&gov, "e3", "third event payload")).await.is_err());
            assert_eq!(std::fs::read_to_string(&target).unwrap(), "preserve-me");
            assert_eq!(gov.recent(10).await.len(), before);

            // Hardlink target must fail closed as well.
            std::fs::remove_file(&backup).unwrap();
            let hl_dir =
                std::env::temp_dir().join(format!("matedive-audit-hl-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&hl_dir).unwrap();
            let hl_path = hl_dir.join("audit.jsonl");
            let victim = hl_dir.join("victim.jsonl");
            std::fs::write(&victim, "original").unwrap();
            std::fs::hard_link(&victim, &hl_path).unwrap();
            let hl_gov = LocalGovernance::new(Some(hl_path));
            assert!(hl_gov.record(make_audit_event(&hl_gov, "e4", "hl")).await.is_err());
            let _ = std::fs::remove_dir_all(&hl_dir);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn concurrent_audit_records_rotate_safely_without_corruption() {
        let dir =
            std::env::temp_dir().join(format!("matedive-audit-conc-{}", uuid::Uuid::new_v4()));
        let path = dir.join("audit.jsonl");
        let backup = rotated_audit_path(&path).unwrap();
        let gov =
            std::sync::Arc::new(LocalGovernance::new(Some(path.clone())).with_max_audit_bytes(600));
        let mut handles = Vec::new();
        for i in 0..16 {
            let g = gov.clone();
            handles.push(tokio::spawn(async move {
                g.record(make_audit_event(&g, &format!("c{i}"), "concurrent payload")).await
            }));
        }
        for h in handles {
            h.await.unwrap().unwrap();
        }
        assert!(backup.exists(), "expected rotation backup to be created");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(std::fs::metadata(&backup).unwrap().permissions().mode() & 0o777, 0o600);
        }
        for p in [path, backup] {
            for line in std::fs::read_to_string(&p).unwrap().lines() {
                let parsed: AuditEvent = serde_json::from_str(line).unwrap();
                assert!(parsed.event_id.starts_with('c'));
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn remote_task_expiry_enforced_on_enqueue_and_dequeue() {
        let gov = LocalGovernance::default();
        let now = Utc::now();

        for bad_exp in [
            (now - chrono::Duration::seconds(5)).to_rfc3339(),
            "not-a-timestamp".into(),
            "2026-12-20 20:00:00Z".into(),
            "2026-12-20T23:59:60Z".into(),
            (now + chrono::Duration::seconds(MAX_REMOTE_TASK_TTL_SECS + 60)).to_rfc3339(),
        ] {
            assert!(
                gov.enqueue_task(RemoteTaskEnvelope {
                    task_id: "bad-exp".into(),
                    prompt: "nope".into(),
                    requested_mode: Mode::DryRun,
                    issuer: "test".into(),
                    created_at: now.to_rfc3339(),
                    correlation_id: None,
                    expires_at: Some(bad_exp.clone()),
                })
                .is_err(),
                "expected rejection for expires_at={bad_exp}"
            );
        }

        // expires_at <= created_at rejected
        assert!(
            gov.enqueue_task(RemoteTaskEnvelope {
                task_id: "inverted".into(),
                prompt: "nope".into(),
                requested_mode: Mode::DryRun,
                issuer: "test".into(),
                created_at: (now + chrono::Duration::seconds(30)).to_rfc3339(),
                correlation_id: None,
                expires_at: Some((now + chrono::Duration::seconds(10)).to_rfc3339()),
            })
            .is_err()
        );

        // Fill queue with MAX_REMOTE_TASKS short-TTL tasks, let them expire, then verify new enqueue succeeds.
        for i in 0..MAX_REMOTE_TASKS {
            gov.enqueue_task(RemoteTaskEnvelope {
                task_id: format!("ttl-{i}"),
                prompt: "ephemeral".into(),
                requested_mode: Mode::DryRun,
                issuer: "test".into(),
                created_at: now.to_rfc3339(),
                correlation_id: None,
                expires_at: Some((now + chrono::Duration::milliseconds(80)).to_rfc3339()),
            })
            .unwrap();
        }
        tokio::time::sleep(std::time::Duration::from_millis(140)).await;
        gov.enqueue_task(RemoteTaskEnvelope {
            task_id: "live".into(),
            prompt: "keep me".into(),
            requested_mode: Mode::DryRun,
            issuer: "test".into(),
            created_at: Utc::now().to_rfc3339(),
            correlation_id: None,
            expires_at: Some((Utc::now() + chrono::Duration::seconds(60)).to_rfc3339()),
        })
        .unwrap();

        let next = gov.next_task().await.unwrap();
        assert_eq!(next.task_id, "live");
        assert!(gov.next_task().await.is_none());
    }

    #[tokio::test]
    async fn policy_version_rollback_rejected_and_same_version_tightens() {
        let gov = LocalGovernance::default();
        let v3 = PolicyBundle {
            policy_id: "corp-v3".into(),
            version: 3,
            allowed_modes: vec![Mode::DryRun, Mode::Guide],
            allowed_providers: None,
            extra_deny_substrings: vec!["blocked-a".into(), " ".into(), "BLOCKED-A ".into()],
            require_confirm_for_all_mutations: false,
            allow_drive_mode: false,
            max_actions_per_minute: 60,
        };
        let applied = gov.apply_remote_policy(v3).await.unwrap();
        assert_eq!(applied.version, 3);
        assert_eq!(applied.extra_deny_substrings, vec!["blocked-a".to_string()]);

        let v2_rollback = PolicyBundle {
            policy_id: "corp-v2".into(),
            version: 2,
            allowed_modes: vec![Mode::DryRun],
            allowed_providers: None,
            extra_deny_substrings: vec!["blocked-b".into()],
            require_confirm_for_all_mutations: true,
            allow_drive_mode: false,
            max_actions_per_minute: 10,
        };
        assert!(gov.apply_remote_policy(v2_rollback).await.is_err());
        let cur = gov.effective_policy().await;
        assert_eq!(cur.version, 3);
        assert_eq!(cur.max_actions_per_minute, 60);

        // No-op looser same-version bundle does not alter policy or emit PolicyUpdated.
        let mut rx = gov.bus().subscribe();
        let v3_noop = PolicyBundle {
            policy_id: "corp-v3-noop".into(),
            version: 3,
            allowed_modes: vec![Mode::DryRun, Mode::Guide, Mode::Drive],
            allowed_providers: None,
            extra_deny_substrings: vec!["blocked-a".into()],
            require_confirm_for_all_mutations: false,
            allow_drive_mode: true,
            max_actions_per_minute: 120,
        };
        let noop_res = gov.apply_remote_policy(v3_noop).await.unwrap();
        assert_eq!(noop_res.policy_id, applied.policy_id);
        assert!(rx.try_recv().is_err());

        // Same version with tighter rules is accepted and monotonically tightens.
        let v3_tighter = PolicyBundle {
            policy_id: "corp-v3b".into(),
            version: 3,
            allowed_modes: vec![Mode::DryRun],
            allowed_providers: None,
            extra_deny_substrings: vec!["blocked-c".into()],
            require_confirm_for_all_mutations: true,
            allow_drive_mode: true,
            max_actions_per_minute: 15,
        };
        let merged = gov.apply_remote_policy(v3_tighter).await.unwrap();
        assert_eq!(merged.version, 3);
        assert!(!merged.allow_drive_mode);
        assert!(merged.require_confirm_for_all_mutations);
        assert_eq!(merged.max_actions_per_minute, 15);
        assert!(merged.extra_deny_substrings.contains(&"blocked-a".to_string()));
        assert!(merged.extra_deny_substrings.contains(&"blocked-c".to_string()));
    }
}
