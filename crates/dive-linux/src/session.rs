//! Linux display-server detection, session capability policy, and X11 compositor grab guards.

use dive_action::PlatformCapabilities;
use dive_capture::{WindowLayer, is_password_manager_window, visible_vault_rects};
use dive_protocol::{Platform, Rect};
use serde::{Deserialize, Serialize};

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
}
