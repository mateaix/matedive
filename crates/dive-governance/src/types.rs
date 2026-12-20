use dive_protocol::{Mode, Platform};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceRegistration {
    pub device_id: String,
    pub hostname: String,
    pub os: Platform,
    pub arch: String,
    pub agent_version: String,
    pub tenant_id: Option<String>,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    pub registered_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum IdentitySource {
    Local,
    EnterpriseOidc,
    Mtls,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentityContext {
    pub subject_id: String,
    pub display_name: Option<String>,
    pub tenant_id: Option<String>,
    pub roles: Vec<String>,
    pub authenticated: bool,
    pub source: IdentitySource,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicyBundle {
    pub policy_id: String,
    pub version: u32,
    pub allowed_modes: Vec<Mode>,
    /// `None` = unrestricted; `Some(vec)` = allowlist (`Some([])` = deny all providers).
    pub allowed_providers: Option<Vec<String>>,
    pub extra_deny_substrings: Vec<String>,
    pub require_confirm_for_all_mutations: bool,
    pub allow_drive_mode: bool,
    pub max_actions_per_minute: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoteTaskEnvelope {
    pub task_id: String,
    pub prompt: String,
    pub requested_mode: Mode,
    pub issuer: String,
    pub created_at: String,
    pub correlation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalTicket {
    pub ticket_id: String,
    pub cmd_summary: String,
    pub reason: String,
    pub mode: Mode,
    pub requested_at: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalDecision {
    pub ticket_id: String,
    pub approved: bool,
    pub approver: String,
    pub reason: Option<String>,
    pub decided_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AuditVerdict {
    Allow,
    Confirm,
    Deny,
    Info,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditEvent {
    pub event_id: String,
    pub timestamp: String,
    pub device_id: String,
    pub subject_id: String,
    pub event_type: String,
    pub mode: Mode,
    pub verdict: AuditVerdict,
    pub summary: String,
    pub correlation_id: Option<String>,
}
