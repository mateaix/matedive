//! Vision helpers: delta bounding box, crop/zoom geometry, and latching privacy FrameGuard.

use dive_protocol::Rect;

/// Computes the fraction of RGB pixels outside `allowed_rects` (padded 6px) whose
/// BT.601 luma exceeds 24, and permanently latches if it exceeds `limit` (default 0.005).
#[derive(Debug, Clone)]
pub struct FrameGuard {
    limit: f64,
    tripped: bool,
    trip_reason: Option<String>,
}

impl Default for FrameGuard {
    fn default() -> Self {
        Self::new(0.005)
    }
}

impl FrameGuard {
    pub fn new(limit: f64) -> Self {
        Self { limit, tripped: false, trip_reason: None }
    }

    pub fn is_tripped(&self) -> bool {
        self.tripped
    }

    pub fn reason(&self) -> Option<&str> {
        self.trip_reason.as_deref()
    }

    pub fn check_rgb(
        &mut self,
        rgb: &[u8],
        width: u32,
        height: u32,
        allowed_rects: &[Rect],
    ) -> Result<f64, String> {
        if self.tripped {
            return Err(self.trip_reason.clone().unwrap_or_else(|| "frame guard tripped".into()));
        }
        let needed = (width as usize).checked_mul(height as usize).and_then(|n| n.checked_mul(3));
        if width == 0 || height == 0 || needed.is_none_or(|n| rgb.len() < n) {
            self.tripped = true;
            self.trip_reason = Some("invalid frame dimensions".to_string());
            return Err(self.trip_reason.clone().unwrap());
        }
        let padded: Vec<Rect> = allowed_rects
            .iter()
            .map(|r| Rect::new(r.x - 6.0, r.y - 6.0, r.w + 12.0, r.h + 12.0))
            .collect();

        let total = (width * height) as usize;
        let mut lit_outside = 0usize;
        for y in 0..height {
            for x in 0..width {
                let p = dive_protocol::Point::new(x as f64, y as f64);
                if padded.iter().any(|r| r.contains(p)) {
                    continue;
                }
                let idx = (y * width + x) as usize * 3;
                let luma =
                    (rgb[idx] as u32 * 77 + rgb[idx + 1] as u32 * 150 + rgb[idx + 2] as u32 * 29)
                        >> 8;
                if luma > 24 {
                    lit_outside += 1;
                }
            }
        }
        let ratio = lit_outside as f64 / total as f64;
        if ratio > self.limit {
            self.tripped = true;
            self.trip_reason = Some(format!(
                "outside-window illumination {ratio:.4} exceeded limit {:.4}",
                self.limit
            ));
            return Err(self.trip_reason.clone().unwrap());
        }
        Ok(ratio)
    }
}

/// Computes a padded bounding box clipped to frame dimensions (for delta crops).
pub fn padded_crop(rect: Rect, pad: f64, frame_w: u32, frame_h: u32) -> Rect {
    let x0 = (rect.x - pad).clamp(0.0, frame_w as f64);
    let y0 = (rect.y - pad).clamp(0.0, frame_h as f64);
    let x1 = (rect.x + rect.w + pad).clamp(0.0, frame_w as f64);
    let y1 = (rect.y + rect.h + pad).clamp(0.0, frame_h as f64);
    Rect::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
}

/// Computes a zoom scale factor capped at 4x and 640px max edge for `inspect` crops.
pub fn inspect_zoom_factor(rect: Rect) -> f64 {
    let long_edge = rect.w.max(rect.h).max(1.0);
    (640.0 / long_edge).clamp(1.0, 4.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_guard_latches_on_foreign_pixels() {
        let mut guard = FrameGuard::default();
        let mut rgb = vec![0u8; 40 * 40 * 3];
        assert!(guard.check_rgb(&rgb, 40, 40, &[Rect::new(5.0, 5.0, 10.0, 10.0)]).is_ok());
        // Bright pixel outside allowed window
        rgb[0] = 255;
        rgb[1] = 255;
        rgb[2] = 255;
        // 1/1600 = 0.000625 <= 0.005 -> OK
        assert!(guard.check_rgb(&rgb, 40, 40, &[Rect::new(5.0, 5.0, 10.0, 10.0)]).is_ok());
        // Light up a large outside region -> permanent trip
        for px in rgb.iter_mut().take(300) {
            *px = 200;
        }
        assert!(guard.check_rgb(&rgb, 40, 40, &[Rect::new(20.0, 20.0, 10.0, 10.0)]).is_err());
        assert!(guard.is_tripped());
    }
}
