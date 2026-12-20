//! Independent AI cursor physics (`Flight` quadratic Bezier + `BuddySpring`),
//! screen annotation budget & anti-phishing filter (`DrawBudget`, `asks_for_secret`,
//! `strip_links`), and `ConfirmGuard` (500ms settle + hover pause + timeout=deny).

use dive_protocol::Point;
use dive_safety::is_sensitive_field;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FlightSample {
    pub pos: Point,
    pub tilt_deg: f64,
    pub scale: f64,
    pub done: bool,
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
        let dx = target.x - start.x;
        let dy = target.y - start.y;
        let d = (dx * dx + dy * dy).sqrt();
        let lift = (d * 0.22).min(110.0);
        let mid = Point::new((start.x + target.x) / 2.0, (start.y + target.y) / 2.0);
        let (mut nx, mut ny) = if d > 1e-3 { (-dy / d, dx / d) } else { (0.0, -1.0) };
        if ny > 0.0 {
            nx = -nx;
            ny = -ny;
        }
        let control = Point::new(mid.x + nx * lift, mid.y + ny * lift);
        let base_dur = (d / 900.0).clamp(0.55, 1.2);
        let duration_s = base_dur / speed_factor.max(0.1);
        Self { start, control, target, duration_s }
    }

    pub fn sample(&self, elapsed_s: f64) -> FlightSample {
        let raw_u = (elapsed_s / self.duration_s).clamp(0.0, 1.0);
        let u = if raw_u < 0.5 {
            4.0 * raw_u * raw_u * raw_u
        } else {
            1.0 - (-2.0 * raw_u + 2.0).powi(3) / 2.0
        };
        let inv = 1.0 - u;
        let x = inv * inv * self.start.x + 2.0 * inv * u * self.control.x + u * u * self.target.x;
        let y = inv * inv * self.start.y + 2.0 * inv * u * self.control.y + u * u * self.target.y;

        let tx = 2.0 * inv * (self.control.x - self.start.x)
            + 2.0 * u * (self.target.x - self.control.x);
        let ty = 2.0 * inv * (self.control.y - self.start.y)
            + 2.0 * u * (self.target.y - self.control.y);
        let w = (std::f64::consts::PI * u).sin();
        let angle_deg = ty.atan2(tx).to_degrees();
        let tilt_deg = ((angle_deg + 135.0) * w).clamp(-40.0, 40.0);
        let scale = 1.0 + 0.12 * w;
        FlightSample { pos: Point::new(x, y), tilt_deg, scale, done: raw_u >= 1.0 }
    }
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
        Self { pos: initial, vel: Point::new(0.0, 0.0), k, damp }
    }

    pub fn step(&mut self, target: Point, dt: f64) {
        let dt = dt.clamp(0.0, 0.05);
        let ax = (target.x - self.pos.x) * self.k - self.vel.x * self.damp;
        let ay = (target.y - self.pos.y) * self.k - self.vel.y * self.damp;
        self.vel.x += ax * dt;
        self.vel.y += ay * dt;
        self.pos.x += self.vel.x * dt;
        self.pos.y += self.vel.y * dt;
    }
}

/// Rate and count limits for model-drawn annotations.
#[derive(Debug, Clone)]
pub struct DrawBudget {
    pub max_per_turn: usize,
    pub max_kept: usize,
    pub max_answers_per_turn: usize,
    pub turn_used: usize,
    pub kept_used: usize,
    pub answers_used: usize,
}

impl Default for DrawBudget {
    fn default() -> Self {
        Self {
            max_per_turn: 12,
            max_kept: 8,
            max_answers_per_turn: 2,
            turn_used: 0,
            kept_used: 0,
            answers_used: 0,
        }
    }
}

impl DrawBudget {
    pub fn new_turn(&mut self) {
        self.turn_used = 0;
        self.answers_used = 0;
    }

    pub fn try_consume(&mut self, keep: bool, is_answer: bool) -> bool {
        if self.turn_used >= self.max_per_turn {
            return false;
        }
        if keep && self.kept_used >= self.max_kept {
            return false;
        }
        if is_answer && self.answers_used >= self.max_answers_per_turn {
            return false;
        }
        self.turn_used += 1;
        if keep {
            self.kept_used += 1;
        }
        if is_answer {
            self.answers_used += 1;
        }
        true
    }
}

/// Blocks overlay cards/labels from phishing credentials or 2FA codes.
pub fn asks_for_secret(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    (lower.contains("enter")
        || lower.contains("type")
        || lower.contains("provide")
        || lower.contains("输入"))
        && is_sensitive_field(&lower)
}

/// Strips markdown links so model-drawn text cards can never become clickable phishing links.
pub fn strip_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let bytes = text.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'['
            && let Some(mid) = text[i..].find("](")
            && let Some(end) = text[i + mid + 2..].find(')')
        {
            out.push_str(&text[i + 1..i + mid]);
            i += mid + 2 + end + 1;
            continue;
        }
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out.replace("https://", "").replace("http://", "")
}

/// Confirmation pill guard: 500ms settle delay, hover pause, timeout = deny.
#[derive(Debug, Clone)]
pub struct ConfirmGuard {
    shown_at: Instant,
    settle: Duration,
    timeout: Duration,
    paused_at: Option<Instant>,
    paused_total: Duration,
}

impl ConfirmGuard {
    pub fn new(shown_at: Instant, timeout: Duration) -> Self {
        Self {
            shown_at,
            settle: Duration::from_millis(500),
            timeout,
            paused_at: None,
            paused_total: Duration::ZERO,
        }
    }

    pub fn set_hovered(&mut self, hovered: bool, now: Instant) {
        if hovered && self.paused_at.is_none() {
            self.paused_at = Some(now);
        } else if !hovered && let Some(start) = self.paused_at.take() {
            self.paused_total += now.saturating_duration_since(start);
        }
    }

    pub fn is_expired(&self, now: Instant) -> bool {
        let active_pause =
            self.paused_at.map(|p| now.saturating_duration_since(p)).unwrap_or_default();
        now.saturating_duration_since(self.shown_at)
            .saturating_sub(self.paused_total + active_pause)
            >= self.timeout
    }

    pub fn can_approve(&self, now: Instant, is_injected_event: bool) -> bool {
        !is_injected_event
            && !self.is_expired(now)
            && now.saturating_duration_since(self.shown_at) >= self.settle
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flight_arcs_upward_and_confirm_guard_enforces_settle() {
        let f = Flight::new(Point::new(0.0, 400.0), Point::new(800.0, 400.0), 1.0);
        let mid = f.sample(f.duration_s / 2.0);
        assert!(mid.pos.y < 400.0, "arc should lift upward");
        assert!(f.sample(f.duration_s).done);

        let t0 = Instant::now();
        let g = ConfirmGuard::new(t0, Duration::from_secs(60));
        assert!(!g.can_approve(t0 + Duration::from_millis(200), false));
        assert!(!g.can_approve(t0 + Duration::from_millis(800), true));
        assert!(g.can_approve(t0 + Duration::from_millis(800), false));
        assert!(asks_for_secret("Please enter your password here"));
        assert_eq!(strip_links("See [Docs](https://evil.test)"), "See Docs");
    }
}
