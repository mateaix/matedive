use dive_capture::{CaptureScope, Frame};
use dive_protocol::{Command, Mode};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

use crate::session::DispatchRecord;

pub type ApprovalWaiter = oneshot::Sender<Result<DispatchRecord, String>>;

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
    pub target_pid: Option<u32>,
    pub scope: CaptureScope,
}

struct PendingSlot {
    pending: PendingApproval,
    waiter: Option<ApprovalWaiter>,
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
    slot: Mutex<Option<PendingSlot>>,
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
        self.set_with_frame_and_waiter(
            confirm_id,
            command,
            summary,
            reason,
            mode,
            ttl_secs,
            None,
            None,
            None,
            CaptureScope::FullScreen,
        );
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
        self.set_with_frame_and_waiter(
            confirm_id,
            command,
            summary,
            reason,
            mode,
            ttl_secs,
            baseline_frame,
            None,
            None,
            CaptureScope::FullScreen,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_with_frame_and_waiter(
        &self,
        confirm_id: String,
        command: Command,
        summary: String,
        reason: String,
        mode: Mode,
        ttl_secs: u64,
        baseline_frame: Option<Frame>,
        target_pid: Option<u32>,
        waiter: Option<ApprovalWaiter>,
        scope: CaptureScope,
    ) {
        let now = Instant::now();
        let ttl = Duration::from_secs(ttl_secs.clamp(5, 300));
        *self.slot.lock() = Some(PendingSlot {
            pending: PendingApproval {
                confirm_id,
                command,
                summary,
                reason,
                mode,
                created_at: now,
                expires_at: now + ttl,
                baseline_frame,
                target_pid,
                scope,
            },
            waiter,
        });
    }

    pub fn peek_target_pid(&self, confirm_id: &str) -> Option<u32> {
        let g = self.slot.lock();
        let slot = g.as_ref()?;
        (slot.pending.confirm_id == confirm_id).then_some(slot.pending.target_pid).flatten()
    }

    pub fn has_matching(&self, confirm_id: &str) -> bool {
        let now = Instant::now();
        let g = self.slot.lock();
        g.as_ref().is_some_and(|s| s.pending.confirm_id == confirm_id && now < s.pending.expires_at)
    }

    pub fn peek_view(&self, now: Instant) -> Option<PendingApprovalView> {
        let mut g = self.slot.lock();
        let p = &g.as_ref()?.pending;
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
        self.take_matching_with_waiter(confirm_id, now).map(|(p, _)| p)
    }

    pub fn take_matching_with_waiter(
        &self,
        confirm_id: &str,
        now: Instant,
    ) -> Result<(PendingApproval, Option<ApprovalWaiter>), ApprovalError> {
        let mut g = self.slot.lock();
        let Some(current) = g.as_ref() else {
            return Err(ApprovalError::NotFound);
        };
        if current.pending.confirm_id != confirm_id {
            return Err(ApprovalError::Mismatch);
        }
        let slot = g.take().ok_or(ApprovalError::NotFound)?;
        if now >= slot.pending.expires_at {
            drop(slot);
            return Err(ApprovalError::Expired);
        }
        Ok((slot.pending, slot.waiter))
    }

    pub fn cancel(&self) -> Option<PendingApproval> {
        self.slot.lock().take().map(|s| s.pending)
    }
}
