use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MacPermissions {
    pub screen_recording: bool,
    pub accessibility: bool,
    pub listen_events: bool,
    pub post_events: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MicAuthStatus {
    NotDetermined,
    Restricted,
    Denied,
    Authorized,
}

/// Non-prompting check of macOS microphone TCC authorization status via `AVCaptureDevice`.
pub fn microphone_auth_status() -> MicAuthStatus {
    #[cfg(target_os = "macos")]
    {
        use objc2::runtime::{AnyClass, AnyObject};

        #[link(name = "AVFoundation", kind = "framework")]
        unsafe extern "C" {
            static AVMediaTypeAudio: *const AnyObject;
        }

        let Some(cls) = AnyClass::get(c"AVCaptureDevice") else {
            return MicAuthStatus::NotDetermined;
        };
        let status: isize =
            unsafe { objc2::msg_send![cls, authorizationStatusForMediaType: AVMediaTypeAudio] };
        match status {
            0 => MicAuthStatus::NotDetermined,
            1 => MicAuthStatus::Restricted,
            2 => MicAuthStatus::Denied,
            3 => MicAuthStatus::Authorized,
            _ => MicAuthStatus::NotDetermined,
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        MicAuthStatus::Authorized
    }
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
    fn AXIsProcessTrustedWithOptions(options: *const std::ffi::c_void) -> bool;
}

#[cfg(target_os = "macos")]
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFBooleanTrue: *const std::ffi::c_void;
    static kCFTypeDictionaryKeyCallBacks: u8;
    static kCFTypeDictionaryValueCallBacks: u8;
    fn CFDictionaryCreate(
        allocator: *const std::ffi::c_void,
        keys: *const *const std::ffi::c_void,
        values: *const *const std::ffi::c_void,
        num_values: isize,
        key_callbacks: *const std::ffi::c_void,
        value_callbacks: *const std::ffi::c_void,
    ) -> *const std::ffi::c_void;
    fn CFRelease(cf: *const std::ffi::c_void);
}

#[cfg(target_os = "macos")]
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
    fn CGPreflightListenEventAccess() -> bool;
    fn CGRequestListenEventAccess() -> bool;
    fn CGPreflightPostEventAccess() -> bool;
}

/// Actively requests/registers the macOS TCC permission for an allowlisted privacy pane key
/// so MateDive appears in System Settings instead of requiring manual `+` addition.
/// Returns `false` for unrecognized pane keys or on non-macOS platforms.
pub fn request_permission_for_pane(pane: &str) -> bool {
    #[cfg(target_os = "macos")]
    {
        match pane {
            "screen" => unsafe { CGRequestScreenCaptureAccess() },
            "input" => unsafe { CGRequestListenEventAccess() },
            "accessibility" => unsafe {
                let key =
                    objc2_core_foundation::CFString::from_static_str("AXTrustedCheckOptionPrompt");
                let keys = [(&*key as *const objc2_core_foundation::CFString).cast()];
                let values = [kCFBooleanTrue];
                let dict = CFDictionaryCreate(
                    std::ptr::null(),
                    keys.as_ptr(),
                    values.as_ptr(),
                    1,
                    (&raw const kCFTypeDictionaryKeyCallBacks).cast(),
                    (&raw const kCFTypeDictionaryValueCallBacks).cast(),
                );
                if dict.is_null() {
                    return AXIsProcessTrusted();
                }
                let trusted = AXIsProcessTrustedWithOptions(dict);
                CFRelease(dict);
                trusted
            },
            _ => false,
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = pane;
        false
    }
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

    #[test]
    fn request_permission_rejects_unknown_pane() {
        assert!(!request_permission_for_pane("unknown"));
        assert!(!request_permission_for_pane("javascript:alert(1)"));
        assert!(!request_permission_for_pane(""));
    }

    #[test]
    fn microphone_auth_status_runs_without_panicking() {
        let st = microphone_auth_status();
        assert!(matches!(
            st,
            MicAuthStatus::NotDetermined
                | MicAuthStatus::Restricted
                | MicAuthStatus::Denied
                | MicAuthStatus::Authorized
        ));
    }
}
