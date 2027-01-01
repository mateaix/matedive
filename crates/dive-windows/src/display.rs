//! Pure Effective DPI scaling, coordinate conversion, and monitor enumeration helpers.
//!
//! Under Windows Per-Monitor V2 DPI awareness, `DisplayGeometry` stores **physical
//! virtual-desktop pixel coordinates** (`origin`, `width_pt`, `height_pt`) along with the
//! true effective DPI factor in `scale` (`dpi_x / 96.0`). This keeps `EnumDisplayMonitors`,
//! `BitBlt`, UIA `CurrentBoundingRectangle`, `WindowFromPoint`, `SendInput` virtual-desktop
//! normalization, `MSLLHOOKSTRUCT.pt`, and `GetCursorPos` in a single gap-free coordinate
//! space across mixed-DPI multi-monitor topologies. WebView2 overlay CSS conversions happen
//! explicitly via the helpers below.

use dive_protocol::{DisplayGeometry, Point, Rect};

const BASE_WINDOWS_DPI: f64 = 96.0;

/// Converts a `GetDpiForMonitor` `HRESULT` + `dpi_x` into a validated effective scale factor.
/// Returns `None` on non-zero `HRESULT`, zero/unreasonable DPI, or non-finite values.
pub fn effective_dpi_scale(hresult: i32, dpi_x: u32) -> Option<f64> {
    if hresult != 0 || dpi_x == 0 || dpi_x > 960 {
        return None;
    }
    let scale = dpi_x as f64 / BASE_WINDOWS_DPI;
    if scale.is_finite() && scale > 0.0 { Some(scale) } else { None }
}

/// Returns a validated positive finite scale factor, defaulting to `1.0`.
pub fn sanitized_scale(scale: f64) -> f64 {
    if scale.is_finite() && scale > 0.0 { scale } else { 1.0 }
}

/// Converts a Windows physical-pixel `DisplayGeometry` into local WebView2 CSS logical size.
pub fn local_css_size(display: &DisplayGeometry) -> (f64, f64) {
    let s = sanitized_scale(display.scale);
    (display.width_pt / s, display.height_pt / s)
}

/// Maps a global Win32 physical-pixel point into display-local WebView2 CSS coordinates.
pub fn physical_to_local_css_pt(display: &DisplayGeometry, global_px: Point) -> Point {
    let s = sanitized_scale(display.scale);
    Point::new((global_px.x - display.origin.x) / s, (global_px.y - display.origin.y) / s)
}

/// Maps a global Win32 physical-pixel rectangle into display-local WebView2 CSS coordinates.
pub fn physical_to_local_css_rect(display: &DisplayGeometry, global_px: Rect) -> Rect {
    let s = sanitized_scale(display.scale);
    Rect::new(
        (global_px.x - display.origin.x) / s,
        (global_px.y - display.origin.y) / s,
        global_px.w / s,
        global_px.h / s,
    )
}

/// Maps a display-local WebView2 CSS rectangle into global Win32 physical-pixel coordinates.
pub fn local_css_to_physical_rect(display: &DisplayGeometry, local_css: Rect) -> Rect {
    let s = sanitized_scale(display.scale);
    Rect::new(
        display.origin.x + local_css.x * s,
        display.origin.y + local_css.y * s,
        local_css.w * s,
        local_css.h * s,
    )
}

/// Selects the display with the largest positive intersection area with `rect`,
/// falling back to the display containing its center if non-empty.
pub fn display_for_rect(displays: &[DisplayGeometry], rect: Rect) -> Option<&DisplayGeometry> {
    if ![rect.x, rect.y, rect.w, rect.h].into_iter().all(f64::is_finite)
        || rect.w <= 0.0
        || rect.h <= 0.0
    {
        return None;
    }
    let rx1 = rect.x + rect.w;
    let ry1 = rect.y + rect.h;
    let mut best: Option<(&DisplayGeometry, f64)> = None;
    for d in displays {
        if ![d.origin.x, d.origin.y, d.width_pt, d.height_pt].into_iter().all(f64::is_finite)
            || d.width_pt <= 0.0
            || d.height_pt <= 0.0
        {
            continue;
        }
        let ix0 = rect.x.max(d.origin.x);
        let iy0 = rect.y.max(d.origin.y);
        let ix1 = rx1.min(d.origin.x + d.width_pt);
        let iy1 = ry1.min(d.origin.y + d.height_pt);
        let area = (ix1 - ix0).max(0.0) * (iy1 - iy0).max(0.0);
        if area > 0.0 && best.is_none_or(|(_, b_area)| area > b_area) {
            best = Some((d, area));
        }
    }
    if let Some((d, _)) = best {
        return Some(d);
    }
    let cx = rect.x + rect.w / 2.0;
    let cy = rect.y + rect.h / 2.0;
    displays.iter().find(|d| {
        cx >= d.origin.x
            && cx < d.origin.x + d.width_pt
            && cy >= d.origin.y
            && cy < d.origin.y + d.height_pt
    })
}

/// Distinct outcome for `EnumDisplayMonitors` so API failures never masquerade as 0 displays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnumerationOutcome {
    Completed,
    MonitorInfoUnreadable,
    DpiUnreadable,
    EnumerationFailed,
}

/// Classifies monitor enumeration results fail-closed.
pub fn classify_enumeration(
    enumerated_ok: bool,
    info_read_failed: bool,
    dpi_read_failed: bool,
) -> EnumerationOutcome {
    if info_read_failed {
        EnumerationOutcome::MonitorInfoUnreadable
    } else if dpi_read_failed {
        EnumerationOutcome::DpiUnreadable
    } else if !enumerated_ok {
        EnumerationOutcome::EnumerationFailed
    } else {
        EnumerationOutcome::Completed
    }
}

/// Computes `(top, right, bottom, left)` logical CSS-pixel safe-area insets for a Windows
/// display given its physical-pixel `rcWork` rectangle (top-left virtual-desktop origin).
pub fn compute_work_area_safe_insets_css(
    display: &DisplayGeometry,
    work_area_px: Rect,
) -> (f64, f64, f64, f64) {
    let finite = [
        display.origin.x,
        display.origin.y,
        display.width_pt,
        display.height_pt,
        work_area_px.x,
        work_area_px.y,
        work_area_px.w,
        work_area_px.h,
    ]
    .iter()
    .all(|v| v.is_finite());
    if !finite
        || display.width_pt <= 0.0
        || display.height_pt <= 0.0
        || work_area_px.w <= 0.0
        || work_area_px.h <= 0.0
    {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let scale = sanitized_scale(display.scale);
    let dx0 = display.origin.x;
    let dy0 = display.origin.y;
    let dx1 = dx0 + display.width_pt;
    let dy1 = dy0 + display.height_pt;
    let ix0 = dx0.max(work_area_px.x);
    let iy0 = dy0.max(work_area_px.y);
    let ix1 = dx1.min(work_area_px.x + work_area_px.w);
    let iy1 = dy1.min(work_area_px.y + work_area_px.h);
    if ix1 <= ix0 || iy1 <= iy0 {
        return (0.0, 0.0, 0.0, 0.0);
    }
    (
        (iy0 - dy0).max(0.0) / scale,
        (dx1 - ix1).max(0.0) / scale,
        (dy1 - iy1).max(0.0) / scale,
        (ix0 - dx0).max(0.0) / scale,
    )
}

/// Places the primary display (origin `(0, 0)`) first while preserving deterministic ordering.
pub fn sort_displays_primary_first(displays: &mut [DisplayGeometry]) {
    displays.sort_by(|a, b| {
        let a_primary = a.origin.x == 0.0 && a.origin.y == 0.0;
        let b_primary = b.origin.x == 0.0 && b.origin.y == 0.0;
        b_primary.cmp(&a_primary).then_with(|| a.id.cmp(&b.id))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effective_dpi_and_enumeration_fail_closed_cleanly() {
        assert_eq!(effective_dpi_scale(0, 96), Some(1.0));
        assert_eq!(effective_dpi_scale(0, 120), Some(1.25));
        assert_eq!(effective_dpi_scale(0, 144), Some(1.5));
        assert_eq!(effective_dpi_scale(0, 192), Some(2.0));
        assert_eq!(effective_dpi_scale(0, 960), Some(10.0));
        assert_eq!(effective_dpi_scale(0, 961), None);
        assert_eq!(effective_dpi_scale(-1, 96), None);
        assert_eq!(effective_dpi_scale(0, 0), None);
        assert_eq!(effective_dpi_scale(0, 9999), None);

        assert_eq!(classify_enumeration(true, false, false), EnumerationOutcome::Completed);
        assert_eq!(
            classify_enumeration(false, false, false),
            EnumerationOutcome::EnumerationFailed
        );
        assert_eq!(
            classify_enumeration(false, true, false),
            EnumerationOutcome::MonitorInfoUnreadable
        );
        assert_eq!(classify_enumeration(true, false, true), EnumerationOutcome::DpiUnreadable);

        let mut list = vec![
            DisplayGeometry {
                id: 2,
                width_pt: 1920.0,
                height_pt: 1080.0,
                scale: 1.0,
                origin: Point::new(-1920.0, 0.0),
            },
            DisplayGeometry {
                id: 1,
                width_pt: 3840.0,
                height_pt: 2160.0,
                scale: 1.5,
                origin: Point::new(0.0, 0.0),
            },
        ];
        sort_displays_primary_first(&mut list);
        assert_eq!(list[0].id, 1);
        assert_eq!(list[1].id, 2);
    }

    #[test]
    fn converts_physical_and_css_coords_across_mixed_dpi_monitors() {
        assert_eq!(sanitized_scale(0.0), 1.0);
        assert_eq!(sanitized_scale(-1.5), 1.0);
        assert_eq!(sanitized_scale(f64::NAN), 1.0);
        assert_eq!(sanitized_scale(1.25), 1.25);

        let primary_200 = DisplayGeometry {
            id: 1,
            width_pt: 3840.0,
            height_pt: 2160.0,
            scale: 2.0,
            origin: Point::new(0.0, 0.0),
        };
        assert_eq!(local_css_size(&primary_200), (1920.0, 1080.0));
        assert_eq!(
            physical_to_local_css_pt(&primary_200, Point::new(1920.0, 1080.0)),
            Point::new(960.0, 540.0)
        );
        let css_rect = Rect::new(100.0, 50.0, 200.0, 80.0);
        let px_rect = local_css_to_physical_rect(&primary_200, css_rect);
        assert_eq!(px_rect, Rect::new(200.0, 100.0, 400.0, 160.0));
        assert_eq!(physical_to_local_css_rect(&primary_200, px_rect), css_rect);

        // Secondary 125% monitor placed to the left of primary (negative physical origin).
        let secondary_125 = DisplayGeometry {
            id: 2,
            width_pt: 1920.0,
            height_pt: 1080.0,
            scale: 1.25,
            origin: Point::new(-1920.0, 120.0),
        };
        assert_eq!(local_css_size(&secondary_125), (1536.0, 864.0));
        let local = physical_to_local_css_pt(&secondary_125, Point::new(-1670.0, 245.0));
        assert!((local.x - 200.0).abs() < 1e-6);
        assert!((local.y - 100.0).abs() < 1e-6);
        let back = local_css_to_physical_rect(&secondary_125, Rect::new(200.0, 100.0, 80.0, 40.0));
        assert_eq!(back, Rect::new(-1670.0, 245.0, 100.0, 50.0));

        // 150% DPI & display_for_rect selection across mixed-DPI monitors.
        let disp_150 = DisplayGeometry {
            id: 3,
            width_pt: 2560.0,
            height_pt: 1440.0,
            scale: 1.5,
            origin: Point::new(3840.0, 0.0),
        };
        let all = [primary_200, secondary_125, disp_150];
        assert_eq!(
            display_for_rect(&all, Rect::new(-1000.0, 200.0, 400.0, 300.0)).map(|d| d.id),
            Some(2)
        );
        assert_eq!(
            display_for_rect(&all, Rect::new(3700.0, 100.0, 600.0, 300.0)).map(|d| d.id),
            Some(3)
        );
        assert_eq!(display_for_rect(&all, Rect::new(100.0, 100.0, 0.0, 50.0)).map(|d| d.id), None);
    }

    #[test]
    fn computes_work_area_safe_insets_in_css_pixels() {
        let disp = DisplayGeometry {
            id: 1,
            width_pt: 2560.0,
            height_pt: 1440.0,
            scale: 1.5,
            origin: Point::new(0.0, 0.0),
        };
        // Bottom 72px taskbar at 150% DPI -> 48 CSS px.
        assert_eq!(
            compute_work_area_safe_insets_css(&disp, Rect::new(0.0, 0.0, 2560.0, 1368.0)),
            (0.0, 0.0, 48.0, 0.0)
        );
        // Side taskbar (60px left, 30px top).
        assert_eq!(
            compute_work_area_safe_insets_css(&disp, Rect::new(60.0, 30.0, 2500.0, 1410.0)),
            (20.0, 0.0, 0.0, 40.0)
        );
        // Disjoint work area yields zero insets.
        assert_eq!(
            compute_work_area_safe_insets_css(&disp, Rect::new(5000.0, 0.0, 1000.0, 1000.0)),
            (0.0, 0.0, 0.0, 0.0)
        );
    }
}
