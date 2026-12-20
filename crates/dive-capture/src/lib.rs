//! Capture traits, frame ring buffer, 256x160 BT.601 luma change gate,
//! password-field BGRA redaction, and JPEG encoding.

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
