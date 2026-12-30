use crate::permissions::check_permissions;
use crate::process::MacProcessProbe;
use dive_action::ProcessProbe;
use dive_capture::{CaptureBackend, CaptureScope, ChangeGate, Frame};
#[cfg(target_os = "macos")]
use dive_capture::{encode_bgra_jpeg, mask_rects_bgra};
use dive_protocol::{DisplayGeometry, Point, Rect};
#[cfg(target_os = "macos")]
use parking_lot::Condvar;
use parking_lot::Mutex;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

pub const DEFAULT_MAX_EDGE: u32 = 1280;
pub const DEFAULT_JPEG_QUALITY: u8 = 70;
pub const QUIET_STREAM_THRESHOLD: Duration = Duration::from_millis(1200);
pub const STREAM_FRESH_REUSE_MAX_AGE: Duration = Duration::from_millis(600);
#[cfg(target_os = "macos")]
const FIRST_FRAME_WAIT: Duration = Duration::from_millis(120);
#[cfg(target_os = "macos")]
const EXISTING_STREAM_WAIT: Duration = Duration::from_millis(80);
#[cfg(target_os = "macos")]
const MAX_WAIT_FOR_CHANGE: Duration = Duration::from_millis(600);
#[cfg(target_os = "macos")]
const STREAM_RETRY_BACKOFF: Duration = Duration::from_secs(30);
#[cfg(target_os = "macos")]
const MAX_CAPTURE_DIM: u32 = 16_384;

/// Pure decision helper: returns `true` when an in-memory live `SCStream` frame can be
/// consumed directly without falling back to `SCScreenshotManager`.
/// Requires a strictly newer frame (`frame_id > last_seen`) captured at or after `grab_started`,
/// a healthy stream, no vault window change, and age within `max_age` (never returns stale frames).
#[allow(clippy::too_many_arguments)]
pub fn should_reuse_live_stream_frame(
    frame_id: u64,
    last_seen: u64,
    received_at: Instant,
    grab_started: Instant,
    now: Instant,
    vault_changed: bool,
    stream_healthy: bool,
    max_age: Duration,
) -> bool {
    if !stream_healthy || vault_changed {
        return false;
    }
    let fresh = now.saturating_duration_since(received_at) <= max_age;
    fresh && frame_id > last_seen && received_at >= grab_started
}

/// Pure watchdog decision: returns `true` when the caller must fall back to a fresh
/// `SCScreenshotManager` snapshot because the persistent `SCStream` errored, has never
/// delivered a frame, or went quiet for at least `threshold`.
pub fn should_use_watchdog(
    last_callback: Option<Instant>,
    latest_frame_at: Option<Instant>,
    stream_errored: bool,
    now: Instant,
    threshold: Duration,
) -> bool {
    if stream_errored {
        return true;
    }
    let Some(frame_at) = latest_frame_at else {
        return true;
    };
    if now.saturating_duration_since(frame_at) >= threshold {
        return true;
    }
    last_callback.is_none_or(|t| now.saturating_duration_since(t) >= threshold)
}

/// Selects the display with the largest positive intersection area against `bounds`,
/// falling back to the first display if no overlap exists or bounds are non-finite.
pub fn select_display_for_bounds(
    displays: &[DisplayGeometry],
    bounds: Rect,
) -> Option<DisplayGeometry> {
    crate::window::display_for_rect(displays, bounds).cloned()
}

/// Returns indices of windows belonging to MateDive's own process for exclusion
/// in full-display captures so floating HUD/overlay chrome never self-occludes.
pub fn select_excluded_window_indices(owner_pids: &[i32], own_pid: u32) -> Vec<usize> {
    owner_pids
        .iter()
        .enumerate()
        .filter_map(|(idx, &pid)| if pid > 0 && pid as u32 == own_pid { Some(idx) } else { None })
        .collect()
}

/// Minimal window identity metadata used to decide `SCContentFilter` exclusions.
pub struct WindowExclusionEntry<'a> {
    pub pid: i32,
    pub bundle_id: Option<&'a str>,
    pub app_name: Option<&'a str>,
    pub title: Option<&'a str>,
}

/// Returns `true` when a `Private`-scope target process belongs to a password manager
/// or system credential UI, matching by bundle ID, process/owner name, OR window title
/// (e.g. System Settings → Passwords).
pub fn is_private_target_password_manager(
    bundle_id: Option<&str>,
    pid: u32,
    windows: &[crate::windows::WindowInfo],
) -> bool {
    if dive_capture::is_password_manager_window(bundle_id, None, None) {
        return true;
    }
    windows.iter().any(|w| {
        w.pid == pid
            && w.layer >= 0
            && dive_capture::is_password_manager_window(
                bundle_id,
                Some(&w.owner_name),
                Some(&w.title),
            )
    })
}

/// Returns indices of windows to exclude from full-display `SCContentFilter` captures:
/// MateDive's own windows (when `exclude_own` is true) AND every password-manager or
/// system credential window (always excluded regardless of `exclude_own`).
pub fn select_fullscreen_excluded_window_indices(
    windows: &[WindowExclusionEntry<'_>],
    own_pid: u32,
    exclude_own: bool,
) -> Vec<usize> {
    windows
        .iter()
        .enumerate()
        .filter_map(|(idx, w)| {
            let is_own = exclude_own && w.pid > 0 && w.pid as u32 == own_pid;
            let is_vault =
                dive_capture::is_password_manager_window(w.bundle_id, w.app_name, w.title);
            (is_own || is_vault).then_some(idx)
        })
        .collect()
}

/// Computes a display-clipped, padded union bounding box of a target app's layer-0 windows
/// (matching Freefall's `CaptureSource.cropRegion`). Returns `None` if no valid window
/// intersects `display` or the resulting region is smaller than 64×64 pt.
pub fn compute_target_crop_region(
    window_bounds: &[Rect],
    display: &DisplayGeometry,
    pad_pt: f64,
) -> Option<DisplayGeometry> {
    if !display.origin.x.is_finite()
        || !display.origin.y.is_finite()
        || !display.width_pt.is_finite()
        || !display.height_pt.is_finite()
        || display.width_pt <= 0.0
        || display.height_pt <= 0.0
    {
        return None;
    }
    let dx0 = display.origin.x;
    let dy0 = display.origin.y;
    let dx1 = dx0 + display.width_pt;
    let dy1 = dy0 + display.height_pt;

    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for r in window_bounds {
        if !r.x.is_finite()
            || !r.y.is_finite()
            || !r.w.is_finite()
            || !r.h.is_finite()
            || r.w <= 0.0
            || r.h <= 0.0
        {
            continue;
        }
        let rx0 = r.x.max(dx0);
        let ry0 = r.y.max(dy0);
        let rx1 = (r.x + r.w).min(dx1);
        let ry1 = (r.y + r.h).min(dy1);
        if rx1 > rx0 && ry1 > ry0 {
            min_x = min_x.min(rx0);
            min_y = min_y.min(ry0);
            max_x = max_x.max(rx1);
            max_y = max_y.max(ry1);
        }
    }
    if !min_x.is_finite() || !min_y.is_finite() {
        return None;
    }
    let pad = if pad_pt.is_finite() { pad_pt.max(0.0) } else { 0.0 };
    let x0 = (min_x - pad).floor().clamp(dx0, dx1);
    let y0 = (min_y - pad).floor().clamp(dy0, dy1);
    let x1 = (max_x + pad).ceil().clamp(dx0, dx1);
    let y1 = (max_y + pad).ceil().clamp(dy0, dy1);
    let w = (x1 - x0).max(0.0);
    let h = (y1 - y0).max(0.0);
    if w < 64.0 || h < 64.0 {
        return None;
    }
    Some(DisplayGeometry {
        id: display.id,
        width_pt: w,
        height_pt: h,
        scale: display.scale,
        origin: Point::new(x0, y0),
    })
}

/// Computes GPU capture target dimensions scaled proportionally so `max(w, h) <= max_edge`
/// without upscaling past logical point size.
pub fn scaled_capture_dims(width_pt: f64, height_pt: f64, max_edge: u32) -> (usize, usize) {
    if !width_pt.is_finite() || !height_pt.is_finite() || width_pt <= 0.0 || height_pt <= 0.0 {
        return (1, 1);
    }
    let long = width_pt.max(height_pt);
    let max_f = f64::from(max_edge.max(1));
    let scale = if long > max_f { max_f / long } else { 1.0 };
    let w = (width_pt * scale).round().clamp(1.0, max_f) as usize;
    let h = (height_pt * scale).round().clamp(1.0, max_f) as usize;
    (w, h)
}

#[cfg(target_os = "macos")]
fn all_layer0_window_bounds_from(wins: &[crate::windows::WindowInfo], pid: u32) -> Vec<Rect> {
    wins.iter()
        .filter(|w| {
            w.layer == 0
                && w.pid == pid
                && w.bounds.x.is_finite()
                && w.bounds.y.is_finite()
                && w.bounds.w.is_finite()
                && w.bounds.h.is_finite()
                && w.bounds.w > 0.0
                && w.bounds.h > 0.0
        })
        .map(|w| w.bounds)
        .collect()
}

#[cfg(target_os = "macos")]
fn best_layer0_window_bounds_from(wins: &[crate::windows::WindowInfo], pid: u32) -> Option<Rect> {
    wins.iter()
        .filter(|w| {
            w.layer == 0
                && w.pid == pid
                && w.bounds.x.is_finite()
                && w.bounds.y.is_finite()
                && w.bounds.w.is_finite()
                && w.bounds.h.is_finite()
                && w.bounds.w > 0.0
                && w.bounds.h > 0.0
        })
        .max_by(|a, b| {
            a.bounds.area().partial_cmp(&b.bounds.area()).unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|w| w.bounds)
}

#[cfg(target_os = "macos")]
fn same_geom(a: &DisplayGeometry, b: &DisplayGeometry) -> bool {
    same_geom_tol(a, b, 0.5)
}

#[cfg(target_os = "macos")]
fn same_geom_tol(a: &DisplayGeometry, b: &DisplayGeometry, tol: f64) -> bool {
    a.id == b.id
        && (a.origin.x - b.origin.x).abs() <= tol
        && (a.origin.y - b.origin.y).abs() <= tol
        && (a.width_pt - b.width_pt).abs() <= tol
        && (a.height_pt - b.height_pt).abs() <= tol
}

#[cfg(target_os = "macos")]
fn same_scope(a: CaptureScope, b: CaptureScope) -> bool {
    match (a, b) {
        (CaptureScope::FullScreen, CaptureScope::FullScreen) => true,
        (CaptureScope::Private(x), CaptureScope::Private(y)) => {
            x.pid == y.pid && x.start_time_us == y.start_time_us
        }
        _ => false,
    }
}

/// Nearest-neighbor BGRA downscaler capping the long edge at `max_edge` with checked arithmetic.
pub fn downscale_bgra(src: &[u8], src_w: u32, src_h: u32, max_edge: u32) -> (Vec<u8>, u32, u32) {
    if src_w == 0 || src_h == 0 || max_edge == 0 {
        return (Vec::new(), 0, 0);
    }
    let long = src_w.max(src_h);
    if long <= max_edge {
        let Some(needed) =
            (src_w as usize).checked_mul(src_h as usize).and_then(|n| n.checked_mul(4))
        else {
            return (Vec::new(), 0, 0);
        };
        if src.len() < needed {
            return (Vec::new(), 0, 0);
        }
        return (src[..needed].to_vec(), src_w, src_h);
    }
    let scale = max_edge as f64 / long as f64;
    let dst_w = ((src_w as f64 * scale).round() as u32).clamp(1, max_edge);
    let dst_h = ((src_h as f64 * scale).round() as u32).clamp(1, max_edge);
    let Some(dst_len) = (dst_w as usize).checked_mul(dst_h as usize).and_then(|n| n.checked_mul(4))
    else {
        return (Vec::new(), 0, 0);
    };
    let mut dst = vec![0u8; dst_len];
    for y in 0..dst_h {
        let sy = ((y as u64 * src_h as u64) / dst_h as u64).min(src_h as u64 - 1) as usize;
        for x in 0..dst_w {
            let sx = ((x as u64 * src_w as u64) / dst_w as u64).min(src_w as u64 - 1) as usize;
            let si = (sy * src_w as usize + sx) * 4;
            let di = (y as usize * dst_w as usize + x as usize) * 4;
            if si + 3 < src.len() {
                dst[di..di + 4].copy_from_slice(&src[si..si + 4]);
            }
        }
    }
    (dst, dst_w, dst_h)
}

/// Converts BGRA8 pixels to tightly packed RGB8 bytes for JPEG encoding.
pub fn bgra_to_rgb(bgra: &[u8]) -> Vec<u8> {
    let px = bgra.len() / 4;
    let mut rgb = Vec::with_capacity(px * 3);
    for c in bgra.as_chunks::<4>().0 {
        rgb.push(c[2]);
        rgb.push(c[1]);
        rgb.push(c[0]);
    }
    rgb
}

#[cfg(target_os = "macos")]
#[derive(Clone)]
struct CachedMacJpeg {
    width: u32,
    height: u32,
    display_key: Option<(u32, u64, u64, u64, u64, u64)>,
    masks: Vec<Rect>,
    bgra: Vec<u8>,
    jpeg: bytes::Bytes,
}

/// Native macOS ScreenCaptureKit capture backend with persistent `SCStream`, quiet-stream
/// `SCScreenshotManager` watchdog, GPU downscaling, Retina mapping, change gate, static-frame
/// JPEG reuse, PID-reuse binding check, explicit 32-bit BGRA config, and in-place password masking.
pub struct MacCapture {
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    seq: Mutex<u64>,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    gate: Mutex<ChangeGate>,
    frame_guard: Mutex<dive_vision::FrameGuard>,
    secure_rects: Arc<Mutex<Vec<Rect>>>,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    max_edge: u32,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    quality: u8,
    watchdog_hits: AtomicU64,
    exclude_own_windows: AtomicBool,
    #[cfg(target_os = "macos")]
    active_stream: Mutex<Option<stream::ActiveStream>>,
    #[cfg(target_os = "macos")]
    stream_start_lock: Mutex<()>,
    #[cfg(target_os = "macos")]
    stream_retry_after: Mutex<Option<Instant>>,
    #[cfg(target_os = "macos")]
    last_consumed_stream_id: AtomicU64,
    #[cfg(target_os = "macos")]
    last_vault_window_ids: Mutex<Vec<u32>>,
    #[cfg(target_os = "macos")]
    last_jpeg: Mutex<Option<CachedMacJpeg>>,
}

impl MacCapture {
    pub fn new(secure_rects: Arc<Mutex<Vec<Rect>>>) -> Self {
        Self {
            seq: Mutex::new(0),
            gate: Mutex::new(ChangeGate::default()),
            frame_guard: Mutex::new(dive_vision::FrameGuard::default()),
            secure_rects,
            max_edge: DEFAULT_MAX_EDGE,
            quality: DEFAULT_JPEG_QUALITY,
            watchdog_hits: AtomicU64::new(0),
            exclude_own_windows: AtomicBool::new(true),
            #[cfg(target_os = "macos")]
            active_stream: Mutex::new(None),
            #[cfg(target_os = "macos")]
            stream_start_lock: Mutex::new(()),
            #[cfg(target_os = "macos")]
            stream_retry_after: Mutex::new(None),
            #[cfg(target_os = "macos")]
            last_consumed_stream_id: AtomicU64::new(0),
            #[cfg(target_os = "macos")]
            last_vault_window_ids: Mutex::new(Vec::new()),
            #[cfg(target_os = "macos")]
            last_jpeg: Mutex::new(None),
        }
    }

    pub fn watchdog_hits(&self) -> u64 {
        self.watchdog_hits.load(Ordering::Relaxed)
    }

    pub fn stop_stream(&self) {
        #[cfg(target_os = "macos")]
        {
            // Pop outside the mutex so stopCaptureWithCompletionHandler never runs under lock.
            let old = self.active_stream.lock().take();
            drop(old);
            *self.stream_retry_after.lock() = None;
            self.last_consumed_stream_id.store(0, Ordering::SeqCst);
            *self.last_jpeg.lock() = None;
        }
    }

    pub fn reset_frame_guard(&self) {
        self.stop_stream();
        *self.frame_guard.lock() = dive_vision::FrameGuard::default();
    }

    pub fn set_secure_rects(&self, rects: Vec<Rect>) {
        *self.secure_rects.lock() = rects;
    }

    pub fn set_exclude_own_windows(&self, exclude: bool) {
        self.exclude_own_windows.store(exclude, Ordering::SeqCst);
        self.stop_stream();
    }

    pub fn exclude_own_windows(&self) -> bool {
        self.exclude_own_windows.load(Ordering::SeqCst)
    }

    #[cfg(target_os = "macos")]
    fn grab_via_stream_or_watchdog(
        &self,
        scope: CaptureScope,
        wins_before: &[crate::windows::WindowInfo],
        vault_ids_before: &[u32],
        grab_started: Instant,
    ) -> Result<(Vec<u8>, u32, u32, Option<DisplayGeometry>), String> {
        let displays = self.displays();
        let exclude_own = self.exclude_own_windows.load(Ordering::SeqCst);
        let desired_display = match scope {
            CaptureScope::FullScreen => displays.first().cloned(),
            CaptureScope::Private(binding) => {
                best_layer0_window_bounds_from(wins_before, binding.pid)
                    .and_then(|bounds| select_display_for_bounds(&displays, bounds))
                    .or_else(|| displays.first().cloned())
            }
        };
        let desired_area = match (scope, desired_display.as_ref()) {
            (CaptureScope::Private(binding), Some(disp)) => compute_target_crop_region(
                &all_layer0_window_bounds_from(wins_before, binding.pid),
                disp,
                8.0,
            )
            .or_else(|| Some(disp.clone())),
            (_, d) => d.cloned(),
        };
        // Keep Private crop tolerance strictly below FrameGuard's 6px padding.
        let area_tol = if matches!(scope, CaptureScope::Private(_)) { 4.0 } else { 0.5 };

        let vault_changed = {
            let mut prev = self.last_vault_window_ids.lock();
            if *prev != vault_ids_before {
                *prev = vault_ids_before.to_vec();
                true
            } else {
                false
            }
        };

        let mut reuse_shared: Option<Arc<stream::StreamShared>> = None;
        let mut stale_to_drop: Option<stream::ActiveStream> = None;
        {
            let mut guard = self.active_stream.lock();
            if let Some(active) = guard.as_ref() {
                let geom_ok = desired_area
                    .as_ref()
                    .is_none_or(|d| same_geom_tol(&active.display_geom, d, area_tol));
                let vault_ok = active.vault_window_ids == vault_ids_before;
                let matches = same_scope(active.scope, scope) && geom_ok && vault_ok;
                if matches && !active.shared.stopped.load(Ordering::SeqCst) {
                    reuse_shared = Some(active.shared.clone());
                } else {
                    stale_to_drop = guard.take();
                }
            }
        }
        if stale_to_drop.is_some() {
            drop(stale_to_drop);
            self.last_consumed_stream_id.store(0, Ordering::SeqCst);
        }

        let mut newly_started = false;
        let shared_opt = if let Some(s) = reuse_shared {
            Some(s)
        } else {
            let in_backoff =
                self.stream_retry_after.lock().is_some_and(|until| Instant::now() < until);
            if in_backoff {
                None
            } else {
                let _start_guard = self.stream_start_lock.lock();
                // Re-check under start lock in case another caller just started a matching stream.
                let existing = {
                    let guard = self.active_stream.lock();
                    guard.as_ref().and_then(|active| {
                        let geom_ok = desired_area
                            .as_ref()
                            .is_none_or(|d| same_geom_tol(&active.display_geom, d, area_tol));
                        let vault_ok = active.vault_window_ids == vault_ids_before;
                        if same_scope(active.scope, scope)
                            && geom_ok
                            && vault_ok
                            && !active.shared.stopped.load(Ordering::SeqCst)
                        {
                            Some(active.shared.clone())
                        } else {
                            None
                        }
                    })
                };
                if let Some(s) = existing {
                    Some(s)
                } else {
                    match stream::start_stream(
                        scope,
                        desired_display.as_ref().map(|d| d.id),
                        wins_before,
                        self.max_edge,
                        exclude_own,
                        vault_ids_before.to_vec(),
                    ) {
                        Ok(active) => {
                            let s = active.shared.clone();
                            let prev = {
                                let mut guard = self.active_stream.lock();
                                self.last_consumed_stream_id.store(0, Ordering::SeqCst);
                                guard.replace(active)
                            };
                            drop(prev);
                            *self.stream_retry_after.lock() = None;
                            newly_started = true;
                            Some(s)
                        }
                        Err(_) => {
                            *self.stream_retry_after.lock() =
                                Some(Instant::now() + STREAM_RETRY_BACKOFF);
                            None
                        }
                    }
                }
            }
        };

        if let Some(shared) = shared_opt {
            let last_seen = self.last_consumed_stream_id.load(Ordering::SeqCst);
            let wait_budget = if newly_started || last_seen == 0 {
                FIRST_FRAME_WAIT
            } else {
                EXISTING_STREAM_WAIT
            };
            let deadline = Instant::now() + wait_budget;
            {
                let mut latest = shared.latest.lock();
                while latest
                    .as_ref()
                    .is_none_or(|f| f.frame_id <= last_seen || f.received_at < grab_started)
                    && !shared.stopped.load(Ordering::SeqCst)
                {
                    let now = Instant::now();
                    if now >= deadline {
                        break;
                    }
                    let _ = shared.cond.wait_for(&mut latest, deadline - now);
                }
            }
            let now = Instant::now();
            let errored = shared.stopped.load(Ordering::SeqCst);
            let last_cb = *shared.last_callback.lock();
            let latest_frame = shared.latest.lock().clone();
            let latest_at = latest_frame.as_ref().map(|f| f.received_at);
            let healthy =
                !should_use_watchdog(last_cb, latest_at, errored, now, QUIET_STREAM_THRESHOLD);
            let can_reuse = latest_frame.as_ref().is_some_and(|f| {
                should_reuse_live_stream_frame(
                    f.frame_id,
                    last_seen,
                    f.received_at,
                    grab_started,
                    now,
                    vault_changed,
                    healthy,
                    STREAM_FRESH_REUSE_MAX_AGE,
                )
            });
            if can_reuse && let Some(frame) = latest_frame {
                if let CaptureScope::Private(binding) = scope
                    && MacProcessProbe.start_time_us(binding.pid) != Some(binding.start_time_us)
                {
                    self.stop_stream();
                    return Err("target process exited or PID was reused".to_string());
                }
                self.last_consumed_stream_id.store(frame.frame_id, Ordering::SeqCst);
                let disp = frame.display.clone();
                let (fw, fh) = (frame.width, frame.height);
                let bgra = match Arc::try_unwrap(frame) {
                    Ok(owned) => owned.bgra,
                    Err(shared_arc) => shared_arc.bgra.clone(),
                };
                return Ok((bgra, fw, fh, Some(disp)));
            }
            if errored {
                let old = self.active_stream.lock().take();
                drop(old);
            }
        }

        // Quiet stream, unchanged/stale pre-action frame, startup timeout, or stream error:
        // fall back to a fresh SCScreenshotManager snapshot (never reuse stale pixels).
        self.watchdog_hits.fetch_add(1, Ordering::Relaxed);
        capture_sck_bgra(scope, wins_before, self.max_edge, exclude_own)
    }
}

impl CaptureBackend for MacCapture {
    fn displays(&self) -> Vec<DisplayGeometry> {
        #[cfg(target_os = "macos")]
        {
            crate::window::all_screen_frames()
        }
        #[cfg(not(target_os = "macos"))]
        {
            Vec::new()
        }
    }

    fn reset_frame_guard(&self) {
        self.reset_frame_guard();
    }

    fn wait_for_change_after(
        &self,
        scope: CaptureScope,
        since: Instant,
        max_wait: Duration,
    ) -> bool {
        if max_wait.is_zero() {
            return false;
        }
        #[cfg(target_os = "macos")]
        {
            let capped_wait = max_wait.min(MAX_WAIT_FOR_CHANGE);
            let shared_opt = {
                let guard = self.active_stream.lock();
                guard.as_ref().and_then(|active| {
                    if same_scope(active.scope, scope)
                        && !active.shared.stopped.load(Ordering::SeqCst)
                    {
                        Some(active.shared.clone())
                    } else {
                        None
                    }
                })
            };
            let Some(shared) = shared_opt else {
                std::thread::sleep(capped_wait);
                return false;
            };
            let deadline = Instant::now() + capped_wait;
            let mut latest = shared.latest.lock();
            loop {
                if latest.as_ref().is_some_and(|f| f.received_at > since) {
                    return true;
                }
                if shared.stopped.load(Ordering::SeqCst) {
                    return false;
                }
                let now = Instant::now();
                if now >= deadline {
                    return false;
                }
                let _ = shared.cond.wait_for(&mut latest, deadline - now);
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (scope, since);
            std::thread::sleep(max_wait);
            false
        }
    }

    fn grab(&self, scope: CaptureScope) -> Result<Frame, String> {
        if crate::window::is_screen_locked() {
            return Err("screen is locked; refusing capture".to_string());
        }
        if !check_permissions().screen_recording {
            return Err("screen recording permission required".to_string());
        }
        #[cfg(target_os = "macos")]
        let (wins_before, vault_ids_before, vault_before) =
            crate::windows::capture_window_snapshot(std::process::id());
        if let CaptureScope::Private(binding) = scope {
            let live = MacProcessProbe.start_time_us(binding.pid);
            if live != Some(binding.start_time_us) {
                self.stop_stream();
                return Err("target process exited or PID was reused".to_string());
            }
            let bundle_id = crate::process::bundle_id_for_pid(binding.pid);
            #[cfg(target_os = "macos")]
            let wins_ref = &wins_before;
            #[cfg(not(target_os = "macos"))]
            let wins_owned = crate::windows::list_onscreen_windows();
            #[cfg(not(target_os = "macos"))]
            let wins_ref = &wins_owned;
            if is_private_target_password_manager(bundle_id.as_deref(), binding.pid, wins_ref) {
                self.stop_stream();
                return Err("refusing to capture password manager window in Private scope".into());
            }
        }

        #[cfg(target_os = "macos")]
        {
            let own_pid = std::process::id();
            let grab_started = Instant::now();
            let (raw_bgra, raw_w, raw_h, display) = self.grab_via_stream_or_watchdog(
                scope,
                &wins_before,
                &vault_ids_before,
                grab_started,
            )?;
            let (wins_after, _, vault_after) = crate::windows::capture_window_snapshot(own_pid);
            let exact_needed =
                (raw_w as usize).checked_mul(raw_h as usize).and_then(|n| n.checked_mul(4));
            let (mut bgra, w, h) =
                if raw_w.max(raw_h) <= self.max_edge && exact_needed == Some(raw_bgra.len()) {
                    (raw_bgra, raw_w, raw_h)
                } else {
                    downscale_bgra(&raw_bgra, raw_w, raw_h, self.max_edge)
                };
            if w == 0 || h == 0 || w > u16::MAX as u32 || h > u16::MAX as u32 {
                return Err("captured frame dimensions invalid".to_string());
            }

            let mut all_masks = self.secure_rects.lock().clone();
            all_masks.extend(vault_before);
            all_masks.extend(vault_after);
            let shot_masks = if !all_masks.is_empty() {
                let Some(disp) = &display else {
                    return Err(
                        "cannot mask sensitive regions without display geometry".to_string()
                    );
                };
                let Some(mapping) = dive_protocol::Mapping::new(disp.clone(), w, h) else {
                    return Err("cannot mask sensitive regions without valid mapping".to_string());
                };
                let shot_rects: Vec<Rect> =
                    all_masks.into_iter().map(|r| mapping.rect_to_shot(r)).collect();
                mask_rects_bgra(&mut bgra, w, h, &shot_rects);
                shot_rects
            } else {
                Vec::new()
            };

            // Fail-closed privacy guard in Private scope: validate each individual layer-0
            // window rect (NOT a union box!) before updating ChangeGate or encoding JPEG.
            if let CaptureScope::Private(binding) = scope {
                let allowed_shot: Vec<Rect> = match display.as_ref() {
                    Some(disp) => match dive_protocol::Mapping::new(disp.clone(), w, h) {
                        Some(m) => wins_after
                            .iter()
                            .filter(|win| win.layer == 0 && win.pid == binding.pid)
                            .filter(|win| {
                                win.bounds.x.is_finite()
                                    && win.bounds.y.is_finite()
                                    && win.bounds.w.is_finite()
                                    && win.bounds.h.is_finite()
                                    && win.bounds.w > 0.0
                                    && win.bounds.h > 0.0
                            })
                            .map(|win| m.rect_to_shot(win.bounds))
                            .collect(),
                        None => Vec::new(),
                    },
                    None => Vec::new(),
                };
                self.frame_guard
                    .lock()
                    .check_bgra(&bgra, w, h, &allowed_shot)
                    .map_err(|r| format!("private capture FrameGuard tripped: {r}"))?;
            }

            let changed_rect = self.gate.lock().check_bgra(&bgra, w, h);
            let display_key = display.as_ref().map(|d| {
                (
                    d.id,
                    d.origin.x.to_bits(),
                    d.origin.y.to_bits(),
                    d.width_pt.to_bits(),
                    d.height_pt.to_bits(),
                    d.scale.to_bits(),
                )
            });
            let jpeg = {
                let mut cache = self.last_jpeg.lock();
                // Require an EXACT byte-for-byte BGRA match (not just lossy 256×160 luma ChangeGate)
                // so `recheck_frame_drift` can never miss a subtle or isoluminant UI mutation.
                if changed_rect.is_none()
                    && let Some(prev) = cache.as_ref()
                    && prev.width == w
                    && prev.height == h
                    && prev.display_key == display_key
                    && prev.masks == shot_masks
                    && prev.bgra == bgra
                {
                    prev.jpeg.clone()
                } else {
                    let encoded = encode_bgra_jpeg(&bgra, w as u16, h as u16, self.quality)?;
                    *cache = Some(CachedMacJpeg {
                        width: w,
                        height: h,
                        display_key,
                        masks: shot_masks,
                        bgra,
                        jpeg: encoded.clone(),
                    });
                    encoded
                }
            };

            let mut seq = self.seq.lock();
            *seq += 1;
            Ok(Frame {
                seq: *seq,
                width: w,
                height: h,
                captured_at: Instant::now(),
                display,
                changed: changed_rect.is_some(),
                changed_rect,
                jpeg,
            })
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = Duration::from_secs(1);
            Err("macOS capture unavailable on this OS".to_string())
        }
    }
}

#[cfg(target_os = "macos")]
mod stream {
    use super::*;
    use block2::RcBlock;
    use dispatch2::{DispatchQueue, DispatchQueueAttr, DispatchRetained};
    use objc2::rc::Retained;
    use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{AnyThread, DefinedClass, define_class, msg_send};
    use objc2_core_graphics::CGDisplayBounds;
    use objc2_foundation::{NSArray, NSError};
    use objc2_screen_capture_kit::{
        SCContentFilter, SCShareableContent, SCStream, SCStreamConfiguration, SCStreamDelegate,
        SCStreamOutput, SCStreamOutputType,
    };
    use std::ffi::c_void;
    use std::ptr::NonNull;
    use std::sync::mpsc;

    const BGRA_FOURCC: u32 = 0x4247_5241;
    const CV_LOCK_READ_ONLY: u64 = 1;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CmTime {
        value: i64,
        timescale: i32,
        flags: u32,
        epoch: i64,
    }

    unsafe impl objc2::encode::Encode for CmTime {
        const ENCODING: objc2::encode::Encoding = objc2::encode::Encoding::Struct(
            "?",
            &[i64::ENCODING, i32::ENCODING, u32::ENCODING, i64::ENCODING],
        );
    }

    #[link(name = "CoreMedia", kind = "framework")]
    unsafe extern "C" {
        fn CMSampleBufferIsValid(sbuf: *const c_void) -> bool;
        fn CMSampleBufferGetImageBuffer(sbuf: *const c_void) -> *mut c_void;
    }

    #[link(name = "CoreVideo", kind = "framework")]
    unsafe extern "C" {
        fn CVPixelBufferGetPixelFormatType(pixel_buffer: *mut c_void) -> u32;
        fn CVPixelBufferLockBaseAddress(pixel_buffer: *mut c_void, lock_flags: u64) -> i32;
        fn CVPixelBufferUnlockBaseAddress(pixel_buffer: *mut c_void, unlock_flags: u64) -> i32;
        fn CVPixelBufferGetWidth(pixel_buffer: *mut c_void) -> usize;
        fn CVPixelBufferGetHeight(pixel_buffer: *mut c_void) -> usize;
        fn CVPixelBufferGetBytesPerRow(pixel_buffer: *mut c_void) -> usize;
        fn CVPixelBufferGetBaseAddress(pixel_buffer: *mut c_void) -> *mut c_void;
    }

    struct PixelBufferLock(*mut c_void);
    impl PixelBufferLock {
        fn acquire(pb: *mut c_void) -> Option<Self> {
            let status = unsafe { CVPixelBufferLockBaseAddress(pb, CV_LOCK_READ_ONLY) };
            if status == 0 { Some(Self(pb)) } else { None }
        }
    }
    impl Drop for PixelBufferLock {
        fn drop(&mut self) {
            let _ = unsafe { CVPixelBufferUnlockBaseAddress(self.0, CV_LOCK_READ_ONLY) };
        }
    }

    #[derive(Clone)]
    pub(super) struct RawStreamFrame {
        pub frame_id: u64,
        pub bgra: Vec<u8>,
        pub width: u32,
        pub height: u32,
        pub display: DisplayGeometry,
        pub received_at: Instant,
    }

    pub(super) struct StreamShared {
        pub latest: Mutex<Option<Arc<RawStreamFrame>>>,
        pub last_callback: Mutex<Option<Instant>>,
        pub stopped: AtomicBool,
        pub last_error: Mutex<Option<String>>,
        pub cond: Condvar,
        next_frame_id: AtomicU64,
        display_geom: Mutex<DisplayGeometry>,
    }

    pub(super) struct StreamDelegateIvars {
        shared: Arc<StreamShared>,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "MateDiveStreamDelegate"]
        #[ivars = StreamDelegateIvars]
        pub(super) struct StreamDelegate;

        unsafe impl NSObjectProtocol for StreamDelegate {}
        unsafe impl SCStreamOutput for StreamDelegate {}
        unsafe impl SCStreamDelegate for StreamDelegate {}

        impl StreamDelegate {
            #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
            unsafe fn did_output_sample_buffer(
                &self,
                _stream: &SCStream,
                sample_buffer: *const c_void,
                output_type: SCStreamOutputType,
            ) {
                let shared = &self.ivars().shared;
                if output_type != SCStreamOutputType::Screen
                    || shared.stopped.load(Ordering::SeqCst)
                {
                    return;
                }
                let now = Instant::now();
                *shared.last_callback.lock() = Some(now);
                if sample_buffer.is_null() {
                    return;
                }
                let valid = unsafe { CMSampleBufferIsValid(sample_buffer) };
                if !valid {
                    return;
                }
                let pb = unsafe { CMSampleBufferGetImageBuffer(sample_buffer) };
                if pb.is_null() {
                    return;
                }
                if unsafe { CVPixelBufferGetPixelFormatType(pb) } != BGRA_FOURCC {
                    return;
                }
                let Some(_lock) = PixelBufferLock::acquire(pb) else {
                    return;
                };
                let w_usize = unsafe { CVPixelBufferGetWidth(pb) };
                let h_usize = unsafe { CVPixelBufferGetHeight(pb) };
                let (Ok(w), Ok(h)) = (u32::try_from(w_usize), u32::try_from(h_usize)) else {
                    return;
                };
                if w == 0 || h == 0 || w > MAX_CAPTURE_DIM || h > MAX_CAPTURE_DIM {
                    return;
                }
                let bpr = unsafe { CVPixelBufferGetBytesPerRow(pb) };
                let Some(row_bytes) = w_usize.checked_mul(4) else {
                    return;
                };
                if bpr < row_bytes {
                    return;
                }
                let Some(total_bytes) = row_bytes.checked_mul(h_usize) else {
                    return;
                };
                let base = unsafe { CVPixelBufferGetBaseAddress(pb) } as *const u8;
                if base.is_null() {
                    return;
                }
                // Compute exact readable extent ending at the last row's pixels (no trailing pad read).
                let Some(src_len) =
                    (h_usize - 1).checked_mul(bpr).and_then(|v| v.checked_add(row_bytes))
                else {
                    return;
                };
                let slice = unsafe { std::slice::from_raw_parts(base, src_len) };
                let mut bgra = Vec::with_capacity(total_bytes);
                for y in 0..h_usize {
                    let s0 = y * bpr;
                    bgra.extend_from_slice(&slice[s0..s0 + row_bytes]);
                }
                drop(_lock);

                let mut geom = shared.display_geom.lock().clone();
                if geom.width_pt > 0.0 {
                    geom.scale = w as f64 / geom.width_pt;
                }
                let frame_id = shared.next_frame_id.fetch_add(1, Ordering::SeqCst) + 1;
                *shared.latest.lock() = Some(Arc::new(RawStreamFrame {
                    frame_id,
                    bgra,
                    width: w,
                    height: h,
                    display: geom,
                    received_at: now,
                }));
                shared.cond.notify_all();
            }

            #[unsafe(method(stream:didStopWithError:))]
            unsafe fn did_stop_with_error(&self, _stream: &SCStream, error: *const NSError) {
                let shared = &self.ivars().shared;
                if !error.is_null() {
                    let msg = unsafe { &*error }.localizedDescription().to_string();
                    *shared.last_error.lock() = Some(msg);
                }
                shared.stopped.store(true, Ordering::SeqCst);
                shared.cond.notify_all();
            }
        }
    );

    impl StreamDelegate {
        fn new(shared: Arc<StreamShared>) -> Retained<Self> {
            let this = Self::alloc().set_ivars(StreamDelegateIvars { shared });
            unsafe { msg_send![super(this), init] }
        }
    }

    pub(super) struct ActiveStream {
        pub scope: CaptureScope,
        pub display_geom: DisplayGeometry,
        pub vault_window_ids: Vec<u32>,
        pub shared: Arc<StreamShared>,
        stream: Retained<SCStream>,
        _delegate: Retained<StreamDelegate>,
        _queue: DispatchRetained<DispatchQueue>,
    }

    // SAFETY: `SCStream`, `StreamDelegate` (Arc<StreamShared>), and `DispatchQueue` are only
    // mutated behind `MacCapture::active_stream` and dropped via ObjC stopCapture.
    unsafe impl Send for ActiveStream {}

    impl Drop for ActiveStream {
        fn drop(&mut self) {
            self.shared.stopped.store(true, Ordering::SeqCst);
            self.shared.cond.notify_all();
            let proto_output = ProtocolObject::from_ref(&*self._delegate);
            unsafe {
                let _ = self
                    .stream
                    .removeStreamOutput_type_error(proto_output, SCStreamOutputType::Screen);
                self.stream.stopCaptureWithCompletionHandler(None);
            }
        }
    }

    pub(super) fn start_stream(
        scope: CaptureScope,
        preferred_display_id: Option<u32>,
        wins_before: &[crate::windows::WindowInfo],
        max_edge: u32,
        exclude_own: bool,
        vault_window_ids: Vec<u32>,
    ) -> Result<ActiveStream, String> {
        let (tx_content, rx_content) =
            mpsc::channel::<Result<Retained<SCShareableContent>, String>>();
        let content_cb =
            RcBlock::new(move |content: *mut SCShareableContent, err: *mut NSError| {
                let res = if !err.is_null() {
                    let msg = unsafe { &*err }.localizedDescription().to_string();
                    Err(format!("SCShareableContent failed: {msg}"))
                } else if let Some(ptr) = NonNull::new(content) {
                    unsafe { Retained::retain(ptr.as_ptr()) }
                        .ok_or_else(|| "failed to retain SCShareableContent".to_string())
                } else {
                    Err("SCShareableContent returned null".to_string())
                };
                let _ = tx_content.send(res);
            });
        unsafe {
            SCShareableContent::getShareableContentWithCompletionHandler(&content_cb);
        }
        let content = rx_content
            .recv_timeout(Duration::from_secs(3))
            .map_err(|_| "SCShareableContent timed out".to_string())??;

        let displays = unsafe { content.displays() };
        let mut selected = None;
        if let Some(target_id) = preferred_display_id {
            for i in 0..displays.count() {
                let d = displays.objectAtIndex(i);
                if unsafe { d.displayID() } == target_id {
                    selected = Some(d);
                    break;
                }
            }
        }
        let display =
            selected.or_else(|| displays.firstObject()).ok_or("no shareable display found")?;
        let disp_id = unsafe { display.displayID() };
        let disp_frame = CGDisplayBounds(disp_id);
        let disp_geom = DisplayGeometry {
            id: disp_id,
            width_pt: disp_frame.size.width,
            height_pt: disp_frame.size.height,
            scale: 1.0,
            origin: Point::new(disp_frame.origin.x, disp_frame.origin.y),
        };

        let mut output_geom = disp_geom.clone();
        let mut source_rect_rel: Option<objc2_core_foundation::CGRect> = None;
        let filter = match scope {
            CaptureScope::FullScreen => {
                let own_pid = std::process::id();
                let wins = unsafe { content.windows() };
                struct OwnedEntry {
                    pid: i32,
                    bundle_id: Option<String>,
                    app_name: Option<String>,
                    title: Option<String>,
                }
                let mut entries: Vec<OwnedEntry> = Vec::with_capacity(wins.count());
                for i in 0..wins.count() {
                    let w = wins.objectAtIndex(i);
                    let app = unsafe { w.owningApplication() };
                    let pid: i32 = app.as_ref().map(|a| unsafe { a.processID() }).unwrap_or(0);
                    let bundle_id =
                        app.as_ref().map(|a| unsafe { a.bundleIdentifier() }.to_string());
                    let app_name = app.as_ref().map(|a| unsafe { a.applicationName() }.to_string());
                    let title = unsafe { w.title() }.map(|s| s.to_string());
                    entries.push(OwnedEntry { pid, bundle_id, app_name, title });
                }
                let refs: Vec<WindowExclusionEntry<'_>> = entries
                    .iter()
                    .map(|e| WindowExclusionEntry {
                        pid: e.pid,
                        bundle_id: e.bundle_id.as_deref(),
                        app_name: e.app_name.as_deref(),
                        title: e.title.as_deref(),
                    })
                    .collect();
                let excluded_idxs =
                    select_fullscreen_excluded_window_indices(&refs, own_pid, exclude_own);
                let excluded_wins: Vec<_> =
                    excluded_idxs.into_iter().map(|i| wins.objectAtIndex(i)).collect();
                let excluded_arr = if excluded_wins.is_empty() {
                    NSArray::new()
                } else {
                    NSArray::from_retained_slice(&excluded_wins)
                };
                unsafe {
                    SCContentFilter::initWithDisplay_excludingWindows(
                        SCContentFilter::alloc(),
                        &display,
                        &excluded_arr,
                    )
                }
            }
            CaptureScope::Private(binding) => {
                // Re-verify process start_time_us after async SCShareableContent wait.
                if MacProcessProbe.start_time_us(binding.pid) != Some(binding.start_time_us) {
                    return Err("target process exited or PID was reused".to_string());
                }
                let pid_i32 = i32::try_from(binding.pid).map_err(|_| "invalid target pid")?;
                let apps = unsafe { content.applications() };
                let mut target_app = None;
                for i in 0..apps.count() {
                    let candidate = apps.objectAtIndex(i);
                    let cpid: i32 = unsafe { candidate.processID() };
                    if cpid == pid_i32 {
                        target_app = Some(candidate);
                        break;
                    }
                }
                let target_app = target_app.ok_or("target app not found in shareable content")?;
                if let Some(area) = compute_target_crop_region(
                    &all_layer0_window_bounds_from(wins_before, binding.pid),
                    &disp_geom,
                    8.0,
                ) && !same_geom(&area, &disp_geom)
                {
                    source_rect_rel = Some(objc2_core_foundation::CGRect::new(
                        objc2_core_foundation::CGPoint::new(
                            area.origin.x - disp_geom.origin.x,
                            area.origin.y - disp_geom.origin.y,
                        ),
                        objc2_core_foundation::CGSize::new(area.width_pt, area.height_pt),
                    ));
                    output_geom = area;
                }
                let include_apps = NSArray::from_retained_slice(&[target_app]);
                let empty_windows = NSArray::new();
                unsafe {
                    SCContentFilter::initWithDisplay_includingApplications_exceptingWindows(
                        SCContentFilter::alloc(),
                        &display,
                        &include_apps,
                        &empty_windows,
                    )
                }
            }
        };

        let cfg = unsafe { SCStreamConfiguration::new() };
        let interval = CmTime { value: 1, timescale: 4, flags: 1, epoch: 0 };
        let (cap_w, cap_h) =
            scaled_capture_dims(output_geom.width_pt, output_geom.height_pt, max_edge);
        unsafe {
            cfg.setWidth(cap_w);
            cfg.setHeight(cap_h);
            if let Some(sr) = source_rect_rel {
                cfg.setSourceRect(sr);
            }
            cfg.setShowsCursor(true);
            cfg.setPixelFormat(BGRA_FOURCC);
            let _: () = msg_send![&cfg, setMinimumFrameInterval: interval];
            let _: () = msg_send![&cfg, setQueueDepth: 3isize];
        }

        let shared = Arc::new(StreamShared {
            latest: Mutex::new(None),
            last_callback: Mutex::new(None),
            stopped: AtomicBool::new(false),
            last_error: Mutex::new(None),
            cond: Condvar::new(),
            next_frame_id: AtomicU64::new(0),
            display_geom: Mutex::new(output_geom.clone()),
        });
        let delegate = StreamDelegate::new(shared.clone());
        let proto_delegate = ProtocolObject::from_ref(&*delegate);
        let proto_output = ProtocolObject::from_ref(&*delegate);
        let stream = unsafe {
            SCStream::initWithFilter_configuration_delegate(
                SCStream::alloc(),
                &filter,
                &cfg,
                Some(proto_delegate),
            )
        };
        let queue = DispatchQueue::new("dev.matedive.capture", DispatchQueueAttr::SERIAL);
        unsafe {
            stream
                .addStreamOutput_type_sampleHandlerQueue_error(
                    proto_output,
                    SCStreamOutputType::Screen,
                    Some(&queue),
                )
                .map_err(|e| format!("addStreamOutput failed: {}", e.localizedDescription()))?;
        }

        let (tx_start, rx_start) = mpsc::channel::<Result<(), String>>();
        let start_cb = RcBlock::new(move |err: *mut NSError| {
            let res = if !err.is_null() {
                let msg = unsafe { &*err }.localizedDescription().to_string();
                Err(format!("SCStream startCapture failed: {msg}"))
            } else {
                Ok(())
            };
            let _ = tx_start.send(res);
        });
        unsafe {
            stream.startCaptureWithCompletionHandler(Some(&start_cb));
        }
        rx_start
            .recv_timeout(Duration::from_secs(3))
            .map_err(|_| "SCStream startCapture timed out".to_string())??;

        if let CaptureScope::Private(binding) = scope
            && MacProcessProbe.start_time_us(binding.pid) != Some(binding.start_time_us)
        {
            shared.stopped.store(true, Ordering::SeqCst);
            shared.cond.notify_all();
            let proto_output = ProtocolObject::from_ref(&*delegate);
            unsafe {
                let _ =
                    stream.removeStreamOutput_type_error(proto_output, SCStreamOutputType::Screen);
                stream.stopCaptureWithCompletionHandler(None);
            }
            return Err("target process exited or PID was reused".to_string());
        }

        Ok(ActiveStream {
            scope,
            display_geom: output_geom,
            vault_window_ids,
            shared,
            stream,
            _delegate: delegate,
            _queue: queue,
        })
    }
}

#[cfg(target_os = "macos")]
fn capture_sck_bgra(
    scope: CaptureScope,
    wins_before: &[crate::windows::WindowInfo],
    max_edge: u32,
    exclude_own: bool,
) -> Result<(Vec<u8>, u32, u32, Option<DisplayGeometry>), String> {
    use block2::RcBlock;
    use objc2::{AnyThread, rc::Retained};
    use objc2_core_graphics::{CGDataProvider, CGDisplayBounds, CGImage};
    use objc2_foundation::{NSArray, NSError};
    use objc2_screen_capture_kit::{
        SCContentFilter, SCScreenshotManager, SCShareableContent, SCStreamConfiguration,
    };
    use std::ptr::NonNull;
    use std::sync::mpsc;

    let (tx_content, rx_content) = mpsc::channel::<Result<Retained<SCShareableContent>, String>>();
    let content_cb = RcBlock::new(move |content: *mut SCShareableContent, err: *mut NSError| {
        let res = if !err.is_null() {
            let msg = unsafe { &*err }.localizedDescription().to_string();
            Err(format!("SCShareableContent failed: {msg}"))
        } else if let Some(ptr) = NonNull::new(content) {
            unsafe { Retained::retain(ptr.as_ptr()) }
                .ok_or_else(|| "failed to retain SCShareableContent".to_string())
        } else {
            Err("SCShareableContent returned null".to_string())
        };
        let _ = tx_content.send(res);
    });
    unsafe {
        SCShareableContent::getShareableContentWithCompletionHandler(&content_cb);
    }
    let content = rx_content
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| "SCShareableContent timed out".to_string())??;

    let displays = unsafe { content.displays() };
    let selected_display = match scope {
        CaptureScope::FullScreen => displays.firstObject(),
        CaptureScope::Private(binding) => {
            let preferred_id =
                best_layer0_window_bounds_from(wins_before, binding.pid).and_then(|bounds| {
                    let mut geoms = Vec::with_capacity(displays.count());
                    for i in 0..displays.count() {
                        let cand = displays.objectAtIndex(i);
                        let id = unsafe { cand.displayID() };
                        let df = CGDisplayBounds(id);
                        geoms.push(DisplayGeometry {
                            id,
                            width_pt: df.size.width,
                            height_pt: df.size.height,
                            scale: 1.0,
                            origin: Point::new(df.origin.x, df.origin.y),
                        });
                    }
                    select_display_for_bounds(&geoms, bounds).map(|g| g.id)
                });
            let mut matched = None;
            if let Some(pid_id) = preferred_id {
                for i in 0..displays.count() {
                    let cand = displays.objectAtIndex(i);
                    if unsafe { cand.displayID() } == pid_id {
                        matched = Some(cand);
                        break;
                    }
                }
            }
            matched.or_else(|| displays.firstObject())
        }
    };
    let display = selected_display.ok_or("no shareable display found")?;
    let disp_id = unsafe { display.displayID() };
    let disp_frame = CGDisplayBounds(disp_id);
    let disp_geom = DisplayGeometry {
        id: disp_id,
        width_pt: disp_frame.size.width,
        height_pt: disp_frame.size.height,
        scale: 1.0,
        origin: Point::new(disp_frame.origin.x, disp_frame.origin.y),
    };

    let mut output_geom = disp_geom.clone();
    let mut source_rect_rel: Option<objc2_core_foundation::CGRect> = None;
    let filter = match scope {
        CaptureScope::FullScreen => {
            let own_pid = std::process::id();
            let wins = unsafe { content.windows() };
            struct OwnedEntry {
                pid: i32,
                bundle_id: Option<String>,
                app_name: Option<String>,
                title: Option<String>,
            }
            let mut entries: Vec<OwnedEntry> = Vec::with_capacity(wins.count());
            for i in 0..wins.count() {
                let w = wins.objectAtIndex(i);
                let app = unsafe { w.owningApplication() };
                let pid: i32 = app.as_ref().map(|a| unsafe { a.processID() }).unwrap_or(0);
                let bundle_id = app.as_ref().map(|a| unsafe { a.bundleIdentifier() }.to_string());
                let app_name = app.as_ref().map(|a| unsafe { a.applicationName() }.to_string());
                let title = unsafe { w.title() }.map(|s| s.to_string());
                entries.push(OwnedEntry { pid, bundle_id, app_name, title });
            }
            let refs: Vec<WindowExclusionEntry<'_>> = entries
                .iter()
                .map(|e| WindowExclusionEntry {
                    pid: e.pid,
                    bundle_id: e.bundle_id.as_deref(),
                    app_name: e.app_name.as_deref(),
                    title: e.title.as_deref(),
                })
                .collect();
            let excluded_idxs =
                select_fullscreen_excluded_window_indices(&refs, own_pid, exclude_own);
            let excluded_wins: Vec<_> =
                excluded_idxs.into_iter().map(|i| wins.objectAtIndex(i)).collect();
            let excluded_arr = if excluded_wins.is_empty() {
                NSArray::new()
            } else {
                NSArray::from_retained_slice(&excluded_wins)
            };
            unsafe {
                SCContentFilter::initWithDisplay_excludingWindows(
                    SCContentFilter::alloc(),
                    &display,
                    &excluded_arr,
                )
            }
        }
        CaptureScope::Private(binding) => {
            // Re-verify process start_time_us after async SCShareableContent wait.
            if MacProcessProbe.start_time_us(binding.pid) != Some(binding.start_time_us) {
                return Err("target process exited or PID was reused".to_string());
            }
            let pid_i32 = i32::try_from(binding.pid).map_err(|_| "invalid target pid")?;
            let apps = unsafe { content.applications() };
            let mut target_app = None;
            for i in 0..apps.count() {
                let candidate = apps.objectAtIndex(i);
                let cpid: i32 = unsafe { candidate.processID() };
                if cpid == pid_i32 {
                    target_app = Some(candidate);
                    break;
                }
            }
            let target_app = target_app.ok_or("target app not found in shareable content")?;
            if let Some(area) = compute_target_crop_region(
                &all_layer0_window_bounds_from(wins_before, binding.pid),
                &disp_geom,
                8.0,
            ) && !same_geom(&area, &disp_geom)
            {
                source_rect_rel = Some(objc2_core_foundation::CGRect::new(
                    objc2_core_foundation::CGPoint::new(
                        area.origin.x - disp_geom.origin.x,
                        area.origin.y - disp_geom.origin.y,
                    ),
                    objc2_core_foundation::CGSize::new(area.width_pt, area.height_pt),
                ));
                output_geom = area;
            }
            let include_apps = NSArray::from_retained_slice(&[target_app]);
            let empty_windows = NSArray::new();
            unsafe {
                SCContentFilter::initWithDisplay_includingApplications_exceptingWindows(
                    SCContentFilter::alloc(),
                    &display,
                    &include_apps,
                    &empty_windows,
                )
            }
        }
    };

    let cfg = unsafe { SCStreamConfiguration::new() };
    let (cap_w, cap_h) = scaled_capture_dims(output_geom.width_pt, output_geom.height_pt, max_edge);
    unsafe {
        cfg.setWidth(cap_w);
        cfg.setHeight(cap_h);
        if let Some(sr) = source_rect_rel {
            cfg.setSourceRect(sr);
        }
        cfg.setShowsCursor(true);
        // Explicitly request 32-bit BGRA pixels (FourCC 'BGRA' = 0x42475241).
        cfg.setPixelFormat(0x4247_5241);
    }

    let (tx_img, rx_img) = mpsc::channel::<Result<Retained<CGImage>, String>>();
    let img_cb = RcBlock::new(move |img: *mut CGImage, err: *mut NSError| {
        let res = if !err.is_null() {
            let msg = unsafe { &*err }.localizedDescription().to_string();
            Err(format!("SCScreenshotManager failed: {msg}"))
        } else if let Some(ptr) = NonNull::new(img) {
            unsafe { Retained::retain(ptr.as_ptr()) }
                .ok_or_else(|| "failed to retain CGImage".to_string())
        } else {
            Err("SCScreenshotManager returned null image".to_string())
        };
        let _ = tx_img.send(res);
    });
    unsafe {
        SCScreenshotManager::captureImageWithFilter_configuration_completionHandler(
            &filter,
            &cfg,
            Some(&img_cb),
        );
    }
    let cg_image = rx_img
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| "SCScreenshotManager timed out".to_string())??;

    let w_usize = CGImage::width(Some(&cg_image));
    let h_usize = CGImage::height(Some(&cg_image));
    let (Ok(w), Ok(h)) = (u32::try_from(w_usize), u32::try_from(h_usize)) else {
        return Err("captured image exceeds u32 dimensions".to_string());
    };
    if w == 0 || h == 0 || w > MAX_CAPTURE_DIM || h > MAX_CAPTURE_DIM {
        return Err("captured image dimensions invalid for JPEG encoding".to_string());
    }
    let bpr = CGImage::bytes_per_row(Some(&cg_image));
    let row_bytes = w_usize.checked_mul(4).ok_or("row overflow")?;
    let total_bytes = row_bytes.checked_mul(h_usize).ok_or("buffer overflow")?;
    if CGImage::bits_per_pixel(Some(&cg_image)) != 32
        || CGImage::bits_per_component(Some(&cg_image)) != 8
    {
        return Err("unexpected CGImage pixel format (expected 32-bit BGRA)".to_string());
    }
    let provider =
        CGImage::data_provider(Some(&cg_image)).ok_or("CGImage missing data provider")?;
    let data = CGDataProvider::data(Some(&provider)).ok_or("CGDataProvider returned empty data")?;
    let ptr = data.byte_ptr();
    let len = data.length().max(0) as usize;
    let slice = if ptr.is_null() { &[] } else { unsafe { std::slice::from_raw_parts(ptr, len) } };
    let mut bgra = Vec::with_capacity(total_bytes);
    for y in 0..h_usize {
        let src_start = y.checked_mul(bpr).ok_or("stride overflow")?;
        let src_end = src_start.checked_add(row_bytes).ok_or("row end overflow")?;
        if src_end > slice.len() {
            return Err("CGImage backing buffer shorter than expected".to_string());
        }
        bgra.extend_from_slice(&slice[src_start..src_end]);
    }
    if let CaptureScope::Private(binding) = scope
        && MacProcessProbe.start_time_us(binding.pid) != Some(binding.start_time_us)
    {
        return Err("target process exited or PID was reused".to_string());
    }
    let scale = if output_geom.width_pt > 0.0 { w as f64 / output_geom.width_pt } else { 1.0 };
    let mut geom = output_geom;
    geom.scale = scale;
    Ok((bgra, w, h, Some(geom)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downscales_bgra_and_converts_to_rgb() {
        let src = [10u8, 20, 30, 255].repeat(400 * 200);
        let (out, w, h) = downscale_bgra(&src, 400, 200, 200);
        assert_eq!((w, h), (200, 100));
        let rgb = bgra_to_rgb(&out);
        assert_eq!(&rgb[0..3], &[30, 20, 10]);
    }

    #[test]
    fn watchdog_triggers_on_quiet_error_or_missing_frame() {
        let now = Instant::now();
        let fresh = now - Duration::from_millis(200);
        let stale = now - Duration::from_millis(1500);
        assert!(!should_use_watchdog(Some(fresh), Some(fresh), false, now, QUIET_STREAM_THRESHOLD));
        assert!(should_use_watchdog(Some(stale), Some(fresh), false, now, QUIET_STREAM_THRESHOLD));
        assert!(should_use_watchdog(Some(fresh), Some(stale), false, now, QUIET_STREAM_THRESHOLD));
        assert!(should_use_watchdog(Some(fresh), Some(fresh), true, now, QUIET_STREAM_THRESHOLD));
        assert!(should_use_watchdog(Some(fresh), None, false, now, QUIET_STREAM_THRESHOLD));
        assert!(should_use_watchdog(None, Some(fresh), false, now, QUIET_STREAM_THRESHOLD));
    }

    #[test]
    fn live_stream_reuse_respects_freshness_health_and_vault_changes() {
        let now = Instant::now();
        let grab_started = now - Duration::from_millis(120);
        let post_action = now - Duration::from_millis(40);
        let pre_action = now - Duration::from_millis(200);
        let stale = now - Duration::from_millis(900);
        // Brand-new post-action frame reuses immediately when healthy & fresh.
        assert!(should_reuse_live_stream_frame(
            5,
            4,
            post_action,
            grab_started,
            now,
            false,
            true,
            STREAM_FRESH_REUSE_MAX_AGE
        ));
        // Rejects pre-action frame, unchanged frame_id, stale frame, vault change, and unhealthy stream.
        assert!(!should_reuse_live_stream_frame(
            5,
            4,
            pre_action,
            grab_started,
            now,
            false,
            true,
            STREAM_FRESH_REUSE_MAX_AGE
        ));
        assert!(!should_reuse_live_stream_frame(
            4,
            4,
            post_action,
            grab_started,
            now,
            false,
            true,
            STREAM_FRESH_REUSE_MAX_AGE
        ));
        assert!(!should_reuse_live_stream_frame(
            5,
            4,
            stale,
            grab_started,
            now,
            false,
            true,
            STREAM_FRESH_REUSE_MAX_AGE
        ));
        assert!(!should_reuse_live_stream_frame(
            5,
            4,
            post_action,
            grab_started,
            now,
            true,
            true,
            STREAM_FRESH_REUSE_MAX_AGE
        ));
        assert!(!should_reuse_live_stream_frame(
            5,
            4,
            post_action,
            grab_started,
            now,
            false,
            false,
            STREAM_FRESH_REUSE_MAX_AGE
        ));
    }

    #[test]
    fn selects_display_by_largest_overlap_or_fallback() {
        let displays = vec![
            DisplayGeometry {
                id: 1,
                width_pt: 1512.0,
                height_pt: 982.0,
                scale: 2.0,
                origin: Point::new(0.0, 0.0),
            },
            DisplayGeometry {
                id: 2,
                width_pt: 1920.0,
                height_pt: 1080.0,
                scale: 1.0,
                origin: Point::new(-1920.0, 0.0),
            },
        ];
        // Straddling window mostly on display 2.
        let win = Rect::new(-1000.0, 100.0, 1200.0, 600.0);
        assert_eq!(select_display_for_bounds(&displays, win).map(|d| d.id), Some(2));
        // Offscreen bounds fall back to primary.
        let off = Rect::new(5000.0, 5000.0, 400.0, 300.0);
        assert_eq!(select_display_for_bounds(&displays, off).map(|d| d.id), Some(1));
    }

    #[test]
    fn excludes_only_own_process_window_indices() {
        assert_eq!(select_excluded_window_indices(&[100, 42, -1, 0, 42, 99], 42), vec![1, 4]);
        assert!(select_excluded_window_indices(&[100, 200], 42).is_empty());
    }

    #[test]
    fn excludes_password_managers_even_when_exclude_own_is_false() {
        let windows = vec![
            WindowExclusionEntry {
                pid: 42,
                bundle_id: Some("dev.matedive.app"),
                app_name: Some("MateDive"),
                title: Some("HUD"),
            },
            WindowExclusionEntry {
                pid: 100,
                bundle_id: Some("com.1password.1password"),
                app_name: Some("1Password"),
                title: Some("Vault"),
            },
            WindowExclusionEntry {
                pid: 101,
                bundle_id: Some("com.google.Chrome"),
                app_name: Some("Google Chrome"),
                title: Some("Docs"),
            },
            WindowExclusionEntry {
                pid: 102,
                bundle_id: Some("com.apple.systempreferences"),
                app_name: Some("System Settings"),
                title: Some("Passwords"),
            },
            WindowExclusionEntry {
                pid: 103,
                bundle_id: Some("com.apple.SecurityAgent"),
                app_name: Some("SecurityAgent"),
                title: Some("Unlock"),
            },
        ];
        assert_eq!(select_fullscreen_excluded_window_indices(&windows, 42, true), vec![0, 1, 3, 4]);
        assert_eq!(select_fullscreen_excluded_window_indices(&windows, 42, false), vec![1, 3, 4]);
    }

    #[test]
    fn private_target_password_manager_checks_owner_name_and_title() {
        use crate::windows::WindowInfo;
        let settings_pw = vec![WindowInfo {
            window_id: 1,
            pid: 500,
            owner_name: "System Settings".into(),
            title: "Passwords".into(),
            bounds: Rect::new(0.0, 0.0, 700.0, 600.0),
            layer: 0,
        }];
        let settings_zh_pw = vec![WindowInfo {
            window_id: 2,
            pid: 500,
            owner_name: "系统设置".into(),
            title: "密码".into(),
            bounds: Rect::new(0.0, 0.0, 700.0, 600.0),
            layer: 0,
        }];
        let settings_displays = vec![WindowInfo {
            window_id: 3,
            pid: 500,
            owner_name: "System Settings".into(),
            title: "Displays".into(),
            bounds: Rect::new(0.0, 0.0, 700.0, 600.0),
            layer: 0,
        }];
        let keepass_no_bundle = vec![WindowInfo {
            window_id: 4,
            pid: 600,
            owner_name: "KeePassXC".into(),
            title: "Vault".into(),
            bounds: Rect::new(0.0, 0.0, 700.0, 600.0),
            layer: 0,
        }];

        assert!(is_private_target_password_manager(
            Some("com.apple.systempreferences"),
            500,
            &settings_pw
        ));
        assert!(is_private_target_password_manager(
            Some("com.apple.systempreferences"),
            500,
            &settings_zh_pw
        ));
        assert!(!is_private_target_password_manager(
            Some("com.apple.systempreferences"),
            500,
            &settings_displays
        ));
        assert!(is_private_target_password_manager(None, 600, &keepass_no_bundle));
        assert!(is_private_target_password_manager(Some("com.1password.1password"), 700, &[]));
    }

    #[test]
    fn computes_clamped_target_crop_region_and_preserves_mapping() {
        let disp = DisplayGeometry {
            id: 2,
            width_pt: 1920.0,
            height_pt: 1080.0,
            scale: 2.0,
            origin: Point::new(-1920.0, 0.0),
        };
        // Union of two windows clipped to display edge, plus invalid/tiny ignored.
        let wins = [
            Rect::new(-2000.0, 100.0, 400.0, 300.0),
            Rect::new(-1500.0, 250.0, 300.0, 200.0),
            Rect::new(f64::NAN, 0.0, 100.0, 100.0),
        ];
        let crop = compute_target_crop_region(&wins, &disp, 8.0).expect("valid crop");
        assert_eq!(crop.id, 2);
        assert_eq!(crop.origin.x, -1920.0);
        assert_eq!(crop.origin.y, 92.0);
        assert_eq!(crop.width_pt, 728.0);
        assert_eq!(crop.height_pt, 366.0);

        // Verify Mapping translates a global point accurately into crop-local pixels & back.
        let m = dive_protocol::Mapping::new(crop.clone(), 728, 366).expect("mapping");
        let shot = m.to_shot(-1500.0, 250.0);
        assert!((shot.x - 420.0).abs() < 1.0 && (shot.y - 158.0).abs() < 1.0);
        let back = m.to_global(shot.x, shot.y);
        assert!((back.x - (-1500.0)).abs() < 1.0 && (back.y - 250.0).abs() < 1.0);

        // Tiny window falls back to None.
        let tiny = [Rect::new(-1000.0, 100.0, 30.0, 30.0)];
        assert!(compute_target_crop_region(&tiny, &disp, 8.0).is_none());
    }

    #[test]
    fn scaled_capture_dims_respects_max_edge_without_upscaling() {
        assert_eq!(scaled_capture_dims(2560.0, 1440.0, 1280), (1280, 720));
        assert_eq!(scaled_capture_dims(1440.0, 2560.0, 1280), (720, 1280));
        assert_eq!(scaled_capture_dims(800.0, 600.0, 1280), (800, 600));
        assert_eq!(scaled_capture_dims(f64::NAN, 600.0, 1280), (1, 1));
    }
}
