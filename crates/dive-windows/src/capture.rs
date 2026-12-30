//! Pure Windows capture routing & deadline budget planner (`WGC` primary, `GDI` fallback).

use dive_capture::is_password_manager_window;
use dive_protocol::Rect;
use serde::{Deserialize, Serialize};

/// Cross-platform descriptor for an enumerable visible top-level Win32 window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WinTargetWindow {
    pub window_id: u32,
    pub pid: u32,
    pub owner_name: String,
    pub title: String,
    pub bounds: Rect,
    pub layer: i32,
}

/// Pure metadata for a top-level Win32 window in front-to-back z-order (`EnumWindows`).
#[derive(Debug, Clone, PartialEq)]
pub struct WinWindowMeta {
    pub visible: bool,
    pub iconic: bool,
    pub cloaked: bool,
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
    for w in front_to_back.iter().filter(|w| w.visible && !w.iconic && !w.cloaked) {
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

/// Maps a validated canonical display name into a real Win32 `ShellExecuteW` launch target.
/// Callers MUST run `dive_protocol::links::validate_open_target` before calling this helper.
pub fn resolve_windows_shell_target(validated: &str) -> &str {
    let lower = validated.trim().to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
    {
        return validated;
    }
    match lower.as_str() {
        "settings" | "system settings" => "ms-settings:",
        "file explorer" | "explorer" => "explorer.exe",
        "calculator" | "calc" => "calc.exe",
        "notepad" => "notepad.exe",
        "terminal" | "windows terminal" => "wt.exe",
        "google chrome" | "chrome" => "chrome.exe",
        "microsoft edge" | "edge" => "msedge.exe",
        "firefox" | "mozilla firefox" => "firefox.exe",
        "brave browser" | "brave" => "brave.exe",
        "visual studio code" | "vscode" | "vs code" => "code",
        "microsoft word" => "winword.exe",
        "microsoft excel" => "excel.exe",
        "microsoft powerpoint" => "powerpnt.exe",
        "microsoft outlook" => "outlook.exe",
        "microsoft teams" => "ms-teams:",
        "wechat" => "WeChat.exe",
        "slack" => "slack.exe",
        "discord" => "discord.exe",
        "telegram" => "Telegram.exe",
        "spotify" => "spotify.exe",
        "zoom" => "Zoom.exe",
        "notion" => "Notion.exe",
        "obsidian" => "Obsidian.exe",
        "figma" => "Figma.exe",
        "docker" | "docker desktop" => "Docker Desktop.exe",
        _ => validated,
    }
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
    fn visible_password_manager_rects_respects_layered_cloaked_and_excluded_covers() {
        let windows = vec![
            WinWindowMeta {
                visible: true,
                iconic: false,
                cloaked: false,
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
                cloaked: false,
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
                cloaked: true,
                see_through: false,
                excluded_from_capture: false,
                process_name: "hidden-cover.exe".into(),
                title: "Virtual Desktop Cover".into(),
                bounds_px: Rect::new(0.0, 0.0, 800.0, 600.0),
                cover_bounds_px: Some(Rect::new(0.0, 0.0, 800.0, 600.0)),
            },
            WinWindowMeta {
                visible: true,
                iconic: false,
                cloaked: true,
                see_through: false,
                excluded_from_capture: false,
                process_name: "1password.exe".into(),
                title: "1Password".into(),
                bounds_px: Rect::new(20.0, 20.0, 300.0, 200.0),
                cover_bounds_px: None,
            },
            WinWindowMeta {
                visible: true,
                iconic: false,
                cloaked: false,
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

    #[test]
    fn resolves_windows_shell_launch_targets() {
        assert_eq!(resolve_windows_shell_target("Settings"), "ms-settings:");
        assert_eq!(resolve_windows_shell_target("System Settings"), "ms-settings:");
        assert_eq!(resolve_windows_shell_target("File Explorer"), "explorer.exe");
        assert_eq!(resolve_windows_shell_target("Calculator"), "calc.exe");
        assert_eq!(resolve_windows_shell_target("Notepad"), "notepad.exe");
        assert_eq!(resolve_windows_shell_target("terminal"), "wt.exe");
        assert_eq!(resolve_windows_shell_target("Google Chrome"), "chrome.exe");
        assert_eq!(resolve_windows_shell_target("Microsoft Edge"), "msedge.exe");
        assert_eq!(resolve_windows_shell_target("Visual Studio Code"), "code");
        assert_eq!(resolve_windows_shell_target("Microsoft Teams"), "ms-teams:");
        assert_eq!(resolve_windows_shell_target("WeChat"), "WeChat.exe");
        assert_eq!(
            resolve_windows_shell_target("https://example.com/docs"),
            "https://example.com/docs"
        );
        assert_eq!(
            resolve_windows_shell_target("mailto:dev@example.com"),
            "mailto:dev@example.com"
        );
        assert_eq!(resolve_windows_shell_target("MyCustomApp"), "MyCustomApp");
    }
}
