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

    pub fn check_bgra(
        &mut self,
        bgra: &[u8],
        width: u32,
        height: u32,
        allowed_rects: &[Rect],
    ) -> Result<f64, String> {
        if self.tripped {
            return Err(self.trip_reason.clone().unwrap_or_else(|| "frame guard tripped".into()));
        }
        let needed = (width as usize).checked_mul(height as usize).and_then(|n| n.checked_mul(4));
        if width == 0 || height == 0 || needed.is_none_or(|n| bgra.len() < n) {
            self.tripped = true;
            self.trip_reason = Some("invalid frame dimensions".to_string());
            return Err(self.trip_reason.clone().unwrap());
        }
        let padded: Vec<Rect> = allowed_rects
            .iter()
            .map(|r| Rect::new(r.x - 6.0, r.y - 6.0, r.w + 12.0, r.h + 12.0))
            .collect();

        let total = width as usize * height as usize;
        let mut lit_outside = 0usize;
        for y in 0..height {
            for x in 0..width {
                let p = dive_protocol::Point::new(x as f64, y as f64);
                if padded.iter().any(|r| r.contains(p)) {
                    continue;
                }
                let idx = (y as usize * width as usize + x as usize) * 4;
                let luma = (bgra[idx + 2] as u32 * 77
                    + bgra[idx + 1] as u32 * 150
                    + bgra[idx] as u32 * 29)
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

const MAX_INSPECT_JPEG_BYTES: usize = 16 * 1024 * 1024;
const MAX_INSPECT_IMAGE_DIM: u32 = 8_192;
const MAX_INSPECT_DECODE_ALLOC: u64 = 64 * 1024 * 1024;

/// Decodes a JPEG frame with anti-decompression-bomb limits, crops a padded region around `rect`,
/// zooms it up to 4x (capped to `max_edge`), and re-encodes as RGB JPEG (quality 82).
pub fn crop_and_zoom_jpeg(
    jpeg: &[u8],
    rect: Rect,
    max_edge: u32,
) -> Result<(Vec<u8>, u32, u32), String> {
    if !rect.x.is_finite()
        || !rect.y.is_finite()
        || !rect.w.is_finite()
        || !rect.h.is_finite()
        || rect.w <= 0.0
        || rect.h <= 0.0
    {
        return Err("invalid inspect rectangle".to_string());
    }
    if !(16..=MAX_INSPECT_IMAGE_DIM).contains(&max_edge) {
        return Err("max_edge must be within 16..=8192".to_string());
    }
    if jpeg.is_empty() || jpeg.len() > MAX_INSPECT_JPEG_BYTES {
        return Err("JPEG payload empty or exceeds size limit".to_string());
    }

    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_INSPECT_IMAGE_DIM);
    limits.max_image_height = Some(MAX_INSPECT_IMAGE_DIM);
    limits.max_alloc = Some(MAX_INSPECT_DECODE_ALLOC);

    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(jpeg), image::ImageFormat::Jpeg);
    reader.limits(limits.clone());
    let (src_w, src_h) =
        reader.into_dimensions().map_err(|e| format!("JPEG header read failed: {e}"))?;
    let rgb_bytes = (src_w as u64).checked_mul(src_h as u64).and_then(|n| n.checked_mul(3));
    if src_w == 0
        || src_h == 0
        || src_w > MAX_INSPECT_IMAGE_DIM
        || src_h > MAX_INSPECT_IMAGE_DIM
        || rgb_bytes.is_none_or(|b| b > MAX_INSPECT_DECODE_ALLOC)
    {
        return Err("JPEG dimensions exceed RGB8 memory limit".to_string());
    }

    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(jpeg), image::ImageFormat::Jpeg);
    reader.limits(limits.clone());
    let img = reader.decode().map_err(|e| format!("JPEG decode failed: {e}"))?.into_rgb8();

    let crop = padded_crop(rect, 12.0, img.width(), img.height());
    if crop.w <= 0.0
        || crop.h <= 0.0
        || crop.x >= img.width() as f64
        || crop.y >= img.height() as f64
    {
        return Err("inspect crop outside image bounds".to_string());
    }
    let x0 = crop.x.floor() as u32;
    let y0 = crop.y.floor() as u32;
    let cw = (crop.w.ceil() as u32).clamp(1, img.width() - x0);
    let ch = (crop.h.ceil() as u32).clamp(1, img.height() - y0);
    let cropped = image::imageops::crop_imm(&img, x0, y0, cw, ch).to_image();

    // Uniform aspect-ratio-preserving scale: upscale up to 4x when smaller than max_edge,
    // or downscale proportionally when larger than max_edge.
    let long = cw.max(ch) as f64;
    let scale = (max_edge as f64 / long).min(4.0);
    let zw = ((cw as f64 * scale).round() as u32).clamp(1, max_edge);
    let zh = ((ch as f64 * scale).round() as u32).clamp(1, max_edge);
    let resized = image::imageops::resize(&cropped, zw, zh, image::imageops::FilterType::Triangle);

    let zw_u16 = u16::try_from(zw).map_err(|_| "zoom width exceeds u16".to_string())?;
    let zh_u16 = u16::try_from(zh).map_err(|_| "zoom height exceeds u16".to_string())?;
    let mut out = Vec::new();
    let encoder = jpeg_encoder::Encoder::new(&mut out, 82);
    encoder
        .encode(resized.as_raw(), zw_u16, zh_u16, jpeg_encoder::ColorType::Rgb)
        .map_err(|e| format!("JPEG encode failed: {e}"))?;
    Ok((out, zw, zh))
}

/// Downscales a JPEG frame so `max(width, height) <= max_edge` while preserving aspect ratio
/// and enforcing anti-decompression-bomb decode limits. Returns `Ok(None)` when the frame is
/// already within `max_edge` (zero re-encode overhead).
pub fn downscale_jpeg_max_edge(
    jpeg: &[u8],
    max_edge: u32,
) -> Result<Option<(Vec<u8>, u32, u32)>, String> {
    if !(256..=MAX_INSPECT_IMAGE_DIM).contains(&max_edge) {
        return Err("max_edge must be within 256..=8192".to_string());
    }
    if jpeg.is_empty() || jpeg.len() > MAX_INSPECT_JPEG_BYTES {
        return Err("JPEG payload empty or exceeds size limit".to_string());
    }

    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_INSPECT_IMAGE_DIM);
    limits.max_image_height = Some(MAX_INSPECT_IMAGE_DIM);
    limits.max_alloc = Some(MAX_INSPECT_DECODE_ALLOC);

    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(jpeg), image::ImageFormat::Jpeg);
    reader.limits(limits.clone());
    let (src_w, src_h) =
        reader.into_dimensions().map_err(|e| format!("JPEG header read failed: {e}"))?;
    let rgb_bytes = (src_w as u64).checked_mul(src_h as u64).and_then(|n| n.checked_mul(3));
    if src_w == 0
        || src_h == 0
        || src_w > MAX_INSPECT_IMAGE_DIM
        || src_h > MAX_INSPECT_IMAGE_DIM
        || rgb_bytes.is_none_or(|b| b > MAX_INSPECT_DECODE_ALLOC)
    {
        return Err("JPEG dimensions exceed RGB8 memory limit".to_string());
    }
    if src_w.max(src_h) <= max_edge {
        return Ok(None);
    }

    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(jpeg), image::ImageFormat::Jpeg);
    reader.limits(limits);
    let img = reader.decode().map_err(|e| format!("JPEG decode failed: {e}"))?.into_rgb8();

    let scale = max_edge as f64 / src_w.max(src_h) as f64;
    let new_w = ((src_w as f64 * scale).round() as u32).clamp(1, max_edge);
    let new_h = ((src_h as f64 * scale).round() as u32).clamp(1, max_edge);
    let resized =
        image::imageops::resize(&img, new_w, new_h, image::imageops::FilterType::Triangle);

    let nw_u16 = u16::try_from(new_w).map_err(|_| "width exceeds u16".to_string())?;
    let nh_u16 = u16::try_from(new_h).map_err(|_| "height exceeds u16".to_string())?;
    let mut out = Vec::new();
    let encoder = jpeg_encoder::Encoder::new(&mut out, 82);
    encoder
        .encode(resized.as_raw(), nw_u16, nh_u16, jpeg_encoder::ColorType::Rgb)
        .map_err(|e| format!("JPEG encode failed: {e}"))?;
    Ok(Some((out, new_w, new_h)))
}

/// Decides whether a dirty bounding box warrants sending a localized delta crop
/// instead of a full frame (smaller than 45% of total frame area and at least 16×16 px).
pub fn should_send_delta_crop(changed_rect: Rect, frame_w: u32, frame_h: u32) -> bool {
    if frame_w == 0
        || frame_h == 0
        || !changed_rect.x.is_finite()
        || !changed_rect.y.is_finite()
        || !changed_rect.w.is_finite()
        || !changed_rect.h.is_finite()
        || changed_rect.w < 16.0
        || changed_rect.h < 16.0
    {
        return false;
    }
    let fw = frame_w as f64;
    let fh = frame_h as f64;
    let x0 = changed_rect.x.clamp(0.0, fw);
    let y0 = changed_rect.y.clamp(0.0, fh);
    let x1 = (changed_rect.x + changed_rect.w).clamp(0.0, fw);
    let y1 = (changed_rect.y + changed_rect.h).clamp(0.0, fh);
    let cw = (x1 - x0).max(0.0);
    let ch = (y1 - y0).max(0.0);
    if cw < 16.0 || ch < 16.0 {
        return false;
    }
    let fraction = (cw * ch) / (fw * fh);
    fraction > 0.0 && fraction < 0.45
}

/// Exact source crop coordinates and encoded output dimensions for a localized delta JPEG.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeltaCrop {
    pub jpeg: Vec<u8>,
    pub src_x: u32,
    pub src_y: u32,
    pub src_w: u32,
    pub src_h: u32,
    pub out_w: u32,
    pub out_h: u32,
}

/// Decodes a JPEG frame with anti-decompression-bomb limits and returns a compact padded
/// RGB JPEG crop (quality 70, downscale-only) plus exact `(src_x, src_y, src_w, src_h, out_w, out_h)`
/// when `changed_rect` covers `< 45%` of the frame.
pub fn diff_box_crop_jpeg_with_rect(
    jpeg: &[u8],
    changed_rect: Rect,
    frame_w: u32,
    frame_h: u32,
    max_edge: u32,
) -> Result<Option<DeltaCrop>, String> {
    if !should_send_delta_crop(changed_rect, frame_w, frame_h) {
        return Ok(None);
    }
    if !(16..=MAX_INSPECT_IMAGE_DIM).contains(&max_edge) {
        return Err("max_edge must be within 16..=8192".to_string());
    }
    if jpeg.is_empty() || jpeg.len() > MAX_INSPECT_JPEG_BYTES {
        return Err("JPEG payload empty or exceeds size limit".to_string());
    }

    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_INSPECT_IMAGE_DIM);
    limits.max_image_height = Some(MAX_INSPECT_IMAGE_DIM);
    limits.max_alloc = Some(MAX_INSPECT_DECODE_ALLOC);

    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(jpeg), image::ImageFormat::Jpeg);
    reader.limits(limits.clone());
    let (src_w, src_h) =
        reader.into_dimensions().map_err(|e| format!("JPEG header read failed: {e}"))?;
    if src_w != frame_w || src_h != frame_h {
        return Err("JPEG dimensions do not match caller frame dimensions".to_string());
    }
    let rgb_bytes = (src_w as u64).checked_mul(src_h as u64).and_then(|n| n.checked_mul(3));
    if src_w == 0
        || src_h == 0
        || src_w > MAX_INSPECT_IMAGE_DIM
        || src_h > MAX_INSPECT_IMAGE_DIM
        || rgb_bytes.is_none_or(|b| b > MAX_INSPECT_DECODE_ALLOC)
    {
        return Err("JPEG dimensions exceed RGB8 memory limit".to_string());
    }

    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(jpeg), image::ImageFormat::Jpeg);
    reader.limits(limits);
    let img = reader.decode().map_err(|e| format!("JPEG decode failed: {e}"))?.into_rgb8();

    let crop = padded_crop(changed_rect, 32.0, img.width(), img.height());
    if crop.w <= 0.0
        || crop.h <= 0.0
        || crop.x >= img.width() as f64
        || crop.y >= img.height() as f64
    {
        return Ok(None);
    }
    let padded_frac = (crop.w * crop.h) / ((img.width() as f64) * (img.height() as f64));
    if padded_frac >= 0.75 {
        return Ok(None);
    }
    let x0 = crop.x.floor() as u32;
    let y0 = crop.y.floor() as u32;
    let cw = (crop.w.ceil() as u32).clamp(1, img.width() - x0);
    let ch = (crop.h.ceil() as u32).clamp(1, img.height() - y0);
    let cropped = image::imageops::crop_imm(&img, x0, y0, cw, ch).to_image();

    // Downscale-only so delta crops never waste bandwidth upscaling small regions.
    let long = cw.max(ch) as f64;
    let (out_img, zw, zh) = if long > max_edge as f64 {
        let scale = max_edge as f64 / long;
        let dw = ((cw as f64 * scale).round() as u32).clamp(1, max_edge);
        let dh = ((ch as f64 * scale).round() as u32).clamp(1, max_edge);
        let resized =
            image::imageops::resize(&cropped, dw, dh, image::imageops::FilterType::Triangle);
        (resized, dw, dh)
    } else {
        (cropped, cw, ch)
    };

    let zw_u16 = u16::try_from(zw).map_err(|_| "delta width exceeds u16".to_string())?;
    let zh_u16 = u16::try_from(zh).map_err(|_| "delta height exceeds u16".to_string())?;
    let mut out = Vec::new();
    let encoder = jpeg_encoder::Encoder::new(&mut out, 70);
    encoder
        .encode(out_img.as_raw(), zw_u16, zh_u16, jpeg_encoder::ColorType::Rgb)
        .map_err(|e| format!("JPEG encode failed: {e}"))?;
    Ok(Some(DeltaCrop {
        jpeg: out,
        src_x: x0,
        src_y: y0,
        src_w: cw,
        src_h: ch,
        out_w: zw,
        out_h: zh,
    }))
}

/// Decodes a JPEG frame with anti-decompression-bomb limits and returns a compact padded
/// RGB JPEG crop (quality 70, downscale-only) when `changed_rect` covers `< 45%` of the frame.
pub fn diff_box_crop_jpeg(
    jpeg: &[u8],
    changed_rect: Rect,
    frame_w: u32,
    frame_h: u32,
    max_edge: u32,
) -> Result<Option<(Vec<u8>, u32, u32)>, String> {
    Ok(diff_box_crop_jpeg_with_rect(jpeg, changed_rect, frame_w, frame_h, max_edge)?
        .map(|d| (d.jpeg, d.out_w, d.out_h)))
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

    #[test]
    fn crop_and_zoom_jpeg_produces_zoomed_valid_jpeg() {
        let mut src = vec![0u8; 120 * 80 * 3];
        for y in 0..80 {
            for x in 0..120 {
                let i = (y * 120 + x) * 3;
                src[i] = (x * 2) as u8;
                src[i + 1] = (y * 3) as u8;
                src[i + 2] = 180;
            }
        }
        let mut jpeg = Vec::new();
        jpeg_encoder::Encoder::new(&mut jpeg, 85)
            .encode(&src, 120, 80, jpeg_encoder::ColorType::Rgb)
            .unwrap();

        let (out, zw, zh) =
            crop_and_zoom_jpeg(&jpeg, Rect::new(30.0, 20.0, 20.0, 20.0), 640).unwrap();
        assert!(!out.is_empty());
        assert!(zw > 20 && zw <= 640);
        assert!(zh > 20 && zh <= 640);
        let decoded = image::load_from_memory_with_format(&out, image::ImageFormat::Jpeg).unwrap();
        assert_eq!(decoded.width(), zw);
        assert_eq!(decoded.height(), zh);

        // Reject invalid rects & empty payload
        assert!(crop_and_zoom_jpeg(&[], Rect::new(0.0, 0.0, 10.0, 10.0), 640).is_err());
        assert!(crop_and_zoom_jpeg(&jpeg, Rect::new(f64::NAN, 0.0, 10.0, 10.0), 640).is_err());
    }

    #[test]
    fn diff_box_crop_shrinks_localized_change_and_skips_fullscreen() {
        let mut src = vec![0u8; 640 * 400 * 3];
        for y in 0..400 {
            for x in 0..640 {
                let i = (y * 640 + x) * 3;
                src[i] = ((x * 5 + y * 3) & 255) as u8;
                src[i + 1] = ((x * 7 + y * 11) & 255) as u8;
                src[i + 2] = ((x * 13 + y * 2) & 255) as u8;
            }
        }
        let mut full_jpeg = Vec::new();
        jpeg_encoder::Encoder::new(&mut full_jpeg, 72)
            .encode(&src, 640, 400, jpeg_encoder::ColorType::Rgb)
            .unwrap();

        // Localized 80×60 change => padded 144×124 valid JPEG smaller than full frame.
        let (crop_jpeg, cw, ch) =
            diff_box_crop_jpeg(&full_jpeg, Rect::new(100.0, 80.0, 80.0, 60.0), 640, 400, 768)
                .unwrap()
                .expect("expected delta crop for small change");
        assert!(cw < 640 && ch < 400);
        assert!(crop_jpeg.len() < full_jpeg.len());
        let decoded =
            image::load_from_memory_with_format(&crop_jpeg, image::ImageFormat::Jpeg).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (cw, ch));

        // Large change (>= 45%) => Ok(None).
        assert!(
            diff_box_crop_jpeg(&full_jpeg, Rect::new(0.0, 0.0, 500.0, 300.0), 640, 400, 768)
                .unwrap()
                .is_none()
        );
        // Tiny / NaN / zero frame => Ok(None).
        assert!(
            diff_box_crop_jpeg(&full_jpeg, Rect::new(10.0, 10.0, 8.0, 8.0), 640, 400, 768)
                .unwrap()
                .is_none()
        );
        assert!(
            diff_box_crop_jpeg(&full_jpeg, Rect::new(f64::NAN, 10.0, 80.0, 60.0), 640, 400, 768)
                .unwrap()
                .is_none()
        );
        // Empty JPEG for a valid localized box => Err (fail closed).
        assert!(
            diff_box_crop_jpeg(&[], Rect::new(100.0, 80.0, 80.0, 60.0), 640, 400, 768).is_err()
        );
    }

    #[test]
    fn downscale_jpeg_max_edge_preserves_aspect_and_skips_small_frames() {
        let mut src = vec![0u8; 2560 * 1440 * 3];
        for i in (0..src.len()).step_by(3) {
            src[i] = 40;
            src[i + 1] = 120;
            src[i + 2] = 200;
        }
        let mut big_jpeg = Vec::new();
        jpeg_encoder::Encoder::new(&mut big_jpeg, 70)
            .encode(&src, 2560, 1440, jpeg_encoder::ColorType::Rgb)
            .unwrap();

        let (scaled, nw, nh) = downscale_jpeg_max_edge(&big_jpeg, 1280).unwrap().unwrap();
        assert_eq!((nw, nh), (1280, 720));
        let dec = image::load_from_memory_with_format(&scaled, image::ImageFormat::Jpeg).unwrap();
        assert_eq!((dec.width(), dec.height()), (1280, 720));

        // Frame already within limit => Ok(None) (zero re-encode).
        let small_src = vec![100u8; 800 * 600 * 3];
        let mut small_jpeg = Vec::new();
        jpeg_encoder::Encoder::new(&mut small_jpeg, 70)
            .encode(&small_src, 800, 600, jpeg_encoder::ColorType::Rgb)
            .unwrap();
        assert!(downscale_jpeg_max_edge(&small_jpeg, 1280).unwrap().is_none());

        // Invalid bounds / empty input fail closed.
        assert!(downscale_jpeg_max_edge(&[], 1280).is_err());
        assert!(downscale_jpeg_max_edge(&small_jpeg, 100).is_err());
    }

    #[test]
    fn frame_guard_check_bgra_matches_check_rgb() {
        let allowed = [Rect::new(0.0, 0.0, 10.0, 10.0)];
        let (w, h) = (40u32, 40u32);
        let mut rgb = vec![0u8; (w * h * 3) as usize];
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        for px in bgra.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        // Dark pass.
        let mut g_rgb = FrameGuard::default();
        let mut g_bgra = FrameGuard::default();
        assert_eq!(g_rgb.check_rgb(&rgb, w, h, &allowed), g_bgra.check_bgra(&bgra, w, h, &allowed));
        // Bright pixel outside allowed area trips both identically.
        for y in 20..30 {
            for x in 20..30 {
                let ri = ((y * w + x) * 3) as usize;
                rgb[ri] = 220;
                rgb[ri + 1] = 100;
                rgb[ri + 2] = 40;
                let bi = ((y * w + x) * 4) as usize;
                bgra[bi] = 40;
                bgra[bi + 1] = 100;
                bgra[bi + 2] = 220;
                bgra[bi + 3] = 255;
            }
        }
        let r_err = g_rgb.check_rgb(&rgb, w, h, &allowed).unwrap_err();
        let b_err = g_bgra.check_bgra(&bgra, w, h, &allowed).unwrap_err();
        assert_eq!(r_err, b_err);
        assert!(g_bgra.is_tripped());
    }
}
