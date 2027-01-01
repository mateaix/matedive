//! Linux display-server detection, session capability policy, X11 compositor grab guards,
//! DPI/coordinate conversion helpers, Linux app launcher planner, and binary PPM P6 decoder.

use dive_action::PlatformCapabilities;
use dive_capture::{WindowLayer, is_password_manager_window, visible_vault_rects};
use dive_protocol::{DisplayGeometry, Platform, Point, Rect};
use serde::{Deserialize, Serialize};

const MAX_PPM_BGRA_BYTES: usize = 256 * 1024 * 1024;

/// Cross-platform descriptor for an enumerable visible top-level X11 window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinuxTargetWindow {
    pub window_id: u32,
    pub pid: u32,
    pub owner_name: String,
    pub title: String,
    pub bounds: Rect,
    pub layer: i32,
}

/// Pure metadata for a mapped X11 window (stacking order: bottom-to-top).
#[derive(Debug, Clone, PartialEq)]
pub struct X11WindowMeta {
    pub viewable: bool,
    pub hidden: bool,
    pub opaque: bool,
    pub names: Vec<String>,
    pub title: String,
    pub bounds_px: Rect,
}

/// Returns a validated positive finite scale factor, defaulting to `1.0`.
pub fn sanitized_scale(scale: f64) -> f64 {
    if scale.is_finite() && scale > 0.0 { scale } else { 1.0 }
}

/// Parses `Xft.dpi` from the X11 `RESOURCE_MANAGER` property string.
pub fn parse_xft_dpi(resource_manager: &str) -> Option<f64> {
    for line in resource_manager.lines() {
        let trimmed = line.trim();
        if let Some((key, val)) = trimmed.split_once(':')
            && key.trim().eq_ignore_ascii_case("xft.dpi")
            && let Ok(dpi) = val.trim().parse::<f64>()
            && dpi.is_finite()
            && (48.0..=960.0).contains(&dpi)
        {
            return Some(dpi);
        }
    }
    None
}

/// Derives effective GTK3/WebKitGTK integer UI scale factor from `GDK_SCALE` or exact
/// integer multiples of `Xft.dpi`. Ignores `QT_SCALE_FACTOR` and fractional `Xft.dpi` because
/// GTK3/GDK3 only applies integer window scale factors to WebKitGTK CSS viewports.
pub fn detect_env_scale(
    gdk_scale: Option<&str>,
    _qt_scale: Option<&str>,
    xft_dpi: Option<f64>,
) -> f64 {
    if let Some(s) = gdk_scale
        && let Ok(v) = s.trim().parse::<u32>()
        && (1..=4).contains(&v)
    {
        return f64::from(v);
    }
    if let Some(dpi) = xft_dpi
        && dpi.is_finite()
        && dpi > 0.0
    {
        let ratio = dpi / 96.0;
        let rounded = ratio.round();
        if (ratio - rounded).abs() <= 0.02 && (1.0..=4.0).contains(&rounded) {
            return rounded;
        }
    }
    1.0
}

/// Converts a Linux physical-pixel `DisplayGeometry` into local WebView CSS logical size.
pub fn local_css_size(display: &DisplayGeometry) -> (f64, f64) {
    let s = sanitized_scale(display.scale);
    (display.width_pt / s, display.height_pt / s)
}

/// Maps a global X11 physical-pixel point into display-local WebView CSS coordinates.
pub fn physical_to_local_css_pt(display: &DisplayGeometry, global_px: Point) -> Point {
    let s = sanitized_scale(display.scale);
    Point::new((global_px.x - display.origin.x) / s, (global_px.y - display.origin.y) / s)
}

/// Maps a global X11 physical-pixel rectangle into display-local WebView CSS coordinates.
pub fn physical_to_local_css_rect(display: &DisplayGeometry, global_px: Rect) -> Rect {
    let s = sanitized_scale(display.scale);
    Rect::new(
        (global_px.x - display.origin.x) / s,
        (global_px.y - display.origin.y) / s,
        global_px.w / s,
        global_px.h / s,
    )
}

/// Maps a display-local WebView CSS rectangle into global X11 physical-pixel coordinates.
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

/// Launch strategy for a validated Linux `open` command target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinuxOpenPlan<'a> {
    XdgUrl(&'a str),
    DesktopOrBin(&'static [&'static str]),
    RawApp(&'a str),
}

/// Plans how to launch a validated Linux target (URL vs canonical display name vs raw app).
/// Callers MUST invoke `dive_protocol::links::validate_open_target` before calling this helper.
pub fn plan_linux_open_target(validated: &str) -> LinuxOpenPlan<'_> {
    let lower = validated.trim().to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
    {
        return LinuxOpenPlan::XdgUrl(validated);
    }
    let bins: &'static [&'static str] = match lower.as_str() {
        "google chrome" | "chrome" => {
            &["google-chrome", "google-chrome-stable", "chromium", "chromium-browser"]
        }
        "firefox" | "mozilla firefox" => &["firefox"],
        "brave browser" | "brave" => &["brave-browser", "brave"],
        "microsoft edge" | "edge" => &["microsoft-edge", "microsoft-edge-stable"],
        "visual studio code" | "vscode" | "vs code" => &["code"],
        "files" | "file manager" => &["nautilus", "dolphin", "thunar", "nemo", "pcmanfm"],
        "terminal" => &[
            "gnome-terminal",
            "konsole",
            "xfce4-terminal",
            "alacritty",
            "kitty",
            "wezterm",
            "x-terminal-emulator",
        ],
        "calculator" | "calc" => &["gnome-calculator", "kcalc", "galculator"],
        "settings" | "system settings" => {
            &["gnome-control-center", "systemsettings", "xfce4-settings-manager"]
        }
        "slack" => &["slack"],
        "discord" => &["discord"],
        "telegram" => &["telegram-desktop", "Telegram"],
        "spotify" => &["spotify"],
        "zoom" => &["zoom"],
        "notion" => &["notion-app", "notion"],
        "obsidian" => &["obsidian"],
        "figma" => &["figma-linux"],
        "wechat" => &["wechat"],
        _ => return LinuxOpenPlan::RawApp(validated),
    };
    LinuxOpenPlan::DesktopOrBin(bins)
}

/// Parses a binary PPM (`P6`, maxval `255`) image directly into a tightly packed BGRA buffer.
pub fn parse_ppm_p6_to_bgra(ppm: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    if !ppm.starts_with(b"P6") || !ppm.get(2).is_some_and(|b| b.is_ascii_whitespace() || *b == b'#')
    {
        return Err("PPM header must start with P6".to_string());
    }
    let mut pos = 2usize;
    let next_token = |buf: &[u8], i: &mut usize| -> Result<u32, String> {
        loop {
            while *i < buf.len() && buf[*i].is_ascii_whitespace() {
                *i += 1;
            }
            if *i < buf.len() && buf[*i] == b'#' {
                while *i < buf.len() && buf[*i] != b'\n' {
                    *i += 1;
                }
                continue;
            }
            break;
        }
        let start = *i;
        while *i < buf.len() && buf[*i].is_ascii_digit() {
            *i += 1;
        }
        if *i == start {
            return Err("missing numeric token in PPM header".to_string());
        }
        let s = std::str::from_utf8(&buf[start..*i]).map_err(|_| "invalid PPM header encoding")?;
        s.parse::<u32>().map_err(|_| "PPM header integer overflow".to_string())
    };

    let width = next_token(ppm, &mut pos)?;
    let height = next_token(ppm, &mut pos)?;
    let maxval = next_token(ppm, &mut pos)?;
    if width == 0 || height == 0 {
        return Err("PPM dimensions must be non-zero".to_string());
    }
    if maxval != 255 {
        return Err(format!("unsupported PPM maxval {maxval} (expected 255)"));
    }
    if pos >= ppm.len() || !ppm[pos].is_ascii_whitespace() {
        return Err("missing whitespace separator after PPM maxval".to_string());
    }
    pos += 1;

    let px_count = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| "PPM pixel count overflow".to_string())?;
    let rgb_len = px_count.checked_mul(3).ok_or("PPM RGB byte length overflow")?;
    let bgra_len = px_count.checked_mul(4).ok_or("PPM BGRA byte length overflow")?;
    if bgra_len > MAX_PPM_BGRA_BYTES {
        return Err("PPM frame exceeds maximum allowed size".to_string());
    }
    let pixels = ppm.get(pos..).ok_or_else(|| "PPM pixel data missing".to_string())?;
    if pixels.len() != rgb_len {
        return Err(format!("PPM pixel data length mismatch: {} != {rgb_len}", pixels.len()));
    }
    let mut bgra = Vec::with_capacity(bgra_len);
    for rgb in pixels[..rgb_len].as_chunks::<3>().0 {
        bgra.push(rgb[2]);
        bgra.push(rgb[1]);
        bgra.push(rgb[0]);
        bgra.push(255);
    }
    Ok((width, height, bgra))
}

/// Computes visible root-pixel rectangles of password-manager windows from a
/// bottom-to-top X11 stacking list (`_NET_CLIENT_LIST_STACKING`).
pub fn visible_x11_password_manager_rects_px(bottom_to_top: &[X11WindowMeta]) -> Vec<Rect> {
    let layers: Vec<WindowLayer> = bottom_to_top
        .iter()
        .rev()
        .filter(|w| w.viewable && !w.hidden)
        .map(|w| WindowLayer {
            bounds: w.bounds_px,
            is_vault: w
                .names
                .iter()
                .any(|n| is_password_manager_window(None, Some(n), Some(&w.title)))
                || (w.names.is_empty() && is_password_manager_window(None, None, Some(&w.title))),
            opaque_cover: w.opaque,
        })
        .collect();
    visible_vault_rects(&layers)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DisplayServer {
    X11,
    Wayland,
    Unknown,
}

/// Detects the active Linux display server from `WAYLAND_DISPLAY` and `DISPLAY`.
/// Wayland takes precedence when both are present (XWayland sessions).
pub fn detect_display_server(
    wayland_display: Option<&str>,
    display: Option<&str>,
) -> DisplayServer {
    if wayland_display.is_some_and(|s| !s.trim().is_empty()) {
        DisplayServer::Wayland
    } else if display.is_some_and(|s| !s.trim().is_empty()) {
        DisplayServer::X11
    } else {
        DisplayServer::Unknown
    }
}

/// Snapshot of Linux desktop session facts used to derive truthful capabilities & refusals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinuxSessionEnv {
    pub wayland_display: Option<String>,
    pub display: Option<String>,
    pub xdg_session_type: Option<String>,
    pub xdg_current_desktop: Option<String>,
    pub compositing: bool,
    pub portal_remote_desktop_granted: bool,
}

impl LinuxSessionEnv {
    /// Captures the live environment variables conservatively (assuming no Portal consent).
    pub fn from_env() -> Self {
        Self {
            wayland_display: std::env::var("WAYLAND_DISPLAY").ok(),
            display: std::env::var("DISPLAY").ok(),
            xdg_session_type: std::env::var("XDG_SESSION_TYPE").ok(),
            xdg_current_desktop: std::env::var("XDG_CURRENT_DESKTOP").ok(),
            // Fail closed until live `_NET_WM_CM_S<screen>` detection is wired.
            compositing: true,
            portal_remote_desktop_granted: false,
        }
    }

    pub fn display_server(&self) -> DisplayServer {
        if self
            .xdg_session_type
            .as_deref()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("wayland"))
        {
            return DisplayServer::Wayland;
        }
        let detected =
            detect_display_server(self.wayland_display.as_deref(), self.display.as_deref());
        if detected != DisplayServer::Unknown {
            return detected;
        }
        match self.xdg_session_type.as_deref().map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            Some("x11") => DisplayServer::X11,
            _ => DisplayServer::Unknown,
        }
    }

    /// Derives truthful v0.1.0 OS-session capabilities.
    /// Note: Wayland compositors refuse client-initiated cross-app window activation,
    /// and live X11/Wayland capture & injection are not enabled in v0.1.0 yet.
    pub fn capabilities(&self, live_backend_enabled: bool) -> PlatformCapabilities {
        let ds = self.display_server();
        let display_server = match ds {
            DisplayServer::X11 => Some("x11".to_string()),
            DisplayServer::Wayland => Some("wayland".to_string()),
            DisplayServer::Unknown => None,
        };
        if !live_backend_enabled {
            return PlatformCapabilities {
                platform: Platform::Linux,
                supports_background_click: false,
                supports_window_activation: false,
                supports_physical_pointer: false,
                supports_clipboard_readback: false,
                supports_global_input_tap: false,
                supports_window_capture: false,
                display_server,
            };
        }
        match ds {
            DisplayServer::Wayland => PlatformCapabilities {
                platform: Platform::Linux,
                supports_background_click: false,
                supports_window_activation: false,
                supports_physical_pointer: self.portal_remote_desktop_granted,
                supports_clipboard_readback: false,
                supports_global_input_tap: false,
                supports_window_capture: true,
                display_server,
            },
            DisplayServer::X11 => PlatformCapabilities {
                platform: Platform::Linux,
                supports_background_click: false,
                supports_window_activation: true,
                supports_physical_pointer: true,
                supports_clipboard_readback: false,
                supports_global_input_tap: false,
                supports_window_capture: true,
                display_server,
            },
            DisplayServer::Unknown => PlatformCapabilities::conservative(Platform::Linux),
        }
    }

    /// Pre-flight pointer refusal reason when no session pointer channel is available.
    pub fn pointer_refusal(&self, live_backend_enabled: bool) -> Option<String> {
        if !live_backend_enabled {
            return Some("linux live input backend is not implemented in v0.1.0".to_string());
        }
        match self.display_server() {
            DisplayServer::Wayland if !self.portal_remote_desktop_granted => {
                Some("wayland RemoteDesktop/EIS portal consent not granted".to_string())
            }
            DisplayServer::Unknown => {
                Some("no active X11 or Wayland display server detected".to_string())
            }
            _ => None,
        }
    }
}

/// Refuses X11 root-window full-screen capture when a compositing window manager is active
/// because the root window can hold only the compositor stage rather than app windows.
pub fn validate_x11_fullscreen_grab(compositing: bool) -> Result<(), String> {
    if compositing {
        return Err(
            "X11 root-window fullscreen grab unavailable under a compositing window manager; capture a specific window instead"
                .to_string(),
        );
    }
    Ok(())
}

/// Computes `(top, right, bottom, left)` logical CSS-pixel safe-area insets for a Linux
/// display given its physical-pixel `_NET_WORKAREA` rectangle (top-left root origin).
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

/// Applies X11 `_NET_WM_STRUT_PARTIAL` (12 cardinals: `left, right, top, bottom,
/// left_start_y, left_end_y, right_start_y, right_end_y, top_start_x, top_end_x,
/// bottom_start_x, bottom_end_x`) struts against a target monitor within the root screen,
/// returning `(top, right, bottom, left)` in logical CSS pixels.
pub fn compute_x11_strut_insets_css(
    display: &DisplayGeometry,
    root_w: f64,
    root_h: f64,
    struts: &[[u32; 12]],
) -> (f64, f64, f64, f64) {
    if !display.origin.x.is_finite()
        || !display.origin.y.is_finite()
        || !display.width_pt.is_finite()
        || !display.height_pt.is_finite()
        || display.width_pt <= 0.0
        || display.height_pt <= 0.0
        || !root_w.is_finite()
        || !root_h.is_finite()
        || root_w <= 0.0
        || root_h <= 0.0
    {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let dx0 = display.origin.x;
    let dy0 = display.origin.y;
    let dx1 = dx0 + display.width_pt;
    let dy1 = dy0 + display.height_pt;
    let mut top = 0.0_f64;
    let mut right = 0.0_f64;
    let mut bottom = 0.0_f64;
    let mut left = 0.0_f64;
    let span_overlaps = |a0: f64, a1: f64, b0: f64, b1: f64| a0 <= b1 && b0 <= a1;

    for s in struts {
        let (sl, sr, st, sb) = (f64::from(s[0]), f64::from(s[1]), f64::from(s[2]), f64::from(s[3]));
        if sl > 0.0 && span_overlaps(f64::from(s[4]), f64::from(s[5]), dy0, dy1 - 1.0) {
            left = left.max((sl - dx0).max(0.0).min(display.width_pt * 0.25));
        }
        if sr > 0.0 && span_overlaps(f64::from(s[6]), f64::from(s[7]), dy0, dy1 - 1.0) {
            let edge = root_w - sr;
            right = right.max((dx1 - edge).max(0.0).min(display.width_pt * 0.25));
        }
        if st > 0.0 && span_overlaps(f64::from(s[8]), f64::from(s[9]), dx0, dx1 - 1.0) {
            top = top.max((st - dy0).max(0.0).min(display.height_pt * 0.25));
        }
        if sb > 0.0 && span_overlaps(f64::from(s[10]), f64::from(s[11]), dx0, dx1 - 1.0) {
            let edge = root_h - sb;
            bottom = bottom.max((dy1 - edge).max(0.0).min(display.height_pt * 0.25));
        }
    }
    let scale = sanitized_scale(display.scale);
    (top / scale, right / scale, bottom / scale, left / scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_display_servers_capabilities_and_compositor_guard() {
        assert_eq!(detect_display_server(Some("wayland-0"), Some(":0")), DisplayServer::Wayland);
        assert_eq!(detect_display_server(Some("wayland-0"), None), DisplayServer::Wayland);
        assert_eq!(detect_display_server(None, Some(":0")), DisplayServer::X11);
        assert_eq!(detect_display_server(Some(""), Some(":1")), DisplayServer::X11);
        assert_eq!(detect_display_server(Some("   "), Some(":0")), DisplayServer::X11);
        assert_eq!(detect_display_server(Some(""), Some("")), DisplayServer::Unknown);
        assert_eq!(detect_display_server(None, None), DisplayServer::Unknown);

        // Wayland without Portal consent blocks pointer and never claims window activation.
        let wl = LinuxSessionEnv {
            wayland_display: Some("wayland-0".into()),
            display: Some(":0".into()),
            xdg_session_type: Some("wayland".into()),
            xdg_current_desktop: Some("GNOME".into()),
            compositing: true,
            portal_remote_desktop_granted: false,
        };
        assert_eq!(wl.display_server(), DisplayServer::Wayland);
        assert!(!wl.capabilities(true).supports_window_activation);
        assert!(!wl.capabilities(true).supports_physical_pointer);
        assert!(wl.pointer_refusal(true).is_some());
        assert!(!wl.capabilities(false).supports_physical_pointer);

        // Wayland WITH Portal consent enables pointer while keeping activation false.
        let wl_ok = LinuxSessionEnv { portal_remote_desktop_granted: true, ..wl.clone() };
        assert!(wl_ok.capabilities(true).supports_physical_pointer);
        assert!(!wl_ok.capabilities(true).supports_window_activation);
        assert!(wl_ok.pointer_refusal(true).is_none());

        // X11 with live backend reports activation + pointer enabled.
        let x11 = LinuxSessionEnv {
            wayland_display: None,
            display: Some(":0".into()),
            xdg_session_type: Some("x11".into()),
            xdg_current_desktop: None,
            compositing: false,
            portal_remote_desktop_granted: false,
        };
        assert!(x11.capabilities(true).supports_window_activation);
        assert!(x11.capabilities(true).supports_physical_pointer);
        assert!(x11.pointer_refusal(true).is_none());

        // XDG_SESSION_TYPE fallback when display vars are absent.
        let xdg_only = LinuxSessionEnv {
            wayland_display: None,
            display: None,
            xdg_session_type: Some("WAYLAND".into()),
            xdg_current_desktop: None,
            compositing: false,
            portal_remote_desktop_granted: false,
        };
        assert_eq!(xdg_only.display_server(), DisplayServer::Wayland);

        // XWayland-only shell with XDG_SESSION_TYPE=wayland and only DISPLAY set stays Wayland.
        let xwayland_only = LinuxSessionEnv {
            wayland_display: None,
            display: Some(":0".into()),
            xdg_session_type: Some("wayland".into()),
            xdg_current_desktop: None,
            compositing: true,
            portal_remote_desktop_granted: false,
        };
        assert_eq!(xwayland_only.display_server(), DisplayServer::Wayland);
        assert!(!xwayland_only.capabilities(true).supports_window_activation);

        assert!(validate_x11_fullscreen_grab(false).is_ok());
        assert!(validate_x11_fullscreen_grab(true).is_err());
    }

    #[test]
    fn visible_x11_password_manager_rects_reverses_bottom_to_top_stacking() {
        let bottom_to_top = vec![
            X11WindowMeta {
                viewable: true,
                hidden: false,
                opaque: true,
                names: vec!["keepassxc".into()],
                title: "Passwords.kdbx".into(),
                bounds_px: Rect::new(100.0, 100.0, 500.0, 400.0),
            },
            // Opaque window above covering the left 200px of KeePassXC.
            X11WindowMeta {
                viewable: true,
                hidden: false,
                opaque: true,
                names: vec!["firefox".into()],
                title: "Docs".into(),
                bounds_px: Rect::new(100.0, 100.0, 200.0, 400.0),
            },
        ];
        assert_eq!(
            visible_x11_password_manager_rects_px(&bottom_to_top),
            vec![Rect::new(300.0, 100.0, 300.0, 400.0)]
        );
    }

    #[test]
    fn dpi_helpers_linux_open_plan_and_ppm_parser_work() {
        assert_eq!(parse_xft_dpi("Xft.antialias: 1\nXft.dpi:\t192\n"), Some(192.0));
        assert_eq!(parse_xft_dpi("Xft.dpi: 12\n"), None);
        assert_eq!(detect_env_scale(Some("2"), Some("1.5"), Some(144.0)), 2.0);
        assert_eq!(detect_env_scale(None, Some("1.5"), Some(144.0)), 1.0);
        assert_eq!(detect_env_scale(None, None, Some(192.0)), 2.0);
        assert_eq!(detect_env_scale(None, None, None), 1.0);

        let d1 = DisplayGeometry {
            id: 1,
            width_pt: 3840.0,
            height_pt: 2160.0,
            scale: 2.0,
            origin: Point::new(0.0, 0.0),
        };
        let d2 = DisplayGeometry {
            id: 2,
            width_pt: 1920.0,
            height_pt: 1080.0,
            scale: 1.0,
            origin: Point::new(3840.0, 0.0),
        };
        assert_eq!(local_css_size(&d1), (1920.0, 1080.0));
        assert_eq!(
            physical_to_local_css_pt(&d1, Point::new(400.0, 200.0)),
            Point::new(200.0, 100.0)
        );
        let phys = local_css_to_physical_rect(&d1, Rect::new(10.0, 20.0, 100.0, 50.0));
        assert_eq!(phys, Rect::new(20.0, 40.0, 200.0, 100.0));
        assert_eq!(physical_to_local_css_rect(&d1, phys), Rect::new(10.0, 20.0, 100.0, 50.0));
        assert_eq!(
            display_for_rect(&[d1, d2], Rect::new(4000.0, 100.0, 200.0, 200.0)).map(|d| d.id),
            Some(2)
        );

        assert_eq!(
            plan_linux_open_target("https://example.com"),
            LinuxOpenPlan::XdgUrl("https://example.com")
        );
        assert!(matches!(
            plan_linux_open_target("Google Chrome"),
            LinuxOpenPlan::DesktopOrBin(c) if c.contains(&"google-chrome")
        ));
        assert!(matches!(
            plan_linux_open_target("Calculator"),
            LinuxOpenPlan::DesktopOrBin(c) if c.contains(&"gnome-calculator")
        ));
        assert_eq!(plan_linux_open_target("MyTool"), LinuxOpenPlan::RawApp("MyTool"));

        // Valid 2x1 PPM P6 with comment line.
        let mut ppm = b"P6\n# grim test\n2 1\n255\n".to_vec();
        ppm.extend_from_slice(&[230, 120, 20, 10, 200, 240]);
        let (w, h, bgra) = parse_ppm_p6_to_bgra(&ppm).unwrap();
        assert_eq!((w, h), (2, 1));
        assert_eq!(bgra, vec![20, 120, 230, 255, 240, 200, 10, 255]);
        assert!(parse_ppm_p6_to_bgra(b"P3\n1 1\n255\n0 0 0").is_err());
        assert!(parse_ppm_p6_to_bgra(b"P62 1\n255\n012345").is_err());
        assert!(parse_ppm_p6_to_bgra(b"P6\n2 1\n255\n123").is_err());
        assert!(parse_ppm_p6_to_bgra(b"P6\n1 1\n255\n1234").is_err());
        assert!(parse_ppm_p6_to_bgra(b"P6\n1 1\n65535\n123456").is_err());
        assert!(parse_ppm_p6_to_bgra(b"P6\n0 1\n255\n").is_err());

        let linux_disp = DisplayGeometry {
            id: 1,
            width_pt: 2560.0,
            height_pt: 1600.0,
            scale: 2.0,
            origin: Point::new(0.0, 0.0),
        };
        assert_eq!(
            compute_work_area_safe_insets_css(&linux_disp, Rect::new(0.0, 64.0, 2560.0, 1440.0)),
            (32.0, 0.0, 48.0, 0.0)
        );
        assert_eq!(
            compute_work_area_safe_insets_css(&linux_disp, Rect::new(3000.0, 0.0, 800.0, 600.0)),
            (0.0, 0.0, 0.0, 0.0)
        );

        // Multi-monitor mixed-height struts: panel only on left 1920x1080 monitor must not
        // add a bogus bottom inset on the right 2560x1440 monitor.
        let left_mon = DisplayGeometry {
            id: 1,
            width_pt: 1920.0,
            height_pt: 1080.0,
            scale: 1.0,
            origin: Point::new(0.0, 0.0),
        };
        let right_mon = DisplayGeometry {
            id: 2,
            width_pt: 2560.0,
            height_pt: 1440.0,
            scale: 1.0,
            origin: Point::new(1920.0, 0.0),
        };
        // Bottom strut spans x=[0, 1919] with height 408px from root bottom (360px height delta + 48px panel).
        let struts = [[0, 0, 0, 408, 0, 0, 0, 0, 0, 0, 0, 1919]];
        assert_eq!(
            compute_x11_strut_insets_css(&left_mon, 4480.0, 1440.0, &struts),
            (0.0, 0.0, 48.0, 0.0)
        );
        assert_eq!(
            compute_x11_strut_insets_css(&right_mon, 4480.0, 1440.0, &struts),
            (0.0, 0.0, 0.0, 0.0)
        );
    }
}
