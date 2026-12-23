//! Pure Windows capture routing & deadline budget planner (`WGC` primary, `GDI` fallback).

use dive_capture::is_password_manager_window;
use dive_protocol::Rect;
use serde::{Deserialize, Serialize};

/// Pure metadata for a top-level Win32 window in front-to-back z-order (`EnumWindows`).
#[derive(Debug, Clone, PartialEq)]
pub struct WinWindowMeta {
    pub visible: bool,
    pub iconic: bool,
    pub see_through: bool,
    pub excluded_from_capture: bool,
    pub process_name: String,
    pub title: String,
    /// Full window rectangle in physical pixels (used when masking vaults so nothing leaks).
    pub bounds_px: Rect,
    /// Visible opaque client area in physical pixels (used as cover so invisible resize borders
    /// never punch holes in a vault stacked behind this window).
    pub cover_bounds_px: Option<Rect>,
}

/// Computes visible physical-pixel rectangles of password-manager windows from
/// front-to-back Win32 window metadata.
pub fn visible_password_manager_rects_px(front_to_back: &[WinWindowMeta]) -> Vec<Rect> {
    let mut out = Vec::new();
    let mut above = Vec::new();
    for w in front_to_back.iter().filter(|w| w.visible && !w.iconic) {
        let is_vault = is_password_manager_window(None, Some(&w.process_name), Some(&w.title));
        if is_vault {
            out.extend(dive_capture::visible_parts(w.bounds_px, &above));
        }
        if !w.see_through
            && !w.excluded_from_capture
            && let Some(cover) = w.cover_bounds_px
        {
            above.push(cover);
        }
    }
    out
}

/// Minimum deadline reserved for the legacy GDI fallback so modern WGC timeouts never starve it.
pub const LEGACY_DEADLINE_FLOOR_MS: u64 = 200;

/// Selected Windows capture backend route.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureRoute {
    /// `Windows.Graphics.Capture` (D3D11) primary with reserved fallback budget.
    ModernWgcThenGdi { modern_budget_ms: u64, fallback_floor_ms: u64 },
    /// Direct GDI fallback (either WGC unsupported or total budget <= floor).
    LegacyGdiOnly { budget_ms: u64 },
}

/// Computes the capture route and budgets ensuring legacy fallback is never starved.
pub fn plan_capture_budget(total_ms: u64, modern_supported: bool) -> CaptureRoute {
    if !modern_supported || total_ms <= LEGACY_DEADLINE_FLOOR_MS {
        return CaptureRoute::LegacyGdiOnly { budget_ms: total_ms };
    }
    CaptureRoute::ModernWgcThenGdi {
        modern_budget_ms: total_ms - LEGACY_DEADLINE_FLOOR_MS,
        fallback_floor_ms: LEGACY_DEADLINE_FLOOR_MS,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_planner_reserves_fallback_floor_and_routes_unsupported_to_gdi() {
        assert_eq!(
            plan_capture_budget(1000, true),
            CaptureRoute::ModernWgcThenGdi {
                modern_budget_ms: 800,
                fallback_floor_ms: LEGACY_DEADLINE_FLOOR_MS,
            }
        );
        assert_eq!(plan_capture_budget(0, true), CaptureRoute::LegacyGdiOnly { budget_ms: 0 });
        assert_eq!(plan_capture_budget(199, true), CaptureRoute::LegacyGdiOnly { budget_ms: 199 });
        assert_eq!(plan_capture_budget(200, true), CaptureRoute::LegacyGdiOnly { budget_ms: 200 });
        assert_eq!(
            plan_capture_budget(201, true),
            CaptureRoute::ModernWgcThenGdi {
                modern_budget_ms: 1,
                fallback_floor_ms: LEGACY_DEADLINE_FLOOR_MS,
            }
        );
        assert_eq!(
            plan_capture_budget(u64::MAX, true),
            CaptureRoute::ModernWgcThenGdi {
                modern_budget_ms: u64::MAX - LEGACY_DEADLINE_FLOOR_MS,
                fallback_floor_ms: LEGACY_DEADLINE_FLOOR_MS,
            }
        );
        assert_eq!(plan_capture_budget(50, true), CaptureRoute::LegacyGdiOnly { budget_ms: 50 });
        assert_eq!(
            plan_capture_budget(1500, false),
            CaptureRoute::LegacyGdiOnly { budget_ms: 1500 }
        );
    }

    #[test]
    fn visible_password_manager_rects_respects_layered_and_excluded_covers() {
        let windows = vec![
            WinWindowMeta {
                visible: true,
                iconic: false,
                see_through: true,
                excluded_from_capture: false,
                process_name: "overlay.exe".into(),
                title: "HUD".into(),
                bounds_px: Rect::new(0.0, 0.0, 800.0, 600.0),
                cover_bounds_px: Some(Rect::new(0.0, 0.0, 800.0, 600.0)),
            },
            WinWindowMeta {
                visible: true,
                iconic: false,
                see_through: false,
                excluded_from_capture: true,
                process_name: "matedive.exe".into(),
                title: "MateDive".into(),
                bounds_px: Rect::new(0.0, 0.0, 800.0, 600.0),
                cover_bounds_px: Some(Rect::new(0.0, 0.0, 800.0, 600.0)),
            },
            WinWindowMeta {
                visible: true,
                iconic: false,
                see_through: false,
                excluded_from_capture: false,
                process_name: "explorer.exe".into(),
                title: "Credential Manager".into(),
                bounds_px: Rect::new(100.0, 100.0, 400.0, 300.0),
                cover_bounds_px: Some(Rect::new(107.0, 100.0, 386.0, 293.0)),
            },
        ];
        assert_eq!(
            visible_password_manager_rects_px(&windows),
            vec![Rect::new(100.0, 100.0, 400.0, 300.0)]
        );
    }
}
