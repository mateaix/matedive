use dive_capture::Frame;
use dive_protocol::{Command, Mode};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct PendingApproval {
    pub confirm_id: String,
    pub command: Command,
    pub summary: String,
    pub reason: String,
    pub mode: Mode,
    pub created_at: Instant,
    pub expires_at: Instant,
    pub baseline_frame: Option<Frame>,
}

/// Serializable view of a pending approval (never includes raw command payloads/secrets).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingApprovalView {
    pub confirm_id: String,
    pub summary: String,
    pub reason: String,
    pub mode: Mode,
    pub remaining_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalError {
    NotFound,
    Mismatch,
    Expired,
}

/// Single-slot approval store preventing approval flooding and bait-and-switch replays.
#[derive(Default)]
pub struct ApprovalStore {
    slot: Mutex<Option<PendingApproval>>,
}

impl ApprovalStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(
        &self,
        confirm_id: String,
        command: Command,
        summary: String,
        reason: String,
        mode: Mode,
        ttl_secs: u64,
    ) {
        self.set_with_frame(confirm_id, command, summary, reason, mode, ttl_secs, None);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_with_frame(
        &self,
        confirm_id: String,
        command: Command,
        summary: String,
        reason: String,
        mode: Mode,
        ttl_secs: u64,
        baseline_frame: Option<Frame>,
    ) {
        let now = Instant::now();
        let ttl = Duration::from_secs(ttl_secs.clamp(5, 300));
        *self.slot.lock() = Some(PendingApproval {
            confirm_id,
            command,
            summary,
            reason,
            mode,
            created_at: now,
            expires_at: now + ttl,
            baseline_frame,
        });
    }

    pub fn peek_view(&self, now: Instant) -> Option<PendingApprovalView> {
        let mut g = self.slot.lock();
        let p = g.as_ref()?;
        if now >= p.expires_at {
            *g = None;
            return None;
        }
        Some(PendingApprovalView {
            confirm_id: p.confirm_id.clone(),
            summary: p.summary.clone(),
            reason: p.reason.clone(),
            mode: p.mode,
            remaining_ms: p.expires_at.saturating_duration_since(now).as_millis() as u64,
        })
    }

    pub fn take_matching(
        &self,
        confirm_id: &str,
        now: Instant,
    ) -> Result<PendingApproval, ApprovalError> {
        let mut g = self.slot.lock();
        let Some(current) = g.as_ref() else {
            return Err(ApprovalError::NotFound);
        };
        if current.confirm_id != confirm_id {
            return Err(ApprovalError::Mismatch);
        }
        let pending = g.take().ok_or(ApprovalError::NotFound)?;
        if now >= pending.expires_at {
            return Err(ApprovalError::Expired);
        }
        Ok(pending)
    }

    pub fn cancel(&self) -> Option<PendingApproval> {
        self.slot.lock().take()
    }
}
