//! Pure-Rust centripetal Catmull-Rom spline smoothing for fluid freehand ink
//! strokes and AI cursor trails without cusps or overshoot.

use dive_protocol::Point;

pub const MAX_SMOOTH_POINTS: usize = 512;

#[inline]
fn dist_alpha(a: Point, b: Point) -> f64 {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    (dx * dx + dy * dy).sqrt().sqrt().max(1e-4)
}

#[inline]
fn lerp_point(a: Point, b: Point, t: f64) -> Point {
    Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
}

/// Evaluates a centripetal (`alpha = 0.5`) Catmull-Rom spline passing through all
/// finite input points. Returns at most `MAX_SMOOTH_POINTS` vertices.
pub fn smooth_catmull_rom(points: &[Point], subdivisions: usize) -> Vec<Point> {
    let clean: Vec<Point> =
        points.iter().copied().filter(|p| p.x.is_finite() && p.y.is_finite()).collect();
    if clean.len() <= 2 || subdivisions == 0 {
        return clean.into_iter().take(MAX_SMOOTH_POINTS).collect();
    }

    let subs = subdivisions.clamp(1, 24);
    let n = clean.len();
    let max_per_seg = (MAX_SMOOTH_POINTS.saturating_sub(1) / (n - 1).max(1)).max(1);
    let step_count = subs.min(max_per_seg);

    let mut out = Vec::with_capacity(((n - 1) * step_count + 1).min(MAX_SMOOTH_POINTS));
    for i in 0..(n - 1) {
        let p0 = if i == 0 {
            Point::new(clean[0].x * 2.0 - clean[1].x, clean[0].y * 2.0 - clean[1].y)
        } else {
            clean[i - 1]
        };
        let p1 = clean[i];
        let p2 = clean[i + 1];
        let p3 = if i + 2 >= n {
            Point::new(clean[n - 1].x * 2.0 - clean[n - 2].x, clean[n - 1].y * 2.0 - clean[n - 2].y)
        } else {
            clean[i + 2]
        };

        let t0 = 0.0;
        let t1 = t0 + dist_alpha(p0, p1);
        let t2 = t1 + dist_alpha(p1, p2);
        let t3 = t2 + dist_alpha(p2, p3);

        for s in 0..step_count {
            if out.len() >= MAX_SMOOTH_POINTS - 1 {
                break;
            }
            let frac = s as f64 / step_count as f64;
            let t = t1 + (t2 - t1) * frac;
            let a1 = lerp_point(p0, p1, (t - t0) / (t1 - t0));
            let a2 = lerp_point(p1, p2, (t - t1) / (t2 - t1));
            let a3 = lerp_point(p2, p3, (t - t2) / (t3 - t2));
            let b1 = lerp_point(a1, a2, (t - t0) / (t2 - t0));
            let b2 = lerp_point(a2, a3, (t - t1) / (t3 - t1));
            out.push(lerp_point(b1, b2, (t - t1) / (t2 - t1)));
        }
        if out.len() >= MAX_SMOOTH_POINTS - 1 {
            break;
        }
    }
    if let Some(&last) = clean.last() {
        out.push(last);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_short_and_non_finite_inputs() {
        assert!(smooth_catmull_rom(&[], 4).is_empty());
        let single = [Point::new(10.0, 20.0)];
        assert_eq!(smooth_catmull_rom(&single, 4), single);
        let dirty = [
            Point::new(0.0, 0.0),
            Point::new(f64::NAN, 5.0),
            Point::new(f64::INFINITY, 1.0),
            Point::new(10.0, 10.0),
        ];
        assert_eq!(
            smooth_catmull_rom(&dirty, 4),
            vec![Point::new(0.0, 0.0), Point::new(10.0, 10.0)]
        );
    }

    #[test]
    fn interpolates_endpoints_and_smooths_curve() {
        let pts = [
            Point::new(0.0, 0.0),
            Point::new(50.0, 100.0),
            Point::new(100.0, 0.0),
            Point::new(150.0, 100.0),
        ];
        let smoothed = smooth_catmull_rom(&pts, 6);
        assert!(smoothed.len() > pts.len());
        assert!(smoothed.len() <= MAX_SMOOTH_POINTS);
        assert_eq!(smoothed.first().copied(), Some(pts[0]));
        assert_eq!(smoothed.last().copied(), Some(pts[3]));
        assert!(smoothed.iter().all(|p| p.x.is_finite() && p.y.is_finite()));
    }

    #[test]
    fn caps_output_length_for_huge_inputs() {
        let pts: Vec<Point> = (0..1000).map(|i| Point::new(i as f64, (i % 10) as f64)).collect();
        let smoothed = smooth_catmull_rom(&pts, 12);
        assert!(smoothed.len() <= MAX_SMOOTH_POINTS);
        assert_eq!(smoothed.last().copied(), pts.last().copied());
    }
}
