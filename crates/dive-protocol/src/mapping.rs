use crate::types::{DisplayGeometry, Point, Rect};

/// Maps screenshot frame pixels to OS global points (macOS Quartz top-left origin)
/// using pixel centers: `gx = origin_x + (x + 0.5) * width_pt / shot_w`.
#[derive(Debug, Clone, PartialEq)]
pub struct Mapping {
    pub display: DisplayGeometry,
    pub shot_width: u32,
    pub shot_height: u32,
}

impl Mapping {
    pub fn new(display: DisplayGeometry, shot_width: u32, shot_height: u32) -> Option<Self> {
        if shot_width == 0
            || shot_height == 0
            || !display.width_pt.is_finite()
            || !display.height_pt.is_finite()
            || !display.scale.is_finite()
            || !display.origin.x.is_finite()
            || !display.origin.y.is_finite()
            || display.width_pt <= 0.0
            || display.height_pt <= 0.0
            || display.scale <= 0.0
        {
            return None;
        }
        Some(Self { display, shot_width, shot_height })
    }

    pub fn to_global(&self, x: f64, y: f64) -> Point {
        let cx = x.clamp(0.0, (self.shot_width.saturating_sub(1)) as f64);
        let cy = y.clamp(0.0, (self.shot_height.saturating_sub(1)) as f64);
        let gx =
            self.display.origin.x + (cx + 0.5) * self.display.width_pt / self.shot_width as f64;
        let gy =
            self.display.origin.y + (cy + 0.5) * self.display.height_pt / self.shot_height as f64;
        Point::new((gx * 10.0).round() / 10.0, (gy * 10.0).round() / 10.0)
    }

    pub fn to_shot(&self, gx: f64, gy: f64) -> Point {
        let sx = (gx - self.display.origin.x) * self.shot_width as f64 / self.display.width_pt;
        let sy = (gy - self.display.origin.y) * self.shot_height as f64 / self.display.height_pt;
        Point::new(sx, sy)
    }

    pub fn rect_to_shot(&self, global: Rect) -> Rect {
        let p1 = self.to_shot(global.x, global.y);
        let p2 = self.to_shot(global.x + global.w, global.y + global.h);
        Rect::new(p1.x, p1.y, (p2.x - p1.x).max(0.0), (p2.y - p1.y).max(0.0))
    }

    pub fn scale_delta(&self, dx: f64, dy: f64) -> Point {
        Point::new(
            dx * self.display.width_pt / self.shot_width as f64,
            dy * self.display.height_pt / self.shot_height as f64,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_retina_frame_pixels_to_global_points() {
        let display = DisplayGeometry {
            id: 1,
            width_pt: 1512.0,
            height_pt: 982.0,
            scale: 2.0,
            origin: Point::new(0.0, 0.0),
        };
        let m = Mapping::new(display, 1280, 832).unwrap();
        let center = m.to_global(640.0, 416.0);
        assert!((center.x - 756.6).abs() < 0.2);
        assert!((center.y - 491.6).abs() < 0.2);
        let back = m.to_shot(center.x, center.y);
        assert!((back.x - 640.5).abs() < 1.0);
        assert!((back.y - 416.5).abs() < 1.0);
    }
}
