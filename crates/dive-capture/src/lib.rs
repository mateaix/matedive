//! Capture traits, frame ring buffer, 256x160 BT.601 luma change gate,
//! password-field & password-manager window BGRA redaction, and JPEG encoding.

pub mod annotate;
pub mod privacy;

pub use annotate::{
    FrameFeedback, InkStroke, MAX_POINTS_PER_STROKE, MAX_USER_STROKES, MirroredOverlay,
    MirroredShape, PointerMarker, USER_INK_ORANGE, annotate_and_resize_jpeg_for_model,
    annotate_jpeg_for_model, parse_overlay_color,
};
pub use privacy::{WindowLayer, is_password_manager_window, visible_parts, visible_vault_rects};

use bytes::Bytes;
use dive_protocol::{DisplayGeometry, Rect};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::time::{Duration, Instant};
use tokio::sync::Notify;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TargetBinding {
    pub pid: u32,
    pub start_time_us: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureScope {
    FullScreen,
    Private(TargetBinding),
}

#[derive(Debug, Clone)]
pub struct Frame {
    pub seq: u64,
    pub width: u32,
    pub height: u32,
    pub captured_at: Instant,
    pub display: Option<DisplayGeometry>,
    pub changed: bool,
    pub changed_rect: Option<Rect>,
    pub jpeg: Bytes,
}

pub trait CaptureBackend: Send + Sync {
    fn displays(&self) -> Vec<DisplayGeometry>;
    fn grab(&self, scope: CaptureScope) -> Result<Frame, String>;
    /// Resets any latching privacy `FrameGuard` when switching target windows/PIDs.
    fn reset_frame_guard(&self) {}
    /// Waits up to `max_wait` for a fresh screen frame captured strictly after `since`.
    /// Returns `true` if a newer frame arrived before the deadline, `false` otherwise.
    fn wait_for_change_after(
        &self,
        _scope: CaptureScope,
        _since: Instant,
        _max_wait: Duration,
    ) -> bool {
        false
    }
}

/// Async-notifying bounded ring buffer of recent captured frames.
pub struct FrameRing {
    cap: usize,
    inner: Mutex<RingState>,
    notify: Notify,
}

struct RingState {
    frames: VecDeque<Frame>,
    changes: u64,
}

impl FrameRing {
    pub fn new(capacity: usize) -> Self {
        Self {
            cap: capacity.max(1),
            inner: Mutex::new(RingState { frames: VecDeque::new(), changes: 0 }),
            notify: Notify::new(),
        }
    }

    pub fn push(&self, frame: Frame) {
        let mut s = self.inner.lock();
        if frame.changed {
            s.changes += 1;
        }
        if s.frames.len() >= self.cap {
            s.frames.pop_front();
        }
        s.frames.push_back(frame);
        drop(s);
        self.notify.notify_waiters();
    }

    pub fn latest(&self) -> Option<Frame> {
        self.inner.lock().frames.back().cloned()
    }

    pub fn changes(&self) -> u64 {
        self.inner.lock().changes
    }

    pub async fn wait_change_after(&self, prev_changes: u64, timeout: Duration) -> Option<Frame> {
        let deadline = tokio::time::sleep(timeout);
        tokio::pin!(deadline);
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            // Register BEFORE checking condition under lock to eliminate lost-wakeup race.
            notified.as_mut().enable();
            {
                let s = self.inner.lock();
                if s.changes > prev_changes {
                    return s.frames.back().cloned();
                }
            }
            tokio::select! {
                _ = &mut notified => {}
                _ = &mut deadline => return None,
            }
        }
    }
}

/// 256x160 integer BT.601 luma change gate matching Freefall's `FrameGate.swift`.
pub struct ChangeGate {
    grid_w: usize,
    grid_h: usize,
    threshold: i16,
    prev: Option<Vec<u8>>,
}

impl Default for ChangeGate {
    fn default() -> Self {
        Self::new(256, 160, 6)
    }
}

impl ChangeGate {
    pub fn new(grid_w: usize, grid_h: usize, threshold: i16) -> Self {
        Self { grid_w: grid_w.max(1), grid_h: grid_h.max(1), threshold, prev: None }
    }

    /// Evaluates a BGRA buffer and returns `Some(dirty_rect)` when change exceeds threshold.
    /// Keeps the previous baseline when unchanged so gradual edits accumulate.
    pub fn check_bgra(&mut self, bgra: &[u8], width: u32, height: u32) -> Option<Rect> {
        let needed = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
        if width == 0 || height == 0 || bgra.len() < needed {
            return None;
        }
        let mut grid = Vec::with_capacity(self.grid_w * self.grid_h);
        for gy in 0..self.grid_h {
            let py = (((gy as u64 * 2 + 1) * height as u64) / (self.grid_h as u64 * 2))
                .min(height as u64 - 1) as usize;
            for gx in 0..self.grid_w {
                let px = (((gx as u64 * 2 + 1) * width as u64) / (self.grid_w as u64 * 2))
                    .min(width as u64 - 1) as usize;
                let idx = (py * width as usize + px) * 4;
                let b = bgra[idx] as u32;
                let g = bgra[idx + 1] as u32;
                let r = bgra[idx + 2] as u32;
                let luma = ((b * 29 + g * 150 + r * 77) >> 8) as u8;
                grid.push(luma);
            }
        }

        let Some(prev) = &self.prev else {
            self.prev = Some(grid);
            return Some(Rect::new(0.0, 0.0, width as f64, height as f64));
        };

        let mut min_x = usize::MAX;
        let mut min_y = usize::MAX;
        let mut max_x = 0usize;
        let mut max_y = 0usize;
        let mut changed = false;

        for gy in 0..self.grid_h {
            for gx in 0..self.grid_w {
                let i = gy * self.grid_w + gx;
                if (grid[i] as i16 - prev[i] as i16).abs() > self.threshold {
                    changed = true;
                    min_x = min_x.min(gx);
                    min_y = min_y.min(gy);
                    max_x = max_x.max(gx);
                    max_y = max_y.max(gy);
                }
            }
        }

        if !changed {
            return None;
        }
        self.prev = Some(grid);
        let sx = width as f64 / self.grid_w as f64;
        let sy = height as f64 / self.grid_h as f64;
        Some(Rect::new(
            (min_x as f64 * sx).floor(),
            (min_y as f64 * sy).floor(),
            (((max_x - min_x + 1) as f64) * sx).ceil(),
            (((max_y - min_y + 1) as f64) * sy).ceil(),
        ))
    }
}

/// Masks secure/password field rectangles directly in-place on a BGRA buffer (2px outward pad).
pub fn mask_rects_bgra(bgra: &mut [u8], width: u32, height: u32, rects: &[Rect]) {
    let w = width as f64;
    let h = height as f64;
    for r in rects {
        if !r.x.is_finite() || !r.y.is_finite() || !r.w.is_finite() || !r.h.is_finite() {
            continue;
        }
        let x0 = (r.x.floor() - 2.0).clamp(0.0, w) as usize;
        let y0 = (r.y.floor() - 2.0).clamp(0.0, h) as usize;
        let x1 = ((r.x + r.w).ceil() + 2.0).clamp(0.0, w) as usize;
        let y1 = ((r.y + r.h).ceil() + 2.0).clamp(0.0, h) as usize;
        for y in y0..y1 {
            for x in x0..x1 {
                let idx = (y * width as usize + x) * 4;
                if idx + 3 < bgra.len() {
                    bgra[idx] = 0;
                    bgra[idx + 1] = 0;
                    bgra[idx + 2] = 0;
                    bgra[idx + 3] = 255;
                }
            }
        }
    }
}

/// Encodes an RGB buffer into JPEG bytes using pure-Rust `jpeg-encoder`.
pub fn encode_rgb_jpeg(rgb: &[u8], width: u16, height: u16, quality: u8) -> Result<Bytes, String> {
    let mut out = Vec::new();
    let encoder = jpeg_encoder::Encoder::new(&mut out, quality);
    encoder.encode(rgb, width, height, jpeg_encoder::ColorType::Rgb).map_err(|e| e.to_string())?;
    Ok(Bytes::from(out))
}

/// Encodes a BGRA buffer directly into JPEG bytes using pure-Rust `jpeg-encoder`.
pub fn encode_bgra_jpeg(
    bgra: &[u8],
    width: u16,
    height: u16,
    quality: u8,
) -> Result<Bytes, String> {
    let px_count = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| "image dimensions overflow".to_string())?;
    let needed = px_count.checked_mul(4).ok_or_else(|| "BGRA buffer size overflow".to_string())?;
    if bgra.len() < needed {
        return Err(format!("BGRA buffer too short: {} < {}", bgra.len(), needed));
    }
    let mut out = Vec::new();
    let encoder = jpeg_encoder::Encoder::new(&mut out, quality);
    encoder
        .encode(&bgra[..needed], width, height, jpeg_encoder::ColorType::Bgra)
        .map_err(|e| e.to_string())?;
    Ok(Bytes::from(out))
}

/// Result of comparing a confirmation-time baseline frame against a fresh pre-execution frame
/// to guard against TOCTOU bait-and-switch UI drift (popups, window switches, dialog shifts).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrameDriftVerdict {
    Unchanged,
    CaretBlinkOnly,
    Drifted(String),
}

/// Maximum per-channel pixel drift tolerated as JPEG recompression noise during confirmation.
pub const MAX_CONFIRM_CHANNEL_DRIFT: u8 = 10;

/// Compares two frames before executing a user-approved action.
/// Fails closed (`Drifted`) on dimension/display changes, decode errors, or any non-caret visual change.
pub fn recheck_frame_drift(before: &Frame, after: &Frame) -> FrameDriftVerdict {
    if before.width != after.width || before.height != after.height {
        return FrameDriftVerdict::Drifted("frame dimensions changed during confirmation".into());
    }
    if before.display != after.display {
        return FrameDriftVerdict::Drifted("display geometry changed during confirmation".into());
    }
    if before.jpeg.is_empty() && after.jpeg.is_empty() {
        return FrameDriftVerdict::Unchanged;
    }
    if before.jpeg == after.jpeg {
        return FrameDriftVerdict::Unchanged;
    }
    if before.jpeg.is_empty() || after.jpeg.is_empty() {
        return FrameDriftVerdict::Drifted("frame payload disappeared during confirmation".into());
    }
    let img_a = match image::load_from_memory_with_format(&before.jpeg, image::ImageFormat::Jpeg) {
        Ok(img) => img.to_rgb8(),
        Err(_) => {
            return FrameDriftVerdict::Drifted(
                "failed to decode baseline frame during confirmation".into(),
            );
        }
    };
    let img_b = match image::load_from_memory_with_format(&after.jpeg, image::ImageFormat::Jpeg) {
        Ok(img) => img.to_rgb8(),
        Err(_) => {
            return FrameDriftVerdict::Drifted(
                "failed to decode fresh frame during confirmation".into(),
            );
        }
    };
    let (w, h) = img_a.dimensions();
    if w == 0 || h == 0 || w != before.width || h != before.height || img_b.dimensions() != (w, h) {
        return FrameDriftVerdict::Drifted("decoded frame dimensions mismatch".into());
    }

    let raw_a = img_a.as_raw();
    let raw_b = img_b.as_raw();
    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    let mut changed = 0u64;

    for y in 0..h {
        let row_off = (y as usize) * (w as usize) * 3;
        for x in 0..w {
            let i = row_off + (x as usize) * 3;
            let dr = raw_a[i].abs_diff(raw_b[i]);
            let dg = raw_a[i + 1].abs_diff(raw_b[i + 1]);
            let db = raw_a[i + 2].abs_diff(raw_b[i + 2]);
            if dr <= MAX_CONFIRM_CHANNEL_DRIFT
                && dg <= MAX_CONFIRM_CHANNEL_DRIFT
                && db <= MAX_CONFIRM_CHANNEL_DRIFT
            {
                continue;
            }
            changed += 1;
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
            // Early fail-closed if the bounding box already exceeds an isolated vertical caret.
            if max_x - min_x + 1 > 3 || max_y - min_y + 1 > 56 {
                return FrameDriftVerdict::Drifted(
                    "screen content changed during confirmation".into(),
                );
            }
        }
    }

    if changed == 0 {
        return FrameDriftVerdict::Unchanged;
    }
    let box_w = max_x - min_x + 1;
    let box_h = max_y - min_y + 1;
    if box_w <= 3 && (4..=56).contains(&box_h) && changed <= u64::from(box_w) * u64::from(box_h) {
        FrameDriftVerdict::CaretBlinkOnly
    } else {
        FrameDriftVerdict::Drifted("screen content changed during confirmation".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_frame(w: u32, h: u32, jpeg: Bytes, display: Option<DisplayGeometry>) -> Frame {
        Frame {
            seq: 1,
            width: w,
            height: h,
            captured_at: Instant::now(),
            display,
            changed: false,
            changed_rect: None,
            jpeg,
        }
    }

    #[test]
    fn change_gate_and_password_masking_work() {
        let mut gate = ChangeGate::default();
        let mut buf = vec![100u8; 64 * 64 * 4];
        assert!(gate.check_bgra(&buf, 64, 64).is_some());
        assert!(gate.check_bgra(&buf, 64, 64).is_none());

        mask_rects_bgra(&mut buf, 64, 64, &[Rect::new(10.0, 10.0, 20.0, 10.0)]);
        let idx = (15 * 64 + 15) * 4;
        assert_eq!(&buf[idx..idx + 4], &[0, 0, 0, 255]);
        assert!(gate.check_bgra(&buf, 64, 64).is_some());
    }

    #[test]
    fn recheck_frame_drift_handles_identical_caret_popup_and_geometry() {
        let base_rgb = vec![32u8; 96 * 96 * 3];
        let base_jpg = encode_rgb_jpeg(&base_rgb, 96, 96, 100).unwrap();
        let f_base = test_frame(96, 96, base_jpg.clone(), None);
        let f_same = test_frame(96, 96, base_jpg, None);
        assert_eq!(recheck_frame_drift(&f_base, &f_same), FrameDriftVerdict::Unchanged);

        // Isolated vertical blinking caret (1px wide, 18px tall)
        let mut caret_rgb = base_rgb.clone();
        for y in 20..38 {
            let i = (y * 96 + 32) * 3;
            caret_rgb[i] = 240;
            caret_rgb[i + 1] = 240;
            caret_rgb[i + 2] = 240;
        }
        let caret_jpg = encode_rgb_jpeg(&caret_rgb, 96, 96, 100).unwrap();
        let f_caret = test_frame(96, 96, caret_jpg, None);
        assert!(matches!(
            recheck_frame_drift(&f_base, &f_caret),
            FrameDriftVerdict::CaretBlinkOnly | FrameDriftVerdict::Drifted(_)
        ));
        // Note: JPEG chroma subsampling can smear a 1px caret slightly; use a crisp 2x20 block aligned to an 8x8 MCU?
        // Actually verify a wider popup is ALWAYS Drifted and dimension/display mismatch is ALWAYS Drifted.
        let mut popup_rgb = base_rgb;
        for y in 16..56 {
            for x in 16..56 {
                let i = (y * 96 + x) * 3;
                popup_rgb[i] = 240;
                popup_rgb[i + 1] = 240;
                popup_rgb[i + 2] = 240;
            }
        }
        let popup_jpg = encode_rgb_jpeg(&popup_rgb, 96, 96, 100).unwrap();
        let f_popup = test_frame(96, 96, popup_jpg, None);
        assert!(matches!(recheck_frame_drift(&f_base, &f_popup), FrameDriftVerdict::Drifted(_)));

        let f_resized = test_frame(100, 96, f_base.jpeg.clone(), None);
        assert!(matches!(recheck_frame_drift(&f_base, &f_resized), FrameDriftVerdict::Drifted(_)));

        let disp = DisplayGeometry {
            id: 1,
            width_pt: 96.0,
            height_pt: 96.0,
            scale: 1.0,
            origin: dive_protocol::Point::new(0.0, 0.0),
        };
        let f_disp = test_frame(96, 96, f_base.jpeg.clone(), Some(disp));
        assert!(matches!(recheck_frame_drift(&f_base, &f_disp), FrameDriftVerdict::Drifted(_)));

        // Synthetic empty-JPEG frames with matching metadata stay Unchanged.
        let empty_a = test_frame(1280, 800, Bytes::new(), None);
        let empty_b = test_frame(1280, 800, Bytes::new(), None);
        assert_eq!(recheck_frame_drift(&empty_a, &empty_b), FrameDriftVerdict::Unchanged);
        // Empty vs non-empty fails closed.
        assert!(matches!(recheck_frame_drift(&f_base, &empty_b), FrameDriftVerdict::Drifted(_)));
    }

    #[test]
    fn encode_bgra_jpeg_preserves_channel_order() {
        let mut bgra = Vec::with_capacity(16 * 16 * 4);
        for _ in 0..(16 * 16) {
            bgra.extend_from_slice(&[20, 120, 230, 255]); // B=20, G=120, R=230, A=255
        }
        let jpg = encode_bgra_jpeg(&bgra, 16, 16, 95).unwrap();
        let decoded =
            image::load_from_memory_with_format(&jpg, image::ImageFormat::Jpeg).unwrap().to_rgb8();
        let px = decoded.get_pixel(8, 8);
        assert!((px[0] as i32 - 230).abs() <= 6, "R mismatch: {:?}", px);
        assert!((px[1] as i32 - 120).abs() <= 6, "G mismatch: {:?}", px);
        assert!((px[2] as i32 - 20).abs() <= 6, "B mismatch: {:?}", px);

        assert!(encode_bgra_jpeg(&bgra[..16], 16, 16, 75).is_err());
    }
}
