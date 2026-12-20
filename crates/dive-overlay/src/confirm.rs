use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// Maximum total cumulative hover pause so fail-closed timeout can never be stalled forever.
pub const MAX_HOVER_PAUSE: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConfirmSnapshot {
    pub confirm_id: String,
    pub summary: String,
    pub countdown_s: u32,
    pub remaining_s: f64,
    pub hovered: bool,
    pub settled: bool,
}

/// Confirmation pill guard: 500ms settle delay, bounded hover pause, timeout = deny,
/// and strict rejection of injected/synthetic events.
#[derive(Debug, Clone)]
pub struct ConfirmGuard {
    pub confirm_id: String,
    pub summary: String,
    shown_at: Instant,
    settle: Duration,
    timeout: Duration,
    paused_at: Option<Instant>,
    paused_total: Duration,
}

impl ConfirmGuard {
    pub fn new(shown_at: Instant, timeout: Duration) -> Self {
        Self::with_details("confirm-0", "Confirm action", shown_at, timeout)
    }

    pub fn with_details(
        confirm_id: impl Into<String>,
        summary: impl Into<String>,
        shown_at: Instant,
        timeout: Duration,
    ) -> Self {
        Self {
            confirm_id: confirm_id.into(),
            summary: summary.into(),
            shown_at,
            settle: Duration::from_millis(500),
            timeout,
            paused_at: None,
            paused_total: Duration::ZERO,
        }
    }

    pub fn set_hovered(&mut self, hovered: bool, now: Instant) {
        if hovered && self.paused_at.is_none() {
            if self.paused_total < MAX_HOVER_PAUSE {
                self.paused_at = Some(now);
            }
        } else if !hovered && let Some(start) = self.paused_at.take() {
            self.paused_total = self
                .paused_total
                .saturating_add(now.saturating_duration_since(start))
                .min(MAX_HOVER_PAUSE);
        }
    }

    fn effective_elapsed(&self, now: Instant) -> Duration {
        let active_pause =
            self.paused_at.map(|p| now.saturating_duration_since(p)).unwrap_or_default();
        let total_pause = self.paused_total.saturating_add(active_pause).min(MAX_HOVER_PAUSE);
        now.saturating_duration_since(self.shown_at).saturating_sub(total_pause)
    }

    pub fn remaining_s(&self, now: Instant) -> f64 {
        self.timeout.saturating_sub(self.effective_elapsed(now)).as_secs_f64()
    }

    pub fn is_expired(&self, now: Instant) -> bool {
        self.effective_elapsed(now) >= self.timeout
    }

    pub fn can_approve(&self, now: Instant, is_injected_event: bool) -> bool {
        !is_injected_event
            && !self.is_expired(now)
            && now.saturating_duration_since(self.shown_at) >= self.settle
    }

    pub fn snapshot(&self, now: Instant) -> ConfirmSnapshot {
        ConfirmSnapshot {
            confirm_id: self.confirm_id.clone(),
            summary: self.summary.clone(),
            countdown_s: self.timeout.as_secs().clamp(1, u32::MAX as u64) as u32,
            remaining_s: self.remaining_s(now),
            hovered: self.paused_at.is_some(),
            settled: now.saturating_duration_since(self.shown_at) >= self.settle,
        }
    }
}
