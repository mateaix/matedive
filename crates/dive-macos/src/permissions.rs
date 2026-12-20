use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MacPermissions {
    pub screen_recording: bool,
    pub accessibility: bool,
    pub listen_events: bool,
    pub post_events: bool,
}

/// Returns the allowlisted macOS System Settings Privacy deep-link URL for a known pane key.
pub fn privacy_pane_url(pane: &str) -> Option<&'static str> {
    match pane {
        "screen" => {
            Some("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture")
        }
        "accessibility" => {
            Some("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")
        }
        "input" => {
            Some("x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent")
        }
        "microphone" => {
            Some("x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone")
        }
        _ => None,
    }
}

#[cfg(target_os = "macos")]
#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> bool;
}

#[cfg(target_os = "macos")]
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGPreflightListenEventAccess() -> bool;
    fn CGPreflightPostEventAccess() -> bool;
}

/// Non-prompting check of current macOS TCC permissions.
pub fn check_permissions() -> MacPermissions {
    #[cfg(target_os = "macos")]
    {
        unsafe {
            MacPermissions {
                screen_recording: CGPreflightScreenCaptureAccess(),
                accessibility: AXIsProcessTrusted(),
                listen_events: CGPreflightListenEventAccess(),
                post_events: CGPreflightPostEventAccess(),
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        MacPermissions::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowlists_privacy_pane_urls_only() {
        assert!(privacy_pane_url("screen").is_some());
        assert!(privacy_pane_url("accessibility").is_some());
        assert!(privacy_pane_url("input").is_some());
        assert!(privacy_pane_url("microphone").is_some());
        assert!(privacy_pane_url("javascript:alert(1)").is_none());
        assert!(privacy_pane_url("https://evil.test").is_none());
    }
}
