use crate::permissions::check_permissions;
use crate::process::MacProcessProbe;
use dive_action::ProcessProbe;
use dive_capture::{
    CaptureBackend, CaptureScope, ChangeGate, Frame, encode_rgb_jpeg, mask_rects_bgra,
};
use dive_protocol::{DisplayGeometry, Point, Rect};
use parking_lot::Mutex;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const DEFAULT_MAX_EDGE: u32 = 1280;
pub const DEFAULT_JPEG_QUALITY: u8 = 70;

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
    for c in bgra.chunks_exact(4) {
        rgb.push(c[2]);
        rgb.push(c[1]);
        rgb.push(c[0]);
    }
    rgb
}

/// Native macOS ScreenCaptureKit capture backend with Retina mapping, change gate,
/// PID-reuse binding check, explicit 32-bit BGRA config, and in-place password masking.
pub struct MacCapture {
    seq: Mutex<u64>,
    gate: Mutex<ChangeGate>,
    frame_guard: Mutex<dive_vision::FrameGuard>,
    secure_rects: Arc<Mutex<Vec<Rect>>>,
    max_edge: u32,
    quality: u8,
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
        }
    }

    pub fn reset_frame_guard(&self) {
        *self.frame_guard.lock() = dive_vision::FrameGuard::default();
    }

    pub fn set_secure_rects(&self, rects: Vec<Rect>) {
        *self.secure_rects.lock() = rects;
    }
}

impl CaptureBackend for MacCapture {
    fn displays(&self) -> Vec<DisplayGeometry> {
        #[cfg(target_os = "macos")]
        {
            use objc2_core_graphics::{CGDisplayBounds, CGDisplayCopyDisplayMode};

            #[link(name = "CoreGraphics", kind = "framework")]
            unsafe extern "C" {
                fn CGGetActiveDisplayList(
                    max_displays: u32,
                    active_displays: *mut u32,
                    display_count: *mut u32,
                ) -> i32;
            }

            let mut ids = [0u32; 16];
            let mut count = 0u32;
            let err = unsafe { CGGetActiveDisplayList(16, ids.as_mut_ptr(), &mut count) };
            if err != 0 {
                return Vec::new();
            }
            let mut out = Vec::with_capacity(count as usize);
            for &id in &ids[..count.min(16) as usize] {
                let b = CGDisplayBounds(id);
                let scale = CGDisplayCopyDisplayMode(id)
                    .map(|mode| {
                        let pw =
                            objc2_core_graphics::CGDisplayMode::pixel_width(Some(&mode)) as f64;
                        let lw = objc2_core_graphics::CGDisplayMode::width(Some(&mode)) as f64;
                        if lw > 0.0 { pw / lw } else { 1.0 }
                    })
                    .unwrap_or(1.0);
                out.push(DisplayGeometry {
                    id,
                    width_pt: b.size.width,
                    height_pt: b.size.height,
                    scale,
                    origin: Point::new(b.origin.x, b.origin.y),
                });
            }
            out
        }
        #[cfg(not(target_os = "macos"))]
        {
            Vec::new()
        }
    }

    fn reset_frame_guard(&self) {
        self.reset_frame_guard();
    }

    fn grab(&self, scope: CaptureScope) -> Result<Frame, String> {
        if !check_permissions().screen_recording {
            return Err("screen recording permission required".to_string());
        }
        if let CaptureScope::Private(binding) = scope {
            let live = MacProcessProbe.start_time_us(binding.pid);
            if live != Some(binding.start_time_us) {
                return Err("target process exited or PID was reused".to_string());
            }
        }

        #[cfg(target_os = "macos")]
        {
            let (raw_bgra, raw_w, raw_h, display) = capture_sck_bgra(scope)?;
            let (mut bgra, w, h) = downscale_bgra(&raw_bgra, raw_w, raw_h, self.max_edge);
            if w == 0 || h == 0 || w > u16::MAX as u32 || h > u16::MAX as u32 {
                return Err("captured frame dimensions invalid".to_string());
            }

            let global_secure = self.secure_rects.lock().clone();
            if !global_secure.is_empty() {
                let Some(disp) = &display else {
                    return Err("cannot mask secure fields without display geometry".to_string());
                };
                let Some(mapping) = dive_protocol::Mapping::new(disp.clone(), w, h) else {
                    return Err("cannot mask secure fields without valid mapping".to_string());
                };
                let shot_rects: Vec<Rect> =
                    global_secure.into_iter().map(|r| mapping.rect_to_shot(r)).collect();
                mask_rects_bgra(&mut bgra, w, h, &shot_rects);
            }

            let rgb = bgra_to_rgb(&bgra);

            // Fail-closed privacy guard in Private scope: validate each individual layer-0
            // window rect (NOT a union box!) before updating ChangeGate or encoding JPEG.
            if let CaptureScope::Private(binding) = scope {
                let wins = crate::windows::list_onscreen_windows();
                let allowed_shot: Vec<Rect> = match display.as_ref() {
                    Some(disp) => match dive_protocol::Mapping::new(disp.clone(), w, h) {
                        Some(m) => wins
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
                    .check_rgb(&rgb, w, h, &allowed_shot)
                    .map_err(|r| format!("private capture FrameGuard tripped: {r}"))?;
            }

            let changed_rect = self.gate.lock().check_bgra(&bgra, w, h);
            let jpeg = encode_rgb_jpeg(&rgb, w as u16, h as u16, self.quality)?;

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
fn capture_sck_bgra(
    scope: CaptureScope,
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
            let wins = crate::windows::list_onscreen_windows();
            let target_win = wins.iter().find(|w| w.layer == 0 && w.pid == binding.pid);
            let mut matched = None;
            if let Some(tw) = target_win {
                let mut best_area = 0.0_f64;
                for i in 0..displays.count() {
                    let cand = displays.objectAtIndex(i);
                    let df = CGDisplayBounds(unsafe { cand.displayID() });
                    let ix0 = tw.bounds.x.max(df.origin.x);
                    let iy0 = tw.bounds.y.max(df.origin.y);
                    let ix1 = (tw.bounds.x + tw.bounds.w).min(df.origin.x + df.size.width);
                    let iy1 = (tw.bounds.y + tw.bounds.h).min(df.origin.y + df.size.height);
                    let area = (ix1 - ix0).max(0.0) * (iy1 - iy0).max(0.0);
                    if area > best_area {
                        best_area = area;
                        matched = Some(cand);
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

    let filter = match scope {
        CaptureScope::FullScreen => {
            let empty_windows = NSArray::new();
            unsafe {
                SCContentFilter::initWithDisplay_excludingWindows(
                    SCContentFilter::alloc(),
                    &display,
                    &empty_windows,
                )
            }
        }
        CaptureScope::Private(binding) => {
            let pid_i32 = i32::try_from(binding.pid).map_err(|_| "invalid target pid")?;
            let apps = unsafe { content.applications() };
            let mut target_app = None;
            for i in 0..apps.count() {
                let candidate = apps.objectAtIndex(i);
                let cpid: i32 = unsafe { objc2::msg_send![&candidate, processID] };
                if cpid == pid_i32 {
                    target_app = Some(candidate);
                    break;
                }
            }
            let target_app = target_app.ok_or("target app not found in shareable content")?;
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
    unsafe {
        cfg.setWidth((disp_frame.size.width as usize).max(1));
        cfg.setHeight((disp_frame.size.height as usize).max(1));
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
    if w == 0 || h == 0 || w > u16::MAX as u32 || h > u16::MAX as u32 {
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
    let mut bgra = vec![0u8; total_bytes];
    for y in 0..h_usize {
        let src_start = y.checked_mul(bpr).ok_or("stride overflow")?;
        let src_end = src_start.checked_add(row_bytes).ok_or("row end overflow")?;
        if src_end > slice.len() {
            return Err("CGImage backing buffer shorter than expected".to_string());
        }
        let dst_start = y * row_bytes;
        bgra[dst_start..dst_start + row_bytes].copy_from_slice(&slice[src_start..src_end]);
    }
    let scale = if disp_frame.size.width > 0.0 { w as f64 / disp_frame.size.width } else { 1.0 };
    let mut geom = disp_geom;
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
}
