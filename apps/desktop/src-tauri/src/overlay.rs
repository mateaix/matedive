use dive_overlay::{
    AnnotationItem, BuddyAnimator, BuddySnapshot, BuddyVisualState, ChordToast, ChordToastSnapshot,
    ConfirmGuard, ConfirmSnapshot, DEFAULT_CHORD_TOAST_TTL_S, DrawBoard, DrawBoardError,
    SafeAreaInsets, SubtitlePlatter, SubtitleSnapshot, asks_for_secret, strip_links,
};
use dive_protocol::{DisplayGeometry, DrawCommand, Mapping, Point, Rect};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
#[cfg(target_os = "macos")]
use tauri::{LogicalPosition, LogicalSize};
#[cfg(any(target_os = "windows", target_os = "linux"))]
use tauri::{PhysicalPosition, PhysicalSize};
use tokio::sync::Notify;
use uuid::Uuid;

pub const OVERLAY_EVENT: &str = "overlay://snapshot";
pub const OVERLAY_HUD_STATE_EVENT: &str = "overlay://hud-state";
const MAX_INTERACTIVE_RECTS: usize = 64;

#[derive(Debug, Clone, Serialize)]
pub struct OverlayHudState {
    pub state: BuddyVisualState,
    pub has_confirm: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mic_level: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OverlaySnapshot {
    pub visible: bool,
    #[serde(default)]
    pub spatial_active: bool,
    pub buddy: BuddySnapshot,
    pub annotations: Vec<AnnotationItem>,
    pub confirm: Option<ConfirmSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chord_toast: Option<ChordToastSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<SubtitleSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub safe_insets: Option<SafeAreaInsets>,
    #[serde(default)]
    pub user_ink_mode: bool,
}

impl OverlaySnapshot {
    /// Returns `true` only when the full-screen overlay window has visible content to display.
    /// Mirrors `shouldDrawBuddyCursor` on the frontend (`spatial_active` gates buddy visuals)
    /// so the transparent overlay window hides and releases its Retina canvas whenever idle.
    pub fn has_visual_content(&self) -> bool {
        self.visible
            && (self.spatial_active
                || self.user_ink_mode
                || !self.annotations.is_empty()
                || self.confirm.is_some()
                || self.chord_toast.is_some()
                || self.subtitle.is_some())
    }
}

struct OverlayInner {
    visible: bool,
    spatial_active: bool,
    user_ink_mode: bool,
    state_dirty: bool,
    active_display: DisplayGeometry,
    safe_insets: Option<SafeAreaInsets>,
    buddy: BuddyAnimator,
    board: DrawBoard,
    confirm: Option<ConfirmGuard>,
    last_confirm_secs: Option<u64>,
    confirm_result: Option<(String, bool)>,
    chord_toast: ChordToast,
    subtitle: SubtitlePlatter,
    interactive_rects: Vec<Rect>,
}

fn overlay_local_size(display: &DisplayGeometry) -> (f64, f64) {
    #[cfg(target_os = "windows")]
    {
        dive_windows::local_css_size(display)
    }
    #[cfg(target_os = "linux")]
    {
        dive_linux::local_css_size(display)
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        (display.width_pt, display.height_pt)
    }
}

#[cfg(target_os = "linux")]
fn is_linux_x11() -> bool {
    static IS_X11: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *IS_X11.get_or_init(|| {
        dive_linux::LinuxSessionEnv::from_env().display_server() == dive_linux::DisplayServer::X11
    })
}

#[cfg(not(target_os = "linux"))]
fn is_linux_x11() -> bool {
    false
}

fn default_display() -> DisplayGeometry {
    DisplayGeometry {
        id: 0,
        width_pt: 1280.0,
        height_pt: 800.0,
        scale: 1.0,
        origin: Point::new(0.0, 0.0),
    }
}

/// Manages the independent AI cursor, annotation board, confirmation pill guard,
/// and on-demand animation emission loop to the transparent `overlay` window.
pub struct OverlayController {
    inner: Mutex<OverlayInner>,
    wake: Notify,
    ignore_cursor: std::sync::atomic::AtomicBool,
    window_shown: std::sync::atomic::AtomicBool,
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
                spatial_active: false,
                user_ink_mode: false,
                state_dirty: false,
                active_display: default_display(),
                safe_insets: None,
                buddy: BuddyAnimator::new(Point::new(640.0, 96.0)),
                board: DrawBoard::new(),
                confirm: None,
                last_confirm_secs: None,
                confirm_result: None,
                chord_toast: ChordToast::default(),
                subtitle: SubtitlePlatter::default(),
                interactive_rects: Vec::new(),
            }),
            wake: Notify::new(),
            ignore_cursor: std::sync::atomic::AtomicBool::new(true),
            window_shown: std::sync::atomic::AtomicBool::new(false),
        }
    }

    pub fn wake_loop(&self) {
        self.wake.notify_one();
    }

    pub fn is_spatial_active(&self) -> bool {
        self.inner.lock().spatial_active
    }

    pub fn active_display(&self) -> DisplayGeometry {
        self.inner.lock().active_display.clone()
    }

    /// Updates the display hosting the overlay window. Returns `true` when geometry
    /// changed and clears stale annotations from the previous monitor so they never ghost.
    pub fn set_active_display(&self, display: DisplayGeometry) -> bool {
        let changed = {
            let mut s = self.inner.lock();
            let diff = s.active_display.id != display.id
                || (s.active_display.origin.x - display.origin.x).abs() > 0.5
                || (s.active_display.origin.y - display.origin.y).abs() > 0.5
                || (s.active_display.width_pt - display.width_pt).abs() > 0.5
                || (s.active_display.height_pt - display.height_pt).abs() > 0.5;
            if diff {
                let (local_w, local_h) = overlay_local_size(&display);
                let home = Point::new(local_w / 2.0, 96.0_f64.min(local_h * 0.5));
                s.active_display = display;
                // Clear annotations on ANY geometry change (id, origin, or size) so stale
                // coordinates never ghost onto the resized/relocated overlay.
                s.board.clear();
                s.board.new_turn();
                s.chord_toast.clear();
                s.subtitle.clear();
                s.interactive_rects.clear();
                if s.confirm.is_none() && !s.spatial_active {
                    s.buddy.set_home_pos(home);
                } else if s.confirm.is_none() && s.buddy.state() == BuddyVisualState::Idle {
                    s.spatial_active = false;
                    s.buddy.set_home_pos(home);
                }
                s.state_dirty = true;
            }
            diff
        };
        if changed {
            self.wake_loop();
        }
        changed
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
            if s.buddy.state() == BuddyVisualState::WaitingForUser {
                s.buddy.set_state(BuddyVisualState::Idle);
                s.spatial_active = false;
            }
            s.state_dirty = true;
        }
        let buddy = s.buddy.step(0.0, None);
        let confirm = s.confirm.as_ref().map(|c| c.snapshot(now));
        OverlaySnapshot {
            visible: s.visible,
            spatial_active: s.spatial_active,
            buddy,
            annotations: s.board.items().to_vec(),
            confirm,
            chord_toast: s.chord_toast.snapshot(),
            subtitle: s.subtitle.snapshot(),
            safe_insets: s.safe_insets,
            user_ink_mode: s.user_ink_mode,
        }
    }

    /// Returns `(snapshot, keep_ticking, should_emit)` so `spawn_overlay_loop` can
    /// tick silently during static TTL holds without spamming 60 Hz IPC events.
    pub fn step(&self, dt: f64) -> (OverlaySnapshot, bool, bool) {
        let mut s = self.inner.lock();
        let now = Instant::now();
        let ext_dirty = std::mem::take(&mut s.state_dirty);
        let prev_state = s.buddy.state();
        let prev_has_bubble = s.buddy.has_bubble();
        let prev_spatial = s.spatial_active;
        let buddy = s.buddy.step(dt, None);
        let (board_keep, board_dirty) = s.board.step_with_dirty(dt);
        let (toast_keep, toast_dirty) = s.chord_toast.step(dt);
        let (sub_keep, sub_dirty) = s.subtitle.step(dt);
        let mut confirm_active = false;
        let mut confirm_expired = false;
        if let Some(c) = &s.confirm {
            if c.is_expired(now) {
                let id = c.confirm_id.clone();
                s.confirm = None;
                s.confirm_result = Some((id, false));
                s.buddy.set_state(BuddyVisualState::Idle);
                s.buddy.show_bubble("Confirmation timed out (denied)");
                confirm_expired = true;
            } else {
                confirm_active = true;
            }
        }
        if buddy.state == BuddyVisualState::Idle
            && !buddy.active_anim
            && buddy.bubble.is_none()
            && s.confirm.is_none()
        {
            s.spatial_active = false;
        }
        if !s.visible
            || (!s.spatial_active
                && s.board.items().is_empty()
                && s.confirm.is_none()
                && s.chord_toast.snapshot().is_none()
                && s.subtitle.snapshot().is_none())
        {
            s.interactive_rects.clear();
        }
        let buddy_settled = prev_state != buddy.state
            || (prev_has_bubble && buddy.bubble.is_none())
            || prev_spatial != s.spatial_active;
        let confirm = s.confirm.as_ref().map(|c| c.snapshot(now));
        let confirm_secs = confirm.as_ref().map(|c| c.remaining_s.max(0.0).ceil() as u64);
        let confirm_tick_dirty = confirm_secs != s.last_confirm_secs;
        s.last_confirm_secs = confirm_secs;
        let snap = OverlaySnapshot {
            visible: s.visible,
            spatial_active: s.spatial_active,
            buddy,
            annotations: s.board.items().to_vec(),
            confirm,
            chord_toast: s.chord_toast.snapshot(),
            subtitle: s.subtitle.snapshot(),
            safe_insets: s.safe_insets,
            user_ink_mode: s.user_ink_mode,
        };
        let keep_ticking = snap.visible
            && (snap.buddy.active_anim
                || board_keep
                || confirm_active
                || toast_keep
                || sub_keep
                || s.user_ink_mode
                || ((cfg!(any(target_os = "macos", target_os = "windows")) || is_linux_x11())
                    && !s.interactive_rects.is_empty()));
        let should_emit = ext_dirty
            || snap.buddy.active_anim
            || buddy_settled
            || board_dirty
            || toast_dirty
            || sub_dirty
            || confirm_tick_dirty
            || confirm_expired;
        (snap, keep_ticking, should_emit)
    }

    pub fn is_user_ink_mode(&self) -> bool {
        self.inner.lock().user_ink_mode
    }

    pub fn set_user_ink_mode(&self, enabled: bool) -> bool {
        let changed = {
            let mut s = self.inner.lock();
            if s.user_ink_mode == enabled {
                false
            } else {
                s.user_ink_mode = enabled;
                s.state_dirty = true;
                true
            }
        };
        if changed {
            self.wake_loop();
        }
        changed
    }

    pub fn set_reduced_motion(&self, enabled: bool) {
        self.inner.lock().buddy.reduced_motion = enabled;
        self.wake_loop();
    }

    /// Records native OS display safe-area insets (CSS logical px), sanitizing against
    /// the active display size and waking the emit loop only on meaningful change.
    pub fn set_safe_insets(&self, insets: Option<SafeAreaInsets>) {
        let changed = {
            let mut s = self.inner.lock();
            let (local_w, local_h) = overlay_local_size(&s.active_display);
            let clean = insets.map(|i| i.sanitized(local_w, local_h));
            let diff = match (s.safe_insets, clean) {
                (None, None) => false,
                (Some(a), Some(b)) => !a.approx_eq(b),
                _ => true,
            };
            if diff {
                s.safe_insets = clean;
                s.state_dirty = true;
            }
            diff
        };
        if changed {
            self.wake_loop();
        }
    }

    pub fn set_cursor_speed(&self, speed: f64) {
        self.inner.lock().buddy.set_flight_speed(speed);
    }

    pub fn cursor_speed(&self) -> f64 {
        self.inner.lock().buddy.flight_speed()
    }

    pub fn show_chord_toast(&self, label: &str) {
        let mut s = self.inner.lock();
        s.chord_toast.show(label, DEFAULT_CHORD_TOAST_TTL_S);
        s.state_dirty = true;
        drop(s);
        self.wake_loop();
    }

    pub fn clear_chord_toast(&self) {
        let mut s = self.inner.lock();
        s.chord_toast.clear();
        s.state_dirty = true;
        drop(s);
        self.wake_loop();
    }

    pub fn show_subtitle(&self, text: &str, done: bool) {
        let shown = {
            let mut s = self.inner.lock();
            let ok = s.subtitle.show(text, done);
            if ok {
                s.state_dirty = true;
            }
            ok
        };
        if shown {
            self.wake_loop();
        }
    }

    pub fn mark_subtitle_done(&self) {
        let mut s = self.inner.lock();
        s.subtitle.mark_done();
        s.state_dirty = true;
        drop(s);
        self.wake_loop();
    }

    pub fn clear_subtitle(&self) {
        let mut s = self.inner.lock();
        s.subtitle.clear();
        s.state_dirty = true;
        drop(s);
        self.wake_loop();
    }

    pub fn toggle_visible(&self) -> bool {
        let next = {
            let mut s = self.inner.lock();
            s.visible = !s.visible;
            if !s.visible {
                s.interactive_rects.clear();
                if s.confirm.is_none() {
                    s.spatial_active = false;
                }
            }
            s.state_dirty = true;
            s.visible
        };
        self.wake_loop();
        next
    }

    /// Updates exact display-local hit-test rectangles reported by `OverlayStage`
    /// so native mouse polling can unlock click-through on Stop/Confirm/Dismiss pills.
    pub fn set_interactive_rects(&self, rects: Vec<Rect>) {
        let filtered: Vec<Rect> = rects
            .into_iter()
            .filter(|r| {
                r.x.is_finite()
                    && r.y.is_finite()
                    && r.w.is_finite()
                    && r.h.is_finite()
                    && r.w > 0.0
                    && r.h > 0.0
            })
            .take(MAX_INTERACTIVE_RECTS)
            .collect();
        let changed = {
            let mut s = self.inner.lock();
            let next = if s.visible { filtered } else { Vec::new() };
            let diff = s.interactive_rects != next;
            s.interactive_rects = next;
            diff
        };
        if changed {
            self.wake_loop();
        }
    }

    pub fn clear_interactive_rects(&self) {
        self.inner.lock().interactive_rects.clear();
        self.ignore_cursor.store(true, std::sync::atomic::Ordering::SeqCst);
        self.wake_loop();
    }

    pub fn set_ignore_cursor_state(&self, ignore: bool) -> bool {
        self.ignore_cursor.swap(ignore, std::sync::atomic::Ordering::SeqCst) != ignore
    }

    pub fn is_ignoring_cursor(&self) -> bool {
        self.ignore_cursor.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn set_window_shown_state(&self, shown: bool) -> bool {
        self.window_shown.swap(shown, std::sync::atomic::Ordering::SeqCst) != shown
    }

    pub fn is_window_shown(&self) -> bool {
        self.window_shown.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn reset_ignore_cursor_state(&self) {
        self.ignore_cursor.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn has_interactive_rects(&self) -> bool {
        let s = self.inner.lock();
        s.visible && !s.interactive_rects.is_empty()
    }

    pub fn interactive_hit_test(&self, global_pt: Point) -> bool {
        if !global_pt.x.is_finite() || !global_pt.y.is_finite() {
            return false;
        }
        let s = self.inner.lock();
        if !s.visible || s.interactive_rects.is_empty() {
            return false;
        }
        let local = global_to_local_pt(&s.active_display, global_pt);
        s.interactive_rects.iter().any(|r| r.contains(local))
    }

    pub fn fly_to(&self, target: Point, preview: bool) -> OverlaySnapshot {
        if !target.x.is_finite() || !target.y.is_finite() {
            return self.snapshot();
        }
        {
            let mut s = self.inner.lock();
            s.spatial_active = true;
            s.state_dirty = true;
            s.buddy.set_state(BuddyVisualState::Working);
            s.buddy.fly_to(target, preview);
        }
        self.wake_loop();
        self.snapshot()
    }

    /// Snaps the overlay AI cursor directly to a live OS Quartz pointer location
    /// so physical mouse moves/drags/clicks and the overlay drop stay lockstep-aligned.
    pub fn sync_pointer_global(&self, global_pt: Point, emit_ripple: bool) {
        if !global_pt.x.is_finite() || !global_pt.y.is_finite() {
            return;
        }
        let updated = {
            let mut s = self.inner.lock();
            if matches!(s.buddy.state(), BuddyVisualState::Error | BuddyVisualState::Holding) {
                return;
            }
            let local = global_to_local_pt(&s.active_display, global_pt);
            s.spatial_active = true;
            s.state_dirty = true;
            s.buddy.set_state(BuddyVisualState::Working);
            s.buddy.snap_to(local, emit_ripple);
            true
        };
        if updated {
            self.wake_loop();
        }
    }

    /// Snaps the overlay cursor to a global Quartz scroll location and emits a directional
    /// scroll cue so both in-place and post-move scrolls render clearly.
    pub fn trigger_scroll_global(&self, global_pt: Point, dx: f64, dy: f64) {
        if !global_pt.x.is_finite()
            || !global_pt.y.is_finite()
            || !dx.is_finite()
            || !dy.is_finite()
        {
            return;
        }
        let updated = {
            let mut s = self.inner.lock();
            if matches!(s.buddy.state(), BuddyVisualState::Error | BuddyVisualState::Holding) {
                return;
            }
            let local = global_to_local_pt(&s.active_display, global_pt);
            s.spatial_active = true;
            s.state_dirty = true;
            s.buddy.set_state(BuddyVisualState::Working);
            s.buddy.trigger_scroll(local, dx, dy);
            true
        };
        if updated {
            self.wake_loop();
        }
    }

    /// Triggers a directional scroll cue using display-local overlay coordinates.
    pub fn trigger_scroll_local(&self, local_pt: Point, dx: f64, dy: f64) {
        if !local_pt.x.is_finite() || !local_pt.y.is_finite() || !dx.is_finite() || !dy.is_finite()
        {
            return;
        }
        let updated = {
            let mut s = self.inner.lock();
            if matches!(s.buddy.state(), BuddyVisualState::Error | BuddyVisualState::Holding) {
                return;
            }
            s.spatial_active = true;
            s.state_dirty = true;
            s.buddy.set_state(BuddyVisualState::Working);
            s.buddy.trigger_scroll(local_pt, dx, dy);
            true
        };
        if updated {
            self.wake_loop();
        }
    }

    pub fn set_state(&self, state: BuddyVisualState, bubble: Option<String>) -> OverlaySnapshot {
        {
            let mut s = self.inner.lock();
            if state != BuddyVisualState::Listening {
                s.buddy.reset_mic_level();
            }
            s.buddy.set_state(state);
            if let Some(msg) = bubble {
                s.buddy.show_bubble(&msg);
            } else if state == BuddyVisualState::Idle && s.confirm.is_none() {
                s.buddy.clear_bubble();
                s.spatial_active = false;
            }
            s.state_dirty = true;
        }
        self.wake_loop();
        self.snapshot()
    }

    /// Only transitions `Listening -> Idle` so dropped hotkey releases never clobber `Error`/`WaitingForUser`.
    pub fn end_listening(&self) {
        {
            let mut s = self.inner.lock();
            s.buddy.reset_mic_level();
            if s.buddy.state() == BuddyVisualState::Listening {
                s.buddy.set_state(BuddyVisualState::Idle);
                if s.confirm.is_none() {
                    s.spatial_active = false;
                }
                s.state_dirty = true;
            }
        }
        self.wake_loop();
    }

    /// Clears lingering `Done`/`Error` cursor visuals and bubbles back to `Idle` when hiding
    /// the assistant. Never disturbs active `Working`, `Thinking`, `Listening`, `WaitingForUser`, or `Holding`.
    pub fn dismiss_idle_cursor(&self) {
        let changed = {
            let mut s = self.inner.lock();
            if s.confirm.is_none()
                && matches!(
                    s.buddy.state(),
                    BuddyVisualState::Idle | BuddyVisualState::Done | BuddyVisualState::Error
                )
            {
                let had_bubble = s.buddy.has_bubble();
                let was_non_idle = s.buddy.state() != BuddyVisualState::Idle;
                let was_spatial = s.spatial_active;
                s.buddy.clear_bubble();
                s.buddy.set_state(BuddyVisualState::Idle);
                s.spatial_active = false;
                let changed = had_bubble || was_non_idle || was_spatial;
                if changed {
                    s.state_dirty = true;
                }
                changed
            } else {
                false
            }
        };
        if changed {
            self.wake_loop();
        }
    }

    /// Feeds live microphone RMS level (`0.0..=1.0`) to the floating cursor visualizer.
    /// Ignores updates outside `Listening` and skips waking the loop when level is unchanged.
    pub fn set_mic_level(&self, raw: f64, dt: f64) {
        let should_wake = {
            let mut s = self.inner.lock();
            if s.buddy.state() != BuddyVisualState::Listening {
                return;
            }
            let prev = s.buddy.mic_level();
            s.buddy.set_mic_level(raw, dt);
            s.visible && (s.buddy.mic_level() - prev).abs() > 1e-4
        };
        if should_wake {
            self.wake_loop();
        }
    }

    pub fn add_annotation(
        &self,
        cmd: DrawCommand,
        secure_rects: &[Rect],
    ) -> Result<String, DrawBoardError> {
        let id = {
            let mut s = self.inner.lock();
            let id = s.board.add(cmd, secure_rects)?;
            s.state_dirty = true;
            id
        };
        self.wake_loop();
        Ok(id)
    }

    pub fn dismiss_annotation(&self, id: &str) -> bool {
        let mut s = self.inner.lock();
        let ok = s.board.dismiss(id);
        if ok {
            s.state_dirty = true;
        }
        drop(s);
        self.wake_loop();
        ok
    }

    pub fn clear_annotations(&self) {
        let mut s = self.inner.lock();
        s.board.clear();
        s.board.new_turn();
        s.state_dirty = true;
        drop(s);
        self.wake_loop();
    }

    pub fn clear_viewport_geometry(&self) {
        let changed = {
            let mut s = self.inner.lock();
            let removed = s.board.clear_viewport_geometry();
            if removed {
                s.state_dirty = true;
            }
            removed
        };
        if changed {
            self.wake_loop();
        }
    }

    pub fn set_annotation_ttl_paused(&self, paused: bool) {
        let changed = {
            let mut s = self.inner.lock();
            let prev = s.board.is_ttl_paused();
            s.board.set_ttl_paused(paused);
            if prev != paused {
                s.state_dirty = true;
                true
            } else {
                false
            }
        };
        if changed && !paused {
            self.wake_loop();
        }
    }

    pub fn refresh_ephemeral_annotation_ttls(&self, min_ttl_s: f64) {
        let changed = {
            let mut s = self.inner.lock();
            let ok = s.board.refresh_ephemeral_ttls(min_ttl_s);
            if ok {
                s.state_dirty = true;
            }
            ok
        };
        if changed {
            self.wake_loop();
        }
    }

    pub fn cancel_confirm(&self, reason: &str) {
        let mut s = self.inner.lock();
        if let Some(old) = s.confirm.take() {
            s.confirm_result = Some((old.confirm_id, false));
            if s.buddy.state() == BuddyVisualState::WaitingForUser {
                s.buddy.set_state(BuddyVisualState::Idle);
            }
            s.buddy.show_bubble(reason);
            s.state_dirty = true;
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
            s.spatial_active = true;
            s.state_dirty = true;
            s.buddy.set_state(BuddyVisualState::WaitingForUser);
            s.confirm = Some(guard);
        }
        self.wake_loop();
        Ok(snap)
    }

    pub fn set_confirm_hovered(&self, hovered: bool) {
        let mut s = self.inner.lock();
        if let Some(c) = &mut s.confirm {
            c.set_hovered(hovered, Instant::now());
            s.state_dirty = true;
            drop(s);
            self.wake_loop();
        }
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
        // Defer `Done` until `resolve_approval` confirms execution.
        s.spatial_active = approved;
        s.buddy.set_state(if approved {
            BuddyVisualState::Working
        } else {
            BuddyVisualState::Idle
        });
        s.buddy.show_bubble(if approved { "Checking..." } else { "Cancelled" });
        s.state_dirty = true;
        drop(s);
        self.wake_loop();
        Ok(approved)
    }

    pub async fn wait_for_wake(&self) {
        self.wake.notified().await;
    }
}

pub fn reset_click_through(app: &AppHandle) {
    if let Some(state) = app.try_state::<crate::AppState>() {
        state.overlay.reset_ignore_cursor_state();
    }
    if let Some(win) = app.get_webview_window("overlay") {
        let _ = win.set_ignore_cursor_events(true);
    }
}

/// Shows or hides the overlay window only on state transitions, reading the latest
/// atomic state on the main thread so queued dispatches can never invert ordering.
pub fn sync_overlay_window_visibility(
    app: &AppHandle,
    controller: &OverlayController,
    want_visible: bool,
) {
    if !controller.set_window_shown_state(want_visible) {
        return;
    }
    let app_handle = app.clone();
    let dispatch = app.run_on_main_thread(move || {
        let Some(win) = app_handle.get_webview_window("overlay") else {
            return;
        };
        let latest = app_handle
            .try_state::<crate::AppState>()
            .map(|st| st.overlay.is_window_shown())
            .unwrap_or(want_visible);
        #[cfg(target_os = "macos")]
        {
            if let Ok(ptr) = win.ns_window() {
                let _ = unsafe { dive_macos::window::set_overlay_nswindow_visible(ptr, latest) };
                return;
            }
        }
        #[cfg(target_os = "windows")]
        {
            if let Ok(hwnd) = win.hwnd() {
                let _ = dive_windows::set_overlay_hwnd_visible(hwnd.0 as isize, latest);
                return;
            }
        }
        if latest {
            let _ = win.show();
        } else {
            let _ = win.hide();
        }
    });
    if dispatch.is_err() {
        controller.window_shown.store(!want_visible, std::sync::atomic::Ordering::SeqCst);
    }
}

fn query_native_safe_insets(display: &DisplayGeometry) -> Option<SafeAreaInsets> {
    #[cfg(target_os = "macos")]
    {
        dive_macos::window::safe_insets_for_display(
            display.origin,
            display.width_pt,
            display.height_pt,
        )
        .map(|(top, right, bottom, left)| SafeAreaInsets { top, right, bottom, left })
    }
    #[cfg(target_os = "windows")]
    {
        dive_windows::safe_insets_for_display_css(display)
            .map(|(top, right, bottom, left)| SafeAreaInsets { top, right, bottom, left })
    }
    #[cfg(target_os = "linux")]
    {
        if is_linux_x11() {
            dive_linux::safe_insets_for_x11_display_css(display)
                .map(|(top, right, bottom, left)| SafeAreaInsets { top, right, bottom, left })
        } else {
            None
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = display;
        None
    }
}

/// Configures the transparent overlay window (click-through, all spaces), sizes it to the
/// primary display, and keeps it hidden until visual content arrives so idle memory stays low.
pub fn configure_overlay_window(app: &AppHandle, controller: &OverlayController) {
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
            controller.set_active_display(geom.clone());
            controller.set_safe_insets(query_native_safe_insets(&geom));
            // Set size BEFORE position on macOS AppKit so growing height never shifts top-left Y negative.
            let _ = win.set_size(LogicalSize::new(geom.width_pt, geom.height_pt));
            let _ = win.set_position(LogicalPosition::new(geom.origin.x, geom.origin.y));
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(hwnd) = win.hwnd() {
            let _ = dive_windows::configure_overlay_hwnd(hwnd.0 as isize);
        }
        let geom = dive_windows::enumerate_monitors()
            .ok()
            .and_then(|d| d.into_iter().next())
            .unwrap_or_else(default_display);
        controller.set_active_display(geom.clone());
        controller.set_safe_insets(query_native_safe_insets(&geom));
        let _ = win.set_size(PhysicalSize::new(
            geom.width_pt.round().max(1.0) as u32,
            geom.height_pt.round().max(1.0) as u32,
        ));
        let _ = win.set_position(PhysicalPosition::new(
            geom.origin.x.round() as i32,
            geom.origin.y.round() as i32,
        ));
    }
    #[cfg(target_os = "linux")]
    {
        let geom = if is_linux_x11() {
            dive_linux::enumerate_x11_displays_live()
                .ok()
                .and_then(|d| d.into_iter().next())
                .unwrap_or_else(default_display)
        } else {
            win.current_monitor()
                .ok()
                .flatten()
                .or_else(|| win.primary_monitor().ok().flatten())
                .map(|mon| {
                    let pos = mon.position();
                    let size = mon.size();
                    let raw_scale = mon.scale_factor();
                    let scale =
                        if raw_scale.is_finite() && raw_scale > 0.0 { raw_scale } else { 1.0 };
                    DisplayGeometry {
                        id: 1,
                        width_pt: f64::from(size.width.max(1)),
                        height_pt: f64::from(size.height.max(1)),
                        scale,
                        origin: Point::new(f64::from(pos.x), f64::from(pos.y)),
                    }
                })
                .unwrap_or_else(default_display)
        };
        controller.set_active_display(geom.clone());
        controller.set_safe_insets(query_native_safe_insets(&geom));
        let _ = win.set_position(PhysicalPosition::new(
            geom.origin.x.round() as i32,
            geom.origin.y.round() as i32,
        ));
        let _ = win.set_size(PhysicalSize::new(
            geom.width_pt.round().max(1.0) as u32,
            geom.height_pt.round().max(1.0) as u32,
        ));
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let geom = default_display();
        controller.set_active_display(geom);
    }
    let want_visible = controller.snapshot().has_visual_content();
    controller.window_shown.store(want_visible, std::sync::atomic::Ordering::SeqCst);
    #[cfg(target_os = "macos")]
    {
        if let Ok(ptr) = win.ns_window() {
            let _ = unsafe { dive_macos::window::set_overlay_nswindow_visible(ptr, want_visible) };
            return;
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(hwnd) = win.hwnd() {
            let _ = dive_windows::set_overlay_hwnd_visible(hwnd.0 as isize, want_visible);
            return;
        }
    }
    if want_visible {
        let _ = win.show();
    } else {
        let _ = win.hide();
    }
}

/// Repositions and resizes the overlay window when the active display changes.
pub fn sync_overlay_display(
    app: &AppHandle,
    controller: &OverlayController,
    display: DisplayGeometry,
) {
    if !display.width_pt.is_finite()
        || !display.height_pt.is_finite()
        || display.width_pt <= 0.0
        || display.height_pt <= 0.0
        || !display.origin.x.is_finite()
        || !display.origin.y.is_finite()
    {
        return;
    }
    let display_changed = controller.set_active_display(display.clone());
    let app_clone = app.clone();
    let _ = app.run_on_main_thread(move || {
        // Always refresh native safe-area insets on the main thread so auto-hiding,
        // moving, or resizing the Dock/taskbar on the same monitor updates cleanly.
        if let Some(state) = app_clone.try_state::<crate::AppState>() {
            state.overlay.set_safe_insets(query_native_safe_insets(&display));
        }
        if display_changed && let Some(win) = app_clone.get_webview_window("overlay") {
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            {
                // Position BEFORE resize so crossing onto a monitor with a different DPI
                // applies the target scale before sizing the overlay window.
                let _ = win.set_position(PhysicalPosition::new(
                    display.origin.x.round() as i32,
                    display.origin.y.round() as i32,
                ));
                let _ = win.set_size(PhysicalSize::new(
                    display.width_pt.round().max(1.0) as u32,
                    display.height_pt.round().max(1.0) as u32,
                ));
            }
            #[cfg(target_os = "macos")]
            {
                // Set size BEFORE position on macOS AppKit so growing height never shifts top-left Y negative.
                let _ = win.set_size(LogicalSize::new(display.width_pt, display.height_pt));
                let _ = win.set_position(LogicalPosition::new(display.origin.x, display.origin.y));
            }
            #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
            let _ = &win;
        }
    });
}

/// Inverse of `global_to_local_pt`: converts a display-local CSS logical point into
/// global OS coordinates (Quartz points on macOS, physical pixels on Windows/Linux).
pub fn local_pt_to_global(display: &DisplayGeometry, local_css: Point) -> Point {
    #[cfg(target_os = "macos")]
    {
        Point::new(display.origin.x + local_css.x, display.origin.y + local_css.y)
    }
    #[cfg(target_os = "windows")]
    {
        let scale = dive_windows::sanitized_scale(display.scale);
        Point::new(display.origin.x + local_css.x * scale, display.origin.y + local_css.y * scale)
    }
    #[cfg(target_os = "linux")]
    {
        let scale = dive_linux::sanitized_scale(display.scale);
        Point::new(display.origin.x + local_css.x * scale, display.origin.y + local_css.y * scale)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        Point::new(display.origin.x + local_css.x, display.origin.y + local_css.y)
    }
}

fn global_to_local_pt(display: &DisplayGeometry, pt: Point) -> Point {
    #[cfg(target_os = "macos")]
    {
        dive_macos::window::global_to_display_local_point(display, pt)
    }
    #[cfg(target_os = "windows")]
    {
        dive_windows::physical_to_local_css_pt(display, pt)
    }
    #[cfg(target_os = "linux")]
    {
        dive_linux::physical_to_local_css_pt(display, pt)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        Point::new(pt.x - display.origin.x, pt.y - display.origin.y)
    }
}

pub(crate) fn global_to_local_rect(display: &DisplayGeometry, rect: Rect) -> Rect {
    #[cfg(target_os = "macos")]
    {
        dive_macos::window::global_to_display_local_rect(display, rect)
    }
    #[cfg(target_os = "windows")]
    {
        dive_windows::physical_to_local_css_rect(display, rect)
    }
    #[cfg(target_os = "linux")]
    {
        dive_linux::physical_to_local_css_rect(display, rect)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        Rect::new(rect.x - display.origin.x, rect.y - display.origin.y, rect.w, rect.h)
    }
}

/// Resolves the full host monitor geometry for a (possibly target-cropped) frame display.
/// Returns `None` if macOS display enumeration transiently fails so callers never shrink
/// the overlay window down to a cropped target rect.
pub fn resolve_host_display(frame_display: &DisplayGeometry) -> Option<DisplayGeometry> {
    #[cfg(target_os = "macos")]
    {
        let all = dive_macos::window::all_screen_frames();
        if let Some(d) = all.iter().find(|d| d.id == frame_display.id) {
            return Some(d.clone());
        }
        let rect = Rect::new(
            frame_display.origin.x,
            frame_display.origin.y,
            frame_display.width_pt,
            frame_display.height_pt,
        );
        dive_macos::window::display_for_rect(&all, rect).cloned()
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(all) = dive_windows::enumerate_monitors() {
            if let Some(d) = all.iter().find(|d| d.id == frame_display.id) {
                return Some(d.clone());
            }
            let rect = Rect::new(
                frame_display.origin.x,
                frame_display.origin.y,
                frame_display.width_pt,
                frame_display.height_pt,
            );
            if let Some(d) = dive_windows::display_for_rect(&all, rect) {
                return Some(d.clone());
            }
        }
        Some(frame_display.clone())
    }
    #[cfg(target_os = "linux")]
    {
        if dive_linux::LinuxSessionEnv::from_env().display_server()
            == dive_linux::DisplayServer::X11
            && let Ok(all) = dive_linux::enumerate_x11_displays_live()
        {
            if let Some(d) = all.iter().find(|d| d.id == frame_display.id) {
                return Some(d.clone());
            }
            let rect = Rect::new(
                frame_display.origin.x,
                frame_display.origin.y,
                frame_display.width_pt,
                frame_display.height_pt,
            );
            if let Some(d) = dive_linux::display_for_rect(&all, rect) {
                return Some(d.clone());
            }
        }
        Some(frame_display.clone())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        Some(frame_display.clone())
    }
}

/// Maps screenshot pixel coordinates from `Brain` to display-local overlay logical points,
/// moving the overlay window onto the frame's full host display when needed.
pub fn project_shot_point_for_overlay(
    app: &AppHandle,
    controller: &OverlayController,
    frame_display: Option<&DisplayGeometry>,
    frame_w: u32,
    frame_h: u32,
    shot_pt: Point,
) -> Point {
    let Some(disp) = frame_display else {
        return shot_pt;
    };
    let Some(mapping) = Mapping::new(disp.clone(), frame_w, frame_h) else {
        return shot_pt;
    };
    let global_pt = mapping.to_global(shot_pt.x, shot_pt.y);
    let host_disp = resolve_host_display(disp).unwrap_or_else(|| controller.active_display());
    sync_overlay_display(app, controller, host_disp.clone());
    global_to_local_pt(&host_disp, global_pt)
}

/// Maps a screenshot-space `DrawCommand` into display-local overlay logical coordinates,
/// returning a single `(projected_cmd, host_display)` snapshot so secure-rect overlap checks
/// and annotation geometry can never diverge across display topology changes.
/// Returns `None` (fail closed) when `frame_display` is present but projection fails.
pub fn project_shot_draw_for_overlay(
    app: &AppHandle,
    controller: &OverlayController,
    frame_display: Option<&DisplayGeometry>,
    frame_w: u32,
    frame_h: u32,
    mut cmd: DrawCommand,
) -> Option<(DrawCommand, DisplayGeometry)> {
    let Some(disp) = frame_display else {
        return Some((cmd, controller.active_display()));
    };
    let mapping = Mapping::new(disp.clone(), frame_w, frame_h)?;
    let host_disp = resolve_host_display(disp)?;
    sync_overlay_display(app, controller, host_disp.clone());
    if let Some(r) = cmd.target_rect {
        let g = if cmd.element.is_some() {
            // Element-grounded target rects come from `AxElement.frame`, already in global Quartz points.
            r
        } else {
            let p1 = mapping.to_global(r.x, r.y);
            let p2 = mapping.to_global(r.x + r.w, r.y + r.h);
            Rect::new(p1.x, p1.y, (p2.x - p1.x).max(0.0), (p2.y - p1.y).max(0.0))
        };
        cmd.target_rect = Some(global_to_local_rect(&host_disp, g));
    }
    if let Some(p) = cmd.from {
        cmd.from = Some(global_to_local_pt(&host_disp, mapping.to_global(p.x, p.y)));
    }
    if let Some(p) = cmd.to {
        cmd.to = Some(global_to_local_pt(&host_disp, mapping.to_global(p.x, p.y)));
    }
    Some((cmd, host_disp))
}

/// Spawns an on-demand 60 Hz event emitter that sleeps completely when idle or hidden.
/// On macOS also performs lightweight native hit-testing against reported interactive DOM rects
/// so Stop/Confirm/Dismiss pills remain clickable despite full-screen click-through.
pub fn spawn_overlay_loop(app: AppHandle, controller: Arc<OverlayController>) {
    tauri::async_runtime::spawn(async move {
        let mut last_hud_state: Option<(BuddyVisualState, bool)> = None;
        let mut last_hud_mic_at = Instant::now() - Duration::from_secs(1);
        let emit_hud = |snap: &OverlaySnapshot,
                        last_state: &mut Option<(BuddyVisualState, bool)>,
                        last_mic: &mut Instant| {
            let key = (snap.buddy.state, snap.confirm.is_some());
            let state_changed = *last_state != Some(key);
            let now = Instant::now();
            let mic_tick = snap.buddy.state == BuddyVisualState::Listening
                && now.saturating_duration_since(*last_mic) >= Duration::from_millis(80);
            if state_changed || mic_tick {
                *last_state = Some(key);
                if mic_tick || state_changed {
                    *last_mic = now;
                }
                let payload = OverlayHudState {
                    state: snap.buddy.state,
                    has_confirm: snap.confirm.is_some(),
                    mic_level: if snap.buddy.state == BuddyVisualState::Listening {
                        Some(snap.buddy.mic_level)
                    } else {
                        None
                    },
                };
                let _ = app.emit_to("main", OVERLAY_HUD_STATE_EVENT, &payload);
            }
        };
        loop {
            controller.wait_for_wake().await;
            let mut last = Instant::now();
            let mut first_after_wake = true;
            loop {
                let now = Instant::now();
                let dt = now.saturating_duration_since(last).as_secs_f64().clamp(0.001, 0.05);
                last = now;
                let (snap, keep_ticking, should_emit) = controller.step(dt);
                let has_content = snap.has_visual_content();
                if has_content {
                    sync_overlay_window_visibility(&app, &controller, true);
                }
                let mut emitted_this_tick = false;
                if first_after_wake || should_emit {
                    let _ = app.emit_to("overlay", OVERLAY_EVENT, &snap);
                    emit_hud(&snap, &mut last_hud_state, &mut last_hud_mic_at);
                    first_after_wake = false;
                    emitted_this_tick = true;
                }
                #[cfg(target_os = "macos")]
                {
                    let ignore = if controller.is_user_ink_mode() {
                        false
                    } else if controller.has_interactive_rects() {
                        !dive_macos::current_mouse_location_quartz()
                            .is_some_and(|pt| controller.interactive_hit_test(pt))
                    } else {
                        true
                    };
                    if controller.set_ignore_cursor_state(ignore) {
                        let app_handle = app.clone();
                        let ctrl = controller.clone();
                        let _ = app.run_on_main_thread(move || {
                            if let Some(win) = app_handle.get_webview_window("overlay") {
                                let latest =
                                    ctrl.ignore_cursor.load(std::sync::atomic::Ordering::SeqCst);
                                let _ = win.set_ignore_cursor_events(latest);
                            }
                        });
                    }
                }
                #[cfg(target_os = "windows")]
                {
                    let ignore = if controller.is_user_ink_mode() {
                        false
                    } else if controller.has_interactive_rects() {
                        !dive_windows::current_cursor_pos_px()
                            .is_some_and(|pt| controller.interactive_hit_test(pt))
                    } else {
                        true
                    };
                    if controller.set_ignore_cursor_state(ignore) {
                        let app_handle = app.clone();
                        let ctrl = controller.clone();
                        let _ = app.run_on_main_thread(move || {
                            if let Some(win) = app_handle.get_webview_window("overlay") {
                                let latest =
                                    ctrl.ignore_cursor.load(std::sync::atomic::Ordering::SeqCst);
                                let _ = win.set_ignore_cursor_events(latest);
                            }
                        });
                    }
                }
                #[cfg(target_os = "linux")]
                {
                    if is_linux_x11() {
                        let ignore = if controller.is_user_ink_mode() {
                            false
                        } else if controller.has_interactive_rects() {
                            let pt = tauri::async_runtime::spawn_blocking(
                                dive_linux::current_x11_cursor_pos_px,
                            )
                            .await
                            .ok()
                            .flatten();
                            !pt.is_some_and(|p| controller.interactive_hit_test(p))
                        } else {
                            true
                        };
                        if controller.set_ignore_cursor_state(ignore) {
                            let app_handle = app.clone();
                            let ctrl = controller.clone();
                            let _ = app.run_on_main_thread(move || {
                                if let Some(win) = app_handle.get_webview_window("overlay") {
                                    let latest = ctrl
                                        .ignore_cursor
                                        .load(std::sync::atomic::Ordering::SeqCst);
                                    let _ = win.set_ignore_cursor_events(latest);
                                }
                            });
                        }
                    }
                }
                if !keep_ticking {
                    if controller.set_ignore_cursor_state(true) {
                        let app_handle = app.clone();
                        let _ = app.run_on_main_thread(move || {
                            reset_click_through(&app_handle);
                        });
                    }
                    if !has_content {
                        if !emitted_this_tick {
                            let _ = app.emit_to("overlay", OVERLAY_EVENT, &snap);
                            emit_hud(&snap, &mut last_hud_state, &mut last_hud_mic_at);
                        }
                        // Give WKWebView ~2 frames to clear & shrink its Retina canvas before hiding.
                        tokio::time::sleep(Duration::from_millis(32)).await;
                        if !controller.snapshot().has_visual_content() {
                            sync_overlay_window_visibility(&app, &controller, false);
                        }
                    }
                    break;
                }
                let sleep_ms = if should_emit { 16 } else { 50 };
                tokio::time::sleep(Duration::from_millis(sleep_ms)).await;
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
            step_number: None,
            text: Some("Ent\u{200b}er your password".into()),
            color: None,
            keep: false,
        };
        assert_eq!(ctrl.add_annotation(phishing, &[]), Err(DrawBoardError::PhishingCopyRejected));

        // Same-display geometry change (resolution/origin) clears stale annotations.
        let ok_box = DrawCommand {
            shape: DrawShape::Box,
            target_rect: Some(Rect::new(10.0, 10.0, 80.0, 40.0)),
            from: None,
            to: None,
            element: None,
            step_number: None,
            text: None,
            color: None,
            keep: true,
        };
        assert!(ctrl.add_annotation(ok_box, &[]).is_ok());
        assert_eq!(ctrl.snapshot().annotations.len(), 1);
        let mut resized = ctrl.active_display();
        resized.width_pt = 1920.0;
        assert!(ctrl.set_active_display(resized));
        assert!(ctrl.snapshot().annotations.is_empty());

        // ChordToast serde omission when None, dirty emit on re-show/clear, cleared on display change.
        let tc = OverlayController::new();
        let empty_json = serde_json::to_value(tc.snapshot()).unwrap();
        assert!(!empty_json.as_object().unwrap().contains_key("chord_toast"));
        tc.show_chord_toast("⌘K");
        let (snap1, keep1, emit1) = tc.step(0.05);
        assert!(keep1 && emit1);
        assert_eq!(snap1.chord_toast.unwrap().label, "⌘K");
        let (_, keep_hold, emit_hold) = tc.step(0.1);
        assert!(keep_hold && !emit_hold);
        tc.show_chord_toast("⌘P");
        let (snap2, _, emit2) = tc.step(0.01);
        assert!(emit2 && snap2.chord_toast.unwrap().label == "⌘P");
        tc.clear_chord_toast();
        let (snap3, keep3, emit3) = tc.step(0.01);
        assert!(!keep3 && emit3 && snap3.chord_toast.is_none());
        tc.show_chord_toast("⌘L");
        let mut moved = tc.active_display();
        moved.origin.x = 1440.0;
        assert!(tc.set_active_display(moved));
        assert!(tc.snapshot().chord_toast.is_none());

        // Subtitle platter omits when None, refuses phishing, emits on show/done/clear.
        let sc = OverlayController::new();
        assert!(
            !serde_json::to_value(sc.snapshot())
                .unwrap()
                .as_object()
                .unwrap()
                .contains_key("subtitle")
        );
        sc.show_subtitle("Please enter your password", false);
        assert!(sc.snapshot().subtitle.is_none());
        sc.show_subtitle("Searching AI news", false);
        let (ss1, s_keep1, s_emit1) = sc.step(0.05);
        assert!(s_keep1 && s_emit1);
        assert_eq!(ss1.subtitle.as_ref().unwrap().text, "Searching AI news");
        assert!(!ss1.subtitle.as_ref().unwrap().done);
        sc.mark_subtitle_done();
        let (ss2, _, s_emit2) = sc.step(0.05);
        assert!(s_emit2 && ss2.subtitle.as_ref().unwrap().done);
        sc.clear_subtitle();
        let (ss3, s_keep3, s_emit3) = sc.step(0.01);
        assert!(!s_keep3 && s_emit3 && ss3.subtitle.is_none());
    }

    #[test]
    fn interactive_rects_filter_cap_hit_test_and_clear() {
        let ctrl = OverlayController::new();
        let mut disp = ctrl.active_display();
        disp.origin = Point::new(100.0, 50.0);
        assert!(ctrl.set_active_display(disp));

        let mut rects = vec![
            Rect::new(f64::NAN, 10.0, 50.0, 20.0),
            Rect::new(10.0, 10.0, 0.0, 20.0),
            Rect::new(20.0, 30.0, 100.0, 40.0),
        ];
        for i in 0..80 {
            rects.push(Rect::new(200.0 + i as f64, 10.0, 10.0, 10.0));
        }
        ctrl.set_interactive_rects(rects);
        assert!(ctrl.has_interactive_rects());
        assert_eq!(ctrl.inner.lock().interactive_rects.len(), MAX_INTERACTIVE_RECTS);
        // Display origin (100, 50) + local rect (20..120, 30..70) => global (120..220, 80..120).
        assert!(ctrl.interactive_hit_test(Point::new(150.0, 100.0)));
        assert!(!ctrl.interactive_hit_test(Point::new(50.0, 50.0)));
        assert!(!ctrl.interactive_hit_test(Point::new(f64::INFINITY, 100.0)));

        // Hiding clears rects and stops hit-testing.
        assert!(!ctrl.toggle_visible());
        assert!(!ctrl.has_interactive_rects());
        assert!(!ctrl.interactive_hit_test(Point::new(150.0, 100.0)));
        assert!(ctrl.toggle_visible());

        // Display geometry change also clears rects.
        ctrl.set_interactive_rects(vec![Rect::new(0.0, 0.0, 100.0, 40.0)]);
        assert!(ctrl.has_interactive_rects());
        let mut moved = ctrl.active_display();
        moved.origin.x = 500.0;
        assert!(ctrl.set_active_display(moved));
        assert!(!ctrl.has_interactive_rects());

        // `clear_interactive_rects` resets both rects and shared click-through state.
        ctrl.set_interactive_rects(vec![Rect::new(0.0, 0.0, 100.0, 40.0)]);
        assert!(ctrl.set_ignore_cursor_state(false));
        ctrl.clear_interactive_rects();
        assert!(!ctrl.has_interactive_rects());
        assert!(!ctrl.set_ignore_cursor_state(true));
    }

    #[test]
    fn step_emits_final_idle_transition_and_dismiss_idle_cursor_preserves_active_states() {
        let ctrl = OverlayController::new();
        ctrl.set_reduced_motion(true);
        ctrl.set_state(BuddyVisualState::Done, Some("done".into()));
        let mut saw_idle_emit = false;
        for _ in 0..80 {
            let (snap, _, should_emit) = ctrl.step(0.05);
            if snap.buddy.state == BuddyVisualState::Idle && snap.buddy.bubble.is_none() {
                assert!(should_emit, "final Done->Idle transition must be emitted");
                saw_idle_emit = true;
                break;
            }
        }
        assert!(saw_idle_emit);

        // dismiss_idle_cursor clears Done/Error + bubble back to Idle.
        for st in [BuddyVisualState::Done, BuddyVisualState::Error] {
            ctrl.set_state(st, Some("msg".into()));
            ctrl.dismiss_idle_cursor();
            let snap = ctrl.snapshot();
            assert_eq!(snap.buddy.state, BuddyVisualState::Idle);
            assert!(snap.buddy.bubble.is_none());
        }

        // dismiss_idle_cursor must NOT disturb active or waiting states.
        for st in [BuddyVisualState::Working, BuddyVisualState::WaitingForUser] {
            ctrl.set_state(st, Some("busy".into()));
            ctrl.dismiss_idle_cursor();
            let snap = ctrl.snapshot();
            assert_eq!(snap.buddy.state, st);
            assert!(snap.buddy.bubble.is_some());
        }
    }

    #[test]
    fn spatial_active_stays_false_for_non_spatial_states_and_reanchors_idle_home() {
        let ctrl = OverlayController::new();
        assert!(!ctrl.is_spatial_active());
        assert!(!ctrl.snapshot().spatial_active);

        ctrl.set_state(BuddyVisualState::Listening, None);
        assert!(!ctrl.is_spatial_active());
        ctrl.set_state(BuddyVisualState::Working, None);
        assert!(!ctrl.is_spatial_active());
        ctrl.set_state(BuddyVisualState::Idle, None);
        assert!(!ctrl.is_spatial_active());

        // Re-anchoring display while idle centers home under the top HUD pill.
        let mut wide = ctrl.active_display();
        wide.width_pt = 1920.0;
        wide.height_pt = 1080.0;
        assert!(ctrl.set_active_display(wide));
        let home = ctrl.snapshot().buddy.pos;
        assert!((home.x - 960.0).abs() < 0.1);
        assert!((home.y - 96.0).abs() < 0.1);

        // fly_to activates spatial mode; returning to Idle clears it.
        ctrl.fly_to(Point::new(400.0, 500.0), false);
        assert!(ctrl.is_spatial_active());
        ctrl.set_state(BuddyVisualState::Idle, None);
        assert!(!ctrl.is_spatial_active());

        // request_confirm also activates spatial mode and survives display geometry changes.
        let c = ctrl.request_confirm("Approve test".into(), 15).unwrap();
        assert!(ctrl.is_spatial_active());
        let mut resized = ctrl.active_display();
        resized.width_pt = 2560.0;
        assert!(ctrl.set_active_display(resized));
        assert!(ctrl.is_spatial_active());
        ctrl.cancel_confirm("Cancelled");
        let _ = c;
        ctrl.dismiss_idle_cursor();
        assert!(!ctrl.is_spatial_active());

        // External state change while inner loop keeps ticking must emit via state_dirty.
        ctrl.set_interactive_rects(vec![Rect::new(0.0, 0.0, 40.0, 40.0)]);
        ctrl.fly_to(Point::new(300.0, 300.0), false);
        let _ = ctrl.step(0.016);
        ctrl.set_state(BuddyVisualState::Idle, None);
        let (snap_idle, _, emit_idle) = ctrl.step(0.016);
        assert!(emit_idle, "state_dirty must emit Idle transition even with interactive_rects");
        assert!(!snap_idle.spatial_active);
    }

    #[test]
    fn overlay_controller_trigger_scroll_global_emits_and_settles() {
        let ctrl = OverlayController::new();
        let initial_json = serde_json::to_value(ctrl.snapshot().buddy).unwrap();
        assert!(!initial_json.as_object().unwrap().contains_key("scroll_cue"));

        ctrl.trigger_scroll_global(Point::new(420.0, 380.0), 0.0, 6.0);
        assert!(ctrl.is_spatial_active());
        let (snap, keep, emit) = ctrl.step(0.016);
        assert!(keep && emit);
        let cue = snap.buddy.scroll_cue.expect("scroll_cue must be emitted");
        assert!((cue.dy - 1.0).abs() < 1e-6);

        let mut last = snap;
        for _ in 0..20 {
            last = ctrl.step(0.05).0;
        }
        assert!(last.buddy.scroll_cue.is_none());
    }

    #[test]
    fn overlay_snapshot_has_visual_content_tracks_all_layers_and_visibility() {
        let ctrl = OverlayController::new();
        assert!(!ctrl.snapshot().has_visual_content());

        ctrl.fly_to(Point::new(200.0, 200.0), false);
        assert!(ctrl.snapshot().has_visual_content());
        ctrl.set_state(BuddyVisualState::Idle, None);
        assert!(!ctrl.snapshot().has_visual_content());

        ctrl.set_state(BuddyVisualState::Idle, Some("hello".into()));
        // Non-spatial Idle + bubble is not drawn by OverlayStage (`shouldDrawBuddyCursor` gates on spatial_active).
        assert!(!ctrl.snapshot().has_visual_content());
        ctrl.dismiss_idle_cursor();
        assert!(!ctrl.snapshot().has_visual_content());

        let cmd = DrawCommand {
            shape: DrawShape::Box,
            target_rect: Some(Rect::new(10.0, 10.0, 60.0, 40.0)),
            from: None,
            to: None,
            element: None,
            step_number: None,
            text: None,
            color: None,
            keep: true,
        };
        assert!(ctrl.add_annotation(cmd, &[]).is_ok());
        assert!(ctrl.snapshot().has_visual_content());
        assert!(!ctrl.toggle_visible());
        assert!(!ctrl.snapshot().has_visual_content());
        assert!(ctrl.toggle_visible());
        assert!(ctrl.snapshot().has_visual_content());
        ctrl.clear_annotations();
        assert!(!ctrl.snapshot().has_visual_content());

        let _ = ctrl.request_confirm("Check".into(), 10).unwrap();
        assert!(ctrl.snapshot().has_visual_content());
        ctrl.cancel_confirm("Done");
        ctrl.dismiss_idle_cursor();
        assert!(!ctrl.snapshot().has_visual_content());

        ctrl.show_chord_toast("⌘K");
        assert!(ctrl.snapshot().has_visual_content());
        ctrl.clear_chord_toast();
        assert!(!ctrl.snapshot().has_visual_content());

        ctrl.show_subtitle("Working on it", false);
        assert!(ctrl.snapshot().has_visual_content());
        ctrl.clear_subtitle();
        assert!(!ctrl.snapshot().has_visual_content());
    }
}
