use dive_protocol::Platform;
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
    pub platform: Platform,
    pub kill_switch: KillSwitch,
    moves: Mutex<Vec<(f64, f64, Instant)>>,
}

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
            platform,
            kill_switch: KillSwitch::default(),
            moves: Mutex::new(Vec::new()),
        }
    }

    pub fn tolerance(&self) -> PointerTolerance {
        PointerTolerance::from_u8(self.tolerance.load(Ordering::Relaxed))
    }

    pub fn set_tolerance(&self, tolerance: PointerTolerance) {
        let mut moves = self.moves.lock();
        self.tolerance.store(tolerance.to_u8(), Ordering::Release);
        moves.clear();
    }

    /// Clears any buffered pointer movement samples and marks the arbiter idle.
    /// Uses a lock-free fast-path when already idle so high-frequency pointer events
    /// do not contend on `self.moves` while no agent run is active.
    pub fn reset_moves(&self) {
        if self.was_busy.load(Ordering::Relaxed) {
            let mut moves = self.moves.lock();
            self.was_busy.store(false, Ordering::Release);
            moves.clear();
        }
    }

    pub fn handle(&self, ev: UserInputEvent, agent_busy: bool) -> InterruptAction {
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
        match ev {
            UserInputEvent::KeyDown { keycode, at, .. } if keycode == esc_code => {
                if self.kill_switch.press_escape(at) {
                    InterruptAction::KillAll
                } else if agent_busy {
                    InterruptAction::Interrupt
                } else {
                    InterruptAction::Ignore
                }
            }
            UserInputEvent::KeyDown { .. }
            | UserInputEvent::MouseDown { .. }
            | UserInputEvent::Scroll { .. } => {
                if agent_busy {
                    InterruptAction::Interrupt
                } else {
                    InterruptAction::Ignore
                }
            }
            UserInputEvent::MouseMove { x, y, at, .. } => {
                if !agent_busy || !x.is_finite() || !y.is_finite() {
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
        let t0 = Instant::now();
        assert_eq!(
            arbiter.handle(UserInputEvent::KeyDown { keycode: 53, tag: EVENT_TAG, at: t0 }, true),
            InterruptAction::Ignore
        );
        assert_eq!(
            arbiter.handle(UserInputEvent::KeyDown { keycode: 53, tag: 0, at: t0 }, true),
            InterruptAction::Interrupt
        );
        assert_eq!(
            arbiter.handle(
                UserInputEvent::KeyDown {
                    keycode: 53,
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
}
