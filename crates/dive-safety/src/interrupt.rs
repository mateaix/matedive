use dive_protocol::{Platform, Point, Rect};
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, Instant};

/// Returns the native Escape keycode/keysym for each supported OS platform.
pub fn escape_keycode_for(platform: Platform) -> u16 {
    match platform {
        Platform::Macos => 53,
        Platform::Windows => 0x1B,
        Platform::Linux => 0xFF1B,
    }
}

/// Unique synthetic event tag stamped onto every MateDive-generated OS event
/// so the global input monitor ignores agent input.
pub const EVENT_TAG: i64 = 0x4D44_5601;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PointerTolerance {
    #[default]
    Standard,
    Sensitive,
    Assistive,
}

impl PointerTolerance {
    pub const fn to_u8(self) -> u8 {
        match self {
            Self::Standard => 0,
            Self::Sensitive => 1,
            Self::Assistive => 2,
        }
    }

    pub const fn from_u8(raw: u8) -> Self {
        match raw {
            1 => Self::Sensitive,
            2 => Self::Assistive,
            _ => Self::Standard,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum UserInputEvent {
    KeyDown { keycode: u16, tag: i64, at: Instant },
    MouseDown { tag: i64, at: Instant },
    MouseMove { x: f64, y: f64, tag: i64, at: Instant },
    Scroll { tag: i64, at: Instant },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InterruptAction {
    Ignore,
    Interrupt,
    KillAll,
}

/// Thread-safe double-Esc kill switch (default window: 1.0s).
pub struct KillSwitch {
    window: Duration,
    state: Mutex<KillState>,
}

struct KillState {
    killed: bool,
    reason: Option<String>,
    last_esc: Option<Instant>,
}

impl Default for KillSwitch {
    fn default() -> Self {
        Self::new(Duration::from_secs(1))
    }
}

impl KillSwitch {
    pub fn new(window: Duration) -> Self {
        Self {
            window,
            state: Mutex::new(KillState { killed: false, reason: None, last_esc: None }),
        }
    }

    /// Registers an Escape press; returns `true` when triggered by double-Esc.
    pub fn press_escape(&self, now: Instant) -> bool {
        let mut s = self.state.lock();
        if let Some(prev) = s.last_esc
            && now.saturating_duration_since(prev) <= self.window
        {
            s.killed = true;
            s.reason = Some("Esc pressed twice".to_string());
            s.last_esc = None;
            return true;
        }
        s.last_esc = Some(now);
        false
    }

    pub fn trigger(&self, reason: impl Into<String>) {
        let mut s = self.state.lock();
        s.killed = true;
        s.reason = Some(reason.into());
    }

    pub fn is_killed(&self) -> bool {
        self.state.lock().killed
    }

    pub fn reason(&self) -> Option<String> {
        self.state.lock().reason.clone()
    }

    pub fn reset(&self) {
        let mut s = self.state.lock();
        s.killed = false;
        s.reason = None;
        s.last_esc = None;
    }
}

/// Arbitrates raw OS events to ignore MateDive's own `EVENT_TAG` and detect human takeover.
pub struct InputArbiter {
    tolerance: AtomicU8,
    was_busy: AtomicBool,
    type_while_working: AtomicBool,
    awaiting_approval: AtomicBool,
    hud_focused: AtomicBool,
    hud_bounds: Mutex<Option<Rect>>,
    approval_ui_rects: Mutex<Vec<Rect>>,
    has_resume_grace: AtomicBool,
    resume_grace_until: Mutex<Option<Instant>>,
    pub platform: Platform,
    pub kill_switch: KillSwitch,
    moves: Mutex<Vec<(f64, f64, Instant)>>,
}

const MAX_RESUME_POINTER_GRACE: Duration = Duration::from_millis(500);

impl Default for InputArbiter {
    fn default() -> Self {
        Self::new(PointerTolerance::Standard)
    }
}

impl InputArbiter {
    pub fn new(tolerance: PointerTolerance) -> Self {
        Self::for_platform(tolerance, Platform::current())
    }

    pub fn for_platform(tolerance: PointerTolerance, platform: Platform) -> Self {
        Self {
            tolerance: AtomicU8::new(tolerance.to_u8()),
            was_busy: AtomicBool::new(false),
            type_while_working: AtomicBool::new(true),
            awaiting_approval: AtomicBool::new(false),
            hud_focused: AtomicBool::new(false),
            hud_bounds: Mutex::new(None),
            approval_ui_rects: Mutex::new(Vec::new()),
            has_resume_grace: AtomicBool::new(false),
            resume_grace_until: Mutex::new(None),
            platform,
            kill_switch: KillSwitch::default(),
            moves: Mutex::new(Vec::new()),
        }
    }

    /// Briefly ignores `MouseMove` jitter right after resuming from takeover so hand inertia
    /// after shrinking the alert card cannot immediately re-pause the run. Duration is hard-capped
    /// at 500ms. `Escape`, `KeyDown`, `MouseDown`, and `Scroll` are NEVER exempted.
    pub fn arm_resume_pointer_grace(&self, duration: Duration) {
        let capped = duration.min(MAX_RESUME_POINTER_GRACE);
        let mut moves = self.moves.lock();
        moves.clear();
        let mut grace = self.resume_grace_until.lock();
        if capped.is_zero() {
            *grace = None;
            self.has_resume_grace.store(false, Ordering::Release);
        } else {
            *grace = Some(Instant::now() + capped);
            self.has_resume_grace.store(true, Ordering::Release);
        }
    }

    /// Clears buffered pointer movement samples without disarming an active resume pointer grace
    /// window. Used when starting a run right after `arm_resume_pointer_grace`.
    pub fn clear_moves_only(&self) {
        self.moves.lock().clear();
    }

    pub fn tolerance(&self) -> PointerTolerance {
        PointerTolerance::from_u8(self.tolerance.load(Ordering::Relaxed))
    }

    pub fn set_tolerance(&self, tolerance: PointerTolerance) {
        let mut moves = self.moves.lock();
        self.tolerance.store(tolerance.to_u8(), Ordering::Release);
        moves.clear();
    }

    pub fn type_while_working(&self) -> bool {
        self.type_while_working.load(Ordering::Relaxed)
    }

    pub fn set_type_while_working(&self, enabled: bool) {
        self.type_while_working.store(enabled, Ordering::Release);
    }

    pub fn set_hud_focused(&self, focused: bool) {
        self.hud_focused.store(focused, Ordering::Release);
    }

    /// When waiting on an explicit approval dialog, exempt cursor movement and clicks on
    /// MateDive's own HUD / approval overlay rects so answering never triggers takeover,
    /// while preserving single-`Esc` cancel, double-`Esc` kill switch, and foreign-app takeover.
    pub fn set_awaiting_approval(&self, waiting: bool) {
        let mut moves = self.moves.lock();
        self.awaiting_approval.store(waiting, Ordering::Release);
        moves.clear();
    }

    pub fn is_awaiting_approval(&self) -> bool {
        self.awaiting_approval.load(Ordering::Acquire)
    }

    pub fn set_approval_ui_rects(&self, rects: Vec<Rect>) {
        let clean: Vec<Rect> = rects
            .into_iter()
            .filter(|r| {
                [r.x, r.y, r.w, r.h].into_iter().all(f64::is_finite) && r.w > 0.0 && r.h > 0.0
            })
            .take(64)
            .collect();
        *self.approval_ui_rects.lock() = clean;
    }

    fn point_in_approval_ui(&self, x: f64, y: f64) -> bool {
        if !x.is_finite() || !y.is_finite() {
            return false;
        }
        let pt = Point::new(x, y);
        self.approval_ui_rects.lock().iter().any(|r| r.contains(pt))
    }

    pub fn set_hud_bounds(&self, bounds: Option<Rect>) {
        let valid = bounds.filter(|r| {
            [r.x, r.y, r.w, r.h].into_iter().all(f64::is_finite) && r.w > 0.0 && r.h > 0.0
        });
        *self.hud_bounds.lock() = valid;
    }

    fn point_in_hud(&self, x: f64, y: f64) -> bool {
        if !x.is_finite() || !y.is_finite() {
            return false;
        }
        self.hud_bounds.lock().is_some_and(|r| r.contains(Point::new(x, y)))
    }

    /// Clears any buffered pointer movement samples and marks the arbiter idle.
    /// Uses a lock-free fast-path when already idle so high-frequency pointer events
    /// do not contend on `self.moves` while no agent run is active.
    pub fn reset_moves(&self) {
        if self.was_busy.load(Ordering::Relaxed) || self.has_resume_grace.load(Ordering::Relaxed) {
            let mut moves = self.moves.lock();
            self.was_busy.store(false, Ordering::Release);
            moves.clear();
            *self.resume_grace_until.lock() = None;
            self.has_resume_grace.store(false, Ordering::Release);
        }
    }

    pub fn handle(&self, ev: UserInputEvent, agent_busy: bool) -> InterruptAction {
        self.handle_at(ev, agent_busy, None)
    }

    /// Same as [`Self::handle`], with optional pointer coordinates so HUD self-interaction
    /// (clicking/moving/scrolling/typing inside MateDive's own HUD when `type_while_working` is
    /// enabled) can steer mid-flight without triggering takeover. `Escape` is NEVER exempted.
    pub fn handle_at(
        &self,
        ev: UserInputEvent,
        agent_busy: bool,
        pt: Option<(f64, f64)>,
    ) -> InterruptAction {
        if self.was_busy.load(Ordering::Relaxed) != agent_busy {
            let mut moves = self.moves.lock();
            if self.was_busy.swap(agent_busy, Ordering::AcqRel) != agent_busy {
                moves.clear();
            }
        }
        match ev {
            UserInputEvent::KeyDown { tag, .. }
            | UserInputEvent::MouseDown { tag, .. }
            | UserInputEvent::MouseMove { tag, .. }
            | UserInputEvent::Scroll { tag, .. }
                if tag == EVENT_TAG =>
            {
                return InterruptAction::Ignore;
            }
            _ => {}
        }

        let esc_code = escape_keycode_for(self.platform);
        let exempt_hud = agent_busy && self.type_while_working.load(Ordering::Relaxed);
        let awaiting = agent_busy && self.awaiting_approval.load(Ordering::Relaxed);
        match ev {
            UserInputEvent::KeyDown { keycode, at, .. } if keycode == esc_code => {
                *self.resume_grace_until.lock() = None;
                self.has_resume_grace.store(false, Ordering::Release);
                // Emergency stop & Esc interrupt are NEVER exempted even when typing in the HUD.
                if self.kill_switch.press_escape(at) {
                    InterruptAction::KillAll
                } else if agent_busy {
                    InterruptAction::Interrupt
                } else {
                    InterruptAction::Ignore
                }
            }
            UserInputEvent::KeyDown { .. } => {
                if !agent_busy {
                    return InterruptAction::Ignore;
                }
                if exempt_hud
                    && self.hud_focused.load(Ordering::Relaxed)
                    && self.hud_bounds.lock().is_some()
                {
                    return InterruptAction::Ignore;
                }
                *self.resume_grace_until.lock() = None;
                self.has_resume_grace.store(false, Ordering::Release);
                InterruptAction::Interrupt
            }
            UserInputEvent::MouseDown { .. } | UserInputEvent::Scroll { .. } => {
                if !agent_busy {
                    return InterruptAction::Ignore;
                }
                let in_hud = pt.is_some_and(|(x, y)| self.point_in_hud(x, y));
                let in_approval_ui = pt.is_some_and(|(x, y)| self.point_in_approval_ui(x, y));
                if (exempt_hud && in_hud) || (awaiting && (in_hud || in_approval_ui)) {
                    return InterruptAction::Ignore;
                }
                *self.resume_grace_until.lock() = None;
                self.has_resume_grace.store(false, Ordering::Release);
                InterruptAction::Interrupt
            }
            UserInputEvent::MouseMove { x, y, at, .. } => {
                if !agent_busy || !x.is_finite() || !y.is_finite() {
                    return InterruptAction::Ignore;
                }
                if awaiting {
                    return InterruptAction::Ignore;
                }
                {
                    let mut grace = self.resume_grace_until.lock();
                    if let Some(deadline) = *grace {
                        if at <= deadline {
                            return InterruptAction::Ignore;
                        }
                        *grace = None;
                        self.has_resume_grace.store(false, Ordering::Release);
                    }
                }
                if exempt_hud && self.point_in_hud(x, y) {
                    return InterruptAction::Ignore;
                }
                let mut moves = self.moves.lock();
                let (window, need_count, min_dist) = match self.tolerance() {
                    PointerTolerance::Standard => (Duration::from_millis(250), 3, 0.0),
                    PointerTolerance::Sensitive => (Duration::from_millis(250), 2, 0.0),
                    PointerTolerance::Assistive => (Duration::from_millis(500), 3, 48.0),
                };
                moves.retain(|(_, _, t)| at.saturating_duration_since(*t) <= window);
                moves.push((x, y, at));
                if moves.len() >= need_count {
                    let (sx, sy, _) = moves[0];
                    let dist = ((x - sx).powi(2) + (y - sy).powi(2)).sqrt();
                    if dist >= min_dist {
                        moves.clear();
                        return InterruptAction::Interrupt;
                    }
                }
                InterruptAction::Ignore
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_own_tag_and_triggers_double_esc() {
        let arbiter = InputArbiter::default();
        let esc = escape_keycode_for(Platform::current());
        let t0 = Instant::now();
        assert_eq!(
            arbiter.handle(UserInputEvent::KeyDown { keycode: esc, tag: EVENT_TAG, at: t0 }, true),
            InterruptAction::Ignore
        );
        assert_eq!(
            arbiter.handle(UserInputEvent::KeyDown { keycode: esc, tag: 0, at: t0 }, true),
            InterruptAction::Interrupt
        );
        assert_eq!(
            arbiter.handle(
                UserInputEvent::KeyDown {
                    keycode: esc,
                    tag: 0,
                    at: t0 + Duration::from_millis(300)
                },
                false
            ),
            InterruptAction::KillAll
        );
        assert!(arbiter.kill_switch.is_killed());
    }

    #[test]
    fn set_tolerance_switches_live_and_clears_move_buffer() {
        let arbiter = InputArbiter::new(PointerTolerance::Standard);
        let t0 = Instant::now();
        let mv = |x: f64, ms: u64| UserInputEvent::MouseMove {
            x,
            y: 100.0,
            tag: 0,
            at: t0 + Duration::from_millis(ms),
        };

        // Standard requires 3 moves within 250ms.
        assert_eq!(arbiter.handle(mv(10.0, 0), true), InterruptAction::Ignore);
        assert_eq!(arbiter.handle(mv(20.0, 40), true), InterruptAction::Ignore);
        // Switching to Sensitive clears prior buffered samples so the next single move won't trip.
        arbiter.set_tolerance(PointerTolerance::Sensitive);
        assert_eq!(arbiter.tolerance(), PointerTolerance::Sensitive);
        assert_eq!(arbiter.handle(mv(30.0, 80), true), InterruptAction::Ignore);
        assert_eq!(arbiter.handle(mv(40.0, 120), true), InterruptAction::Interrupt);

        // Assistive requires 3 moves AND >= 48px displacement.
        arbiter.set_tolerance(PointerTolerance::Assistive);
        assert_eq!(arbiter.tolerance(), PointerTolerance::Assistive);
        assert_eq!(arbiter.handle(mv(10.0, 200), true), InterruptAction::Ignore);
        assert_eq!(arbiter.handle(mv(25.0, 260), true), InterruptAction::Ignore);
        assert_eq!(arbiter.handle(mv(40.0, 320), true), InterruptAction::Ignore);
        assert_eq!(arbiter.handle(mv(90.0, 400), true), InterruptAction::Interrupt);
    }

    #[test]
    fn busy_transition_clears_stale_moves_across_runs() {
        let arbiter = InputArbiter::new(PointerTolerance::Standard);
        let t0 = Instant::now();
        let mv = |x: f64, ms: u64| UserInputEvent::MouseMove {
            x,
            y: 50.0,
            tag: 0,
            at: t0 + Duration::from_millis(ms),
        };
        assert_eq!(arbiter.handle(mv(10.0, 0), true), InterruptAction::Ignore);
        assert_eq!(arbiter.handle(mv(20.0, 20), true), InterruptAction::Ignore);
        // Run ends -> transitions to idle, clearing buffered moves.
        assert_eq!(arbiter.handle(mv(30.0, 40), false), InterruptAction::Ignore);
        // Next run starts within 250ms: first 2 moves must NOT trip Standard (needs 3).
        assert_eq!(arbiter.handle(mv(40.0, 60), true), InterruptAction::Ignore);
        assert_eq!(arbiter.handle(mv(50.0, 80), true), InterruptAction::Ignore);
        assert_eq!(arbiter.handle(mv(60.0, 100), true), InterruptAction::Interrupt);
    }

    #[test]
    fn non_finite_mouse_move_is_ignored_without_poisoning_assistive() {
        let arbiter = InputArbiter::new(PointerTolerance::Assistive);
        let t0 = Instant::now();
        assert_eq!(
            arbiter
                .handle(UserInputEvent::MouseMove { x: f64::NAN, y: 10.0, tag: 0, at: t0 }, true),
            InterruptAction::Ignore
        );
        assert_eq!(
            arbiter.handle(
                UserInputEvent::MouseMove {
                    x: f64::INFINITY,
                    y: 10.0,
                    tag: 0,
                    at: t0 + Duration::from_millis(20),
                },
                true
            ),
            InterruptAction::Ignore
        );
        // Valid sequence still evaluates cleanly after non-finite samples.
        assert_eq!(
            arbiter.handle(
                UserInputEvent::MouseMove {
                    x: 10.0,
                    y: 10.0,
                    tag: 0,
                    at: t0 + Duration::from_millis(40),
                },
                true
            ),
            InterruptAction::Ignore
        );
        assert_eq!(
            arbiter.handle(
                UserInputEvent::MouseMove {
                    x: 20.0,
                    y: 10.0,
                    tag: 0,
                    at: t0 + Duration::from_millis(80),
                },
                true
            ),
            InterruptAction::Ignore
        );
        assert_eq!(
            arbiter.handle(
                UserInputEvent::MouseMove {
                    x: 70.0,
                    y: 10.0,
                    tag: 0,
                    at: t0 + Duration::from_millis(120),
                },
                true
            ),
            InterruptAction::Interrupt
        );
    }

    #[test]
    fn type_while_working_exempts_hud_input_but_never_escape_or_outside_clicks() {
        let arbiter = InputArbiter::for_platform(PointerTolerance::Standard, Platform::Macos);
        arbiter.set_hud_bounds(Some(Rect::new(480.0, 50.0, 480.0, 76.0)));
        arbiter.set_hud_focused(true);
        let t0 = Instant::now();
        let inside = Some((600.0, 80.0));
        let outside = Some((100.0, 300.0));

        // Typing, clicking, scrolling, and moving inside HUD are exempted in Automatic mode.
        assert_eq!(
            arbiter.handle_at(UserInputEvent::KeyDown { keycode: 0, tag: 0, at: t0 }, true, None),
            InterruptAction::Ignore
        );
        assert_eq!(
            arbiter.handle_at(UserInputEvent::MouseDown { tag: 0, at: t0 }, true, inside),
            InterruptAction::Ignore
        );
        assert_eq!(
            arbiter.handle_at(UserInputEvent::Scroll { tag: 0, at: t0 }, true, inside),
            InterruptAction::Ignore
        );
        for ms in [0, 20, 40] {
            assert_eq!(
                arbiter.handle_at(
                    UserInputEvent::MouseMove {
                        x: 600.0 + ms as f64,
                        y: 80.0,
                        tag: 0,
                        at: t0 + Duration::from_millis(ms),
                    },
                    true,
                    None
                ),
                InterruptAction::Ignore
            );
        }

        // Actions outside HUD immediately trigger takeover (including MouseMove & unknown point).
        assert_eq!(
            arbiter.handle_at(UserInputEvent::MouseDown { tag: 0, at: t0 }, true, outside),
            InterruptAction::Interrupt
        );
        assert_eq!(
            arbiter.handle_at(UserInputEvent::MouseDown { tag: 0, at: t0 }, true, None),
            InterruptAction::Interrupt
        );
        assert_eq!(
            arbiter.handle_at(UserInputEvent::Scroll { tag: 0, at: t0 }, true, outside),
            InterruptAction::Interrupt
        );
        for ms in [0, 20, 40] {
            assert_eq!(
                arbiter.handle_at(
                    UserInputEvent::MouseMove {
                        x: 100.0 + ms as f64,
                        y: 300.0,
                        tag: 0,
                        at: t0 + Duration::from_millis(ms),
                    },
                    true,
                    None
                ),
                if ms == 40 { InterruptAction::Interrupt } else { InterruptAction::Ignore }
            );
        }

        // Hidden HUD (bounds == None) fails closed even if hud_focused is still true.
        arbiter.set_hud_bounds(None);
        assert_eq!(
            arbiter.handle_at(UserInputEvent::KeyDown { keycode: 0, tag: 0, at: t0 }, true, None),
            InterruptAction::Interrupt
        );
        arbiter.set_hud_bounds(Some(Rect::new(480.0, 50.0, 480.0, 76.0)));

        // Typing when HUD is unfocused interrupts immediately.
        arbiter.set_hud_focused(false);
        assert_eq!(
            arbiter.handle_at(UserInputEvent::KeyDown { keycode: 0, tag: 0, at: t0 }, true, None),
            InterruptAction::Interrupt
        );

        // Esc and double-Esc are NEVER exempted even when HUD is focused.
        arbiter.set_hud_focused(true);
        assert_eq!(
            arbiter.handle_at(
                UserInputEvent::KeyDown { keycode: 53, tag: 0, at: t0 },
                true,
                inside
            ),
            InterruptAction::Interrupt
        );
        assert_eq!(
            arbiter.handle_at(
                UserInputEvent::KeyDown {
                    keycode: 53,
                    tag: 0,
                    at: t0 + Duration::from_millis(200),
                },
                true,
                inside
            ),
            InterruptAction::KillAll
        );

        // Disabling type_while_working ("Pause") restores strict pause on HUD input.
        arbiter.kill_switch.reset();
        arbiter.set_type_while_working(false);
        assert_eq!(
            arbiter.handle_at(UserInputEvent::KeyDown { keycode: 0, tag: 0, at: t0 }, true, inside),
            InterruptAction::Interrupt
        );
        assert_eq!(
            arbiter.handle_at(UserInputEvent::MouseDown { tag: 0, at: t0 }, true, inside),
            InterruptAction::Interrupt
        );
    }

    #[test]
    fn supports_windows_and_linux_escape_keycodes() {
        let t0 = Instant::now();
        for (platform, code) in [(Platform::Windows, 0x1B), (Platform::Linux, 0xFF1B)] {
            let arbiter = InputArbiter::for_platform(PointerTolerance::Standard, platform);
            assert_eq!(
                arbiter.handle(UserInputEvent::KeyDown { keycode: 53, tag: 0, at: t0 }, true),
                InterruptAction::Interrupt
            );
            assert_eq!(
                arbiter.handle(UserInputEvent::KeyDown { keycode: code, tag: 0, at: t0 }, true),
                InterruptAction::Interrupt
            );
            assert_eq!(
                arbiter.handle(
                    UserInputEvent::KeyDown {
                        keycode: code,
                        tag: 0,
                        at: t0 + Duration::from_millis(200),
                    },
                    false
                ),
                InterruptAction::KillAll
            );
            assert!(arbiter.kill_switch.is_killed());
        }
    }

    #[test]
    fn awaiting_approval_exempts_mouse_move_and_approval_ui_only() {
        let t0 = Instant::now();
        let arbiter = InputArbiter::for_platform(PointerTolerance::Standard, Platform::Macos);
        arbiter.set_type_while_working(false);
        arbiter.set_hud_bounds(Some(Rect::new(400.0, 20.0, 480.0, 76.0)));
        arbiter.set_approval_ui_rects(vec![Rect::new(500.0, 300.0, 280.0, 120.0)]);
        arbiter.set_awaiting_approval(true);

        for i in 0..5 {
            assert_eq!(
                arbiter.handle_at(
                    UserInputEvent::MouseMove {
                        x: 100.0 + i as f64 * 40.0,
                        y: 100.0 + i as f64 * 30.0,
                        tag: 0,
                        at: t0 + Duration::from_millis(i * 20),
                    },
                    true,
                    Some((100.0 + i as f64 * 40.0, 100.0 + i as f64 * 30.0)),
                ),
                InterruptAction::Ignore
            );
        }
        assert_eq!(
            arbiter.handle_at(
                UserInputEvent::MouseDown { tag: 0, at: t0 },
                true,
                Some((450.0, 50.0)),
            ),
            InterruptAction::Ignore
        );
        assert_eq!(
            arbiter.handle_at(
                UserInputEvent::MouseDown { tag: 0, at: t0 },
                true,
                Some((600.0, 360.0)),
            ),
            InterruptAction::Ignore
        );
        assert_eq!(
            arbiter.handle_at(
                UserInputEvent::MouseDown { tag: 0, at: t0 },
                true,
                Some((50.0, 500.0)),
            ),
            InterruptAction::Interrupt
        );
        assert_eq!(
            arbiter.handle_at(UserInputEvent::KeyDown { keycode: 0, tag: 0, at: t0 }, true, None),
            InterruptAction::Interrupt
        );
        assert_eq!(
            arbiter.handle_at(UserInputEvent::KeyDown { keycode: 53, tag: 0, at: t0 }, true, None),
            InterruptAction::Interrupt
        );
        assert_eq!(
            arbiter.handle_at(
                UserInputEvent::KeyDown {
                    keycode: 53,
                    tag: 0,
                    at: t0 + Duration::from_millis(180),
                },
                true,
                None,
            ),
            InterruptAction::KillAll
        );
    }

    #[test]
    fn resume_pointer_grace_only_exempts_mousemove_and_caps_duration() {
        let arbiter = InputArbiter::for_platform(PointerTolerance::Standard, Platform::Macos);
        // Oversized duration is hard-capped to MAX_RESUME_POINTER_GRACE (500ms).
        let before = Instant::now();
        arbiter.arm_resume_pointer_grace(Duration::from_secs(60));
        let deadline = (*arbiter.resume_grace_until.lock()).expect("grace deadline armed");
        assert!(
            deadline.duration_since(before) <= MAX_RESUME_POINTER_GRACE + Duration::from_millis(50)
        );

        let during = before + Duration::from_millis(120);
        // MouseMove jitter is ignored while grace is active.
        for i in 0..4 {
            assert_eq!(
                arbiter.handle_at(
                    UserInputEvent::MouseMove {
                        x: 200.0 + i as f64 * 10.0,
                        y: 300.0,
                        tag: 0,
                        at: during + Duration::from_millis(i * 10),
                    },
                    true,
                    Some((200.0 + i as f64 * 10.0, 300.0)),
                ),
                InterruptAction::Ignore
            );
        }

        // Intentional click, scroll, and non-Esc key STILL interrupt immediately during grace.
        assert_eq!(
            arbiter.handle_at(
                UserInputEvent::MouseDown { tag: 0, at: during },
                true,
                Some((50.0, 500.0)),
            ),
            InterruptAction::Interrupt
        );
        assert_eq!(
            arbiter.handle_at(
                UserInputEvent::Scroll { tag: 0, at: during },
                true,
                Some((50.0, 500.0)),
            ),
            InterruptAction::Interrupt
        );
        assert_eq!(
            arbiter.handle_at(
                UserInputEvent::KeyDown { keycode: 0, tag: 0, at: during },
                true,
                None
            ),
            InterruptAction::Interrupt
        );

        // After grace expires, MouseMove resumes normal interruption immediately.
        let after = deadline + Duration::from_millis(10);
        for i in 0..2 {
            assert_eq!(
                arbiter.handle_at(
                    UserInputEvent::MouseMove {
                        x: 400.0 + i as f64 * 5.0,
                        y: 400.0,
                        tag: 0,
                        at: after + Duration::from_millis(i * 5)
                    },
                    true,
                    Some((400.0, 400.0)),
                ),
                InterruptAction::Ignore
            );
        }
        assert_eq!(
            arbiter.handle_at(
                UserInputEvent::MouseMove {
                    x: 420.0,
                    y: 400.0,
                    tag: 0,
                    at: after + Duration::from_millis(20)
                },
                true,
                Some((420.0, 400.0)),
            ),
            InterruptAction::Interrupt
        );

        // Duration::ZERO immediately disarms an active grace window.
        arbiter.arm_resume_pointer_grace(Duration::from_millis(400));
        assert!(arbiter.resume_grace_until.lock().is_some());
        arbiter.arm_resume_pointer_grace(Duration::ZERO);
        assert!(arbiter.resume_grace_until.lock().is_none());

        // Escape clears grace and still triggers KillAll on double press.
        arbiter.arm_resume_pointer_grace(Duration::from_millis(400));
        let esc_t = Instant::now();
        assert_eq!(
            arbiter.handle_at(
                UserInputEvent::KeyDown { keycode: 53, tag: 0, at: esc_t },
                true,
                None
            ),
            InterruptAction::Interrupt
        );
        assert!(arbiter.resume_grace_until.lock().is_none());
        assert_eq!(
            arbiter.handle_at(
                UserInputEvent::KeyDown {
                    keycode: 53,
                    tag: 0,
                    at: esc_t + Duration::from_millis(150)
                },
                true,
                None,
            ),
            InterruptAction::KillAll
        );
    }

    #[test]
    fn reset_moves_clears_grace_even_when_idle_and_clear_moves_only_preserves_grace() {
        let arbiter = InputArbiter::for_platform(PointerTolerance::Standard, Platform::Macos);
        // Idle fast-path must NOT leak an armed grace window when was_busy == false.
        arbiter.arm_resume_pointer_grace(Duration::from_millis(400));
        assert!(!arbiter.was_busy.load(Ordering::Relaxed));
        assert!(arbiter.has_resume_grace.load(Ordering::Relaxed));
        arbiter.reset_moves();
        assert!(!arbiter.has_resume_grace.load(Ordering::Relaxed));
        assert!(arbiter.resume_grace_until.lock().is_none());

        // clear_moves_only preserves grace after MouseMove flipped was_busy == true.
        arbiter.arm_resume_pointer_grace(Duration::from_millis(400));
        let t0 = Instant::now() + Duration::from_millis(50);
        assert_eq!(
            arbiter.handle_at(
                UserInputEvent::MouseMove { x: 10.0, y: 10.0, tag: 0, at: t0 },
                true,
                Some((10.0, 10.0)),
            ),
            InterruptAction::Ignore
        );
        assert!(arbiter.was_busy.load(Ordering::Relaxed));
        arbiter.clear_moves_only();
        assert!(arbiter.has_resume_grace.load(Ordering::Relaxed));
        for i in 1..=3 {
            assert_eq!(
                arbiter.handle_at(
                    UserInputEvent::MouseMove {
                        x: 10.0 + i as f64 * 10.0,
                        y: 10.0,
                        tag: 0,
                        at: t0 + Duration::from_millis(i * 10),
                    },
                    true,
                    Some((10.0 + i as f64 * 10.0, 10.0)),
                ),
                InterruptAction::Ignore
            );
        }
        // Exit guard reset_moves() clears both was_busy and grace.
        arbiter.reset_moves();
        assert!(!arbiter.was_busy.load(Ordering::Relaxed));
        assert!(!arbiter.has_resume_grace.load(Ordering::Relaxed));
        assert!(arbiter.resume_grace_until.lock().is_none());
    }
}
