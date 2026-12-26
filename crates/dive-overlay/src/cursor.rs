use dive_protocol::Point;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

const SNAP_TRAIL_MAX_POINTS: usize = 20;
const SNAP_TRAIL_TTL_S: f64 = 0.42;
const SCROLL_CUE_DURATION_S: f64 = 0.58;

/// Visual state of the independent MateDive AI cursor ("the Drop").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum BuddyVisualState {
    #[default]
    Idle,
    Listening,
    Thinking,
    Working,
    WaitingForUser,
    Holding,
    Error,
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FlightSample {
    pub pos: Point,
    pub tilt_deg: f64,
    pub scale: f64,
    pub done: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CometDot {
    pub pos: Point,
    pub diameter: f64,
    pub opacity: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ClickRipple {
    pub pos: Point,
    pub progress: f64,
    pub radius: f64,
    pub opacity: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ScrollCue {
    pub pos: Point,
    pub dx: f64,
    pub dy: f64,
    pub progress: f64,
    pub opacity: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeechBubble {
    pub text: String,
    pub remaining_s: f64,
    pub total_s: f64,
}

fn safe_dt(dt: f64) -> f64 {
    if dt.is_finite() { dt.clamp(0.0, 0.05) } else { 0.0 }
}

fn is_finite_point(p: Point) -> bool {
    p.x.is_finite() && p.y.is_finite()
}

/// Quadratic Bézier flight animation matching Freefall's `Flight.swift`.
#[derive(Debug, Clone, Copy)]
pub struct Flight {
    pub start: Point,
    pub control: Point,
    pub target: Point,
    pub duration_s: f64,
}

impl Flight {
    pub fn new(start: Point, target: Point, speed_factor: f64) -> Self {
        let s = if is_finite_point(start) { start } else { Point::new(0.0, 0.0) };
        let t = if is_finite_point(target) { target } else { s };
        let dx = t.x - s.x;
        let dy = t.y - s.y;
        let d = (dx * dx + dy * dy).sqrt();
        let speed = if speed_factor.is_finite() && speed_factor > 0.0 {
            speed_factor.clamp(0.1, 10.0)
        } else {
            1.0
        };
        if d < 1.0 {
            return Self { start: s, control: t, target: t, duration_s: 0.001 };
        }
        let lift = (d * 0.22).min(110.0);
        let mid = Point::new((s.x + t.x) / 2.0, (s.y + t.y) / 2.0);
        let (mut nx, mut ny) = (-dy / d, dx / d);
        if ny > 0.0 {
            nx = -nx;
            ny = -ny;
        }
        let control = Point::new(mid.x + nx * lift, mid.y + ny * lift);
        let base_dur = (d / 900.0).clamp(0.55, 1.2);
        let duration_s = (base_dur / speed).max(0.05);
        Self { start: s, control, target: t, duration_s }
    }

    pub fn sample(&self, elapsed_s: f64) -> FlightSample {
        let elapsed = if elapsed_s.is_finite() { elapsed_s.max(0.0) } else { self.duration_s };
        let raw_u = (elapsed / self.duration_s.max(0.001)).clamp(0.0, 1.0);
        let u = cubic_ease_in_out(raw_u);
        let inv = 1.0 - u;
        let x = inv * inv * self.start.x + 2.0 * inv * u * self.control.x + u * u * self.target.x;
        let y = inv * inv * self.start.y + 2.0 * inv * u * self.control.y + u * u * self.target.y;

        let tx = 2.0 * inv * (self.control.x - self.start.x)
            + 2.0 * u * (self.target.x - self.control.x);
        let ty = 2.0 * inv * (self.control.y - self.start.y)
            + 2.0 * u * (self.target.y - self.control.y);
        let (tilt_deg, scale) = if tx.abs() < 1e-3 && ty.abs() < 1e-3 {
            (0.0, 1.0)
        } else {
            let w = (std::f64::consts::PI * u).sin();
            let angle_deg = ty.atan2(tx).to_degrees();
            (((angle_deg + 135.0) * w).clamp(-40.0, 40.0), 1.0 + 0.12 * w)
        };
        FlightSample { pos: Point::new(x, y), tilt_deg, scale, done: raw_u >= 1.0 }
    }

    /// Samples 12 trailing comet dots spaced 22 ms backward along the flight curve.
    pub fn comet_trail(&self, elapsed_s: f64) -> Vec<CometDot> {
        const COUNT: usize = 12;
        const STEP_S: f64 = 0.022;
        if !elapsed_s.is_finite() {
            return Vec::new();
        }
        let mut dots = Vec::with_capacity(COUNT);
        for i in 1..=COUNT {
            let t = elapsed_s - i as f64 * STEP_S;
            if t < 0.0 {
                break;
            }
            let frac = i as f64 / COUNT as f64;
            let sample = self.sample(t);
            dots.push(CometDot {
                pos: sample.pos,
                diameter: 8.5 - 6.0 * frac,
                opacity: 0.72 * (1.0 - frac),
            });
        }
        dots
    }
}

pub fn cubic_ease_in_out(t: f64) -> f64 {
    if !t.is_finite() {
        return 0.0;
    }
    let u = t.clamp(0.0, 1.0);
    if u < 0.5 { 4.0 * u * u * u } else { 1.0 - (-2.0 * u + 2.0).powi(3) / 2.0 }
}

/// Damped Euler spring for pointer-following companion (`k=120`, `damp=2*sqrt(k)*0.72`).
#[derive(Debug, Clone, Copy)]
pub struct BuddySpring {
    pub pos: Point,
    pub vel: Point,
    pub k: f64,
    pub damp: f64,
}

impl BuddySpring {
    pub fn new(initial: Point) -> Self {
        let k: f64 = 120.0;
        let damp = 2.0 * k.sqrt() * 0.72;
        let pos = if is_finite_point(initial) { initial } else { Point::new(0.0, 0.0) };
        Self { pos, vel: Point::new(0.0, 0.0), k, damp }
    }

    pub fn step(&mut self, target: Point, dt: f64) {
        if !is_finite_point(target) {
            return;
        }
        let dt = safe_dt(dt);
        if dt == 0.0 {
            return;
        }
        let ax = (target.x - self.pos.x) * self.k - self.vel.x * self.damp;
        let ay = (target.y - self.pos.y) * self.k - self.vel.y * self.damp;
        self.vel.x += ax * dt;
        self.vel.y += ay * dt;
        self.pos.x += self.vel.x * dt;
        self.pos.y += self.vel.y * dt;
    }
}

/// Serializable frame snapshot sent from Rust overlay controller to the React canvas.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BuddySnapshot {
    pub pos: Point,
    pub tilt_deg: f64,
    pub scale: f64,
    pub state: BuddyVisualState,
    pub trail: Vec<CometDot>,
    pub ripple: Option<ClickRipple>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scroll_cue: Option<ScrollCue>,
    pub mic_level: f64,
    pub shake_x: f64,
    pub breath_phase: f64,
    pub bubble: Option<SpeechBubble>,
    pub active_anim: bool,
}

/// Complete stateful animator for the independent AI cursor.
pub struct BuddyAnimator {
    spring: BuddySpring,
    home: Point,
    flight: Option<(Flight, f64)>,
    is_preview: bool,
    state: BuddyVisualState,
    mic_level: f64,
    ripple_state: Option<(Point, f64)>,
    scroll_cue_state: Option<(Point, f64, f64, f64)>,
    snap_trail: VecDeque<(Point, f64)>,
    error_shake_t: Option<f64>,
    bubble: Option<SpeechBubble>,
    terminal_pending_idle: bool,
    breath_t: f64,
    tilt_deg: f64,
    scale: f64,
    flight_speed: f64,
    pub reduced_motion: bool,
}

impl BuddyAnimator {
    pub fn new(initial: Point) -> Self {
        let pos = if is_finite_point(initial) { initial } else { Point::new(0.0, 0.0) };
        Self {
            spring: BuddySpring::new(pos),
            home: pos,
            flight: None,
            is_preview: false,
            state: BuddyVisualState::Idle,
            mic_level: 0.0,
            ripple_state: None,
            scroll_cue_state: None,
            snap_trail: VecDeque::new(),
            error_shake_t: None,
            bubble: None,
            terminal_pending_idle: false,
            breath_t: 0.0,
            tilt_deg: 0.0,
            scale: 1.0,
            flight_speed: 1.0,
            reduced_motion: false,
        }
    }

    pub fn set_flight_speed(&mut self, speed: f64) {
        self.flight_speed = if speed.is_finite() { speed.clamp(0.4, 2.5) } else { 1.0 };
    }

    pub fn flight_speed(&self) -> f64 {
        self.flight_speed
    }

    pub fn pos(&self) -> Point {
        self.spring.pos
    }

    pub fn state(&self) -> BuddyVisualState {
        self.state
    }

    /// Re-anchors the resting cursor position and home without triggering a flight animation.
    pub fn set_home_pos(&mut self, pos: Point) {
        if !is_finite_point(pos) {
            return;
        }
        self.spring.pos = pos;
        self.spring.vel = Point::new(0.0, 0.0);
        self.home = pos;
        self.flight = None;
        self.is_preview = false;
        self.ripple_state = None;
        self.scroll_cue_state = None;
        self.snap_trail.clear();
        self.error_shake_t = None;
        self.tilt_deg = 0.0;
        self.scale = 1.0;
    }

    pub fn fly_to(&mut self, target: Point, preview: bool) {
        if !is_finite_point(target) {
            return;
        }
        let start = self.spring.pos;
        if !preview {
            self.home = start;
        }
        let d = ((target.x - start.x).powi(2) + (target.y - start.y).powi(2)).sqrt();
        if self.reduced_motion || d < 1.0 {
            self.spring.pos = target;
            self.spring.vel = Point::new(0.0, 0.0);
            self.flight = None;
            self.is_preview = false;
            self.tilt_deg = 0.0;
            self.scale = 1.0;
            if !preview && !self.reduced_motion {
                self.ripple_state = Some((target, 0.0));
            }
            return;
        }
        self.is_preview = preview;
        self.snap_trail.clear();
        self.flight = Some((Flight::new(start, target, self.flight_speed), 0.0));
    }

    fn record_snap_trail(&mut self, prev: Point, next: Point) {
        if self.reduced_motion {
            self.snap_trail.clear();
            return;
        }
        let dist = ((next.x - prev.x).powi(2) + (next.y - prev.y).powi(2)).sqrt();
        if self.snap_trail.is_empty() && dist >= 2.0 && is_finite_point(prev) {
            self.snap_trail.push_back((prev, 0.0));
        }
        let append = match self.snap_trail.back_mut() {
            Some((last_pt, last_age)) => {
                let d = ((next.x - last_pt.x).powi(2) + (next.y - last_pt.y).powi(2)).sqrt();
                if d >= 2.0 {
                    true
                } else {
                    *last_age = 0.0;
                    false
                }
            }
            None => true,
        };
        if append {
            self.snap_trail.push_back((next, 0.0));
        }
        while self.snap_trail.len() > SNAP_TRAIL_MAX_POINTS {
            self.snap_trail.pop_front();
        }
    }

    /// Snaps the cursor directly to a live OS pointer sample without queuing a separate
    /// Bezier flight animation, keeping the AI drop icon lockstep-aligned with physical motion.
    pub fn snap_to(&mut self, target: Point, emit_ripple: bool) {
        if !is_finite_point(target) {
            return;
        }
        let prev = self.spring.pos;
        self.spring.pos = target;
        self.spring.vel = Point::new(0.0, 0.0);
        self.home = target;
        self.flight = None;
        self.is_preview = false;
        self.tilt_deg = 0.0;
        self.scale = 1.0;
        self.record_snap_trail(prev, target);
        if emit_ripple && !self.reduced_motion {
            self.ripple_state = Some((target, 0.0));
        }
    }

    /// Snaps the cursor to `pos` and emits a normalized directional scroll cue so in-place
    /// and post-move scrolls always render a clear trajectory on screen.
    pub fn trigger_scroll(&mut self, pos: Point, dx: f64, dy: f64) {
        if !is_finite_point(pos) || !dx.is_finite() || !dy.is_finite() {
            return;
        }
        let prev = self.spring.pos;
        self.spring.pos = pos;
        self.spring.vel = Point::new(0.0, 0.0);
        self.home = pos;
        self.flight = None;
        self.is_preview = false;
        self.tilt_deg = 0.0;
        self.scale = 1.0;
        self.record_snap_trail(prev, pos);
        let mag = (dx * dx + dy * dy).sqrt();
        if mag <= 1e-6 || self.reduced_motion {
            return;
        }
        self.scroll_cue_state = Some((pos, dx / mag, dy / mag, 0.0));
    }

    pub fn cancel_preview(&mut self) {
        if self.is_preview {
            self.is_preview = false;
            self.fly_to(self.home, false);
        }
    }

    pub fn set_state(&mut self, next: BuddyVisualState) {
        self.state = next;
        self.terminal_pending_idle = false;
        if matches!(next, BuddyVisualState::Error | BuddyVisualState::Holding) {
            self.scroll_cue_state = None;
            self.snap_trail.clear();
        }
        if next == BuddyVisualState::Error && !self.reduced_motion {
            self.error_shake_t = Some(0.0);
        } else {
            self.error_shake_t = None;
        }
    }

    pub fn set_mic_level(&mut self, raw: f64, dt: f64) {
        if !raw.is_finite() {
            return;
        }
        let clamped = raw.clamp(0.0, 1.0);
        let tau = if clamped > self.mic_level { 0.04 } else { 0.18 };
        let alpha = 1.0 - (-safe_dt(dt) / tau).exp();
        self.mic_level += (clamped - self.mic_level) * alpha;
    }

    pub fn mic_level(&self) -> f64 {
        self.mic_level
    }

    pub fn reset_mic_level(&mut self) {
        self.mic_level = 0.0;
    }

    pub fn has_bubble(&self) -> bool {
        self.bubble.is_some()
    }

    pub fn clear_bubble(&mut self) {
        self.bubble = None;
        self.terminal_pending_idle = false;
    }

    pub fn show_bubble(&mut self, raw_text: &str) {
        let safe = crate::board::strip_links(raw_text);
        let cleaned: String = safe
            .chars()
            .filter(|&c| !dive_safety::is_invisible_char(c))
            .map(|c| if matches!(c, '\r' | '\n' | '\t') || c.is_control() { ' ' } else { c })
            .collect();
        let trimmed: String =
            cleaned.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(280).collect();
        if trimmed.is_empty() {
            self.bubble = None;
            return;
        }
        // CJK-aware reading duration capped between 2.5s and 12.0s.
        let units =
            (trimmed.chars().count() as f64 / 5.0).max(trimmed.split_whitespace().count() as f64);
        let hold = (2.5 + 0.25 * units).clamp(2.5, 12.0);
        self.bubble = Some(SpeechBubble { text: trimmed, remaining_s: hold, total_s: hold });
    }

    pub fn step(&mut self, dt: f64, pointer_override: Option<Point>) -> BuddySnapshot {
        let dt = safe_dt(dt);
        self.breath_t += dt;
        let mut trail = Vec::new();
        let mut active_anim = false;

        if let Some((flight, mut elapsed)) = self.flight {
            if self.reduced_motion {
                self.spring.pos = flight.target;
                self.flight = None;
                self.is_preview = false;
                self.tilt_deg = 0.0;
                self.scale = 1.0;
            } else {
                elapsed += dt;
                let sample = flight.sample(elapsed);
                self.spring.pos = sample.pos;
                self.spring.vel = Point::new(0.0, 0.0);
                self.tilt_deg = sample.tilt_deg;
                self.scale = sample.scale;
                trail = flight.comet_trail(elapsed);
                if sample.done {
                    self.flight = None;
                    self.tilt_deg = 0.0;
                    self.scale = 1.0;
                    if !self.is_preview {
                        self.ripple_state = Some((flight.target, 0.0));
                    }
                    self.is_preview = false;
                } else {
                    self.flight = Some((flight, elapsed));
                    active_anim = true;
                }
            }
        } else if let Some(ptr) = pointer_override
            && is_finite_point(ptr)
        {
            let follow = Point::new(ptr.x + 24.0, ptr.y + 20.0);
            if self.reduced_motion {
                self.spring.pos = follow;
            } else {
                self.spring.step(follow, dt);
                let dist = ((follow.x - self.spring.pos.x).powi(2)
                    + (follow.y - self.spring.pos.y).powi(2))
                .sqrt();
                if dist > 0.5 || self.spring.vel.x.abs() > 0.5 || self.spring.vel.y.abs() > 0.5 {
                    active_anim = true;
                }
            }
            self.tilt_deg = 0.0;
            self.scale = 1.0;
        }

        if self.reduced_motion {
            self.snap_trail.clear();
        } else {
            for (_, age) in &mut self.snap_trail {
                *age += dt;
            }
            while self.snap_trail.front().is_some_and(|(_, age)| *age >= SNAP_TRAIL_TTL_S) {
                self.snap_trail.pop_front();
            }
            if self.flight.is_none() && !self.snap_trail.is_empty() {
                trail = self
                    .snap_trail
                    .iter()
                    .rev()
                    .map(|(pt, age)| {
                        let frac = (*age / SNAP_TRAIL_TTL_S).clamp(0.0, 1.0);
                        CometDot {
                            pos: *pt,
                            diameter: 8.5 - 6.0 * frac,
                            opacity: 0.78 * (1.0 - frac),
                        }
                    })
                    .collect();
                active_anim = true;
            }
        }

        let ripple = if self.reduced_motion {
            self.ripple_state = None;
            None
        } else if let Some((pos, mut t)) = self.ripple_state {
            t += dt;
            if t >= 0.6 {
                self.ripple_state = None;
                None
            } else {
                self.ripple_state = Some((pos, t));
                active_anim = true;
                let p = t / 0.6;
                Some(ClickRipple {
                    pos,
                    progress: p,
                    radius: 10.0 + 34.0 * p,
                    opacity: 0.65 * (1.0 - p),
                })
            }
        } else {
            None
        };

        let scroll_cue = if self.reduced_motion {
            self.scroll_cue_state = None;
            None
        } else if let Some((pos, dx, dy, mut t)) = self.scroll_cue_state {
            t += dt;
            if t >= SCROLL_CUE_DURATION_S {
                self.scroll_cue_state = None;
                None
            } else {
                self.scroll_cue_state = Some((pos, dx, dy, t));
                active_anim = true;
                let p = (t / SCROLL_CUE_DURATION_S).clamp(0.0, 1.0);
                Some(ScrollCue { pos, dx, dy, progress: p, opacity: (1.0 - p).powf(0.85) })
            }
        } else {
            None
        };

        let shake_x = if self.reduced_motion {
            self.error_shake_t = None;
            0.0
        } else if let Some(mut t) = self.error_shake_t {
            t += dt;
            if t >= 0.4 {
                self.error_shake_t = None;
                0.0
            } else {
                self.error_shake_t = Some(t);
                active_anim = true;
                6.0 * (t / 0.4 * 3.0 * std::f64::consts::TAU).sin() * (1.0 - t / 0.4)
            }
        } else {
            0.0
        };

        if let Some(b) = &mut self.bubble {
            b.remaining_s -= dt;
            if b.remaining_s <= 0.0 {
                self.bubble = None;
                if matches!(self.state, BuddyVisualState::Done | BuddyVisualState::Error) {
                    self.terminal_pending_idle = true;
                }
            } else {
                active_anim = true;
            }
        }
        if self.terminal_pending_idle
            && matches!(self.state, BuddyVisualState::Done | BuddyVisualState::Error)
            && self.bubble.is_none()
            && self.flight.is_none()
            && self.ripple_state.is_none()
            && self.scroll_cue_state.is_none()
            && self.snap_trail.is_empty()
            && self.error_shake_t.is_none()
        {
            self.state = BuddyVisualState::Idle;
            self.terminal_pending_idle = false;
        }

        let breath_phase = if self.reduced_motion {
            0.0
        } else {
            (1.0 - (std::f64::consts::TAU * self.breath_t / 3.6).cos()) / 2.0
        };

        if !self.reduced_motion
            && matches!(self.state, BuddyVisualState::Listening | BuddyVisualState::Thinking)
        {
            active_anim = true;
        }

        BuddySnapshot {
            pos: self.spring.pos,
            tilt_deg: self.tilt_deg,
            scale: self.scale,
            state: self.state,
            trail,
            ripple,
            scroll_cue,
            mic_level: self.mic_level,
            shake_x,
            breath_phase,
            bubble: self.bubble.clone(),
            active_anim,
        }
    }
}
