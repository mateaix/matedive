use crate::overlay::OverlayController;
use crate::{AppState, queue_overlay_confirm};
use chrono::Utc;
use dive_governance::{
    AuditEvent, AuditSink, AuditVerdict, GovernanceEvent, GovernanceServerConfig, PolicyEngine,
    RemoteTaskIngress, spawn_governance_http,
};
use dive_mcp::{McpHandler, McpServerConfig, spawn_mcp_http};
use dive_model::{LocalDecider, Provider};
use dive_protocol::Mode;
use dive_runtime::{Brain, Session, SessionMcpHandler, match_instant};
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::json;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;
use tauri::{AppHandle, Manager};
use tokio::task::JoinHandle;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize)]
pub struct ControlPlaneStatus {
    pub mcp_running: bool,
    pub mcp_addr: Option<String>,
    pub gov_running: bool,
    pub gov_addr: Option<String>,
    pub audit_path: Option<String>,
    pub remote_tasks_handled: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpStartInfo {
    pub addr: String,
    pub bearer_token: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct GovStartInfo {
    pub addr: String,
    pub bearer_token: String,
    pub hmac_secret: String,
}

struct RunningServer {
    addr: String,
    handle: JoinHandle<()>,
    extra_handle: Option<JoinHandle<()>>,
}

/// Manages optional desktop-hosted loopback MCP & Governance HTTP servers and the
/// `RemoteTaskIngress` background consumer. Disabled by default (local-first).
/// Every secret is freshly generated from two OS-random UUIDv4s (244 random bits, 64 hex chars)
/// and returned once on explicit start.
pub struct ControlPlaneManager {
    audit_path: Option<String>,
    mcp_lock: tokio::sync::Mutex<()>,
    gov_lock: tokio::sync::Mutex<()>,
    mcp_gen: AtomicU64,
    gov_gen: AtomicU64,
    mcp: Mutex<Option<RunningServer>>,
    gov: Mutex<Option<RunningServer>>,
    remote_tasks_handled: Arc<AtomicU64>,
}

impl Drop for ControlPlaneManager {
    fn drop(&mut self) {
        self.stop_mcp();
        self.stop_governance();
    }
}

fn csprng_token() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

fn validate_bind_port(port: Option<u16>) -> Result<SocketAddr, String> {
    let p = match port {
        None | Some(0) => 0,
        Some(p) if p >= 1024 => p,
        Some(_) => return Err("port must be 0 (ephemeral) or >= 1024".to_string()),
    };
    Ok(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), p))
}

impl ControlPlaneManager {
    pub fn new(audit_path: Option<String>) -> Self {
        Self {
            audit_path,
            mcp_lock: tokio::sync::Mutex::new(()),
            gov_lock: tokio::sync::Mutex::new(()),
            mcp_gen: AtomicU64::new(0),
            gov_gen: AtomicU64::new(0),
            mcp: Mutex::new(None),
            gov: Mutex::new(None),
            remote_tasks_handled: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn status(&self) -> ControlPlaneStatus {
        let mcp_addr = self.mcp.lock().as_ref().map(|r| r.addr.clone());
        let gov_addr = self.gov.lock().as_ref().map(|r| r.addr.clone());
        ControlPlaneStatus {
            mcp_running: mcp_addr.is_some(),
            mcp_addr,
            gov_running: gov_addr.is_some(),
            gov_addr,
            audit_path: self.audit_path.clone(),
            remote_tasks_handled: self.remote_tasks_handled.load(Ordering::SeqCst),
        }
    }

    pub async fn start_mcp(
        &self,
        port: Option<u16>,
        session: Arc<Session>,
        provider_slot: Arc<Mutex<Option<Arc<dyn Provider>>>>,
    ) -> Result<McpStartInfo, String> {
        let _guard = self.mcp_lock.lock().await;
        let bind = validate_bind_port(port)?;
        self.stop_mcp();
        let my_gen = self.mcp_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let token = csprng_token();
        let handler = Arc::new(
            SessionMcpHandler::new(session, Arc::new(LocalDecider))
                .with_shared_provider(provider_slot),
        );
        let (addr, handle) =
            spawn_mcp_http(McpServerConfig { bind, bearer_token: token.clone() }, handler)
                .await
                .map_err(|e| e.to_string())?;
        if self.mcp_gen.load(Ordering::SeqCst) != my_gen {
            handle.abort();
            return Err("MCP server start superseded by stop".to_string());
        }
        let addr_str = addr.to_string();
        if let Some(prev) = self.mcp.lock().replace(RunningServer {
            addr: addr_str.clone(),
            handle,
            extra_handle: None,
        }) {
            prev.handle.abort();
            if let Some(ex) = prev.extra_handle {
                ex.abort();
            }
        }
        Ok(McpStartInfo { addr: addr_str, bearer_token: token })
    }

    pub fn stop_mcp(&self) -> ControlPlaneStatus {
        self.mcp_gen.fetch_add(1, Ordering::SeqCst);
        if let Some(srv) = self.mcp.lock().take() {
            srv.handle.abort();
            if let Some(ex) = srv.extra_handle {
                ex.abort();
            }
        }
        self.status()
    }

    pub async fn start_governance(
        &self,
        app: AppHandle,
        port: Option<u16>,
        session: Arc<Session>,
        overlay: Arc<OverlayController>,
        provider_slot: Arc<Mutex<Option<Arc<dyn Provider>>>>,
    ) -> Result<GovStartInfo, String> {
        let _guard = self.gov_lock.lock().await;
        let bind = validate_bind_port(port)?;
        self.stop_governance();
        let my_gen = self.gov_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let bearer_token = csprng_token();
        let hmac_secret = csprng_token();
        let (addr, handle) = spawn_governance_http(
            GovernanceServerConfig {
                bind,
                bearer_token: bearer_token.clone(),
                hmac_secret: Some(hmac_secret.clone()),
            },
            session.governance.clone(),
        )
        .await
        .map_err(|e| e.to_string())?;
        if self.gov_gen.load(Ordering::SeqCst) != my_gen {
            handle.abort();
            return Err("governance server start superseded by stop".to_string());
        }

        // Background RemoteTaskIngress consumer subscribed to GovernanceEventBus.
        let mut rx = session.governance.bus().subscribe();
        let handled = self.remote_tasks_handled.clone();
        let consumer = tokio::spawn(async move {
            loop {
                while let Some(task) = session.governance.next_task().await {
                    handle_remote_task(&app, &session, &overlay, &provider_slot, &handled, task)
                        .await;
                }
                match rx.recv().await {
                    Ok(GovernanceEvent::RemoteTaskReceived(_)) => continue,
                    Ok(_) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        let addr_str = addr.to_string();
        if let Some(prev) = self.gov.lock().replace(RunningServer {
            addr: addr_str.clone(),
            handle,
            extra_handle: Some(consumer),
        }) {
            prev.handle.abort();
            if let Some(ex) = prev.extra_handle {
                ex.abort();
            }
        }
        Ok(GovStartInfo { addr: addr_str, bearer_token, hmac_secret })
    }

    pub fn stop_governance(&self) -> ControlPlaneStatus {
        self.gov_gen.fetch_add(1, Ordering::SeqCst);
        if let Some(srv) = self.gov.lock().take() {
            srv.handle.abort();
            if let Some(ex) = srv.extra_handle {
                ex.abort();
            }
        }
        self.status()
    }
}

async fn audit_remote_reject(session: &Session, task_id: &str, reason: &str) {
    let ev = AuditEvent {
        event_id: Uuid::new_v4().to_string(),
        timestamp: Utc::now().to_rfc3339(),
        device_id: session.governance.device_id(),
        subject_id: session.governance.subject_id(),
        event_type: "remote_task.rejected".to_string(),
        mode: session.mode(),
        verdict: AuditVerdict::Deny,
        summary: format!("remote task rejected: {reason}"),
        correlation_id: Some(task_id.to_string()),
    };
    let _ = session.governance.record(ev).await;
}

async fn handle_remote_task(
    app: &AppHandle,
    session: &Arc<Session>,
    _overlay: &Arc<OverlayController>,
    provider_slot: &Arc<Mutex<Option<Arc<dyn Provider>>>>,
    handled: &Arc<AtomicU64>,
    task: dive_governance::RemoteTaskEnvelope,
) {
    if session.kill_switch.is_killed() {
        audit_remote_reject(session, &task.task_id, "kill switch active").await;
        return;
    }
    let policy = session.governance.effective_policy().await;
    if !policy.allowed_modes.contains(&task.requested_mode) {
        audit_remote_reject(session, &task.task_id, "requested_mode disallowed by policy").await;
        return;
    }
    // Fail closed on any mode mismatch or Drive policy denial so remote tasks can never
    // silently execute with higher local privileges (e.g. DryRun task running in Drive mode).
    if task.requested_mode != session.mode() {
        audit_remote_reject(session, &task.task_id, "requested_mode does not match local mode")
            .await;
        return;
    }
    if task.requested_mode == Mode::Drive && !policy.allow_drive_mode {
        audit_remote_reject(session, &task.task_id, "Drive mode disallowed by policy").await;
        return;
    }
    if dive_governance::local::is_task_expired(&task, chrono::Utc::now()) {
        audit_remote_reject(session, &task.task_id, "remote task expired").await;
        return;
    }
    if session.approvals.peek_view(Instant::now()).is_some() {
        audit_remote_reject(session, &task.task_id, "local approval already pending").await;
        return;
    }
    if session.agent_busy.load(Ordering::SeqCst) {
        audit_remote_reject(session, &task.task_id, "agent busy").await;
        return;
    }

    let maybe_provider = provider_slot.lock().clone();
    if let Some(provider) = maybe_provider {
        // Brain::run handles BOTH instant commands (through LocalDecider escalation)
        // and multi-step planning atomically under BusyGuard.
        let brain = Brain::new(session.clone(), provider, 6).with_decider(Arc::new(LocalDecider));
        match brain.run(&task.prompt).await {
            Ok(rep) => {
                if let Some((cmd, reason)) = rep.pending_confirm {
                    let st = app.state::<AppState>();
                    queue_overlay_confirm(&st, cmd, reason);
                }
                handled.fetch_add(1, Ordering::SeqCst);
            }
            Err(_) => {
                audit_remote_reject(session, &task.task_id, "task execution failed").await;
            }
        }
        return;
    }

    // No provider configured: only allow recognized instant commands, routed through
    // SessionMcpHandler so SafetyGate + LocalDecider escalation + BusyGuard checks all apply.
    let (cx, cy) = session
        .frames
        .latest()
        .map(|f| ((f.width / 2) as f64, (f.height / 2) as f64))
        .unwrap_or((640.0, 400.0));
    if match_instant(&task.prompt, session.platform, cx, cy).is_none() {
        audit_remote_reject(session, &task.task_id, "no model provider configured").await;
        return;
    }
    let handler = SessionMcpHandler::new(session.clone(), Arc::new(LocalDecider));
    match handler.call_tool("matedive_run_task", json!({ "prompt": task.prompt })).await {
        Ok(_) => {
            handled.fetch_add(1, Ordering::SeqCst);
        }
        Err(_) => {
            audit_remote_reject(session, &task.task_id, "instant task rejected").await;
        }
    }
}
