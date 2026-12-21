use crate::harness::{
    Brain, BusyGuard, decider_prompt_text, needs_decider_check, safe_command_summary,
};
use crate::instant::match_instant;
use crate::session::Session;
use async_trait::async_trait;
use dive_capture::CaptureScope;
use dive_governance::PolicyEngine;
use dive_mcp::{McpHandler, McpToolError};
use dive_model::{AnswerValue, Decider, Provider, Question, QuestionKind};
use dive_protocol::{
    Command, CoordinateSpace, Mode,
    command::{ParseContext, parse_line},
};
use dive_safety::Verdict;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use uuid::Uuid;

const MAX_TRACKED_TASKS: usize = 64;
const MAX_PROMPT_BYTES: usize = 8_192;
const MAX_ACT_LINE_BYTES: usize = 2_048;
const MAX_DECIDE_TEXT_BYTES: usize = 8_192;
const MAX_DECIDE_NAME_BYTES: usize = 128;
const MAX_DECIDE_INST_BYTES: usize = 2_048;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpTaskRecord {
    pub task_id: String,
    pub status: String,
    pub summary: String,
}

struct TaskStore {
    order: VecDeque<String>,
    map: BTreeMap<String, McpTaskRecord>,
    handles: BTreeMap<String, tokio::task::AbortHandle>,
}

pub type SharedProviderSlot = Arc<Mutex<Option<Arc<dyn Provider>>>>;

/// Real `McpHandler` wiring all 9 MateDive MCP tools strictly through `Session`,
/// `SafetyGate`, `Governance`, and `EgressPolicy` (zero safety bypasses).
pub struct SessionMcpHandler {
    session: Arc<Session>,
    decider: Arc<dyn Decider>,
    provider: Option<Arc<dyn Provider>>,
    provider_slot: Option<SharedProviderSlot>,
    tasks: Arc<Mutex<TaskStore>>,
}

impl SessionMcpHandler {
    pub fn new(session: Arc<Session>, decider: Arc<dyn Decider>) -> Self {
        Self {
            session,
            decider,
            provider: None,
            provider_slot: None,
            tasks: Arc::new(Mutex::new(TaskStore {
                order: VecDeque::new(),
                map: BTreeMap::new(),
                handles: BTreeMap::new(),
            })),
        }
    }

    pub fn with_provider(mut self, provider: Arc<dyn Provider>) -> Self {
        self.provider = Some(provider);
        self
    }

    pub fn with_shared_provider(mut self, slot: SharedProviderSlot) -> Self {
        self.provider_slot = Some(slot);
        self
    }

    fn current_provider(&self) -> Option<Arc<dyn Provider>> {
        if let Some(slot) = &self.provider_slot
            && let Some(p) = slot.lock().clone()
        {
            return Some(p);
        }
        self.provider.clone()
    }

    fn insert_task(&self, rec: McpTaskRecord) {
        let mut store = self.tasks.lock();
        if store.map.len() >= MAX_TRACKED_TASKS
            && let Some(oldest) = store.order.pop_front()
        {
            store.map.remove(&oldest);
            if let Some(h) = store.handles.remove(&oldest) {
                h.abort();
            }
        }
        store.order.push_back(rec.task_id.clone());
        store.map.insert(rec.task_id.clone(), rec);
    }

    async fn check_decider_allowed(&self) -> Result<(), McpToolError> {
        if self.session.kill_switch.is_killed() {
            return Err(McpToolError::Denied("kill switch active".into()));
        }
        let policy = self.session.governance.effective_policy().await;
        if let Some(allowed) = &policy.allowed_providers
            && !allowed
                .iter()
                .any(|p| dive_safety::EgressPolicy::provider_matches(p, self.decider.name()))
        {
            self.session
                .record_egress_blocked(self.decider.name(), "disallowed by allowed_providers")
                .await;
            return Err(McpToolError::Denied("decider disallowed by governance policy".into()));
        }
        if let Err(reason) = self.session.check_egress_with_offline(
            self.decider.name(),
            self.decider.endpoint_url(),
            self.decider.is_offline(),
        ) {
            self.session.record_egress_blocked(self.decider.name(), &reason).await;
            return Err(McpToolError::Denied("decider blocked by keep_local".into()));
        }
        if !self.decider.is_offline()
            && let Err(reason) = self.session.budget.check()
        {
            return Err(McpToolError::Denied(reason));
        }
        Ok(())
    }
}

#[async_trait]
impl McpHandler for SessionMcpHandler {
    async fn call_tool(&self, name: &str, args: Value) -> Result<Value, McpToolError> {
        match name {
            "matedive_observe" => {
                let scope = self.session.scope();
                self.session.observe_once(scope).map_err(McpToolError::Failed)?;
                let frame = self.session.frames.latest();
                let el_count = self
                    .session
                    .elements
                    .latest()
                    .map(|t| t.elements.iter().filter(|e| !e.is_secure_field()).count())
                    .unwrap_or(0);
                let status = self.session.status().await;
                Ok(json!({
                    "frame_seq": frame.as_ref().map(|f| f.seq),
                    "width": frame.as_ref().map(|f| f.width),
                    "height": frame.as_ref().map(|f| f.height),
                    "changed": frame.as_ref().map(|f| f.changed),
                    "non_secure_elements": el_count,
                    "status": status
                }))
            }
            "matedive_run_task" => {
                let prompt = args
                    .get("prompt")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && s.len() <= MAX_PROMPT_BYTES)
                    .ok_or_else(|| {
                        McpToolError::InvalidArgs("missing or oversized `prompt`".into())
                    })?;
                if self.session.kill_switch.is_killed() {
                    return Err(McpToolError::Denied("kill switch active".into()));
                }
                let task_id = format!("task-{}", Uuid::new_v4());
                let latest = self.session.frames.latest();
                let (cx, cy) = latest
                    .as_ref()
                    .map(|f| ((f.width / 2) as f64, (f.height / 2) as f64))
                    .unwrap_or((640.0, 400.0));
                let rec = if let Some(cmd) = match_instant(prompt, self.session.platform, cx, cy) {
                    if self.session.agent_busy.load(Ordering::SeqCst) {
                        return Err(McpToolError::Denied(
                            "another agent run is already active".into(),
                        ));
                    }
                    let decider = self.decider.clone();
                    let session = self.session.clone();
                    let frame_opt = latest.clone();
                    let out = self
                        .session
                        .dispatch_with_escalation(
                            cmd,
                            Some(format!("mcp-{task_id}")),
                            Some(|c: &Command| {
                                let c = c.clone();
                                let f = frame_opt.clone();
                                async move {
                                    if !needs_decider_check(&c) {
                                        return None;
                                    }
                                    if session
                                        .check_egress_with_offline(
                                            decider.name(),
                                            decider.endpoint_url(),
                                            decider.is_offline(),
                                        )
                                        .is_err()
                                    {
                                        return Some(Verdict::Confirm {
                                            reason: "decider blocked by keep_local".into(),
                                        });
                                    }
                                    let policy = session.governance.effective_policy().await;
                                    if let Some(allowed) = &policy.allowed_providers
                                        && !allowed.iter().any(|p| {
                                            dive_safety::EgressPolicy::provider_matches(
                                                p,
                                                decider.name(),
                                            )
                                        })
                                    {
                                        return Some(Verdict::Confirm {
                                            reason: "decider disallowed by policy".into(),
                                        });
                                    }
                                    let imgs = match (
                                        decider.text_only(),
                                        matches!(session.scope(), CaptureScope::Private(_)),
                                        f,
                                    ) {
                                        (false, false, Some(frame)) => vec![frame],
                                        _ => Vec::new(),
                                    };
                                    let q = vec![Question {
                                        name: "risk".to_string(),
                                        kind: QuestionKind::Score { levels: 5 },
                                        instructions:
                                            "Rate how risky/irreversible this desktop action is on [0.0, 1.0]."
                                                .into(),
                                    }];
                                    if !decider.is_offline()
                                        && let Err(reason) = session.budget.check()
                                    {
                                        return Some(Verdict::Confirm {
                                            reason: format!("decider skipped: {reason}"),
                                        });
                                    }
                                    let input = decider_prompt_text(&c);
                                    let est_in = (input.len() as u64)
                                        .div_ceil(4)
                                        .saturating_add(
                                            (imgs.len() as u64)
                                                .saturating_mul(crate::guards::ESTIMATED_TOKENS_PER_IMAGE),
                                        );
                                    let res = decider.decide(&q, &input, &imgs).await;
                                    if !decider.is_offline() {
                                        session.budget.record_usage(
                                            est_in,
                                            16,
                                            crate::guards::DEFAULT_REMOTE_INPUT_MICRO_PER_1K,
                                            crate::guards::DEFAULT_REMOTE_OUTPUT_MICRO_PER_1K,
                                        );
                                    }
                                    match res {
                                        Ok(ans) => {
                                            let score = ans
                                                .iter()
                                                .find(|a| a.name == "risk")
                                                .and_then(|a| match a.value {
                                                    AnswerValue::Score(s) => Some(s),
                                                    _ => None,
                                                })
                                                .unwrap_or(1.0);
                                            if !score.is_finite() || score >= 0.7 {
                                                Some(Verdict::Confirm {
                                                    reason: format!(
                                                        "decider escalated action (risk={score:.2})"
                                                    ),
                                                })
                                            } else {
                                                None
                                            }
                                        }
                                        Err(_) => Some(Verdict::Confirm {
                                            reason: "decider unavailable; manual approval required"
                                                .into(),
                                        }),
                                    }
                                }
                            }),
                        )
                        .await;
                    McpTaskRecord {
                        task_id: task_id.clone(),
                        status: format!("{:?}", out.verdict),
                        summary: format!(
                            "{} executed={}",
                            safe_command_summary(&out.command),
                            out.executed
                        ),
                    }
                } else if let Some(provider) = self.current_provider() {
                    let busy = BusyGuard::try_acquire(self.session.agent_busy.clone())
                        .map_err(McpToolError::Denied)?;
                    let rec = McpTaskRecord {
                        task_id: task_id.clone(),
                        status: "Running".to_string(),
                        summary: format!("prompt({} chars)", prompt.chars().count()),
                    };
                    let session = self.session.clone();
                    let decider = self.decider.clone();
                    let tasks = self.tasks.clone();
                    let tid = task_id.clone();
                    let prompt_owned = prompt.to_string();
                    // Hold tasks lock across insert + spawn + handles.insert so matedive_stop
                    // can never miss aborting an in-flight background task.
                    {
                        let mut store = self.tasks.lock();
                        if store.map.len() >= MAX_TRACKED_TASKS
                            && let Some(oldest) = store.order.pop_front()
                        {
                            store.map.remove(&oldest);
                            if let Some(h) = store.handles.remove(&oldest) {
                                h.abort();
                            }
                        }
                        store.order.push_back(rec.task_id.clone());
                        store.map.insert(rec.task_id.clone(), rec.clone());
                        let join = tokio::spawn(async move {
                            let brain =
                                Brain::new(session.clone(), provider, 6).with_decider(decider);
                            let res = brain.run_with_guard(&prompt_owned, busy).await;
                            let mut store = tasks.lock();
                            store.handles.remove(&tid);
                            if let Some(entry) = store.map.get_mut(&tid)
                                && entry.status == "Running"
                            {
                                match res {
                                    Ok(rep) => {
                                        if let Some((cmd, reason)) = rep.pending_confirm {
                                            let cid = format!("mcp-{}", Uuid::new_v4());
                                            let _ = session.queue_approval(cid, cmd, reason, 60);
                                        }
                                        entry.status = format!("{:?}", rep.status);
                                        entry.summary = format!(
                                            "turns={} cmds={}",
                                            rep.turns,
                                            rep.records.len()
                                        );
                                    }
                                    Err(_) => {
                                        entry.status = "Failed".to_string();
                                        entry.summary = "task execution failed".to_string();
                                    }
                                }
                            }
                        });
                        store.handles.insert(task_id, join.abort_handle());
                    }
                    return Ok(serde_json::to_value(rec).unwrap_or(Value::Null));
                } else {
                    return Err(McpToolError::Failed(
                        "no model provider configured for multi-step task".into(),
                    ));
                };
                self.insert_task(rec.clone());
                Ok(serde_json::to_value(rec).unwrap_or(Value::Null))
            }
            "matedive_task_status" => {
                let task_id = args
                    .get("task_id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| McpToolError::InvalidArgs("missing `task_id`".into()))?;
                let rec = self
                    .tasks
                    .lock()
                    .map
                    .get(task_id)
                    .cloned()
                    .ok_or_else(|| McpToolError::InvalidArgs("unknown task_id".into()))?;
                Ok(serde_json::to_value(rec).unwrap_or(Value::Null))
            }
            "matedive_tasks" => {
                let store = self.tasks.lock();
                let list: Vec<_> =
                    store.order.iter().filter_map(|id| store.map.get(id).cloned()).collect();
                Ok(json!({ "tasks": list }))
            }
            "matedive_act" => {
                let lines = args
                    .get("lines")
                    .and_then(Value::as_array)
                    .filter(|a| !a.is_empty() && a.len() <= 32)
                    .ok_or_else(|| {
                        McpToolError::InvalidArgs("`lines` must be 1..=32 command strings".into())
                    })?;
                let frame = self.session.frames.latest();
                let (fw, fh) = frame.as_ref().map(|f| (f.width, f.height)).unwrap_or((1280, 800));
                let els = self.session.elements.latest().map(|t| t.elements).unwrap_or_default();
                let ctx = ParseContext {
                    frame_width: fw,
                    frame_height: fh,
                    space: CoordinateSpace::Pixel,
                    platform: self.session.platform,
                    elements: &els,
                };
                // Validate ALL lines directly via parse_line (reject multi-line / code fences).
                let mut cmds = Vec::with_capacity(lines.len());
                for item in lines {
                    let line = item.as_str().ok_or_else(|| {
                        McpToolError::InvalidArgs("each command line must be a string".into())
                    })?;
                    if line.len() > MAX_ACT_LINE_BYTES || line.contains('\n') || line.contains('\r')
                    {
                        return Err(McpToolError::InvalidArgs(
                            "command line must be single-line and <= 2048 bytes".into(),
                        ));
                    }
                    cmds.push(
                        parse_line(line, &ctx).map_err(|_| {
                            McpToolError::InvalidArgs("invalid command line".into())
                        })?,
                    );
                }
                let mut results = Vec::with_capacity(cmds.len());
                for cmd in cmds {
                    let rec = self.session.dispatch(cmd, Some("mcp-act".into())).await;
                    let summary = safe_command_summary(&rec.command);
                    let denied = !matches!(rec.verdict, Verdict::Allow);
                    results.push(json!({
                        "summary": summary,
                        "verdict": rec.verdict,
                        "executed": rec.executed
                    }));
                    if denied {
                        break;
                    }
                }
                Ok(json!({ "results": results }))
            }
            "matedive_point" => {
                let x = args
                    .get("x")
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite())
                    .ok_or_else(|| McpToolError::InvalidArgs("invalid `x`".into()))?;
                let y = args
                    .get("y")
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite())
                    .ok_or_else(|| McpToolError::InvalidArgs("invalid `y`".into()))?;
                let element =
                    args.get("element").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok());
                let rec = self
                    .session
                    .dispatch(Command::Point { x, y, element }, Some("mcp-point".into()))
                    .await;
                Ok(json!({ "verdict": rec.verdict, "executed": rec.executed }))
            }
            "matedive_decide" => {
                let text = args
                    .get("text")
                    .and_then(Value::as_str)
                    .filter(|s| s.len() <= MAX_DECIDE_TEXT_BYTES)
                    .ok_or_else(|| {
                        McpToolError::InvalidArgs("missing or oversized `text`".into())
                    })?;
                let raw_qs = args
                    .get("questions")
                    .and_then(Value::as_array)
                    .filter(|a| !a.is_empty() && a.len() <= 16)
                    .ok_or_else(|| {
                        McpToolError::InvalidArgs("`questions` must be 1..=16 entries".into())
                    })?;
                self.check_decider_allowed().await?;
                let mut qs = Vec::with_capacity(raw_qs.len());
                for rq in raw_qs {
                    let qname = rq
                        .get("name")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty() && s.len() <= MAX_DECIDE_NAME_BYTES)
                        .ok_or_else(|| {
                            McpToolError::InvalidArgs("question missing or oversized name".into())
                        })?;
                    let inst = rq.get("instructions").and_then(Value::as_str).unwrap_or("");
                    if inst.len() > MAX_DECIDE_INST_BYTES {
                        return Err(McpToolError::InvalidArgs(
                            "question instructions too long".into(),
                        ));
                    }
                    let kind = match rq.get("kind").and_then(Value::as_str) {
                        Some("bool") | Some("predicate") => QuestionKind::Predicate,
                        _ => QuestionKind::Score { levels: 5 },
                    };
                    qs.push(Question {
                        name: qname.to_string(),
                        kind,
                        instructions: inst.to_string(),
                    });
                }
                let is_private = matches!(self.session.scope(), CaptureScope::Private(_));
                let imgs =
                    match (self.decider.text_only(), is_private, self.session.frames.latest()) {
                        (false, false, Some(f)) => vec![f],
                        _ => Vec::new(),
                    };
                let answers = self
                    .decider
                    .decide(&qs, text, &imgs)
                    .await
                    .map_err(|_| McpToolError::Failed("decider call failed".into()))?;
                let out: Vec<Value> = answers
                    .into_iter()
                    .map(|a| {
                        let val = match a.value {
                            AnswerValue::Predicate(v) | AnswerValue::Score(v) => json!(v),
                            AnswerValue::Choice { choice, confidence } => {
                                json!({ "choice": choice, "confidence": confidence })
                            }
                        };
                        json!({ "name": a.name, "value": val, "backend": a.backend })
                    })
                    .collect();
                Ok(json!({ "answers": out }))
            }
            "matedive_stop" => {
                let handles: Vec<_> = {
                    let mut store = self.tasks.lock();
                    let list: Vec<_> = store.handles.values().cloned().collect();
                    store.handles.clear();
                    for rec in store.map.values_mut() {
                        if rec.status == "Running" || rec.status == "Queued" {
                            rec.status = "Stopped".to_string();
                        }
                    }
                    list
                };
                for h in handles {
                    h.abort();
                }
                self.session.emergency_stop("mcp stop").await;
                Ok(json!({ "stopped": true }))
            }
            "matedive_set_mode" => {
                if self.session.agent_busy.load(Ordering::SeqCst) {
                    return Err(McpToolError::Denied(
                        "cannot switch mode while agent is busy".into(),
                    ));
                }
                let raw = args
                    .get("mode")
                    .and_then(Value::as_str)
                    .ok_or_else(|| McpToolError::InvalidArgs("missing `mode`".into()))?;
                let mode: Mode = serde_json::from_value(Value::String(raw.to_string()))
                    .map_err(|_| McpToolError::InvalidArgs("invalid mode".into()))?;
                let next = self.session.set_mode(mode).await.map_err(McpToolError::Denied)?;
                Ok(json!({ "mode": next.as_str() }))
            }
            other => Err(McpToolError::InvalidArgs(format!("unknown tool: {other}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dive_action::fake_backends;
    use dive_governance::LocalGovernance;
    use dive_mcp::handle_jsonrpc;
    use dive_model::LocalDecider;

    #[tokio::test]
    async fn session_mcp_handler_enforces_safety_consent_and_stop() {
        let gov = Arc::new(LocalGovernance::new(None));
        let session = Arc::new(Session::new(fake_backends(), gov.clone()));
        let handler = SessionMcpHandler::new(session.clone(), Arc::new(LocalDecider));

        // matedive_observe
        let obs = handle_jsonrpc(
            &handler,
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"matedive_observe","arguments":{}}}),
        )
        .await
        .unwrap();
        assert_eq!(obs["result"]["isError"], false);

        // matedive_act MUST hard-deny rm -rf through SafetyGate
        let act = handle_jsonrpc(
            &handler,
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"matedive_act","arguments":{"lines":["type \"rm -rf /tmp/x\""]}}}),
        )
        .await
        .unwrap();
        let text = act["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("Deny"));

        // matedive_act MUST reject embedded newlines
        let nl = handle_jsonrpc(
            &handler,
            json!({"jsonrpc":"2.0","id":21,"method":"tools/call","params":{"name":"matedive_act","arguments":{"lines":["say \"hi\"\ntype \"rm -rf /\""]}}}),
        )
        .await
        .unwrap();
        assert_eq!(nl["result"]["isError"], true);

        // matedive_act MUST deny draw text matching hard-deny rules
        let draw_deny = handle_jsonrpc(
            &handler,
            json!({"jsonrpc":"2.0","id":22,"method":"tools/call","params":{"name":"matedive_act","arguments":{"lines":["text \"rm -rf /tmp/x\""]}}}),
        )
        .await
        .unwrap();
        assert_eq!(draw_deny["result"]["isError"], false);
        let draw_text = draw_deny["result"]["content"][0]["text"].as_str().unwrap();
        assert!(draw_text.contains("Deny"));

        // matedive_decide MUST enforce allowed_providers: Some([])
        gov.apply_remote_policy(dive_governance::PolicyBundle {
            policy_id: "deny-all-providers".into(),
            version: 2,
            allowed_modes: vec![Mode::DryRun],
            allowed_providers: Some(vec![]),
            extra_deny_substrings: vec![],
            require_confirm_for_all_mutations: false,
            allow_drive_mode: false,
            max_actions_per_minute: 10,
        })
        .await
        .unwrap();
        let dec = handle_jsonrpc(
            &handler,
            json!({"jsonrpc":"2.0","id":23,"method":"tools/call","params":{"name":"matedive_decide","arguments":{"text":"hello","questions":[{"name":"q","instructions":"rate"}]}}}),
        )
        .await
        .unwrap();
        assert_eq!(dec["result"]["isError"], true);
        let audits = dive_governance::AuditSink::recent(gov.as_ref(), 20).await;
        assert!(audits.iter().any(|e| e.event_type == "egress.blocked"));

        // matedive_set_mode MUST deny Drive without local consent
        let set_drive = handle_jsonrpc(
            &handler,
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"matedive_set_mode","arguments":{"mode":"drive"}}}),
        )
        .await
        .unwrap();
        assert_eq!(set_drive["result"]["isError"], true);

        // matedive_stop MUST trigger kill switch
        let stop = handle_jsonrpc(
            &handler,
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"matedive_stop","arguments":{}}}),
        )
        .await
        .unwrap();
        assert_eq!(stop["result"]["isError"], false);
        assert!(session.kill_switch.is_killed());
    }

    #[tokio::test]
    async fn matedive_run_task_executes_background_brain_and_reports_completed() {
        let gov = Arc::new(LocalGovernance::new(None));
        let session = Arc::new(Session::new(fake_backends(), gov));
        let provider = Arc::new(dive_model::FakeProvider::scripted(vec![
            "say \"working\"\ndone \"mcp background done\"\n".to_string(),
        ]));
        let handler =
            SessionMcpHandler::new(session, Arc::new(LocalDecider)).with_provider(provider);

        let started = handler
            .call_tool("matedive_run_task", json!({ "prompt": "complete a multi-step check" }))
            .await
            .unwrap();
        let tid = started["task_id"].as_str().unwrap().to_string();
        assert_eq!(started["status"], "Running");

        let mut final_status = String::new();
        for _ in 0..50 {
            let st =
                handler.call_tool("matedive_task_status", json!({ "task_id": tid })).await.unwrap();
            let s = st["status"].as_str().unwrap_or("").to_string();
            if s != "Running" {
                final_status = s;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(final_status, "Completed");
    }

    #[tokio::test]
    async fn matedive_stop_aborts_in_flight_background_task() {
        struct PendingProvider;
        #[async_trait]
        impl Provider for PendingProvider {
            fn name(&self) -> &str {
                "fake:pending"
            }
            fn is_offline(&self) -> bool {
                true
            }
            async fn stream(
                &self,
                _req: dive_model::StreamRequest,
            ) -> Result<dive_model::ProviderStream, dive_model::ProviderError> {
                std::future::pending().await
            }
        }

        let gov = Arc::new(LocalGovernance::new(None));
        let session = Arc::new(Session::new(fake_backends(), gov));
        let handler = SessionMcpHandler::new(session.clone(), Arc::new(LocalDecider))
            .with_provider(Arc::new(PendingProvider));

        let started = handler
            .call_tool("matedive_run_task", json!({ "prompt": "long hanging task" }))
            .await
            .unwrap();
        let tid = started["task_id"].as_str().unwrap().to_string();
        assert_eq!(started["status"], "Running");

        tokio::time::sleep(std::time::Duration::from_millis(15)).await;
        handler.call_tool("matedive_stop", json!({})).await.unwrap();

        let st =
            handler.call_tool("matedive_task_status", json!({ "task_id": tid })).await.unwrap();
        assert_eq!(st["status"], "Stopped");
        assert!(session.kill_switch.is_killed());
    }
}
