//! In-memory closed-loop visual feedback annotations synthesized onto the JPEG frame
//! sent to the vision model (never drawn onto the real user screen and never mutating
//! `Session::frames`). Mirrors the previous pointer target as a crisp dual-ring red
//! crosshair and active transparent overlay shapes excluded from OS screen capture.

use crate::encode_rgb_jpeg;
use bytes::Bytes;
use image::RgbImage;

const MAX_ANNOTATE_BYTES: usize = 16 * 1024 * 1024;
const MAX_ANNOTATE_DIM: u32 = 8_192;
const MAX_DECODE_ALLOC: u64 = 64 * 1024 * 1024;
pub const MAX_OVERLAY_COUNT: usize = 32;
pub const MAX_USER_STROKES: usize = 16;
pub const MAX_POINTS_PER_STROKE: usize = 256;
pub const USER_INK_ORANGE: [u8; 3] = [255, 92, 56];
const CROSSHAIR_RED: [u8; 3] = [255, 36, 36];
const HALO_WHITE: [u8; 3] = [255, 255, 255];
const HALO_DARK: [u8; 3] = [18, 22, 30];

/// Normalized `[0.0, 1.0]` pointer feedback target from the immediately preceding turn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointerMarker {
    pub x: f64,
    pub y: f64,
    /// Optional drag origin `(x1, y1)` in normalized `[0.0, 1.0]` frame coordinates.
    pub drag_from: Option<(f64, f64)>,
}

/// Overlay primitive mirrored into the model-bound frame in normalized `[0.0, 1.0]` coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MirroredShape {
    Rect { x: f64, y: f64, w: f64, h: f64 },
    Ellipse { x: f64, y: f64, w: f64, h: f64 },
    Line { x1: f64, y1: f64, x2: f64, y2: f64, arrow: bool },
}

/// One active screen overlay shape tracked for closed-loop visual verification.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MirroredOverlay {
    pub shape: MirroredShape,
    pub color: [u8; 3],
    pub keep: bool,
}

/// One user-drawn freehand stroke or box outline in normalized `[0.0, 1.0]` frame coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct InkStroke {
    pub points: Vec<(f64, f64)>,
    pub color: [u8; 3],
}

/// Combined visual feedback rendered strictly onto the outbound model JPEG.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FrameFeedback {
    pub pointer: Option<PointerMarker>,
    pub overlays: Vec<MirroredOverlay>,
    pub user_strokes: Vec<InkStroke>,
}

impl FrameFeedback {
    pub fn is_empty(&self) -> bool {
        self.pointer.is_none() && self.overlays.is_empty() && self.user_strokes.is_empty()
    }
}

/// Parses hex (`#RRGGBB`, `#RGB`) or named overlay colors into RGB bytes.
pub fn parse_overlay_color(raw: Option<&str>, fallback: [u8; 3]) -> [u8; 3] {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return fallback;
    };
    if let Some(hex) = s.strip_prefix('#') {
        if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            let r = u8::from_str_radix(&hex[0..2], 16).unwrap_or(fallback[0]);
            let g = u8::from_str_radix(&hex[2..4], 16).unwrap_or(fallback[1]);
            let b = u8::from_str_radix(&hex[4..6], 16).unwrap_or(fallback[2]);
            return [r, g, b];
        }
        if hex.len() == 3 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            let r = u8::from_str_radix(&hex[0..1], 16).unwrap_or(0) * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).unwrap_or(0) * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).unwrap_or(0) * 17;
            return [r, g, b];
        }
        return fallback;
    }
    match s.to_ascii_lowercase().as_str() {
        "red" => [255, 59, 48],
        "blue" => [56, 189, 248],
        "cyan" | "aqua" => [34, 211, 238],
        "green" => [46, 209, 122],
        "yellow" => [252, 199, 46],
        "amber" => [245, 158, 11],
        "orange" => [255, 149, 0],
        "purple" | "violet" => [168, 85, 247],
        "pink" | "magenta" => [245, 76, 138],
        "white" => [245, 247, 250],
        _ => fallback,
    }
}

#[inline]
fn valid_norm(v: f64) -> Option<f64> {
    v.is_finite().then(|| v.clamp(0.0, 1.0))
}

#[inline]
fn to_px(norm: f64, dim: u32) -> i32 {
    if dim <= 1 {
        return 0;
    }
    (norm.clamp(0.0, 1.0) * (dim - 1) as f64).round() as i32
}

#[inline]
fn put_px(img: &mut RgbImage, x: i32, y: i32, color: [u8; 3]) {
    if x >= 0 && y >= 0 && (x as u32) < img.width() && (y as u32) < img.height() {
        img.put_pixel(x as u32, y as u32, image::Rgb(color));
    }
}

fn fill_disc(img: &mut RgbImage, cx: i32, cy: i32, radius: i32, color: [u8; 3]) {
    if radius <= 0 {
        put_px(img, cx, cy, color);
        return;
    }
    let r2 = radius * radius;
    for dy in -radius..=radius {
        for dx in -radius..=radius {
            if dx * dx + dy * dy <= r2 {
                put_px(img, cx + dx, cy + dy, color);
            }
        }
    }
}

fn stroke_line(
    img: &mut RgbImage,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    radius: i32,
    color: [u8; 3],
) {
    let mut x = x0;
    let mut y = y0;
    let dx = (x1 - x0).abs();
    let dy = -(y1 - y0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    let max_steps = (img.width() as i32 + img.height() as i32).saturating_mul(2).max(16);
    for _ in 0..=max_steps {
        fill_disc(img, x, y, radius, color);
        if x == x1 && y == y1 {
            break;
        }
        let e2 = err * 2;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
}

fn stroke_dashed_line(
    img: &mut RgbImage,
    from: (i32, i32),
    to: (i32, i32),
    dash_px: i32,
    radius: i32,
    color: [u8; 3],
) {
    let (x0, y0) = from;
    let (x1, y1) = to;
    let mut x = x0;
    let mut y = y0;
    let dx = (x1 - x0).abs();
    let dy = -(y1 - y0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    let period = (dash_px.max(2)) * 2;
    let max_steps = (img.width() as i32 + img.height() as i32).saturating_mul(2).max(16);
    for step in 0..=max_steps {
        if (step % period) < dash_px.max(2) {
            fill_disc(img, x, y, radius, color);
        }
        if x == x1 && y == y1 {
            break;
        }
        let e2 = err * 2;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
}

fn stroke_ring(img: &mut RgbImage, cx: i32, cy: i32, radius: i32, half_thick: i32, color: [u8; 3]) {
    let inner = (radius - half_thick).max(0);
    let outer = radius + half_thick;
    let inner2 = inner * inner;
    let outer2 = outer * outer;
    for dy in -outer..=outer {
        for dx in -outer..=outer {
            let d2 = dx * dx + dy * dy;
            if d2 >= inner2 && d2 <= outer2 {
                put_px(img, cx + dx, cy + dy, color);
            }
        }
    }
}

fn draw_rect_overlay(img: &mut RgbImage, x: f64, y: f64, w: f64, h: f64, color: [u8; 3]) {
    let (Some(nx), Some(ny)) = (valid_norm(x), valid_norm(y)) else {
        return;
    };
    if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
        return;
    }
    let iw = img.width();
    let ih = img.height();
    let x0 = to_px(nx, iw);
    let y0 = to_px(ny, ih);
    let x1 = to_px((x + w).clamp(0.0, 1.0), iw);
    let y1 = to_px((y + h).clamp(0.0, 1.0), ih);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    // Subtle dark outer halo for contrast on bright/white pages.
    let hx0 = x0 - 1;
    let hy0 = y0 - 1;
    let hx1 = x1 + 1;
    let hy1 = y1 + 1;
    stroke_line(img, hx0, hy0, hx1, hy0, 1, HALO_DARK);
    stroke_line(img, hx1, hy0, hx1, hy1, 1, HALO_DARK);
    stroke_line(img, hx1, hy1, hx0, hy1, 1, HALO_DARK);
    stroke_line(img, hx0, hy1, hx0, hy0, 1, HALO_DARK);
    // Primary 3px colored outline.
    stroke_line(img, x0, y0, x1, y0, 1, color);
    stroke_line(img, x1, y0, x1, y1, 1, color);
    stroke_line(img, x1, y1, x0, y1, 1, color);
    stroke_line(img, x0, y1, x0, y0, 1, color);
}

fn draw_ellipse_overlay(img: &mut RgbImage, x: f64, y: f64, w: f64, h: f64, color: [u8; 3]) {
    if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0
    {
        return;
    }
    let iw = img.width().saturating_sub(1) as f64;
    let ih = img.height().saturating_sub(1) as f64;
    let cx = (x + w * 0.5).clamp(0.0, 1.0) * iw;
    let cy = (y + h * 0.5).clamp(0.0, 1.0) * ih;
    let rx = (w.clamp(0.0, 1.0) * 0.5 * iw).max(2.0);
    let ry = (h.clamp(0.0, 1.0) * 0.5 * ih).max(2.0);
    let segs = 48usize;
    let mut prev: Option<(i32, i32)> = None;
    let mut first: Option<(i32, i32)> = None;
    for i in 0..=segs {
        let theta = (i as f64 / segs as f64) * std::f64::consts::TAU;
        let px = (cx + rx * theta.cos()).round() as i32;
        let py = (cy + ry * theta.sin()).round() as i32;
        if let Some((px0, py0)) = prev {
            stroke_line(img, px0, py0, px, py, 2, HALO_DARK);
        } else {
            first = Some((px, py));
        }
        prev = Some((px, py));
    }
    if let (Some((lx, ly)), Some((fx, fy))) = (prev, first) {
        stroke_line(img, lx, ly, fx, fy, 2, HALO_DARK);
    }
    prev = None;
    first = None;
    for i in 0..=segs {
        let theta = (i as f64 / segs as f64) * std::f64::consts::TAU;
        let px = (cx + rx * theta.cos()).round() as i32;
        let py = (cy + ry * theta.sin()).round() as i32;
        if let Some((px0, py0)) = prev {
            stroke_line(img, px0, py0, px, py, 1, color);
        } else {
            first = Some((px, py));
        }
        prev = Some((px, py));
    }
    if let (Some((lx, ly)), Some((fx, fy))) = (prev, first) {
        stroke_line(img, lx, ly, fx, fy, 1, color);
    }
}

fn draw_line_overlay(
    img: &mut RgbImage,
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    arrow: bool,
    color: [u8; 3],
) {
    let (Some(nx1), Some(ny1), Some(nx2), Some(ny2)) =
        (valid_norm(x1), valid_norm(y1), valid_norm(x2), valid_norm(y2))
    else {
        return;
    };
    let px1 = to_px(nx1, img.width());
    let py1 = to_px(ny1, img.height());
    let px2 = to_px(nx2, img.width());
    let py2 = to_px(ny2, img.height());
    stroke_line(img, px1, py1, px2, py2, 2, HALO_DARK);
    stroke_line(img, px1, py1, px2, py2, 1, color);
    if arrow {
        let dx = (px2 - px1) as f64;
        let dy = (py2 - py1) as f64;
        let len = (dx * dx + dy * dy).sqrt();
        if len >= 4.0 {
            let head_len = 12.0_f64.min(len * 0.6);
            let base_angle = dy.atan2(dx);
            let spread = 28.0_f64.to_radians();
            for sign in [-1.0_f64, 1.0_f64] {
                let a = base_angle + std::f64::consts::PI + sign * spread;
                let wx = (px2 as f64 + head_len * a.cos()).round() as i32;
                let wy = (py2 as f64 + head_len * a.sin()).round() as i32;
                stroke_line(img, px2, py2, wx, wy, 2, HALO_DARK);
                stroke_line(img, px2, py2, wx, wy, 1, color);
            }
        }
    }
}

fn draw_user_strokes(img: &mut RgbImage, strokes: &[InkStroke]) {
    let iw = img.width();
    let ih = img.height();
    let flush = |img: &mut RgbImage, pts: &mut Vec<(i32, i32)>, color: [u8; 3]| {
        if pts.is_empty() {
            return;
        }
        if pts.len() == 1 {
            let (x, y) = pts[0];
            fill_disc(img, x, y, 4, HALO_DARK);
            fill_disc(img, x, y, 3, color);
        } else {
            for pair in pts.windows(2) {
                stroke_line(img, pair[0].0, pair[0].1, pair[1].0, pair[1].1, 3, HALO_DARK);
            }
            for pair in pts.windows(2) {
                stroke_line(img, pair[0].0, pair[0].1, pair[1].0, pair[1].1, 2, color);
            }
        }
        pts.clear();
    };
    for stroke in strokes.iter().take(MAX_USER_STROKES) {
        let mut seg: Vec<(i32, i32)> = Vec::new();
        for &(nx, ny) in stroke.points.iter().take(MAX_POINTS_PER_STROKE) {
            if let (Some(vx), Some(vy)) = (valid_norm(nx), valid_norm(ny)) {
                seg.push((to_px(vx, iw), to_px(vy, ih)));
            } else {
                flush(img, &mut seg, stroke.color);
            }
        }
        flush(img, &mut seg, stroke.color);
    }
}

fn draw_pointer_marker(img: &mut RgbImage, marker: PointerMarker) {
    let (Some(nx), Some(ny)) = (valid_norm(marker.x), valid_norm(marker.y)) else {
        return;
    };
    let iw = img.width();
    let ih = img.height();
    let cx = to_px(nx, iw);
    let cy = to_px(ny, ih);

    if let Some((fx, fy)) = marker.drag_from
        && let (Some(nfx), Some(nfy)) = (valid_norm(fx), valid_norm(fy))
    {
        let sx = to_px(nfx, iw);
        let sy = to_px(nfy, ih);
        stroke_dashed_line(img, (sx, sy), (cx, cy), 6, 2, HALO_WHITE);
        stroke_dashed_line(img, (sx, sy), (cx, cy), 6, 1, CROSSHAIR_RED);
        fill_disc(img, sx, sy, 5, HALO_WHITE);
        fill_disc(img, sx, sy, 3, CROSSHAIR_RED);
    }

    let r = ((iw.min(ih) / 64) as i32).clamp(10, 16);
    let tick = r + 7;
    // White outer halo ring + ticks for legibility on dark apps.
    stroke_ring(img, cx, cy, r + 2, 1, HALO_WHITE);
    stroke_line(img, cx - tick - 1, cy, cx + tick + 1, cy, 2, HALO_WHITE);
    stroke_line(img, cx, cy - tick - 1, cx, cy + tick + 1, 2, HALO_WHITE);
    // Crisp bright red crosshair.
    stroke_ring(img, cx, cy, r, 1, CROSSHAIR_RED);
    stroke_line(img, cx - tick, cy, cx + tick, cy, 1, CROSSHAIR_RED);
    stroke_line(img, cx, cy - tick, cx, cy + tick, 1, CROSSHAIR_RED);
    fill_disc(img, cx, cy, 3, CROSSHAIR_RED);
}

/// Renders closed-loop pointer crosshair and mirrored overlay shapes strictly onto an
/// in-memory copy of `jpeg` for the vision model. Returns `Ok(None)` when `feedback`
/// is empty or `jpeg` is empty so no unnecessary decode/re-encode occurs.
pub fn annotate_jpeg_for_model(
    jpeg: &[u8],
    feedback: &FrameFeedback,
    quality: u8,
) -> Result<Option<Bytes>, String> {
    Ok(annotate_and_resize_jpeg_for_model(jpeg, feedback, None, quality)?.map(|(b, _, _)| b))
}

/// Decodes `jpeg` at most once, optionally downscales proportionally so `max(w, h) <= max_edge`,
/// renders closed-loop pointer crosshair & mirrored overlay shapes at target resolution, and
/// re-encodes once. Returns `Ok(None)` when no annotations and no downscale are needed.
pub fn annotate_and_resize_jpeg_for_model(
    jpeg: &[u8],
    feedback: &FrameFeedback,
    max_edge: Option<u32>,
    quality: u8,
) -> Result<Option<(Bytes, u32, u32)>, String> {
    if jpeg.is_empty() {
        return Ok(None);
    }
    if jpeg.len() > MAX_ANNOTATE_BYTES {
        return Err("annotate JPEG payload exceeds size limit".to_string());
    }
    if let Some(cap) = max_edge
        && !(256..=MAX_ANNOTATE_DIM).contains(&cap)
    {
        return Err("max_edge must be within 256..=8192".to_string());
    }
    if feedback.is_empty() && max_edge.is_none() {
        return Ok(None);
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_ANNOTATE_DIM);
    limits.max_image_height = Some(MAX_ANNOTATE_DIM);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);

    // Inspect JPEG header dimensions before full pixel allocation (guards against bombs).
    let mut reader = image::ImageReader::new(std::io::Cursor::new(jpeg))
        .with_guessed_format()
        .map_err(|e| format!("annotate format: {e}"))?;
    if reader.format() != Some(image::ImageFormat::Jpeg) {
        return Err("annotate input must be JPEG".to_string());
    }
    reader.limits(limits.clone());
    let (hdr_w, hdr_h) =
        reader.into_dimensions().map_err(|e| format!("annotate dimensions: {e}"))?;
    let rgb_bytes = (hdr_w as u64).checked_mul(hdr_h as u64).and_then(|n| n.checked_mul(3));
    if hdr_w == 0
        || hdr_h == 0
        || hdr_w > MAX_ANNOTATE_DIM
        || hdr_h > MAX_ANNOTATE_DIM
        || rgb_bytes.is_none_or(|b| b > MAX_DECODE_ALLOC)
    {
        return Err(format!("annotate image dimensions out of bounds: {hdr_w}x{hdr_h}"));
    }
    let needs_resize = max_edge.is_some_and(|cap| hdr_w.max(hdr_h) > cap);
    if feedback.is_empty() && !needs_resize {
        return Ok(None);
    }
    let mut decode_reader =
        image::ImageReader::with_format(std::io::Cursor::new(jpeg), image::ImageFormat::Jpeg);
    decode_reader.limits(limits);
    let decoded = decode_reader.decode().map_err(|e| format!("annotate decode: {e}"))?;
    let mut rgb = decoded.into_rgb8();
    let (orig_w, orig_h) = rgb.dimensions();
    if orig_w == 0 || orig_h == 0 || orig_w > MAX_ANNOTATE_DIM || orig_h > MAX_ANNOTATE_DIM {
        return Err(format!("annotate image dimensions out of bounds: {orig_w}x{orig_h}"));
    }
    if let Some(cap) = max_edge
        && orig_w.max(orig_h) > cap
    {
        let scale = cap as f64 / orig_w.max(orig_h) as f64;
        let new_w = ((orig_w as f64 * scale).round() as u32).clamp(1, cap);
        let new_h = ((orig_h as f64 * scale).round() as u32).clamp(1, cap);
        rgb = image::imageops::resize(&rgb, new_w, new_h, image::imageops::FilterType::Triangle);
    }
    let (w, h) = rgb.dimensions();

    for ov in feedback.overlays.iter().take(MAX_OVERLAY_COUNT) {
        match ov.shape {
            MirroredShape::Rect { x, y, w, h } => draw_rect_overlay(&mut rgb, x, y, w, h, ov.color),
            MirroredShape::Ellipse { x, y, w, h } => {
                draw_ellipse_overlay(&mut rgb, x, y, w, h, ov.color)
            }
            MirroredShape::Line { x1, y1, x2, y2, arrow } => {
                draw_line_overlay(&mut rgb, x1, y1, x2, y2, arrow, ov.color)
            }
        }
    }

    if !feedback.user_strokes.is_empty() {
        draw_user_strokes(&mut rgb, &feedback.user_strokes);
    }

    if let Some(marker) = feedback.pointer {
        draw_pointer_marker(&mut rgb, marker);
    }

    let encoded = encode_rgb_jpeg(rgb.as_raw(), w as u16, h as u16, quality.clamp(50, 92))?;
    Ok(Some((encoded, w, h)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid_jpeg(w: u16, h: u16, color: [u8; 3]) -> Bytes {
        let mut img = RgbImage::new(w as u32, h as u32);
        for px in img.pixels_mut() {
            *px = image::Rgb(color);
        }
        encode_rgb_jpeg(img.as_raw(), w, h, 90).expect("encode solid jpeg")
    }

    #[test]
    fn empty_feedback_skips_decode() {
        let out = annotate_jpeg_for_model(b"not-even-a-jpeg", &FrameFeedback::default(), 78)
            .expect("empty feedback should short-circuit");
        assert!(out.is_none());
    }

    #[test]
    fn annotates_pointer_and_overlays_onto_jpeg() {
        let base = solid_jpeg(320, 200, [240, 240, 240]);
        let feedback = FrameFeedback {
            pointer: Some(PointerMarker { x: 0.5, y: 0.5, drag_from: Some((0.25, 0.5)) }),
            overlays: vec![
                MirroredOverlay {
                    shape: MirroredShape::Rect { x: 0.1, y: 0.1, w: 0.25, h: 0.3 },
                    color: parse_overlay_color(Some("blue"), [56, 189, 248]),
                    keep: true,
                },
                MirroredOverlay {
                    shape: MirroredShape::Ellipse { x: 0.65, y: 0.2, w: 0.2, h: 0.25 },
                    color: parse_overlay_color(Some("#2ed17a"), [46, 209, 122]),
                    keep: false,
                },
                MirroredOverlay {
                    shape: MirroredShape::Line { x1: 0.2, y1: 0.8, x2: 0.8, y2: 0.8, arrow: true },
                    color: parse_overlay_color(Some("#fc3"), [252, 199, 46]),
                    keep: false,
                },
            ],
            user_strokes: Vec::new(),
        };

        let annotated =
            annotate_jpeg_for_model(&base, &feedback, 85).expect("annotate").expect("some bytes");
        let img = image::load_from_memory(&annotated).expect("decode annotated").into_rgb8();
        assert_eq!(img.dimensions(), (320, 200));

        // Center pixel should be strongly red (crosshair).
        let center = img.get_pixel(160, 100);
        assert!(center[0] > 200 && center[1] < 90 && center[2] < 90, "center={center:?}");

        // Top edge of blue rectangle at (x=0.1*319≈32..112, y=0.1*199≈20) should be bluish.
        let rect_edge = img.get_pixel(70, 20);
        assert!(rect_edge[2] > 180 && rect_edge[0] < 120, "rect_edge={rect_edge:?}");

        // Line at y=0.8*199≈159 should show warm yellow tint.
        let line_px = img.get_pixel(160, 159);
        assert!(line_px[0] > 190 && line_px[1] > 160 && line_px[2] < 110, "line_px={line_px:?}");
    }

    #[test]
    fn handles_non_finite_and_out_of_bounds_safely() {
        let base = solid_jpeg(160, 120, [20, 24, 32]);
        let feedback = FrameFeedback {
            pointer: Some(PointerMarker {
                x: f64::NAN,
                y: 2.5,
                drag_from: Some((-5.0, f64::INFINITY)),
            }),
            overlays: vec![
                MirroredOverlay {
                    shape: MirroredShape::Rect { x: -0.5, y: 0.2, w: 5.0, h: -0.1 },
                    color: [255, 0, 0],
                    keep: false,
                },
                MirroredOverlay {
                    shape: MirroredShape::Ellipse { x: f64::INFINITY, y: 0.0, w: 0.5, h: 0.5 },
                    color: [0, 255, 0],
                    keep: false,
                },
                MirroredOverlay {
                    shape: MirroredShape::Line {
                        x1: -1.0,
                        y1: -1.0,
                        x2: 2.0,
                        y2: 2.0,
                        arrow: true,
                    },
                    color: [0, 180, 255],
                    keep: false,
                },
            ],
            user_strokes: Vec::new(),
        };
        let out = annotate_jpeg_for_model(&base, &feedback, 78)
            .expect("must not panic on weird coords")
            .expect("some bytes");
        assert!(!out.is_empty());
    }

    #[test]
    fn corrupt_jpeg_returns_err() {
        let feedback = FrameFeedback {
            pointer: Some(PointerMarker { x: 0.5, y: 0.5, drag_from: None }),
            overlays: Vec::new(),
            user_strokes: Vec::new(),
        };
        assert!(annotate_jpeg_for_model(b"invalid-jpeg-bytes", &feedback, 78).is_err());
    }

    #[test]
    fn single_pass_resize_and_annotate_short_circuits_and_scales_cleanly() {
        let base = solid_jpeg(640, 320, [240, 240, 240]);
        // No feedback and already within max_edge -> zero decode/encode.
        assert!(
            annotate_and_resize_jpeg_for_model(&base, &FrameFeedback::default(), Some(1024), 72)
                .unwrap()
                .is_none()
        );
        // Resize-only path.
        let (resized, rw, rh) =
            annotate_and_resize_jpeg_for_model(&base, &FrameFeedback::default(), Some(320), 72)
                .unwrap()
                .expect("expected resized bytes");
        assert_eq!((rw, rh), (320, 160));
        assert!(!resized.is_empty());
        // Combined resize + pointer crosshair drawn at target resolution.
        let fb = FrameFeedback {
            pointer: Some(PointerMarker { x: 0.5, y: 0.5, drag_from: None }),
            overlays: Vec::new(),
            user_strokes: Vec::new(),
        };
        let (both, bw, bh) =
            annotate_and_resize_jpeg_for_model(&base, &fb, Some(320), 72).unwrap().unwrap();
        assert_eq!((bw, bh), (320, 160));
        let img = image::load_from_memory(&both).unwrap().into_rgb8();
        let center = img.get_pixel(160, 80);
        assert!(center[0] > 200 && center[1] < 90 && center[2] < 90, "center={center:?}");
    }

    #[test]
    fn user_strokes_render_and_ignore_non_finite_safely() {
        let base = solid_jpeg(320, 200, [240, 240, 240]);
        let fb = FrameFeedback {
            user_strokes: vec![
                InkStroke { points: vec![(0.2, 0.5), (0.8, 0.5)], color: USER_INK_ORANGE },
                InkStroke {
                    points: vec![(f64::NAN, 0.2), (0.1, f64::INFINITY)],
                    color: USER_INK_ORANGE,
                },
                InkStroke { points: vec![(0.5, 0.2)], color: USER_INK_ORANGE },
            ],
            ..FrameFeedback::default()
        };
        let out = annotate_jpeg_for_model(&base, &fb, 85).unwrap().expect("annotated bytes");
        let img = image::load_from_memory(&out).unwrap().into_rgb8();
        let line_px = img.get_pixel(160, 100);
        assert!(
            line_px[0] > 200 && line_px[1] < 130 && line_px[2] < 100,
            "expected orange user stroke at center, got {line_px:?}"
        );
        let dot_px = img.get_pixel(160, 40);
        assert!(
            dot_px[0] > 200 && dot_px[1] < 130 && dot_px[2] < 100,
            "expected orange single-point dot, got {dot_px:?}"
        );
    }
}
