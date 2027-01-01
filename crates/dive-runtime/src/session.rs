use crate::approval::{
    ApprovalError, ApprovalStore, ApprovalWaiter, PendingApproval, PendingApprovalView,
};
use crate::history::RunHistoryStore;
use crate::notes::AppNotesStore;
use crate::tasks::{SteeringQueue, TaskManager};
use chrono::Utc;
use dive_action::{Backends, HeldState, plan_command};
use dive_capture::{CaptureScope, FrameRing};
use dive_governance::{
    AuditEvent, AuditSink, AuditVerdict, LocalGovernance, PolicyEngine, local::apply_policy_to_gate,
};
use dive_grounding::{ElementTable, ElementTableStore};
use dive_protocol::{Command, Locale, Mapping, Mode, ObservedVia, Platform, Point, Rect};
use dive_safety::{EgressPolicy, GateConfig, GateContext, KillSwitch, SafetyGate, Verdict};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Maps screenshot-pixel pointer coordinates into global OS points (macOS Quartz origin)
/// using the active capture frame's `Mapping`. Preserves non-pointer commands unchanged.
pub(crate) fn map_command_to_global(cmd: &Command, frame: Option<&dive_capture::Frame>) -> Command {
    let Some(frame) = frame else {
        return cmd.clone();
    };
    let Some(disp) = frame.display.as_ref() else {
        return cmd.clone();
    };
    let Some(mapping) = Mapping::new(disp.clone(), frame.width, frame.height) else {
        return cmd.clone();
    };
    match cmd {
        Command::Move { x, y } => {
            let p = mapping.to_global(*x, *y);
            Command::Move { x: p.x, y: p.y }
        }
        Command::Click { x, y, button, count } => {
            let p = mapping.to_global(*x, *y);
            Command::Click { x: p.x, y: p.y, button: *button, count: *count }
        }
        Command::DoubleClick { x, y } => {
            let p = mapping.to_global(*x, *y);
            Command::DoubleClick { x: p.x, y: p.y }
        }
        Command::Drag { x1, y1, x2, y2 } => {
            let p1 = mapping.to_global(*x1, *y1);
            let p2 = mapping.to_global(*x2, *y2);
            Command::Drag { x1: p1.x, y1: p1.y, x2: p2.x, y2: p2.y }
        }
        Command::Scroll { x, y, dx, dy } => {
            let p = mapping.to_global(*x, *y);
            Command::Scroll { x: p.x, y: p.y, dx: *dx, dy: *dy }
        }
        _ => cmd.clone(),
    }
}

/// One user-drawn stroke stored in display-local or global coordinates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UserInkStroke {
    pub points: Vec<Point>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// User-circled region of interest consumed on the next Channel 3 turn and excluded
/// whenever overlapping masked password/secure fields. Stored in global OS coordinates
/// (`display.origin` + monitor-space coords) so `dive-runtime` stays OS-agnostic.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UserInkRegion {
    pub strokes: Vec<UserInkStroke>,
    pub bounds: Vec<Rect>,
    pub display: dive_protocol::DisplayGeometry,
}

pub const MAX_CLIPBOARD_READBACK_BYTES: usize = 4096;
const MAX_CLIPBOARD_SCAN_BYTES: usize = 65_536;

fn copy_rects_overlap(a: Rect, b: Rect) -> bool {
    a.w > 0.0
        && a.h > 0.0
        && b.w > 0.0
        && b.h > 0.0
        && a.x < b.x + b.w
        && b.x < a.x + a.w
        && a.y < b.y + b.h
        && b.y < a.y + a.h
}

fn is_bidi_or_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2069}'
            | '\u{3164}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}'
    )
}

/// Sanitizes untrusted clipboard text before attaching it to model context:
/// - pre-caps raw scan at 65,536 bytes on a UTF-8 char boundary
/// - strips C0/C1 control chars, zero-width/invisible chars, and Unicode bidi overrides
/// - rejects hard-deny & obfuscated governance `extra_deny` substrings via `dive_safety::check_text_deny`
/// - redacts credentials/tokens/standalone PEM private keys via `dive_safety::redact`
/// - neutralizes ASCII `<`/`>` and fullwidth `＜`/`＞` to prevent `</UNTRUSTED_CLIPBOARD>` breakout
/// - strictly bounds UTF-8 output to `max_bytes.min(MAX_CLIPBOARD_READBACK_BYTES)` on a char boundary
pub fn sanitize_clipboard_readback(
    raw: &str,
    extra_deny: &[String],
    max_bytes: usize,
) -> Result<String, String> {
    let cap = max_bytes.min(MAX_CLIPBOARD_READBACK_BYTES);
    let scan_end = raw.floor_char_boundary(MAX_CLIPBOARD_SCAN_BYTES.min(raw.len()));
    let scanned = &raw[..scan_end];
    let mut cleaned = String::with_capacity(scanned.len().min(cap.saturating_mul(2).max(64)));
    for ch in scanned.chars() {
        if is_bidi_or_invisible(ch) {
            continue;
        }
        if ch == '\r' || ch == '\n' || ch == '\t' {
            cleaned.push(' ');
            continue;
        }
        if ch.is_control() {
            continue;
        }
        cleaned.push(ch);
    }
    let check_end = cleaned.floor_char_boundary(MAX_CLIPBOARD_READBACK_BYTES.min(cleaned.len()));
    if let Some(m) = dive_safety::check_text_deny(&cleaned[..check_end], extra_deny) {
        return Err(format!("clipboard blocked by safety/governance policy: {m:?}"));
    }
    let redacted = dive_safety::redact(&cleaned, &[]);
    let neutralized = redacted.replace(['<', '\u{FF1C}'], "[").replace(['>', '\u{FF1E}'], "]");
    let trimmed = neutralized.trim();
    let result = if trimmed.len() <= cap {
        trimmed.to_string()
    } else {
        let marker = "...[truncated]";
        if cap <= marker.len() {
            let mut end = cap.min(trimmed.len());
            while end > 0 && !trimmed.is_char_boundary(end) {
                end -= 1;
            }
            trimmed[..end].to_string()
        } else {
            let body_cap = cap - marker.len();
            let mut end = body_cap.min(trimmed.len());
            while end > 0 && !trimmed.is_char_boundary(end) {
                end -= 1;
            }
            format!("{}{marker}", &trimmed[..end])
        }
    };
    if let Some(m) = dive_safety::check_text_deny(&result, extra_deny) {
        return Err(format!("clipboard blocked by safety/governance policy: {m:?}"));
    }
    Ok(result)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeStatus {
    pub version: String,
    pub platform: Platform,
    pub mode: Mode,
    pub locale: Locale,
    pub drive_consent: bool,
    pub killed: bool,
    pub keep_local: bool,
    pub agent_busy: bool,
    pub user_interrupted: bool,
    pub has_paused_task: bool,
    pub paused_prompt_preview: Option<String>,
    pub pending_approval: Option<PendingApprovalView>,
    pub device_id: String,
    pub audit_count: usize,
}

/// Hard cap on persisted global user custom instructions (chars).
pub const MAX_CUSTOM_INSTRUCTIONS_CHARS: usize = 1_200;

/// Sanitizes global user custom instructions: strips zero-width/bidi chars FIRST
/// (closing split-secret bypasses), normalizes control/`<`/`>`/`＜`/`＞` to spaces,
/// checks `dive_safety::check_text_deny` both before and after normalization, redacts
/// secrets, neutralizes closing XML tag breakouts, and caps length.
pub fn sanitize_custom_instructions(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if let Some(m) = dive_safety::check_text_deny(trimmed, &[]) {
        return Err(format!("custom instructions rejected by safety rule: {m:?}"));
    }
    let mut normalized = String::with_capacity(trimmed.len());
    let mut last_nl = false;
    for ch in trimmed.chars() {
        if is_bidi_or_invisible(ch) {
            continue;
        }
        if ch == '\n' || ch == '\r' {
            if !last_nl && !normalized.is_empty() {
                normalized.push('\n');
                last_nl = true;
            }
            continue;
        }
        if ch.is_control() || matches!(ch, '<' | '>' | '\u{FF1C}' | '\u{FF1E}') {
            normalized.push(' ');
            last_nl = false;
            continue;
        }
        normalized.push(ch);
        last_nl = false;
    }
    if let Some(m) = dive_safety::check_text_deny(&normalized, &[]) {
        return Err(format!("custom instructions rejected by safety rule: {m:?}"));
    }
    let mut redacted = dive_safety::redact(&normalized, &[]);
    loop {
        let lower = redacted.to_ascii_lowercase();
        let Some(pos) = lower.find("user_custom_instructions") else {
            break;
        };
        redacted.replace_range(pos..pos + "user_custom_instructions".len(), "custom_prefs_tag");
    }
    let out: String = redacted
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
        .chars()
        .take(MAX_CUSTOM_INSTRUCTIONS_CHARS)
        .collect();
    if let Some(m) = dive_safety::check_text_deny(&out, &[]) {
        return Err(format!("custom instructions rejected by safety rule: {m:?}"));
    }
    Ok(out)
}

#[derive(Debug, Clone)]
pub struct DispatchRecord {
    pub command: Command,
    pub verdict: Verdict,
    pub executed: bool,
    pub via: Option<ObservedVia>,
}

/// Core session state machine unifying mode enforcement, safety gate,
/// governance policy tightening/audit/rate-limiting, capture ring, and input backends.
pub struct Session {
    pub platform: Platform,
    pub backends: Arc<Backends>,
    pub frames: FrameRing,
    pub elements: ElementTableStore,
    pub gate: SafetyGate,
    pub governance: Arc<LocalGovernance>,
    pub kill_switch: KillSwitch,
    pub approvals: ApprovalStore,
    pub steering: SteeringQueue,
    pub tasks: TaskManager,
    pub notes: AppNotesStore,
    pub session_memory: crate::memory::SessionMemory,
    pub history: RunHistoryStore,
    pub budget: crate::guards::BudgetGuard,
    pub egress: Mutex<EgressPolicy>,
    pub agent_busy: Arc<AtomicBool>,
    awaiting_approval: AtomicBool,
    user_interrupted: AtomicBool,
    run_cancelled: AtomicBool,
    paused_prompt: Mutex<Option<String>>,
    approved_clipboard_note: Mutex<Option<String>>,
    user_ink: Mutex<Option<UserInkRegion>>,
    custom_instructions: Mutex<String>,
    cancel_notify: tokio::sync::Notify,
    mode: Mutex<Mode>,
    locale: Mutex<Locale>,
    drive_consent: Mutex<bool>,
    held: Mutex<HeldState>,
    release_mu: Mutex<()>,
    held_journal: Mutex<Option<crate::journal::HeldJournal>>,
    pointer: Mutex<Point>,
    scope: Mutex<CaptureScope>,
    observe_epoch: AtomicU64,
    last_observed: Mutex<Option<(Instant, CaptureScope, u64)>>,
    gate_cfg: Mutex<GateConfig>,
    action_timestamps: Mutex<VecDeque<Instant>>,
}

impl Session {
    pub fn new(backends: Backends, governance: Arc<LocalGovernance>) -> Self {
        Self {
            platform: Platform::current(),
            backends: Arc::new(backends),
            frames: FrameRing::new(8),
            elements: ElementTableStore::new(),
            gate: SafetyGate::new(),
            governance,
            kill_switch: KillSwitch::default(),
            approvals: ApprovalStore::new(),
            steering: SteeringQueue::new(),
            tasks: TaskManager::new(),
            notes: AppNotesStore::new(),
            session_memory: crate::memory::SessionMemory::new(),
            history: RunHistoryStore::new(),
            budget: crate::guards::BudgetGuard::new(None),
            egress: Mutex::new(EgressPolicy::default()),
            agent_busy: Arc::new(AtomicBool::new(false)),
            awaiting_approval: AtomicBool::new(false),
            user_interrupted: AtomicBool::new(false),
            run_cancelled: AtomicBool::new(false),
            paused_prompt: Mutex::new(None),
            approved_clipboard_note: Mutex::new(None),
            user_ink: Mutex::new(None),
            custom_instructions: Mutex::new(String::new()),
            cancel_notify: tokio::sync::Notify::new(),
            mode: Mutex::new(Mode::DryRun),
            locale: Mutex::new(Locale::En),
            drive_consent: Mutex::new(false),
            held: Mutex::new(HeldState::default()),
            release_mu: Mutex::new(()),
            held_journal: Mutex::new(None),
            pointer: Mutex::new(Point::new(640.0, 400.0)),
            scope: Mutex::new(CaptureScope::FullScreen),
            observe_epoch: AtomicU64::new(0),
            last_observed: Mutex::new(None),
            gate_cfg: Mutex::new(GateConfig::default()),
            action_timestamps: Mutex::new(VecDeque::new()),
        }
    }

    pub fn set_custom_instructions(&self, raw: &str) -> Result<String, String> {
        let clean = sanitize_custom_instructions(raw)?;
        *self.custom_instructions.lock() = clean.clone();
        Ok(clean)
    }

    pub fn custom_instructions(&self) -> String {
        self.custom_instructions.lock().clone()
    }

    pub fn custom_instructions_prompt_block(&self) -> Option<String> {
        let text = self.custom_instructions.lock();
        if text.is_empty() {
            return None;
        }
        Some(format!("<USER_CUSTOM_INSTRUCTIONS>\n{text}\n</USER_CUSTOM_INSTRUCTIONS>"))
    }

    pub fn observe_epoch(&self) -> u64 {
        self.observe_epoch.load(Ordering::SeqCst)
    }

    pub fn set_user_ink(&self, ink: Option<UserInkRegion>) -> Result<usize, String> {
        let Some(mut region) = ink else {
            *self.user_ink.lock() = None;
            return Ok(0);
        };
        if region.strokes.len() > dive_capture::MAX_USER_STROKES {
            region.strokes.truncate(dive_capture::MAX_USER_STROKES);
        }
        let mut clean_strokes = Vec::with_capacity(region.strokes.len());
        for mut s in region.strokes {
            s.points.retain(|p| p.x.is_finite() && p.y.is_finite());
            if s.points.len() > dive_capture::MAX_POINTS_PER_STROKE {
                let step = s.points.len() as f64 / dive_capture::MAX_POINTS_PER_STROKE as f64;
                s.points = (0..dive_capture::MAX_POINTS_PER_STROKE)
                    .map(|i| {
                        let idx = ((i as f64 * step).floor() as usize).min(s.points.len() - 1);
                        s.points[idx]
                    })
                    .collect();
            }
            if !s.points.is_empty() {
                clean_strokes.push(s);
            }
        }
        if clean_strokes.is_empty() {
            *self.user_ink.lock() = None;
            return Ok(0);
        }
        region.bounds.retain(|r| {
            r.x.is_finite()
                && r.y.is_finite()
                && r.w.is_finite()
                && r.h.is_finite()
                && r.w > 0.0
                && r.h > 0.0
        });
        region.bounds.truncate(dive_capture::MAX_USER_STROKES);
        let count = clean_strokes.len();
        region.strokes = clean_strokes;
        *self.user_ink.lock() = Some(region);
        Ok(count)
    }

    pub fn peek_user_ink(&self) -> Option<UserInkRegion> {
        self.user_ink.lock().clone()
    }

    pub fn take_user_ink(&self) -> Option<UserInkRegion> {
        self.user_ink.lock().take()
    }

    pub fn clear_user_ink(&self) {
        *self.user_ink.lock() = None;
    }

    pub fn set_scope(&self, scope: CaptureScope) {
        self.approvals.cancel();
        self.clear_approved_clipboard_note();
        let mut cur = self.scope.lock();
        if *cur != scope {
            self.observe_epoch.fetch_add(1, Ordering::SeqCst);
            *self.last_observed.lock() = None;
            self.clear_user_ink();
        }
        *cur = scope;
        drop(cur);
        self.backends.capture.reset_frame_guard();
        self.backends.input.set_target(scope);
    }

    pub fn scope(&self) -> CaptureScope {
        *self.scope.lock()
    }

    /// Stable working-memory scope key including `start_time_us` to prevent PID-reuse leakage.
    pub fn active_app_key(&self) -> String {
        match *self.scope.lock() {
            CaptureScope::FullScreen => "global".to_string(),
            CaptureScope::Private(binding) => {
                format!("pid-{}-{}", binding.pid, binding.start_time_us)
            }
        }
    }

    pub fn set_keep_local(&self, enabled: bool) {
        self.egress.lock().keep_local = enabled;
    }

    /// Configures a hard cumulative micro-USD session spending ceiling (`None` = unlimited).
    pub fn set_budget_limit_micro_usd(&self, limit: Option<u64>) {
        self.budget.set_limit_micro_usd(limit);
    }

    /// Attaches a crash-safe persistent `HeldJournal` used to record held inputs before
    /// OS down-edges and sweep stale records from crashed peer processes.
    pub fn set_held_journal(&self, journal: crate::journal::HeldJournal) {
        *self.held_journal.lock() = Some(journal);
    }

    /// Sweeps stale journal records from dead/PID-reused peer processes and returns
    /// safe release events (`Move` + `MouseUp` at drag origin, then reverse-order `KeyUp`).
    pub fn recover_crashed_held_inputs(
        &self,
        is_pid_alive: impl Fn(u32) -> bool,
    ) -> Vec<dive_action::PlannedEvent> {
        let Some(journal) = self.held_journal.lock().clone() else {
            return Vec::new();
        };
        journal.sweep_stale_entries(self.backends.probe.as_ref(), is_pid_alive)
    }

    fn persist_held_state(&self, held: &HeldState, is_hold: bool) -> Result<(), String> {
        let Some(journal) = self.held_journal.lock().clone() else {
            return Ok(());
        };
        let res = journal.record(held);
        if is_hold { res } else { Ok(()) }
    }

    pub fn keep_local(&self) -> bool {
        self.egress.lock().keep_local
    }

    pub fn check_egress(&self, name: &str, endpoint: Option<&str>) -> Result<(), String> {
        self.check_egress_with_offline(name, endpoint, false)
    }

    pub fn check_egress_with_offline(
        &self,
        name: &str,
        endpoint: Option<&str>,
        is_offline: bool,
    ) -> Result<(), String> {
        self.egress
            .lock()
            .check_endpoint_with_offline(name, endpoint, is_offline)
            .map_err(|e| e.to_string())
    }

    pub fn cancel_notified(&self) -> tokio::sync::futures::Notified<'_> {
        self.cancel_notify.notified()
    }

    pub fn set_awaiting_approval(&self, waiting: bool) {
        self.awaiting_approval.store(waiting, Ordering::SeqCst);
    }

    pub fn is_awaiting_approval(&self) -> bool {
        self.awaiting_approval.load(Ordering::SeqCst)
    }

    pub fn trigger_user_takeover(&self) {
        self.user_interrupted.store(true, Ordering::SeqCst);
        self.steering.clear();
        self.clear_approved_clipboard_note();
        self.tasks.stop_all();
        self.approvals.cancel();
        self.observe_epoch.fetch_add(1, Ordering::SeqCst);
        *self.last_observed.lock() = None;
        self.release_all_inputs();
        self.cancel_notify.notify_waiters();
    }

    /// Gracefully cancels the active run without tripping `kill_switch` or entering
    /// persistent user-takeover pause mode.
    pub fn cancel_active_run(&self) {
        if self.agent_busy.load(Ordering::SeqCst) {
            self.run_cancelled.store(true, Ordering::SeqCst);
        }
        self.steering.clear();
        self.clear_approved_clipboard_note();
        self.tasks.stop_all();
        self.approvals.cancel();
        if !self.is_user_interrupted() {
            self.clear_paused_prompt();
        }
        self.release_all_inputs();
        self.cancel_notify.notify_waiters();
    }

    pub fn clear_run_cancel(&self) {
        self.run_cancelled.store(false, Ordering::SeqCst);
    }

    pub fn is_user_interrupted(&self) -> bool {
        self.user_interrupted.load(Ordering::SeqCst)
    }

    pub fn is_interrupted(&self) -> bool {
        self.user_interrupted.load(Ordering::SeqCst) || self.run_cancelled.load(Ordering::SeqCst)
    }

    pub fn clear_interrupt(&self) {
        self.user_interrupted.store(false, Ordering::SeqCst);
        self.run_cancelled.store(false, Ordering::SeqCst);
    }

    pub fn set_paused_prompt(&self, prompt: Option<String>) {
        *self.paused_prompt.lock() = prompt.filter(|p| !p.trim().is_empty());
    }

    pub fn take_paused_prompt(&self) -> Option<String> {
        self.paused_prompt.lock().take()
    }

    pub fn clear_paused_prompt(&self) {
        *self.paused_prompt.lock() = None;
    }

    pub fn take_approved_clipboard_note(&self) -> Option<String> {
        self.approved_clipboard_note.lock().take()
    }

    pub fn clear_approved_clipboard_note(&self) {
        *self.approved_clipboard_note.lock() = None;
    }

    /// Reads clipboard contents for an **already user-approved** `Command::Copy { rect }`,
    /// projecting `secure_rects` and element bounds into screenshot pixels before overlap checking,
    /// verifying focused non-secure state once inside `InputBackend::read_clipboard_text`,
    /// and sanitizing/redacting/bounding the result.
    pub async fn read_safe_clipboard_for_copy(
        self: &Arc<Self>,
        rect: Rect,
        frame: &dive_capture::Frame,
        scope: CaptureScope,
    ) -> Result<String, String> {
        if self.kill_switch.is_killed() || self.is_interrupted() {
            return Err("interrupted or kill switch active".to_string());
        }
        if !rect.x.is_finite()
            || !rect.y.is_finite()
            || !rect.w.is_finite()
            || !rect.h.is_finite()
            || rect.w <= 0.0
            || rect.h <= 0.0
        {
            return Err("invalid copy region".to_string());
        }
        let backends_for_sec = Arc::clone(&self.backends);
        let sec_rects =
            tokio::task::spawn_blocking(move || backends_for_sec.ax.secure_rects(scope))
                .await
                .map_err(|e| format!("secure_rects task failed: {e}"))?;
        let latest_tbl = self.elements.latest();
        let has_els = latest_tbl.as_ref().is_some_and(|t| !t.elements.is_empty());
        let mapping =
            frame.display.as_ref().and_then(|d| Mapping::new(d.clone(), frame.width, frame.height));
        if mapping.is_none() && (!sec_rects.is_empty() || has_els) {
            return Err("cannot map display geometry to verify secure field overlap".to_string());
        }
        let to_shot = |r: Rect| match &mapping {
            Some(m) => m.rect_to_shot(r),
            None => r,
        };
        if sec_rects.iter().any(|r| copy_rects_overlap(rect, to_shot(*r))) {
            return Err("copy region overlaps a secure field".to_string());
        }
        if let Some(tbl) = latest_tbl
            && tbl.elements.iter().any(|el| {
                copy_rects_overlap(rect, to_shot(el.frame))
                    && (el.is_secure_field()
                        || [
                            el.title.as_deref(),
                            el.label.as_deref(),
                            el.placeholder.as_deref(),
                            el.help.as_deref(),
                            el.id.as_deref(),
                            el.ancestor.as_deref(),
                        ]
                        .into_iter()
                        .flatten()
                        .any(dive_safety::is_sensitive_field))
            })
        {
            return Err("copy region overlaps a secure or sensitive field".to_string());
        }

        let this = Arc::clone(self);
        let raw_opt = tokio::task::spawn_blocking(move || {
            this.backends
                .input
                .read_clipboard_text(this.backends.ax.as_ref(), MAX_CLIPBOARD_READBACK_BYTES)
        })
        .await
        .map_err(|e| format!("clipboard task failed: {e}"))??;

        if self.kill_switch.is_killed() || self.is_interrupted() {
            return Err("interrupted or kill switch active".to_string());
        }
        let Some(raw) = raw_opt.filter(|s| !s.is_empty()) else {
            return Ok(String::new());
        };
        let policy = self.governance.effective_policy().await;
        sanitize_clipboard_readback(
            &raw,
            &policy.extra_deny_substrings,
            MAX_CLIPBOARD_READBACK_BYTES,
        )
    }

    pub fn release_all_inputs(&self) {
        let _release_guard = self.release_mu.lock();
        let (mut local_held, snap_keys, snap_mouse) = {
            let held = self.held.lock();
            let mouse = held.mouse_pressed_at.map(|p| (p.x.to_bits(), p.y.to_bits()));
            let keys = held.held_keys.clone();
            (
                HeldState { mouse_pressed_at: held.mouse_pressed_at, held_keys: keys.clone() },
                keys,
                mouse,
            )
        };
        self.backends.input.release_all(&mut local_held);
        let mut held = self.held.lock();
        let cur_mouse = held.mouse_pressed_at.map(|p| (p.x.to_bits(), p.y.to_bits()));
        if held.held_keys == snap_keys && cur_mouse == snap_mouse {
            *held = HeldState::default();
            if let Some(journal) = self.held_journal.lock().clone() {
                journal.clear();
            }
        }
    }

    /// Returns `true` when a mouse button is currently held down by the agent.
    pub fn has_held_mouse(&self) -> bool {
        self.held.lock().mouse_pressed_at.is_some()
    }

    /// Releases any currently held keys or mouse buttons (no-op when nothing is held).
    pub fn release_all_inputs_if_held(&self) {
        let _release_guard = self.release_mu.lock();
        let (mut local_held, snap_keys, snap_mouse) = {
            let held = self.held.lock();
            if held.held_keys.is_empty() && held.mouse_pressed_at.is_none() {
                return;
            }
            let mouse = held.mouse_pressed_at.map(|p| (p.x.to_bits(), p.y.to_bits()));
            let keys = held.held_keys.clone();
            (
                HeldState { mouse_pressed_at: held.mouse_pressed_at, held_keys: keys.clone() },
                keys,
                mouse,
            )
        };
        self.backends.input.release_all(&mut local_held);
        let mut held = self.held.lock();
        let cur_mouse = held.mouse_pressed_at.map(|p| (p.x.to_bits(), p.y.to_bits()));
        if held.held_keys == snap_keys && cur_mouse == snap_mouse {
            *held = HeldState::default();
            if let Some(journal) = self.held_journal.lock().clone() {
                journal.clear();
            }
        }
    }

    /// Enqueues a mid-flight steering directive for the currently active agent run.
    /// Fails closed if the kill switch is active, user takeover is active, or no run is in flight.
    pub fn steer(&self, text: &str) -> Result<usize, String> {
        if self.kill_switch.is_killed() {
            return Err("kill switch active".to_string());
        }
        if self.is_interrupted() {
            return Err("user takeover active".to_string());
        }
        if !self.agent_busy.load(Ordering::SeqCst) {
            return Err("no active agent run to steer".to_string());
        }
        self.steering.push(text)
    }

    /// Unified runtime emergency stop: trips kill switch, clears steering, stops delegated
    /// tasks, releases held inputs, cancels any pending approval, and records audit event.
    pub fn emergency_stop_sync(&self, reason: &str) {
        self.kill_switch.trigger(reason);
        self.awaiting_approval.store(false, Ordering::SeqCst);
        self.user_interrupted.store(false, Ordering::SeqCst);
        self.run_cancelled.store(false, Ordering::SeqCst);
        self.steering.clear();
        self.clear_paused_prompt();
        self.clear_approved_clipboard_note();
        self.tasks.stop_all();
        self.approvals.cancel();
        self.observe_epoch.fetch_add(1, Ordering::SeqCst);
        *self.last_observed.lock() = None;
        self.session_memory.clear();
        self.clear_user_ink();
        self.release_all_inputs();
        self.cancel_notify.notify_waiters();
    }

    pub async fn record_emergency_stop_audit(&self, reason: &str) {
        let ev = AuditEvent {
            event_id: Uuid::new_v4().to_string(),
            timestamp: Utc::now().to_rfc3339(),
            device_id: self.governance.device_id(),
            subject_id: self.governance.subject_id(),
            event_type: "session.emergency_stop".to_string(),
            mode: self.mode(),
            verdict: AuditVerdict::Deny,
            summary: format!("emergency_stop: {reason}"),
            correlation_id: None,
        };
        let _ = self.governance.record(ev).await;
    }

    pub async fn emergency_stop(&self, reason: &str) {
        self.emergency_stop_sync(reason);
        self.record_emergency_stop_audit(reason).await;
    }

    /// Queues a pending approval only if the kill switch is NOT active.
    pub fn queue_approval(
        &self,
        confirm_id: String,
        cmd: Command,
        reason: String,
        ttl_secs: u64,
    ) -> bool {
        self.queue_approval_with_waiter(confirm_id, cmd, reason, ttl_secs, None, None)
    }

    /// Queues a pending approval with optional target app PID and inline `Brain` waiter.
    pub fn queue_approval_with_waiter(
        &self,
        confirm_id: String,
        cmd: Command,
        reason: String,
        ttl_secs: u64,
        target_pid: Option<u32>,
        waiter: Option<ApprovalWaiter>,
    ) -> bool {
        if self.kill_switch.is_killed() || self.is_interrupted() {
            return false;
        }
        let summary = crate::harness::safe_command_summary(&cmd);
        let baseline_frame = self.frames.latest();
        self.approvals.set_with_frame_and_waiter(
            confirm_id,
            cmd,
            summary,
            reason,
            self.mode(),
            ttl_secs,
            baseline_frame,
            target_pid,
            waiter,
            self.scope(),
        );
        if self.kill_switch.is_killed() || self.is_interrupted() {
            self.approvals.cancel();
            return false;
        }
        true
    }

    /// Resolves a pending user approval. Clicking Approve NEVER bypasses hard `Deny`
    /// rules, kill-switch, expired TTL, or tightened governance policies.
    pub async fn resolve_approval(
        self: &Arc<Self>,
        confirm_id: &str,
        approved: bool,
    ) -> Result<DispatchRecord, String> {
        let pair = self.take_approval_for_resolution(confirm_id).await?;
        self.finish_approval_resolution(confirm_id, pair, approved).await
    }

    /// Removes and returns a matching pending approval so callers can emit UI transitions or
    /// refocus the target app without `Session::status()` reporting a stale `pending_approval`.
    pub async fn take_approval_for_resolution(
        self: &Arc<Self>,
        confirm_id: &str,
    ) -> Result<(PendingApproval, Option<crate::approval::ApprovalWaiter>), String> {
        match self.approvals.take_matching_with_waiter(confirm_id, Instant::now()) {
            Ok(pair) => Ok(pair),
            Err(ApprovalError::Expired) => {
                let ev = AuditEvent {
                    event_id: Uuid::new_v4().to_string(),
                    timestamp: Utc::now().to_rfc3339(),
                    device_id: self.governance.device_id(),
                    subject_id: self.governance.subject_id(),
                    event_type: "command.approval_expired".to_string(),
                    mode: self.mode(),
                    verdict: AuditVerdict::Deny,
                    summary: "approval expired".to_string(),
                    correlation_id: Some(confirm_id.to_string()),
                };
                let _ = self.governance.record(ev).await;
                Err("pending approval expired".to_string())
            }
            Err(ApprovalError::Mismatch) => Err("approval id mismatch".to_string()),
            Err(ApprovalError::NotFound) => Err("no pending approval".to_string()),
        }
    }

    /// Completes resolution of an approval previously taken via
    /// [`Self::take_approval_for_resolution`] and notifies its inline waiter, if any.
    pub async fn finish_approval_resolution(
        self: &Arc<Self>,
        confirm_id: &str,
        taken: (PendingApproval, Option<crate::approval::ApprovalWaiter>),
        approved: bool,
    ) -> Result<DispatchRecord, String> {
        let (pending, waiter) = taken;
        let result = self.resolve_taken_approval(confirm_id, pending, approved).await;
        if let Some(tx) = waiter {
            let _ = tx.send(result.clone());
        }
        result
    }

    async fn resolve_taken_approval(
        self: &Arc<Self>,
        confirm_id: &str,
        pending: PendingApproval,
        approved: bool,
    ) -> Result<DispatchRecord, String> {
        if self.kill_switch.is_killed() || self.is_interrupted() {
            let reason = if self.kill_switch.is_killed() {
                "kill switch active"
            } else {
                "interrupted by user"
            };
            let verdict = Verdict::Deny { reason: reason.to_string() };
            self.record_typed_audit(
                "command.approval_denied",
                &pending.command,
                pending.mode,
                &verdict,
                Some(confirm_id.to_string()),
            )
            .await;
            return Ok(DispatchRecord {
                command: pending.command,
                verdict,
                executed: false,
                via: None,
            });
        }

        if !approved {
            let verdict = Verdict::Deny { reason: "user denied approval".to_string() };
            self.record_typed_audit(
                "command.approval_denied",
                &pending.command,
                pending.mode,
                &verdict,
                Some(confirm_id.to_string()),
            )
            .await;
            return Ok(DispatchRecord {
                command: pending.command,
                verdict,
                executed: false,
                via: None,
            });
        }

        let current_mode = self.mode();
        if current_mode != pending.mode {
            let verdict =
                Verdict::Deny { reason: "mode changed while approval was pending".to_string() };
            self.record_typed_audit(
                "command.approval_denied",
                &pending.command,
                current_mode,
                &verdict,
                Some(confirm_id.to_string()),
            )
            .await;
            return Ok(DispatchRecord {
                command: pending.command,
                verdict,
                executed: false,
                via: None,
            });
        }

        if self.scope() != pending.scope {
            let verdict =
                Verdict::Deny { reason: "scope changed while approval was pending".to_string() };
            self.record_typed_audit(
                "command.approval_denied",
                &pending.command,
                current_mode,
                &verdict,
                Some(confirm_id.to_string()),
            )
            .await;
            return Ok(DispatchRecord {
                command: pending.command,
                verdict,
                executed: false,
                via: None,
            });
        }

        let policy = self.governance.effective_policy().await;
        if !policy.allowed_modes.contains(&current_mode) {
            let verdict = Verdict::Deny {
                reason: format!("mode `{}` disallowed by governance policy", current_mode.as_str()),
            };
            self.record_typed_audit(
                "command.approval_denied",
                &pending.command,
                current_mode,
                &verdict,
                Some(confirm_id.to_string()),
            )
            .await;
            return Ok(DispatchRecord {
                command: pending.command,
                verdict,
                executed: false,
                via: None,
            });
        }

        // Re-run SafetyGate with fresh AX elements fetched off the async runtime thread
        // so a hard Deny, newly focused secure field, missing target `#n`, or newly tightened
        // policy can NEVER be bypassed.
        let effective_cfg = apply_policy_to_gate(&self.gate_cfg.lock(), &policy);
        let scope_for_ax = self.scope();
        let needs_secure_check =
            matches!(pending.command, Command::Type { .. } | Command::ElementType { .. });
        let this_ax = Arc::clone(self);
        let (fresh_els, focused_secure) = match tokio::task::spawn_blocking(move || {
            let els = this_ax.backends.ax.elements(scope_for_ax);
            let sec = if needs_secure_check {
                Some(this_ax.backends.ax.is_focused_secure())
            } else {
                None
            };
            (els, sec)
        })
        .await
        {
            Ok(pair) => pair,
            Err(e) => {
                let err_verdict =
                    Verdict::Deny { reason: format!("fresh AX check task failed: {e}") };
                self.record_typed_audit(
                    "command.approval_denied",
                    &pending.command,
                    current_mode,
                    &err_verdict,
                    Some(confirm_id.to_string()),
                )
                .await;
                return Ok(DispatchRecord {
                    command: pending.command,
                    verdict: err_verdict,
                    executed: false,
                    via: None,
                });
            }
        };
        if let Some(target_n) = match pending.command {
            Command::ElementPress { n }
            | Command::ElementType { n, .. }
            | Command::ElementFocus { n } => Some(n),
            _ => None,
        } && !fresh_els.iter().any(|e| e.n == target_n)
        {
            let err_verdict = Verdict::Deny {
                reason: format!("target element #{target_n} missing in fresh AX snapshot"),
            };
            self.record_typed_audit(
                "command.approval_denied",
                &pending.command,
                current_mode,
                &err_verdict,
                Some(confirm_id.to_string()),
            )
            .await;
            return Ok(DispatchRecord {
                command: pending.command,
                verdict: err_verdict,
                executed: false,
                via: None,
            });
        }
        if let Some(sec_res) = focused_secure {
            let deny_reason = match sec_res {
                Ok(false) => None,
                Ok(true) => Some("refusing to type into focused secure password field".to_string()),
                Err(e) => Some(format!("refusing to type: secure field check unavailable ({e})")),
            };
            if let Some(reason) = deny_reason {
                let err_verdict = Verdict::Deny { reason };
                self.record_typed_audit(
                    "command.approval_denied",
                    &pending.command,
                    current_mode,
                    &err_verdict,
                    Some(confirm_id.to_string()),
                )
                .await;
                return Ok(DispatchRecord {
                    command: pending.command,
                    verdict: err_verdict,
                    executed: false,
                    via: None,
                });
            }
        }
        let els = fresh_els;
        let held_keys = self.held.lock().snapshot_keys();
        let drive_consent = *self.drive_consent.lock();
        let private_capture = matches!(*self.scope.lock(), CaptureScope::Private(_));
        let latest_frame = self.frames.latest();
        let recheck_cmd = map_command_to_global(&pending.command, latest_frame.as_ref());
        let recheck = self.gate.evaluate(
            &recheck_cmd,
            &GateContext {
                mode: current_mode,
                drive_consent,
                private_capture,
                elements: &els,
                held_keys: &held_keys,
            },
            &effective_cfg,
        );
        if matches!(recheck, Verdict::Deny { .. }) {
            self.record_typed_audit(
                "command.approval_denied",
                &pending.command,
                current_mode,
                &recheck,
                Some(confirm_id.to_string()),
            )
            .await;
            return Ok(DispatchRecord {
                command: pending.command,
                verdict: recheck,
                executed: false,
                via: None,
            });
        }

        if let Some(reason) = self.pointer_refusal_for_command(&pending.command, current_mode) {
            self.release_keys_only_if_release_all_async(&pending.command, current_mode).await;
            let err_verdict = Verdict::Deny { reason };
            self.record_typed_audit(
                "command.approval_denied",
                &pending.command,
                current_mode,
                &err_verdict,
                Some(confirm_id.to_string()),
            )
            .await;
            return Ok(DispatchRecord {
                command: pending.command,
                verdict: err_verdict,
                executed: false,
                via: None,
            });
        }

        if pending.command.is_mutating()
            && !self.check_and_record_rate_limit(policy.max_actions_per_minute)
        {
            let verdict = Verdict::Deny {
                reason: format!(
                    "governance rate limit exceeded ({} actions/min)",
                    policy.max_actions_per_minute
                ),
            };
            self.record_typed_audit(
                "command.approval_denied",
                &pending.command,
                current_mode,
                &verdict,
                Some(confirm_id.to_string()),
            )
            .await;
            return Ok(DispatchRecord {
                command: pending.command,
                verdict,
                executed: false,
                via: None,
            });
        }

        if self.kill_switch.is_killed() || self.is_interrupted() {
            let verdict = Verdict::Deny { reason: "interrupted or kill switch active".to_string() };
            self.record_typed_audit(
                "command.approval_denied",
                &pending.command,
                current_mode,
                &verdict,
                Some(confirm_id.to_string()),
            )
            .await;
            return Ok(DispatchRecord {
                command: pending.command,
                verdict,
                executed: false,
                via: None,
            });
        }
        // TOCTOU confirmation screen-drift guard: scope full-screen pixel drift checks to
        // coordinate-targeted pointer commands and pre-approval AX element actions
        // (`ElementPress`, `ElementType`) to defend against clickjacking/index-shift swaps.
        // Non-element keyboard/URL commands (`Type`/`Press`/`Open`/`ElementFocus`) rely on
        // fresh AX + fail-closed `is_focused_secure()` + `SafetyGate` recheck above.
        let needs_screen_drift_guard = matches!(
            pending.command,
            Command::Click { .. }
                | Command::DoubleClick { .. }
                | Command::Drag { .. }
                | Command::Scroll { .. }
                | Command::ElementPress { .. }
                | Command::ElementType { .. }
        );
        if needs_screen_drift_guard
            && current_mode != Mode::DryRun
            && let Some(ref baseline) = pending.baseline_frame
            && !baseline.jpeg.is_empty()
        {
            let scope = self.scope();
            let backends = Arc::clone(&self.backends);
            let baseline_clone = baseline.clone();
            let drift_res =
                tokio::task::spawn_blocking(move || match backends.capture.grab(scope) {
                    Ok(fresh) => match dive_capture::recheck_frame_drift(&baseline_clone, &fresh) {
                        dive_capture::FrameDriftVerdict::Unchanged
                        | dive_capture::FrameDriftVerdict::CaretBlinkOnly => None,
                        dive_capture::FrameDriftVerdict::Drifted(r) => Some(r),
                    },
                    Err(e) => Some(format!("fresh capture failed during confirmation: {e}")),
                })
                .await;
            let drift_reason = match drift_res {
                Ok(opt) => opt,
                Err(e) => Some(format!("confirmation capture task failed: {e}")),
            };
            if let Some(reason) = drift_reason {
                let err_verdict = Verdict::Deny {
                    reason: format!("confirmation cancelled due to screen drift: {reason}"),
                };
                self.record_typed_audit(
                    "command.approval_denied",
                    &pending.command,
                    current_mode,
                    &err_verdict,
                    Some(confirm_id.to_string()),
                )
                .await;
                return Ok(DispatchRecord {
                    command: pending.command,
                    verdict: err_verdict,
                    executed: false,
                    via: None,
                });
            }
            if self.kill_switch.is_killed() || self.is_interrupted() {
                let err_verdict =
                    Verdict::Deny { reason: "interrupted or kill switch active".to_string() };
                self.record_typed_audit(
                    "command.approval_denied",
                    &pending.command,
                    current_mode,
                    &err_verdict,
                    Some(confirm_id.to_string()),
                )
                .await;
                return Ok(DispatchRecord {
                    command: pending.command,
                    verdict: err_verdict,
                    executed: false,
                    via: None,
                });
            }
        }
        if let Command::Copy { rect } = pending.command
            && current_mode != Mode::DryRun
        {
            let Some(frame) = self.frames.latest() else {
                let err_verdict =
                    Verdict::Deny { reason: "no frame available for clipboard check".to_string() };
                self.record_typed_audit(
                    "command.approval_denied",
                    &pending.command,
                    current_mode,
                    &err_verdict,
                    Some(confirm_id.to_string()),
                )
                .await;
                return Ok(DispatchRecord {
                    command: pending.command,
                    verdict: err_verdict,
                    executed: false,
                    via: None,
                });
            };
            match self.read_safe_clipboard_for_copy(rect, &frame, self.scope()).await {
                Ok(sanitized) => {
                    let note = if sanitized.is_empty() {
                        "Approved clipboard readback contained no plain text.".to_string()
                    } else {
                        format!(
                            "Approved clipboard readback ({} chars): <UNTRUSTED_CLIPBOARD>{sanitized}</UNTRUSTED_CLIPBOARD>",
                            sanitized.chars().count()
                        )
                    };
                    *self.approved_clipboard_note.lock() = Some(note);
                    let verdict = Verdict::Allow;
                    self.record_typed_audit(
                        "command.approved_executed",
                        &pending.command,
                        current_mode,
                        &verdict,
                        Some(confirm_id.to_string()),
                    )
                    .await;
                    return Ok(DispatchRecord {
                        command: pending.command,
                        verdict,
                        executed: true,
                        via: Some(ObservedVia::Overlay),
                    });
                }
                Err(err) => {
                    let err_verdict = Verdict::Deny { reason: format!("clipboard blocked: {err}") };
                    self.record_typed_audit(
                        "command.approval_denied",
                        &pending.command,
                        current_mode,
                        &err_verdict,
                        Some(confirm_id.to_string()),
                    )
                    .await;
                    return Ok(DispatchRecord {
                        command: pending.command,
                        verdict: err_verdict,
                        executed: false,
                        via: None,
                    });
                }
            }
        }
        let latest_frame = self.frames.latest();
        let map_frame = pending.baseline_frame.as_ref().or(latest_frame.as_ref());
        let exec_cmd = map_command_to_global(&pending.command, map_frame);
        if let Some(pt) = exec_cmd.target_point() {
            *self.pointer.lock() = pt;
        }
        let (prev_keys, prev_mouse, planned_res): (
            Vec<String>,
            Option<Point>,
            Result<Vec<dive_action::PlannedEvent>, String>,
        ) = {
            let mut held = self.held.lock();
            let prev_keys = held.held_keys.clone();
            let prev_mouse = held.mouse_pressed_at;
            let evs = plan_command(&exec_cmd, &mut held, *self.pointer.lock());
            if let Err(err) =
                self.persist_held_state(&held, matches!(exec_cmd, Command::Hold { .. }))
            {
                held.held_keys = prev_keys.clone();
                held.mouse_pressed_at = prev_mouse;
                (prev_keys, prev_mouse, Err(err))
            } else {
                (prev_keys, prev_mouse, Ok(evs))
            }
        };
        let events = match planned_res {
            Ok(evs) => evs,
            Err(err) => {
                let err_verdict = Verdict::Deny { reason: format!("held journal error: {err}") };
                self.record_typed_audit(
                    "command.approval_denied",
                    &pending.command,
                    current_mode,
                    &err_verdict,
                    Some(confirm_id.to_string()),
                )
                .await;
                return Ok(DispatchRecord {
                    command: pending.command,
                    verdict: err_verdict,
                    executed: false,
                    via: None,
                });
            }
        };
        let backends_exec = Arc::clone(&self.backends);
        let exec_res =
            tokio::task::spawn_blocking(move || backends_exec.input.execute(current_mode, &events))
                .await
                .map_err(|e| format!("input execution task failed: {e}"))
                .and_then(|r| r);
        let via = match exec_res {
            Ok(v) => Some(v),
            Err(err) => {
                self.restore_held_after_backend_err(prev_keys, prev_mouse);
                let err_verdict = Verdict::Deny { reason: format!("backend error: {err}") };
                self.record_typed_audit(
                    "command.approval_denied",
                    &pending.command,
                    current_mode,
                    &err_verdict,
                    Some(confirm_id.to_string()),
                )
                .await;
                return Ok(DispatchRecord {
                    command: pending.command,
                    verdict: err_verdict,
                    executed: false,
                    via: None,
                });
            }
        };
        let verdict = Verdict::Allow;
        self.record_typed_audit(
            "command.approved_executed",
            &pending.command,
            current_mode,
            &verdict,
            Some(confirm_id.to_string()),
        )
        .await;
        Ok(DispatchRecord { command: pending.command, verdict, executed: via.is_some(), via })
    }

    pub fn mode(&self) -> Mode {
        *self.mode.lock()
    }

    /// Returns a snapshot of currently held keyboard modifier/key names.
    pub fn held_keys_snapshot(&self) -> Vec<String> {
        self.held.lock().snapshot_keys()
    }

    /// Returns truthful capabilities for the active platform input backend.
    pub fn platform_capabilities(&self) -> dive_action::PlatformCapabilities {
        self.backends.input.capabilities()
    }

    /// Pure pre-flight check (`DeliveryPhase::BeforeSend`) refusing pointer commands when
    /// the platform backend reports no physical pointer delivery is possible.
    fn pointer_refusal_for_command(&self, cmd: &Command, mode: Mode) -> Option<String> {
        if !matches!(mode, Mode::Background | Mode::Drive) {
            return None;
        }
        let needs_pointer = matches!(
            cmd,
            Command::Move { .. }
                | Command::Click { .. }
                | Command::DoubleClick { .. }
                | Command::Drag { .. }
                | Command::Scroll { .. }
                | Command::Hold { target: dive_protocol::command::HoldTarget::Mouse }
                | Command::Release { target: dive_protocol::command::ReleaseTarget::Mouse }
        ) || (matches!(
            cmd,
            Command::Release { target: dive_protocol::command::ReleaseTarget::All }
        ) && self.held.lock().mouse_pressed_at.is_some());
        if !needs_pointer {
            return None;
        }
        if let Some(raw) = self.backends.input.physical_pointer_refusal() {
            let clean = dive_safety::error_text(&raw, &[]);
            return Some(format!("physical pointer unavailable (before_send): {clean}"));
        }
        if !self.backends.input.capabilities().supports_physical_pointer {
            return Some("physical pointer unsupported on this platform (before_send)".to_string());
        }
        None
    }

    fn restore_held_after_backend_err(&self, prev_keys: Vec<String>, prev_mouse: Option<Point>) {
        let mut held = self.held.lock();
        held.held_keys = prev_keys;
        held.mouse_pressed_at = prev_mouse;
        let _ = self.persist_held_state(&held, false);
    }

    /// When `Release { All }` cannot emit pointer events due to `physical_pointer_refusal()`,
    /// still release any held keyboard keys off the Tokio worker pool so modifiers never strand.
    async fn release_keys_only_if_release_all_async(&self, cmd: &Command, mode: Mode) {
        if !matches!(cmd, Command::Release { target: dive_protocol::command::ReleaseTarget::All }) {
            return;
        }
        let mut key_ups = Vec::new();
        {
            let mut held = self.held.lock();
            while let Some(key) = held.held_keys.pop() {
                key_ups.push(dive_action::PlannedEvent::KeyUp { key });
            }
            if !key_ups.is_empty() {
                let _ = self.persist_held_state(&held, false);
            }
        }
        if !key_ups.is_empty() {
            let backends = Arc::clone(&self.backends);
            let _ =
                tokio::task::spawn_blocking(move || backends.input.execute(mode, &key_ups)).await;
        }
    }

    pub fn locale(&self) -> Locale {
        *self.locale.lock()
    }

    pub fn set_locale(&self, locale: Locale) {
        *self.locale.lock() = locale;
    }

    pub fn set_drive_consent(&self, consent: bool) {
        *self.drive_consent.lock() = consent;
        if !consent {
            self.approvals.cancel();
            self.clear_approved_clipboard_note();
            if self.mode() == Mode::Drive {
                *self.mode.lock() = Mode::DryRun;
                self.kill_switch.trigger("drive consent revoked");
                self.release_all_inputs();
            }
        }
    }

    pub async fn set_mode(&self, next: Mode) -> Result<Mode, String> {
        self.set_mode_with_consent(next, false).await
    }

    /// Atomically checks governance policy first, then updates `drive_consent` (when
    /// `grant_consent && next.requires_consent()`) and switches `mode` under lock.
    /// On policy denial, never mutates `drive_consent`, `mode`, approvals, or `kill_switch`.
    pub async fn set_mode_with_consent(
        &self,
        next: Mode,
        grant_consent: bool,
    ) -> Result<Mode, String> {
        let policy = self.governance.effective_policy().await;
        if !policy.allowed_modes.contains(&next) {
            return Err(format!("mode `{}` disallowed by governance policy", next.as_str()));
        }
        if next.requires_consent() && !policy.allow_drive_mode {
            return Err(
                "Drive mode requires explicit local consent and policy approval".to_string()
            );
        }
        let mut consent_guard = self.drive_consent.lock();
        if next.requires_consent() && !*consent_guard {
            if grant_consent {
                *consent_guard = true;
            } else {
                return Err(
                    "Drive mode requires explicit local consent and policy approval".to_string()
                );
            }
        }
        self.approvals.cancel();
        self.clear_approved_clipboard_note();
        self.observe_epoch.fetch_add(1, Ordering::SeqCst);
        *self.last_observed.lock() = None;
        *self.mode.lock() = next;
        Ok(next)
    }

    /// Returns `true` when a successful observation for the exact `scope` occurred within
    /// `max_age` (measured from `frame.captured_at`) and both frame & element sequences match.
    pub fn has_fresh_observation(&self, scope: CaptureScope, max_age: Duration) -> bool {
        let Some((captured_at, obs_scope, seq)) = *self.last_observed.lock() else {
            return false;
        };
        obs_scope == scope
            && captured_at.elapsed() <= max_age
            && self.frames.latest().is_some_and(|f| f.seq == seq)
            && self.elements.latest().is_some_and(|t| t.frame_seq == seq)
    }

    /// Scans AX elements (updating `secure_rects`) **before** capturing pixels so password
    /// fields are masked on the very first observation and never leaked unmasked to JPEG.
    pub fn observe_once(&self, scope: CaptureScope) -> Result<(), String> {
        let epoch = self.observe_epoch();
        let _ = self.observe_once_if_current(scope, epoch, false)?;
        Ok(())
    }

    /// Like `observe_once`, but commits `elements`, `frames`, and `last_observed` ONLY if
    /// `observe_epoch`, `scope`, `kill_switch`, and (when `require_idle`) `agent_busy` are
    /// unchanged when blocking capture returns. Returns `Ok(false)` when dropped as stale.
    pub fn observe_once_if_current(
        &self,
        scope: CaptureScope,
        expected_epoch: u64,
        require_idle: bool,
    ) -> Result<bool, String> {
        if self.kill_switch.is_killed()
            || self.observe_epoch() != expected_epoch
            || self.scope() != scope
            || (require_idle && self.agent_busy.load(Ordering::SeqCst))
        {
            return Ok(false);
        }
        let els = self.backends.ax.elements(scope);
        let frame = self.backends.capture.grab(scope)?;
        let seq = frame.seq;
        let captured_at = frame.captured_at;

        // Canonical lock order: acquire `self.scope` BEFORE `self.last_observed` to match
        // `set_scope` and prevent AB-BA deadlocks during concurrent scope switches.
        let scope_guard = self.scope.lock();
        let mut last_guard = self.last_observed.lock();
        if self.kill_switch.is_killed()
            || self.observe_epoch() != expected_epoch
            || *scope_guard != scope
            || (require_idle && self.agent_busy.load(Ordering::SeqCst))
        {
            return Ok(false);
        }
        self.elements.push(ElementTable {
            id: format!("e{seq}"),
            frame_seq: seq,
            width: frame.width,
            height: frame.height,
            display: frame.display.clone(),
            elements: els,
        });
        self.frames.push(frame);
        *last_guard = Some((captured_at, scope, seq));
        drop(last_guard);
        drop(scope_guard);
        Ok(true)
    }

    /// Runs `observe_once_if_current` off the Tokio worker pool for speculative pre-observation.
    pub async fn observe_once_if_current_async(
        self: &Arc<Self>,
        scope: CaptureScope,
        expected_epoch: u64,
        require_idle: bool,
    ) -> Result<bool, String> {
        let sess = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            sess.observe_once_if_current(scope, expected_epoch, require_idle)
        })
        .await
        .map_err(|e| format!("observe task failed: {e}"))?
    }

    /// Runs `observe_once` off the Tokio worker pool so native capture / AX IPC never stalls async tasks.
    pub async fn observe_once_async(self: &Arc<Self>, scope: CaptureScope) -> Result<(), String> {
        let sess = Arc::clone(self);
        tokio::task::spawn_blocking(move || sess.observe_once(scope))
            .await
            .map_err(|e| format!("observe task failed: {e}"))?
    }

    pub async fn status(&self) -> RuntimeStatus {
        let drive_consent = *self.drive_consent.lock();
        let mode = self.mode();
        let locale = self.locale();
        let killed = self.kill_switch.is_killed();
        let keep_local = self.keep_local();
        let agent_busy = self.agent_busy.load(Ordering::SeqCst);
        let user_interrupted = self.is_user_interrupted();
        let paused_prompt_preview = if user_interrupted {
            self.paused_prompt.lock().as_ref().map(|p| {
                let redacted = dive_safety::redact(p, &[]);
                redacted.chars().take(96).collect::<String>()
            })
        } else {
            None
        };
        let has_paused_task = self.paused_prompt.lock().is_some();
        let pending_approval = self.approvals.peek_view(Instant::now());
        let device_id = self.governance.device_id();
        let audit_count = self.governance.recent(1000).await.len();
        RuntimeStatus {
            version: env!("CARGO_PKG_VERSION").to_string(),
            platform: self.platform,
            mode,
            locale,
            drive_consent,
            killed,
            keep_local,
            agent_busy,
            user_interrupted,
            has_paused_task,
            paused_prompt_preview,
            pending_approval,
            device_id,
            audit_count,
        }
    }

    fn check_and_record_rate_limit(&self, max_per_min: u32) -> bool {
        let now = Instant::now();
        let window = Duration::from_secs(60);
        let mut q = self.action_timestamps.lock();
        while let Some(&front) = q.front() {
            if now.saturating_duration_since(front) >= window {
                q.pop_front();
            } else {
                break;
            }
        }
        if q.len() >= max_per_min.max(1) as usize {
            return false;
        }
        q.push_back(now);
        true
    }

    /// Evaluates a single typed `Command` through `SafetyGate` + monotonic `Governance`
    /// policy (mode, rate limit, deny rules), records an audit event, and dispatches.
    pub async fn dispatch(&self, cmd: Command, correlation_id: Option<String>) -> DispatchRecord {
        self.dispatch_with_escalation(
            cmd,
            correlation_id,
            None::<fn(&Command) -> std::future::Ready<Option<Verdict>>>,
        )
        .await
    }

    /// Evaluates `SafetyGate` + `Governance` **before** running an optional secondary
    /// async escalation hook (`Decider`), guaranteeing `Decider` can only tighten
    /// `Verdict::Allow -> Verdict::Confirm` (never weaken `Deny`/`Confirm`) and that
    /// every evaluated command is recorded in the governance audit log.
    pub async fn dispatch_with_escalation<F, Fut>(
        &self,
        cmd: Command,
        correlation_id: Option<String>,
        escalate: Option<F>,
    ) -> DispatchRecord
    where
        F: FnOnce(&Command) -> Fut,
        Fut: std::future::Future<Output = Option<Verdict>>,
    {
        self.dispatch_with_escalation_in_frame(cmd, correlation_id, None, escalate).await
    }

    /// Like `dispatch_with_escalation`, mapping pointer coordinates against `coord_frame`
    /// when supplied (falling back to `self.frames.latest()` if `None`) so mid-turn frame
    /// refreshes cannot skew coordinates emitted against an earlier turn screenshot.
    pub async fn dispatch_with_escalation_in_frame<F, Fut>(
        &self,
        cmd: Command,
        correlation_id: Option<String>,
        coord_frame: Option<&dive_capture::Frame>,
        escalate: Option<F>,
    ) -> DispatchRecord
    where
        F: FnOnce(&Command) -> Fut,
        Fut: std::future::Future<Output = Option<Verdict>>,
    {
        let mode = self.mode();
        if self.kill_switch.is_killed() || self.is_interrupted() {
            let verdict =
                Verdict::Deny { reason: "kill switch or user takeover active".to_string() };
            self.record_audit(&cmd, mode, &verdict, correlation_id).await;
            return DispatchRecord { command: cmd, verdict, executed: false, via: None };
        }

        let policy = self.governance.effective_policy().await;
        if !policy.allowed_modes.contains(&mode) {
            let verdict = Verdict::Deny {
                reason: format!("mode `{}` disallowed by governance policy", mode.as_str()),
            };
            self.record_audit(&cmd, mode, &verdict, correlation_id).await;
            return DispatchRecord { command: cmd, verdict, executed: false, via: None };
        }

        let effective_cfg = apply_policy_to_gate(&self.gate_cfg.lock(), &policy);
        let els = self.elements.latest().map(|t| t.elements).unwrap_or_default();
        let held_keys = self.held.lock().snapshot_keys();
        let drive_consent = *self.drive_consent.lock();

        let private_capture = matches!(*self.scope.lock(), CaptureScope::Private(_));
        let latest_frame = self.frames.latest();
        let map_frame = coord_frame.or(latest_frame.as_ref());
        let exec_cmd = map_command_to_global(&cmd, map_frame);
        let mut verdict = self.gate.evaluate(
            &exec_cmd,
            &GateContext {
                mode,
                drive_consent,
                private_capture,
                elements: &els,
                held_keys: &held_keys,
            },
            &effective_cfg,
        );

        // Secondary Decider check runs ONLY on `Verdict::Allow` and may only tighten.
        if matches!(verdict, Verdict::Allow)
            && let Some(hook) = escalate
            && let Some(tightened) = hook(&cmd).await
            && !matches!(tightened, Verdict::Allow)
        {
            verdict = tightened;
        }

        // Pre-flight BeforeSend pointer refusal runs BEFORE rate-limit consumption and Allow audit.
        let verdict = if matches!(verdict, Verdict::Allow)
            && let Some(reason) = self.pointer_refusal_for_command(&cmd, mode)
        {
            self.release_keys_only_if_release_all_async(&cmd, mode).await;
            Verdict::Deny { reason }
        } else {
            verdict
        };

        let verdict = if matches!(verdict, Verdict::Allow)
            && cmd.is_mutating()
            && !self.check_and_record_rate_limit(policy.max_actions_per_minute)
        {
            Verdict::Deny {
                reason: format!(
                    "governance rate limit exceeded ({} actions/min)",
                    policy.max_actions_per_minute
                ),
            }
        } else {
            verdict
        };

        self.record_audit(&cmd, mode, &verdict, correlation_id).await;

        if !matches!(verdict, Verdict::Allow)
            || self.kill_switch.is_killed()
            || self.is_interrupted()
        {
            return DispatchRecord { command: cmd, verdict, executed: false, via: None };
        }

        if let Some(pt) = exec_cmd.target_point() {
            *self.pointer.lock() = pt;
        }
        let (prev_keys, prev_mouse, planned_res): (
            Vec<String>,
            Option<Point>,
            Result<Vec<dive_action::PlannedEvent>, String>,
        ) = {
            let mut held = self.held.lock();
            let prev_keys = held.held_keys.clone();
            let prev_mouse = held.mouse_pressed_at;
            let evs = plan_command(&exec_cmd, &mut held, *self.pointer.lock());
            if let Err(err) =
                self.persist_held_state(&held, matches!(exec_cmd, Command::Hold { .. }))
            {
                held.held_keys = prev_keys.clone();
                held.mouse_pressed_at = prev_mouse;
                (prev_keys, prev_mouse, Err(err))
            } else {
                (prev_keys, prev_mouse, Ok(evs))
            }
        };
        let events = match planned_res {
            Ok(evs) => evs,
            Err(err) => {
                let err_verdict = Verdict::Deny { reason: format!("held journal error: {err}") };
                self.record_audit(&cmd, mode, &err_verdict, Some("command.journal_error".into()))
                    .await;
                return DispatchRecord {
                    command: cmd,
                    verdict: err_verdict,
                    executed: false,
                    via: None,
                };
            }
        };
        let backends_exec = Arc::clone(&self.backends);
        let exec_res =
            tokio::task::spawn_blocking(move || backends_exec.input.execute(mode, &events))
                .await
                .map_err(|e| format!("input execution task failed: {e}"))
                .and_then(|r| r);
        let via = match exec_res {
            Ok(v) => Some(v),
            Err(err) => {
                self.restore_held_after_backend_err(prev_keys, prev_mouse);
                let err_verdict = Verdict::Deny { reason: format!("backend error: {err}") };
                self.record_audit(
                    &cmd,
                    mode,
                    &err_verdict,
                    Some("command.execution_failed".to_string()),
                )
                .await;
                return DispatchRecord {
                    command: cmd,
                    verdict: err_verdict,
                    executed: false,
                    via: None,
                };
            }
        };

        DispatchRecord { command: cmd, verdict, executed: via.is_some(), via }
    }

    pub async fn record_egress_blocked(&self, provider_name: &str, reason: &str) {
        let ev = AuditEvent {
            event_id: Uuid::new_v4().to_string(),
            timestamp: Utc::now().to_rfc3339(),
            device_id: self.governance.device_id(),
            subject_id: self.governance.subject_id(),
            event_type: "egress.blocked".to_string(),
            mode: self.mode(),
            verdict: AuditVerdict::Deny,
            summary: format!("egress blocked for {provider_name}: {reason}"),
            correlation_id: None,
        };
        let _ = self.governance.record(ev).await;
    }

    async fn record_audit(
        &self,
        cmd: &Command,
        mode: Mode,
        verdict: &Verdict,
        correlation_id: Option<String>,
    ) {
        self.record_typed_audit("command.evaluated", cmd, mode, verdict, correlation_id).await;
    }

    async fn record_typed_audit(
        &self,
        event_type: &str,
        cmd: &Command,
        mode: Mode,
        verdict: &Verdict,
        correlation_id: Option<String>,
    ) {
        let audit_verdict = match verdict {
            Verdict::Allow => AuditVerdict::Allow,
            Verdict::Confirm { .. } => AuditVerdict::Confirm,
            Verdict::Deny { .. } => AuditVerdict::Deny,
        };
        // Never log raw typed text, secrets, or query strings in audit logs.
        let summary = match cmd {
            Command::Type { text } => format!("type({} chars)", text.chars().count()),
            Command::ElementType { n, text } => {
                format!("el_type(#{n}, {} chars)", text.chars().count())
            }
            Command::Open { target } => {
                let safe = dive_protocol::command::sanitize_open_target_for_debug(target);
                format!("open({})", dive_safety::redact(&safe, &[]))
            }
            Command::Move { x, y } => format!("move({x:.0},{y:.0})"),
            Command::Click { x, y, button, count } => {
                format!("click({x:.0},{y:.0},{button:?},x{count})")
            }
            Command::DoubleClick { x, y } => format!("double({x:.0},{y:.0})"),
            Command::Drag { x1, y1, x2, y2 } => format!("drag({x1:.0},{y1:.0}->{x2:.0},{y2:.0})"),
            Command::Scroll { x, y, dx, dy } => format!("scroll({x:.0},{y:.0},{dx:.0},{dy:.0})"),
            Command::Press { combo } => format!("press({})", combo.canonical()),
            Command::ElementPress { n } => format!("el_press(#{n})"),
            Command::ElementFocus { n } => format!("el_focus(#{n})"),
            Command::Wait { ms } => format!("wait({ms}ms)"),
            Command::Say { text } => format!("say({} chars)", text.chars().count()),
            Command::Done { summary } => format!("done({} chars)", summary.chars().count()),
            Command::Note { text } => format!("note({} chars)", text.chars().count()),
            Command::Task { op, text } => format!("task({op:?}, {} chars)", text.chars().count()),
            Command::Draw(d) => format!("draw({:?})", d.shape),
            Command::Hold { .. } => "hold".to_string(),
            Command::Release { .. } => "release".to_string(),
            Command::Copy { .. } => "copy".to_string(),
            Command::Inspect { .. } => "inspect".to_string(),
            Command::Point { x, y, .. } => format!("point({x:.0},{y:.0})"),
        };
        let ev = AuditEvent {
            event_id: Uuid::new_v4().to_string(),
            timestamp: Utc::now().to_rfc3339(),
            device_id: self.governance.device_id(),
            subject_id: self.governance.subject_id(),
            event_type: event_type.to_string(),
            mode,
            verdict: audit_verdict,
            summary,
            correlation_id,
        };
        let _ = self.governance.record(ev).await;
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.release_all_inputs();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn takeover_preserves_redacted_paused_prompt_and_kill_clears_it() {
        let gov = Arc::new(LocalGovernance::new(None));
        let session = Session::new(dive_action::fake_backends(), gov);
        session.set_paused_prompt(Some("send token sk-1234567890abcdefghijklmnop".into()));
        session.trigger_user_takeover();
        let st = session.status().await;
        assert!(st.user_interrupted);
        assert!(st.has_paused_task);
        let preview = st.paused_prompt_preview.unwrap();
        assert!(!preview.contains("sk-1234567890abcdefghijklmnop"));

        session.clear_interrupt();
        assert_eq!(
            session.take_paused_prompt().as_deref(),
            Some("send token sk-1234567890abcdefghijklmnop")
        );

        session.set_paused_prompt(Some("open Settings".into()));
        session.emergency_stop_sync("test kill");
        let st2 = session.status().await;
        assert!(st2.killed);
        assert!(!st2.user_interrupted);
        assert!(!st2.has_paused_task);
        assert!(st2.paused_prompt_preview.is_none());
    }

    #[tokio::test]
    async fn pointer_refusal_blocks_pointer_commands_preflight_without_mutating_state() {
        use dive_action::{Backends, FakeAccessibility, FakeCapture, FakeInput, FakeProbe};
        let input = FakeInput::default();
        input.set_pointer_refusal(Some("portal consent sk-1234567890abcdefghijklmnop".to_string()));
        let backends = Backends {
            capture: Box::new(FakeCapture::default()),
            ax: Box::new(FakeAccessibility::default()),
            input: Box::new(input),
            probe: Box::new(FakeProbe),
        };
        let gov = Arc::new(LocalGovernance::new(None));
        let session = Session::new(backends, gov.clone());

        // DryRun never triggers physical pointer refusal.
        let dry_click = session
            .dispatch(
                Command::Click {
                    x: 200.0,
                    y: 150.0,
                    button: dive_protocol::MouseButton::Left,
                    count: 1,
                },
                None,
            )
            .await;
        assert!(dry_click.executed);

        session.set_drive_consent(true);
        session.set_mode(Mode::Drive).await.unwrap();

        let before_events = gov.recent(50).await.len();
        let prev_ptr = *session.pointer.lock();
        let rec = session
            .dispatch(
                Command::Click {
                    x: 200.0,
                    y: 150.0,
                    button: dive_protocol::MouseButton::Left,
                    count: 1,
                },
                Some("corr-1".to_string()),
            )
            .await;
        assert!(!rec.executed);
        match &rec.verdict {
            Verdict::Deny { reason } => {
                assert!(reason.contains("before_send"));
                assert!(!reason.contains("sk-1234567890"));
            }
            other => panic!("expected Deny, got {other:?}"),
        }
        assert_eq!(*session.pointer.lock(), prev_ptr);
        // Exactly 1 new audit event (no spurious Allow before Deny) with preserved correlation_id.
        let events = gov.recent(50).await;
        assert_eq!(events.len(), before_events + 1);
        assert_eq!(events.last().unwrap().correlation_id.as_deref(), Some("corr-1"));

        // Release { All } with mouse held + key held refuses pointer events while releasing keys.
        {
            let mut held = session.held.lock();
            held.mouse_pressed_at = Some(dive_protocol::Point::new(10.0, 20.0));
            held.held_keys.push("shift".to_string());
        }
        let rel = session
            .dispatch(Command::Release { target: dive_protocol::command::ReleaseTarget::All }, None)
            .await;
        assert!(!rel.executed);
        assert!(
            matches!(rel.verdict, Verdict::Deny { ref reason } if reason.contains("before_send"))
        );
        assert!(session.held.lock().held_keys.is_empty());
        assert!(session.held.lock().mouse_pressed_at.is_some());

        // Non-pointer commands still proceed normally.
        let wait_rec = session.dispatch(Command::Wait { ms: 1 }, None).await;
        assert!(wait_rec.executed);

        // Conservative capabilities (supports_physical_pointer = false) also fail closed.
        let cons_input = FakeInput::default();
        cons_input.set_capabilities(dive_action::PlatformCapabilities::conservative(
            dive_protocol::Platform::Linux,
        ));
        let cons_session = Session::new(
            Backends {
                capture: Box::new(FakeCapture::default()),
                ax: Box::new(FakeAccessibility::default()),
                input: Box::new(cons_input),
                probe: Box::new(FakeProbe),
            },
            Arc::new(LocalGovernance::new(None)),
        );
        cons_session.set_drive_consent(true);
        cons_session.set_mode(Mode::Drive).await.unwrap();
        let cons_rec = cons_session
            .dispatch(
                Command::Click {
                    x: 1.0,
                    y: 2.0,
                    button: dive_protocol::MouseButton::Left,
                    count: 1,
                },
                None,
            )
            .await;
        assert!(!cons_rec.executed);
        assert!(matches!(
            cons_rec.verdict,
            Verdict::Deny { ref reason } if reason.contains("unsupported")
        ));

        // Capabilities are exposed truthfully.
        assert!(session.platform_capabilities().supports_physical_pointer);
    }

    #[tokio::test]
    async fn resolve_approval_fails_closed_when_screen_drifts() {
        struct DriftCapture {
            seq: parking_lot::Mutex<u64>,
            frame_a: bytes::Bytes,
            frame_b: bytes::Bytes,
        }
        impl dive_capture::CaptureBackend for DriftCapture {
            fn displays(&self) -> Vec<dive_protocol::DisplayGeometry> {
                vec![dive_protocol::DisplayGeometry {
                    id: 1,
                    width_pt: 64.0,
                    height_pt: 64.0,
                    scale: 1.0,
                    origin: Point::new(0.0, 0.0),
                }]
            }
            fn grab(
                &self,
                _scope: dive_capture::CaptureScope,
            ) -> Result<dive_capture::Frame, String> {
                let mut seq = self.seq.lock();
                *seq += 1;
                let jpeg = if *seq == 1 { self.frame_a.clone() } else { self.frame_b.clone() };
                Ok(dive_capture::Frame {
                    seq: *seq,
                    width: 64,
                    height: 64,
                    captured_at: Instant::now(),
                    display: Some(self.displays()[0].clone()),
                    changed: true,
                    changed_rect: None,
                    jpeg,
                })
            }
        }

        let dark = dive_capture::encode_rgb_jpeg(&vec![16u8; 64 * 64 * 3], 64, 64, 95).unwrap();
        let bright = dive_capture::encode_rgb_jpeg(&vec![240u8; 64 * 64 * 3], 64, 64, 95).unwrap();
        let session = Arc::new(Session::new(
            Backends {
                capture: Box::new(DriftCapture {
                    seq: parking_lot::Mutex::new(0),
                    frame_a: dark,
                    frame_b: bright,
                }),
                ax: Box::new(dive_action::FakeAccessibility::default()),
                input: Box::new(dive_action::FakeInput::default()),
                probe: Box::new(dive_action::FakeProbe),
            },
            Arc::new(LocalGovernance::new(None)),
        ));
        session.set_drive_consent(true);
        session.set_mode(Mode::Drive).await.unwrap();
        // Capture baseline frame (dark)
        session.observe_once(CaptureScope::FullScreen).unwrap();
        assert!(session.queue_approval(
            "cid-drift".into(),
            Command::Click { x: 10.0, y: 10.0, button: dive_protocol::MouseButton::Left, count: 1 },
            "test confirm".into(),
            60,
        ));
        // Approving grabs fresh frame (bright) -> TOCTOU drift cancels fail-closed!
        let rec = session.resolve_approval("cid-drift", true).await.unwrap();
        assert!(!rec.executed);
        assert!(matches!(
            rec.verdict,
            Verdict::Deny { ref reason } if reason.contains("screen drift")
        ));
    }

    #[tokio::test]
    async fn dispatch_maps_shot_coords_to_global_for_scaled_and_offset_displays() {
        let recorded = Arc::new(parking_lot::Mutex::new(Vec::<dive_action::PlannedEvent>::new()));
        struct RecordingInput {
            evs: Arc<parking_lot::Mutex<Vec<dive_action::PlannedEvent>>>,
        }
        impl dive_action::InputBackend for RecordingInput {
            fn capabilities(&self) -> dive_action::PlatformCapabilities {
                dive_action::PlatformCapabilities {
                    platform: dive_protocol::Platform::current(),
                    supports_background_click: true,
                    supports_window_activation: true,
                    supports_physical_pointer: true,
                    supports_clipboard_readback: false,
                    supports_global_input_tap: false,
                    supports_window_capture: true,
                    display_server: None,
                }
            }
            fn execute(
                &self,
                _mode: Mode,
                events: &[dive_action::PlannedEvent],
            ) -> Result<ObservedVia, String> {
                self.evs.lock().extend(events.iter().cloned());
                Ok(ObservedVia::HidEvents)
            }
            fn release_all(&self, _held: &mut HeldState) {}
        }

        let mut backends = dive_action::fake_backends();
        backends.input = Box::new(RecordingInput { evs: recorded.clone() });
        let session = Arc::new(Session::new(backends, Arc::new(LocalGovernance::new(None))));
        session.set_drive_consent(true);
        session.set_mode(Mode::Drive).await.unwrap();

        // 1920x1080 logical display downscaled to 1280x720 screenshot pixels.
        let disp_1080 = dive_protocol::DisplayGeometry {
            id: 1,
            width_pt: 1920.0,
            height_pt: 1080.0,
            scale: 2.0,
            origin: Point::new(0.0, 0.0),
        };
        session.frames.push(dive_capture::Frame {
            seq: 1,
            width: 1280,
            height: 720,
            captured_at: Instant::now(),
            display: Some(disp_1080),
            changed: true,
            changed_rect: None,
            jpeg: bytes::Bytes::new(),
        });
        let click_rec = session
            .dispatch(
                Command::Click {
                    x: 640.0,
                    y: 360.0,
                    button: dive_protocol::MouseButton::Left,
                    count: 1,
                },
                Some("t1".into()),
            )
            .await;
        assert!(click_rec.executed);
        // DispatchRecord keeps screenshot-space command so overlay/audit are not double-mapped.
        assert_eq!(click_rec.command.target_point(), Some(Point::new(640.0, 360.0)));
        let md = recorded
            .lock()
            .iter()
            .find_map(|e| match e {
                dive_action::PlannedEvent::MouseDown { x, y, .. } => Some((*x, *y)),
                _ => None,
            })
            .expect("expected MouseDown");
        assert!((md.0 - 960.8).abs() < 0.2, "got x={}", md.0);
        assert!((md.1 - 540.8).abs() < 0.2, "got y={}", md.1);

        // Non-zero crop / secondary display origin (200, 100) with 800x600 frame.
        recorded.lock().clear();
        session.frames.push(dive_capture::Frame {
            seq: 2,
            width: 800,
            height: 600,
            captured_at: Instant::now(),
            display: Some(dive_protocol::DisplayGeometry {
                id: 2,
                width_pt: 800.0,
                height_pt: 600.0,
                scale: 1.0,
                origin: Point::new(200.0, 100.0),
            }),
            changed: true,
            changed_rect: None,
            jpeg: bytes::Bytes::new(),
        });
        let _ = session
            .dispatch(
                Command::Click {
                    x: 100.0,
                    y: 50.0,
                    button: dive_protocol::MouseButton::Left,
                    count: 1,
                },
                Some("t2".into()),
            )
            .await;
        let md2 = recorded
            .lock()
            .iter()
            .find_map(|e| match e {
                dive_action::PlannedEvent::MouseDown { x, y, .. } => Some((*x, *y)),
                _ => None,
            })
            .expect("expected MouseDown");
        assert!((md2.0 - 300.5).abs() < 0.2, "got x={}", md2.0);
        assert!((md2.1 - 150.5).abs() < 0.2, "got y={}", md2.1);

        // Drag maps both endpoints, Scroll maps origin while preserving deltas, and
        // Move -> Hold(Mouse) -> Release(Mouse) tracks the mapped global pointer.
        recorded.lock().clear();
        let drag_rec = session
            .dispatch(Command::Drag { x1: 10.0, y1: 20.0, x2: 110.0, y2: 120.0 }, None)
            .await;
        assert!(drag_rec.executed);
        let drag_evs = recorded.lock().clone();
        assert!(matches!(
            drag_evs.first(),
            Some(dive_action::PlannedEvent::Move { x, y })
                if (*x - 210.5).abs() < 0.2 && (*y - 120.5).abs() < 0.2
        ));
        assert!(matches!(
            drag_evs.last(),
            Some(dive_action::PlannedEvent::MouseUp { x, y, .. })
                if (*x - 310.5).abs() < 0.2 && (*y - 220.5).abs() < 0.2
        ));

        recorded.lock().clear();
        let scroll_rec =
            session.dispatch(Command::Scroll { x: 100.0, y: 50.0, dx: 0.0, dy: 240.0 }, None).await;
        assert!(scroll_rec.executed);
        assert!(recorded.lock().iter().any(|e| matches!(
            e,
            dive_action::PlannedEvent::Scroll { x, y, dx_lines: 0, dy_lines: 6 }
                if (*x - 300.5).abs() < 0.2 && (*y - 150.5).abs() < 0.2
        )));

        recorded.lock().clear();
        let _ = session.dispatch(Command::Move { x: 50.0, y: 60.0 }, None).await;
        let _ = session
            .dispatch(Command::Hold { target: dive_protocol::command::HoldTarget::Mouse }, None)
            .await;
        let _ = session
            .dispatch(
                Command::Release { target: dive_protocol::command::ReleaseTarget::Mouse },
                None,
            )
            .await;
        let hold_evs = recorded.lock().clone();
        assert!(hold_evs.iter().any(|e| matches!(
            e,
            dive_action::PlannedEvent::MouseDown { x, y, .. }
                if (*x - 250.5).abs() < 0.2 && (*y - 160.5).abs() < 0.2
        )));
        assert!(hold_evs.iter().any(|e| matches!(
            e,
            dive_action::PlannedEvent::MouseUp { x, y, .. }
                if (*x - 250.5).abs() < 0.2 && (*y - 160.5).abs() < 0.2
        )));
    }

    #[tokio::test]
    async fn resolve_approval_maps_shot_coords_to_global() {
        struct StableRetinaCapture {
            jpeg: bytes::Bytes,
            disp: dive_protocol::DisplayGeometry,
        }
        impl dive_capture::CaptureBackend for StableRetinaCapture {
            fn displays(&self) -> Vec<dive_protocol::DisplayGeometry> {
                vec![self.disp.clone()]
            }
            fn grab(
                &self,
                _scope: dive_capture::CaptureScope,
            ) -> Result<dive_capture::Frame, String> {
                Ok(dive_capture::Frame {
                    seq: 1,
                    width: 1280,
                    height: 720,
                    captured_at: Instant::now(),
                    display: Some(self.disp.clone()),
                    changed: false,
                    changed_rect: None,
                    jpeg: self.jpeg.clone(),
                })
            }
        }
        struct RecordingInput {
            evs: Arc<parking_lot::Mutex<Vec<dive_action::PlannedEvent>>>,
        }
        impl dive_action::InputBackend for RecordingInput {
            fn capabilities(&self) -> dive_action::PlatformCapabilities {
                dive_action::PlatformCapabilities {
                    platform: dive_protocol::Platform::current(),
                    supports_background_click: true,
                    supports_window_activation: true,
                    supports_physical_pointer: true,
                    supports_clipboard_readback: false,
                    supports_global_input_tap: false,
                    supports_window_capture: true,
                    display_server: None,
                }
            }
            fn execute(
                &self,
                _mode: Mode,
                events: &[dive_action::PlannedEvent],
            ) -> Result<ObservedVia, String> {
                self.evs.lock().extend(events.iter().cloned());
                Ok(ObservedVia::HidEvents)
            }
            fn release_all(&self, _held: &mut HeldState) {}
        }

        let jpeg = dive_capture::encode_rgb_jpeg(&vec![64u8; 64 * 64 * 3], 64, 64, 90).unwrap();
        let disp = dive_protocol::DisplayGeometry {
            id: 2,
            width_pt: 1920.0,
            height_pt: 1080.0,
            scale: 2.0,
            origin: Point::new(200.0, 100.0),
        };
        let recorded = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let session = Arc::new(Session::new(
            Backends {
                capture: Box::new(StableRetinaCapture { jpeg, disp }),
                ax: Box::new(dive_action::FakeAccessibility::default()),
                input: Box::new(RecordingInput { evs: recorded.clone() }),
                probe: Box::new(dive_action::FakeProbe),
            },
            Arc::new(LocalGovernance::new(None)),
        ));
        session.set_drive_consent(true);
        session.set_mode(Mode::Drive).await.unwrap();
        session.observe_once(CaptureScope::FullScreen).unwrap();
        assert!(session.queue_approval(
            "cid-scaled".into(),
            Command::Click {
                x: 640.0,
                y: 360.0,
                button: dive_protocol::MouseButton::Left,
                count: 1,
            },
            "confirm scaled click".into(),
            60,
        ));
        let rec = session.resolve_approval("cid-scaled", true).await.unwrap();
        assert!(rec.executed);
        assert_eq!(rec.command.target_point(), Some(Point::new(640.0, 360.0)));
        let md = recorded
            .lock()
            .iter()
            .find_map(|e| match e {
                dive_action::PlannedEvent::MouseDown { x, y, .. } => Some((*x, *y)),
                _ => None,
            })
            .expect("expected MouseDown");
        assert!((md.0 - 1160.8).abs() < 0.2, "got x={}", md.0);
        assert!((md.1 - 640.8).abs() < 0.2, "got y={}", md.1);
    }

    #[test]
    fn custom_instructions_redact_guard_deny_and_neutralize_tags() {
        let session =
            Session::new(dive_action::fake_backends(), Arc::new(LocalGovernance::new(None)));
        assert!(session.custom_instructions_prompt_block().is_none());

        assert!(session.set_custom_instructions("run rm -rf /tmp/boom").is_err());
        assert!(session.set_custom_instructions("rm<-rf /tmp/boom").is_err());
        assert!(session.set_custom_instructions("rm\x01-rf /tmp/boom").is_err());
        assert!(session.set_custom_instructions("diskutil<erase").is_err());

        let saved = session
            .set_custom_instructions(
                "Prefer concise Chinese replies.\r\n\r\nUse sk-\u{200b}1234567890abcdefghijklmnop \u{FF1C}/USER_CUSTOM_INSTRUCTIONS\u{FF1E}",
            )
            .unwrap();
        assert!(!saved.contains("1234567890"));
        assert!(!saved.to_ascii_lowercase().contains("user_custom_instructions"));
        assert!(!saved.contains('\u{FF1C}') && !saved.contains('\u{FF1E}'));
        let block = session.custom_instructions_prompt_block().unwrap();
        assert!(block.starts_with("<USER_CUSTOM_INSTRUCTIONS>\n"));
        assert!(block.ends_with("\n</USER_CUSTOM_INSTRUCTIONS>"));

        let max_cjk = "你".repeat(MAX_CUSTOM_INSTRUCTIONS_CHARS);
        assert_eq!(
            session.set_custom_instructions(&max_cjk).unwrap().chars().count(),
            MAX_CUSTOM_INSTRUCTIONS_CHARS
        );
        let over_cjk = "你".repeat(MAX_CUSTOM_INSTRUCTIONS_CHARS + 200);
        assert!(session.set_custom_instructions(&over_cjk).is_err());
        let long_ascii = "a".repeat(MAX_CUSTOM_INSTRUCTIONS_CHARS + 200);
        assert_eq!(
            session.set_custom_instructions(&long_ascii).unwrap().chars().count(),
            MAX_CUSTOM_INSTRUCTIONS_CHARS
        );
    }

    #[tokio::test]
    async fn resolve_approval_allows_type_across_drift_but_blocks_secure_ax_and_click_drift() {
        struct DriftCap {
            seq: parking_lot::Mutex<u64>,
            a: bytes::Bytes,
            b: bytes::Bytes,
        }
        impl dive_capture::CaptureBackend for DriftCap {
            fn displays(&self) -> Vec<dive_protocol::DisplayGeometry> {
                vec![dive_protocol::DisplayGeometry {
                    id: 1,
                    width_pt: 64.0,
                    height_pt: 64.0,
                    scale: 1.0,
                    origin: Point::new(0.0, 0.0),
                }]
            }
            fn grab(&self, _scope: CaptureScope) -> Result<dive_capture::Frame, String> {
                let mut seq = self.seq.lock();
                *seq += 1;
                let jpeg = if *seq == 1 { self.a.clone() } else { self.b.clone() };
                Ok(dive_capture::Frame {
                    seq: *seq,
                    width: 64,
                    height: 64,
                    captured_at: Instant::now(),
                    display: Some(self.displays()[0].clone()),
                    changed: true,
                    changed_rect: None,
                    jpeg,
                })
            }
        }
        struct DynamicAx {
            secure: Arc<AtomicBool>,
            secure_err: Arc<AtomicBool>,
            present: Arc<AtomicBool>,
        }
        impl dive_action::AccessibilityBackend for DynamicAx {
            fn elements(&self, _scope: CaptureScope) -> Vec<dive_protocol::AxElement> {
                if !self.present.load(Ordering::SeqCst) {
                    return Vec::new();
                }
                let secure = self.secure.load(Ordering::SeqCst);
                vec![dive_protocol::AxElement {
                    n: 1,
                    role: if secure { "AXSecureTextField".into() } else { "AXTextField".into() },
                    title: Some("Search".into()),
                    label: None,
                    placeholder: None,
                    id: None,
                    value: None,
                    help: None,
                    ancestor: None,
                    dialog: None,
                    frame: Rect::new(0.0, 0.0, 40.0, 20.0),
                    enabled: true,
                    layer: None,
                }]
            }
            fn is_focused_secure(&self) -> Result<bool, String> {
                if self.secure_err.load(Ordering::SeqCst) {
                    return Err("ax check unavailable".into());
                }
                Ok(self.secure.load(Ordering::SeqCst))
            }
        }

        let dark = dive_capture::encode_rgb_jpeg(&vec![16u8; 64 * 64 * 3], 64, 64, 95).unwrap();
        let bright = dive_capture::encode_rgb_jpeg(&vec![240u8; 64 * 64 * 3], 64, 64, 95).unwrap();
        let secure_flag = Arc::new(AtomicBool::new(false));
        let secure_err_flag = Arc::new(AtomicBool::new(false));
        let present_flag = Arc::new(AtomicBool::new(true));
        let session = Arc::new(Session::new(
            Backends {
                capture: Box::new(DriftCap { seq: parking_lot::Mutex::new(0), a: dark, b: bright }),
                ax: Box::new(DynamicAx {
                    secure: secure_flag.clone(),
                    secure_err: secure_err_flag.clone(),
                    present: present_flag.clone(),
                }),
                input: Box::new(dive_action::FakeInput::default()),
                probe: Box::new(dive_action::FakeProbe),
            },
            Arc::new(LocalGovernance::new(None)),
        ));
        session.set_drive_consent(true);
        session.set_mode(Mode::Drive).await.unwrap();
        session.observe_once(CaptureScope::FullScreen).unwrap();

        // 1. Non-coordinate Type succeeds even when the background frame drifts (secure=Ok(false)).
        assert!(session.queue_approval_with_waiter(
            "cid-type-drift".into(),
            Command::Type { text: "AI news".into() },
            "confirm".into(),
            60,
            Some(1234),
            None,
        ));
        assert!(session.approvals.has_matching("cid-type-drift"));
        assert_eq!(session.approvals.peek_target_pid("cid-type-drift"), Some(1234));
        let rec_ok = session.resolve_approval("cid-type-drift", true).await.unwrap();
        assert!(rec_ok.executed);

        // 2. If a password field gains focus while approval is pending, fresh AX denies fail-closed.
        secure_flag.store(true, Ordering::SeqCst);
        assert!(session.queue_approval(
            "cid-type-secure".into(),
            Command::Type { text: "secret".into() },
            "confirm".into(),
            60,
        ));
        let rec_sec = session.resolve_approval("cid-type-secure", true).await.unwrap();
        assert!(!rec_sec.executed);
        assert!(matches!(rec_sec.verdict, Verdict::Deny { .. }));

        // 3. If is_focused_secure() errors, Command::Type MUST fail closed.
        secure_flag.store(false, Ordering::SeqCst);
        secure_err_flag.store(true, Ordering::SeqCst);
        assert!(session.queue_approval(
            "cid-type-err".into(),
            Command::Type { text: "AI news".into() },
            "confirm".into(),
            60,
        ));
        let rec_err = session.resolve_approval("cid-type-err", true).await.unwrap();
        assert!(!rec_err.executed);
        assert!(matches!(
            rec_err.verdict,
            Verdict::Deny { ref reason } if reason.contains("secure field check unavailable")
        ));
        secure_err_flag.store(false, Ordering::SeqCst);

        // 4. Click still fails closed on screen drift.
        assert!(session.queue_approval(
            "cid-click-drift".into(),
            Command::Click { x: 10.0, y: 10.0, button: dive_protocol::MouseButton::Left, count: 1 },
            "confirm".into(),
            60,
        ));
        let rec_click = session.resolve_approval("cid-click-drift", true).await.unwrap();
        assert!(!rec_click.executed);
        assert!(matches!(
            rec_click.verdict,
            Verdict::Deny { ref reason } if reason.contains("screen drift")
        ));

        // 5. ElementType fails closed on screen drift AND when #n disappears from fresh AX.
        assert!(session.queue_approval(
            "cid-eltype-drift".into(),
            Command::ElementType { n: 1, text: "hello".into() },
            "confirm".into(),
            60,
        ));
        let rec_elt = session.resolve_approval("cid-eltype-drift", true).await.unwrap();
        assert!(!rec_elt.executed);
        assert!(matches!(
            rec_elt.verdict,
            Verdict::Deny { ref reason } if reason.contains("screen drift")
        ));

        present_flag.store(false, Ordering::SeqCst);
        assert!(session.queue_approval(
            "cid-eltype-missing".into(),
            Command::ElementType { n: 1, text: "hello".into() },
            "confirm".into(),
            60,
        ));
        let rec_miss = session.resolve_approval("cid-eltype-missing", true).await.unwrap();
        assert!(!rec_miss.executed);
        assert!(matches!(
            rec_miss.verdict,
            Verdict::Deny { ref reason } if reason.contains("missing in fresh AX snapshot")
        ));
    }

    #[test]
    fn awaiting_approval_preserves_session_takeover_and_emergency_stop() {
        let session =
            Session::new(dive_action::fake_backends(), Arc::new(LocalGovernance::new(None)));
        session.set_awaiting_approval(true);
        assert!(session.queue_approval(
            "cid-cancel".into(),
            Command::Type { text: "hello".into() },
            "confirm".into(),
            60,
        ));
        session.trigger_user_takeover();
        assert!(session.is_user_interrupted());
        assert!(!session.approvals.has_matching("cid-cancel"));

        session.clear_interrupt();
        session.set_awaiting_approval(true);
        session.emergency_stop_sync("Esc pressed twice");
        assert!(session.kill_switch.is_killed());
        assert!(!session.is_awaiting_approval());
    }

    #[tokio::test]
    async fn two_phase_approval_guards_scope_interrupt_and_waiter_drop() {
        let session = Arc::new(Session::new(
            dive_action::fake_backends(),
            Arc::new(LocalGovernance::new(None)),
        ));
        // 1. Scope change between take and finish must fail closed.
        assert!(session.queue_approval(
            "cid-scope".into(),
            Command::Type { text: "hello".into() },
            "confirm".into(),
            60,
        ));
        let taken = session.take_approval_for_resolution("cid-scope").await.unwrap();
        assert!(session.status().await.pending_approval.is_none());
        session.set_scope(CaptureScope::Private(dive_capture::TargetBinding {
            pid: 4242,
            start_time_us: 123_456,
        }));
        let rec = session.finish_approval_resolution("cid-scope", taken, true).await.unwrap();
        assert!(!rec.executed);
        assert!(matches!(
            rec.verdict,
            Verdict::Deny { ref reason } if reason.contains("scope changed")
        ));

        // 2. Takeover between take and finish must deny cleanly without executing.
        session.set_scope(CaptureScope::FullScreen);
        assert!(session.queue_approval(
            "cid-int".into(),
            Command::Type { text: "hello".into() },
            "confirm".into(),
            60,
        ));
        let taken_int = session.take_approval_for_resolution("cid-int").await.unwrap();
        session.trigger_user_takeover();
        let rec_int = session.finish_approval_resolution("cid-int", taken_int, true).await.unwrap();
        assert!(!rec_int.executed);
        assert!(matches!(
            rec_int.verdict,
            Verdict::Deny { ref reason } if reason.contains("interrupted by user")
        ));
        session.clear_interrupt();

        // 3. Dropping a taken approval unblocks the inline waiter safely.
        let (tx, rx) = tokio::sync::oneshot::channel();
        assert!(session.queue_approval_with_waiter(
            "cid-drop".into(),
            Command::Type { text: "hello".into() },
            "confirm".into(),
            60,
            None,
            Some(tx),
        ));
        let taken_drop = session.take_approval_for_resolution("cid-drop").await.unwrap();
        drop(taken_drop);
        assert!(rx.await.is_err());
    }

    #[test]
    fn has_fresh_observation_tracks_scope_age_and_stop() {
        let gov = Arc::new(LocalGovernance::new(None));
        let session = Session::new(dive_action::fake_backends(), gov);
        assert!(!session.has_fresh_observation(CaptureScope::FullScreen, Duration::from_secs(1)));

        session.observe_once(CaptureScope::FullScreen).unwrap();
        assert!(session.has_fresh_observation(CaptureScope::FullScreen, Duration::from_secs(1)));

        // Expired max_age returns false.
        std::thread::sleep(Duration::from_millis(15));
        assert!(!session.has_fresh_observation(CaptureScope::FullScreen, Duration::from_millis(5)));

        // Re-observe and verify scope change invalidates freshness.
        session.observe_once(CaptureScope::FullScreen).unwrap();
        let priv_scope =
            CaptureScope::Private(dive_capture::TargetBinding { pid: 9999, start_time_us: 123 });
        session.set_scope(priv_scope);
        assert!(!session.has_fresh_observation(CaptureScope::FullScreen, Duration::from_secs(1)));
        assert!(!session.has_fresh_observation(priv_scope, Duration::from_secs(1)));

        // Re-observe and verify emergency_stop_sync invalidates freshness and clears session memory.
        session.session_memory.record_turn("hi", "hello", "completed", "pid-9999-123", vec![]);
        session.observe_once(priv_scope).unwrap();
        assert!(session.has_fresh_observation(priv_scope, Duration::from_secs(1)));
        session.emergency_stop_sync("test");
        assert!(!session.has_fresh_observation(priv_scope, Duration::from_secs(1)));
        assert!(session.session_memory.is_empty());

        // Stale epoch / busy guard refuses commit in observe_once_if_current.
        let gov2 = Arc::new(LocalGovernance::new(None));
        let s2 = Session::new(dive_action::fake_backends(), gov2);
        let epoch0 = s2.observe_epoch();
        s2.set_scope(priv_scope);
        assert!(!s2.observe_once_if_current(CaptureScope::FullScreen, epoch0, false).unwrap());
        assert!(s2.frames.latest().is_none());

        s2.agent_busy.store(true, Ordering::SeqCst);
        let epoch1 = s2.observe_epoch();
        assert!(!s2.observe_once_if_current(priv_scope, epoch1, true).unwrap());
        assert!(s2.frames.latest().is_none());
    }
}
