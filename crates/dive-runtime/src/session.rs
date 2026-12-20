use chrono::Utc;
use dive_action::{Backends, HeldState, plan_command};
use dive_capture::{CaptureScope, FrameRing};
use dive_governance::{
    AuditEvent, AuditSink, AuditVerdict, LocalGovernance, PolicyEngine, local::apply_policy_to_gate,
};
use dive_grounding::{ElementTable, ElementTableStore};
use dive_protocol::{Command, Locale, Mode, ObservedVia, Platform, Point};
use dive_safety::{GateConfig, GateContext, KillSwitch, SafetyGate, Verdict};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeStatus {
    pub version: String,
    pub platform: Platform,
    pub mode: Mode,
    pub locale: Locale,
    pub drive_consent: bool,
    pub killed: bool,
    pub device_id: String,
    pub audit_count: usize,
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
    pub backends: Backends,
    pub frames: FrameRing,
    pub elements: ElementTableStore,
    pub gate: SafetyGate,
    pub governance: Arc<LocalGovernance>,
    pub kill_switch: KillSwitch,
    mode: Mutex<Mode>,
    locale: Mutex<Locale>,
    drive_consent: Mutex<bool>,
    held: Mutex<HeldState>,
    pointer: Mutex<Point>,
    scope: Mutex<CaptureScope>,
    gate_cfg: Mutex<GateConfig>,
    action_timestamps: Mutex<VecDeque<Instant>>,
}

impl Session {
    pub fn new(backends: Backends, governance: Arc<LocalGovernance>) -> Self {
        Self {
            platform: Platform::current(),
            backends,
            frames: FrameRing::new(8),
            elements: ElementTableStore::new(),
            gate: SafetyGate::new(),
            governance,
            kill_switch: KillSwitch::default(),
            mode: Mutex::new(Mode::DryRun),
            locale: Mutex::new(Locale::En),
            drive_consent: Mutex::new(false),
            held: Mutex::new(HeldState::default()),
            pointer: Mutex::new(Point::new(640.0, 400.0)),
            scope: Mutex::new(CaptureScope::FullScreen),
            gate_cfg: Mutex::new(GateConfig::default()),
            action_timestamps: Mutex::new(VecDeque::new()),
        }
    }

    pub fn set_scope(&self, scope: CaptureScope) {
        *self.scope.lock() = scope;
        self.backends.input.set_target(scope);
    }

    pub fn scope(&self) -> CaptureScope {
        *self.scope.lock()
    }

    pub fn mode(&self) -> Mode {
        *self.mode.lock()
    }

    pub fn locale(&self) -> Locale {
        *self.locale.lock()
    }

    pub fn set_locale(&self, locale: Locale) {
        *self.locale.lock() = locale;
    }

    pub fn set_drive_consent(&self, consent: bool) {
        *self.drive_consent.lock() = consent;
        if !consent && self.mode() == Mode::Drive {
            *self.mode.lock() = Mode::DryRun;
            self.kill_switch.trigger("drive consent revoked");
            let mut held = self.held.lock();
            self.backends.input.release_all(&mut held);
        }
    }

    pub async fn set_mode(&self, next: Mode) -> Result<Mode, String> {
        let policy = self.governance.effective_policy().await;
        if !policy.allowed_modes.contains(&next) {
            return Err(format!("mode `{}` disallowed by governance policy", next.as_str()));
        }
        if next.requires_consent() && (!*self.drive_consent.lock() || !policy.allow_drive_mode) {
            return Err(
                "Drive mode requires explicit local consent and policy approval".to_string()
            );
        }
        *self.mode.lock() = next;
        Ok(next)
    }

    /// Scans AX elements (updating `secure_rects`) **before** capturing pixels so password
    /// fields are masked on the very first observation and never leaked unmasked to JPEG.
    pub fn observe_once(&self, scope: CaptureScope) -> Result<(), String> {
        let els = self.backends.ax.elements(scope);
        let frame = self.backends.capture.grab(scope)?;
        self.elements.push(ElementTable {
            id: format!("e{}", frame.seq),
            frame_seq: frame.seq,
            width: frame.width,
            height: frame.height,
            elements: els,
        });
        self.frames.push(frame);
        Ok(())
    }

    pub async fn status(&self) -> RuntimeStatus {
        let drive_consent = *self.drive_consent.lock();
        let mode = self.mode();
        let locale = self.locale();
        let killed = self.kill_switch.is_killed();
        let device_id = self.governance.device_id();
        let audit_count = self.governance.recent(1000).await.len();
        RuntimeStatus {
            version: env!("CARGO_PKG_VERSION").to_string(),
            platform: self.platform,
            mode,
            locale,
            drive_consent,
            killed,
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
        let mode = self.mode();
        if self.kill_switch.is_killed() {
            let verdict = Verdict::Deny { reason: "kill switch active".to_string() };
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
        let mut verdict = self.gate.evaluate(
            &cmd,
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

        if !matches!(verdict, Verdict::Allow) || self.kill_switch.is_killed() {
            return DispatchRecord { command: cmd, verdict, executed: false, via: None };
        }

        if let Some(pt) = cmd.target_point() {
            *self.pointer.lock() = pt;
        }
        let events = {
            let mut held = self.held.lock();
            plan_command(&cmd, &mut held, *self.pointer.lock())
        };
        let via = match self.backends.input.execute(mode, &events) {
            Ok(v) => Some(v),
            Err(err) => {
                let err_verdict = Verdict::Deny { reason: format!("backend error: {err}") };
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

    async fn record_audit(
        &self,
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
                let sanitized = target.split(['?', '#']).next().unwrap_or("");
                format!("open({})", dive_safety::redact(sanitized, &[]))
            }
            Command::Move { x, y } => format!("move({x:.0},{y:.0})"),
            Command::Click { x, y, button, count } => {
                format!("click({x:.0},{y:.0},{button:?},x{count})")
            }
            Command::DoubleClick { x, y } => format!("double({x:.0},{y:.0})"),
            Command::Drag { x1, y1, x2, y2 } => format!("drag({x1:.0},{y1:.0}->{x2:.0},{y2:.0})"),
            Command::Scroll { x, y, dx, dy } => format!("scroll({x:.0},{y:.0},{dx:.0},{dy:.0})"),
            Command::Press { combo } => format!("press({combo:?})"),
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
            event_type: "command.evaluated".to_string(),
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
        let mut held = self.held.lock();
        self.backends.input.release_all(&mut held);
    }
}
