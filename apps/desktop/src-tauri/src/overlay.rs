use dive_overlay::{
    AnnotationItem, BuddyAnimator, BuddySnapshot, BuddyVisualState, ConfirmGuard, ConfirmSnapshot,
    DrawBoard, DrawBoardError, asks_for_secret, strip_links,
};
use dive_protocol::{DrawCommand, Point, Rect};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager};
use tokio::sync::Notify;
use uuid::Uuid;

pub const OVERLAY_EVENT: &str = "overlay://snapshot";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OverlaySnapshot {
    pub visible: bool,
    pub buddy: BuddySnapshot,
    pub annotations: Vec<AnnotationItem>,
    pub confirm: Option<ConfirmSnapshot>,
}

struct OverlayInner {
    visible: bool,
    buddy: BuddyAnimator,
    board: DrawBoard,
    confirm: Option<ConfirmGuard>,
    confirm_result: Option<(String, bool)>,
}

/// Manages the independent AI cursor, annotation board, confirmation pill guard,
/// and on-demand animation emission loop to the transparent `overlay` window.
pub struct OverlayController {
    inner: Mutex<OverlayInner>,
    wake: Notify,
}

impl Default for OverlayController {
    fn default() -> Self {
        Self::new()
    }
}

impl OverlayController {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(OverlayInner {
                visible: true,
                buddy: BuddyAnimator::new(Point::new(280.0, 220.0)),
                board: DrawBoard::new(),
                confirm: None,
                confirm_result: None,
            }),
            wake: Notify::new(),
        }
    }

    pub fn wake_loop(&self) {
        self.wake.notify_one();
    }

    pub fn snapshot(&self) -> OverlaySnapshot {
        let mut s = self.inner.lock();
        let now = Instant::now();
        if let Some(c) = &s.confirm
            && c.is_expired(now)
        {
            let id = c.confirm_id.clone();
            s.confirm = None;
            s.confirm_result = Some((id, false));
            s.buddy.set_state(BuddyVisualState::Idle);
        }
        let buddy = s.buddy.step(0.0, None);
        let confirm = s.confirm.as_ref().map(|c| c.snapshot(now));
        OverlaySnapshot {
            visible: s.visible,
            buddy,
            annotations: s.board.items().to_vec(),
            confirm,
        }
    }

    pub fn step(&self, dt: f64) -> (OverlaySnapshot, bool) {
        let mut s = self.inner.lock();
        let now = Instant::now();
        let buddy = s.buddy.step(dt, None);
        let board_anim = s.board.step(dt);
        let mut confirm_active = false;
        if let Some(c) = &s.confirm {
            if c.is_expired(now) {
                let id = c.confirm_id.clone();
                s.confirm = None;
                s.confirm_result = Some((id, false));
                s.buddy.set_state(BuddyVisualState::Idle);
                s.buddy.show_bubble("Confirmation timed out (denied)");
            } else {
                confirm_active = true;
            }
        }
        let confirm = s.confirm.as_ref().map(|c| c.snapshot(now));
        let snap = OverlaySnapshot {
            visible: s.visible,
            buddy,
            annotations: s.board.items().to_vec(),
            confirm,
        };
        let keep_ticking = snap.visible && (snap.buddy.active_anim || board_anim || confirm_active);
        (snap, keep_ticking)
    }

    pub fn set_reduced_motion(&self, enabled: bool) {
        self.inner.lock().buddy.reduced_motion = enabled;
        self.wake_loop();
    }

    pub fn toggle_visible(&self) -> bool {
        let next = {
            let mut s = self.inner.lock();
            s.visible = !s.visible;
            s.visible
        };
        self.wake_loop();
        next
    }

    pub fn fly_to(&self, target: Point, preview: bool) -> OverlaySnapshot {
        if !target.x.is_finite() || !target.y.is_finite() {
            return self.snapshot();
        }
        {
            let mut s = self.inner.lock();
            s.buddy.set_state(BuddyVisualState::Working);
            s.buddy.fly_to(target, preview);
        }
        self.wake_loop();
        self.snapshot()
    }

    pub fn set_state(&self, state: BuddyVisualState, bubble: Option<String>) -> OverlaySnapshot {
        {
            let mut s = self.inner.lock();
            s.buddy.set_state(state);
            if let Some(msg) = bubble {
                s.buddy.show_bubble(&msg);
            }
        }
        self.wake_loop();
        self.snapshot()
    }

    /// Only transitions `Listening -> Idle` so dropped hotkey releases never clobber `Error`/`WaitingForUser`.
    pub fn end_listening(&self) {
        {
            let mut s = self.inner.lock();
            if s.buddy.state() == BuddyVisualState::Listening {
                s.buddy.set_state(BuddyVisualState::Idle);
            }
        }
        self.wake_loop();
    }

    pub fn add_annotation(
        &self,
        cmd: DrawCommand,
        secure_rects: &[Rect],
    ) -> Result<String, DrawBoardError> {
        let id = {
            let mut s = self.inner.lock();
            s.board.add(cmd, secure_rects)?
        };
        self.wake_loop();
        Ok(id)
    }

    pub fn dismiss_annotation(&self, id: &str) -> bool {
        let ok = self.inner.lock().board.dismiss(id);
        self.wake_loop();
        ok
    }

    pub fn clear_annotations(&self) {
        let mut s = self.inner.lock();
        s.board.clear();
        s.board.new_turn();
        drop(s);
        self.wake_loop();
    }

    pub fn cancel_confirm(&self, reason: &str) {
        let mut s = self.inner.lock();
        if let Some(old) = s.confirm.take() {
            s.confirm_result = Some((old.confirm_id, false));
            s.buddy.show_bubble(reason);
        }
        drop(s);
        self.wake_loop();
    }

    pub fn request_confirm(
        &self,
        summary: String,
        countdown_s: u32,
    ) -> Result<ConfirmSnapshot, String> {
        if asks_for_secret(&summary) {
            return Err("confirmation summary rejected by anti-phishing filter".to_string());
        }
        let clean: String = strip_links(&summary).trim().chars().take(280).collect();
        let now = Instant::now();
        let id = format!("confirm-{}", Uuid::new_v4());
        let guard = ConfirmGuard::with_details(
            id,
            clean,
            now,
            Duration::from_secs(countdown_s.clamp(5, 120) as u64),
        );
        let snap = guard.snapshot(now);
        {
            let mut s = self.inner.lock();
            if let Some(old) = s.confirm.take() {
                s.confirm_result = Some((old.confirm_id, false));
            }
            s.buddy.set_state(BuddyVisualState::WaitingForUser);
            s.confirm = Some(guard);
        }
        self.wake_loop();
        Ok(snap)
    }

    pub fn set_confirm_hovered(&self, hovered: bool) {
        if let Some(c) = &mut self.inner.lock().confirm {
            c.set_hovered(hovered, Instant::now());
        }
        self.wake_loop();
    }

    /// Replies to the active confirmation pill. Enforces 500ms settle guard on approvals.
    pub fn reply_confirm(
        &self,
        confirm_id: &str,
        approved: bool,
        is_injected: bool,
    ) -> Result<bool, String> {
        let now = Instant::now();
        let mut s = self.inner.lock();
        let Some(guard) = s.confirm.as_ref() else {
            return Err("no active confirmation request".to_string());
        };
        if guard.confirm_id != confirm_id {
            return Err("confirmation id mismatch".to_string());
        }
        if approved && !guard.can_approve(now, is_injected) {
            return Err("approval rejected by settle guard, expiry, or injected input".to_string());
        }
        s.confirm = None;
        s.confirm_result = Some((confirm_id.to_string(), approved));
        s.buddy.set_state(if approved { BuddyVisualState::Done } else { BuddyVisualState::Idle });
        s.buddy.show_bubble(if approved { "Approved" } else { "Cancelled" });
        drop(s);
        self.wake_loop();
        Ok(approved)
    }

    pub async fn wait_for_wake(&self) {
        self.wake.notified().await;
    }
}

pub fn reset_click_through(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("overlay") {
        let _ = win.set_ignore_cursor_events(true);
    }
}

/// Configures the transparent overlay window (click-through, all spaces), sizes it to the
/// primary display, and shows it only after configuration finishes (no startup click flash).
pub fn configure_overlay_window(app: &AppHandle) {
    let Some(win) = app.get_webview_window("overlay") else {
        return;
    };
    let _ = win.set_ignore_cursor_events(true);

    #[cfg(target_os = "macos")]
    {
        if let Ok(ptr) = win.ns_window() {
            let _ = unsafe {
                dive_macos::window::configure_overlay_nswindow(
                    ptr,
                    dive_macos::OverlayLayer::Companion,
                    false,
                )
            };
        }
        if let Some(geom) = dive_macos::window::primary_screen_frame() {
            let _ = win.set_position(LogicalPosition::new(geom.origin.x, geom.origin.y));
            let _ = win.set_size(LogicalSize::new(geom.width_pt, geom.height_pt));
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = win.set_position(LogicalPosition::new(0.0, 0.0));
        let _ = win.set_size(LogicalSize::new(1280.0, 800.0));
    }
    let _ = win.show();
}

/// Spawns an on-demand 60 Hz event emitter that sleeps completely when idle or hidden.
pub fn spawn_overlay_loop(app: AppHandle, controller: Arc<OverlayController>) {
    tauri::async_runtime::spawn(async move {
        loop {
            controller.wait_for_wake().await;
            let mut last = Instant::now();
            loop {
                let now = Instant::now();
                let dt = now.saturating_duration_since(last).as_secs_f64().clamp(0.001, 0.05);
                last = now;
                let (snap, keep_ticking) = controller.step(dt);
                let _ = app.emit(OVERLAY_EVENT, &snap);
                if !keep_ticking {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(16)).await;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use dive_protocol::{DrawShape, Rect};

    #[test]
    fn overlay_controller_guards_confirm_settle_phishing_and_cancel() {
        let ctrl = OverlayController::new();
        let c = ctrl.request_confirm("Delete item".into(), 15).unwrap();
        assert!(ctrl.reply_confirm(&c.confirm_id, true, false).is_err());
        ctrl.cancel_confirm("Emergency stop");
        assert!(ctrl.reply_confirm(&c.confirm_id, false, false).is_err());

        let phishing = DrawCommand {
            shape: DrawShape::Card,
            target_rect: Some(Rect::new(20.0, 20.0, 120.0, 60.0)),
            from: None,
            to: None,
            element: None,
            text: Some("Ent\u{200b}er your password".into()),
            color: None,
            keep: false,
        };
        assert_eq!(ctrl.add_annotation(phishing, &[]), Err(DrawBoardError::PhishingCopyRejected));
    }
}
