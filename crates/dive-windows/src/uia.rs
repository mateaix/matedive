//! Pure UI Automation (UIA) role normalization, secure-field classification, and
//! truthful fail-closed `WindowsBackends` adapter stubs.

use dive_action::{
    AccessibilityBackend, Backends, HeldState, InputBackend, PlannedEvent, PlatformCapabilities,
    ProcessProbe,
};
use dive_capture::{CaptureBackend, CaptureScope, Frame};
use dive_protocol::{AxElement, DisplayGeometry, Mode, ObservedVia, Platform};

/// Common Win32 UIA `ControlTypeId` constants.
pub const UIA_BUTTON_CONTROL_TYPE: i32 = 50000;
pub const UIA_CHECKBOX_CONTROL_TYPE: i32 = 50002;
pub const UIA_COMBOBOX_CONTROL_TYPE: i32 = 50003;
pub const UIA_EDIT_CONTROL_TYPE: i32 = 50004;
pub const UIA_HYPERLINK_CONTROL_TYPE: i32 = 50005;
pub const UIA_LISTITEM_CONTROL_TYPE: i32 = 50007;
pub const UIA_MENUITEM_CONTROL_TYPE: i32 = 50011;
pub const UIA_RADIOBUTTON_CONTROL_TYPE: i32 = 50013;
pub const UIA_TEXT_CONTROL_TYPE: i32 = 50020;
pub const UIA_TABITEM_CONTROL_TYPE: i32 = 50019;
pub const UIA_DOCUMENT_CONTROL_TYPE: i32 = 50030;
pub const UIA_WINDOW_CONTROL_TYPE: i32 = 50032;

/// Maps a UIA `ControlTypeId` (with optional ARIA role override) into a canonical role label.
pub fn normalize_uia_role(control_type: i32, aria_role: Option<&str>) -> &'static str {
    if let Some(aria) = aria_role.map(|s| s.trim().to_ascii_lowercase()) {
        match aria.as_str() {
            "button" => return "button",
            "textbox" | "searchbox" => return "textfield",
            "checkbox" => return "checkbox",
            "radio" => return "radiobutton",
            "combobox" => return "combobox",
            "menuitem" => return "menuitem",
            "link" => return "link",
            "tab" => return "tab",
            "dialog" | "alertdialog" => return "dialog",
            _ => {}
        }
    }
    match control_type {
        UIA_BUTTON_CONTROL_TYPE => "button",
        UIA_CHECKBOX_CONTROL_TYPE => "checkbox",
        UIA_COMBOBOX_CONTROL_TYPE => "combobox",
        UIA_EDIT_CONTROL_TYPE => "textfield",
        UIA_HYPERLINK_CONTROL_TYPE => "link",
        UIA_LISTITEM_CONTROL_TYPE => "listitem",
        UIA_MENUITEM_CONTROL_TYPE => "menuitem",
        UIA_RADIOBUTTON_CONTROL_TYPE => "radiobutton",
        UIA_TABITEM_CONTROL_TYPE => "tab",
        UIA_TEXT_CONTROL_TYPE => "text",
        UIA_DOCUMENT_CONTROL_TYPE => "document",
        UIA_WINDOW_CONTROL_TYPE => "window",
        _ => "other",
    }
}

/// Fail-closed UIA password/sensitive field detector combining `IsPassword` and
/// `dive_safety::is_sensitive_field` across element metadata on any control type
/// (covering `Edit`, `ComboBox`, `Document`, WebView2, and custom controls).
pub fn is_uia_element_secure(
    is_password: bool,
    _control_type: i32,
    name: Option<&str>,
    automation_id: Option<&str>,
) -> bool {
    if is_password {
        return true;
    }
    [name, automation_id].into_iter().flatten().any(dive_safety::is_sensitive_field)
}

/// Honest Windows capture adapter (live WGC/GDI backend not yet bound).
#[derive(Default)]
pub struct WindowsCapture;

impl CaptureBackend for WindowsCapture {
    fn displays(&self) -> Vec<DisplayGeometry> {
        Vec::new()
    }

    fn grab(&self, _scope: CaptureScope) -> Result<Frame, String> {
        Err("windows live capture (WGC/GDI) is not implemented in v0.1.0".to_string())
    }
}

/// Honest Windows UIA accessibility adapter (fails closed on all mutating/focus checks).
#[derive(Default)]
pub struct WindowsAccessibility;

impl AccessibilityBackend for WindowsAccessibility {
    fn elements(&self, _scope: CaptureScope) -> Vec<AxElement> {
        Vec::new()
    }

    fn is_focused_secure(&self) -> Result<bool, String> {
        Err("windows UIA focused secure check is not implemented in v0.1.0".to_string())
    }
}

/// Honest Windows input adapter reporting conservative fail-closed `PlatformCapabilities`.
#[derive(Default)]
pub struct WindowsInput;

impl InputBackend for WindowsInput {
    fn capabilities(&self) -> PlatformCapabilities {
        PlatformCapabilities {
            platform: Platform::Windows,
            supports_background_click: false,
            supports_window_activation: false,
            supports_physical_pointer: false,
            supports_clipboard_readback: false,
            supports_global_input_tap: false,
            supports_window_capture: false,
            display_server: if cfg!(target_os = "windows") {
                Some("win32".to_string())
            } else {
                None
            },
        }
    }

    fn physical_pointer_refusal(&self) -> Option<String> {
        Some("windows SendInput backend is not implemented in v0.1.0".to_string())
    }

    fn execute(&self, mode: Mode, _events: &[PlannedEvent]) -> Result<ObservedVia, String> {
        match mode {
            Mode::DryRun => Ok(ObservedVia::DryRun),
            Mode::Guide => Ok(ObservedVia::Overlay),
            Mode::Background | Mode::Drive => {
                Err("windows live input (SendInput/UIA) is not implemented in v0.1.0".to_string())
            }
        }
    }

    fn release_all(&self, held: &mut HeldState) {
        let _ = held.let_go_events();
    }
}

/// Honest Windows process probe (returns `None` until Win32 `GetProcessTimes` is bound).
#[derive(Default)]
pub struct WindowsProcessProbe;

impl ProcessProbe for WindowsProcessProbe {
    fn start_time_us(&self, _pid: u32) -> Option<i64> {
        None
    }
}

/// Constructs truthful `Backends` for Windows hosts (live GDI capture, `SendInput`,
/// UIPI gate, clipboard readback, and `GetProcessTimes` probe on Windows; fail-closed
/// stubs on non-Windows hosts so cross-host unit tests remain valid).
pub fn windows_backends() -> Backends {
    windows_backends_with_hook(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)))
}

/// Constructs Windows `Backends` sharing a live `hook_active` flag with `WindowsInputHookHandle`.
pub fn windows_backends_with_hook(
    hook_active: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Backends {
    windows_backends_shared(hook_active).0
}

/// Constructs Windows `Backends` AND the shared `secure_rects` store updated by live UIA
/// and consumed by `LiveWindowsCapture` and the desktop overlay (matching `dive_macos::mac_backends`).
pub fn windows_backends_shared(
    hook_active: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> (Backends, std::sync::Arc<parking_lot::Mutex<Vec<dive_protocol::Rect>>>) {
    windows_backends_with_abort(hook_active, None)
}

/// Same as [`windows_backends_shared`], additionally wiring an abort predicate polled
/// between typed characters so kill-switch / takeover stops typing mid-line.
pub fn windows_backends_with_abort(
    hook_active: std::sync::Arc<std::sync::atomic::AtomicBool>,
    should_abort: Option<std::sync::Arc<dyn Fn() -> bool + Send + Sync>>,
) -> (Backends, std::sync::Arc<parking_lot::Mutex<Vec<dive_protocol::Rect>>>) {
    windows_backends_with_hooks(hook_active, should_abort, None)
}

/// Same as [`windows_backends_with_abort`], additionally wiring a live `PointerObserver`
/// so the overlay AI cursor stays lockstep-aligned with physical pointer events during Drive.
pub fn windows_backends_with_hooks(
    hook_active: std::sync::Arc<std::sync::atomic::AtomicBool>,
    should_abort: Option<std::sync::Arc<dyn Fn() -> bool + Send + Sync>>,
    pointer_observer: Option<dive_action::PointerObserver>,
) -> (Backends, std::sync::Arc<parking_lot::Mutex<Vec<dive_protocol::Rect>>>) {
    let secure_rects = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
    #[cfg(target_os = "windows")]
    {
        struct SharedAx(std::sync::Arc<crate::win_uia::LiveWindowsAccessibility>);
        impl AccessibilityBackend for SharedAx {
            fn elements(&self, scope: CaptureScope) -> Vec<AxElement> {
                self.0.elements(scope)
            }
            fn secure_rects(&self, scope: CaptureScope) -> Vec<dive_protocol::Rect> {
                self.0.secure_rects(scope)
            }
            fn is_focused_secure(&self) -> Result<bool, String> {
                self.0.is_focused_secure()
            }
            fn perform_press(&self, n: u32) -> Result<(), String> {
                self.0.perform_press(n)
            }
            fn perform_focus(&self, n: u32) -> Result<(), String> {
                self.0.perform_focus(n)
            }
            fn perform_type(&self, n: u32, text: &str) -> Result<(), String> {
                self.0.perform_type(n, text)
            }
        }
        let uia = std::sync::Arc::new(crate::win_uia::LiveWindowsAccessibility::new(
            secure_rects.clone(),
        ));
        let capture = Box::new(crate::win_capture::LiveWindowsCapture::new(secure_rects.clone()));
        let input = Box::new(crate::win_input::LiveWindowsInput::with_hooks(
            hook_active,
            Some(uia.clone()),
            should_abort,
            pointer_observer,
        ));
        let probe = Box::new(crate::win_input::LiveWindowsProcessProbe);
        (Backends { capture, ax: Box::new(SharedAx(uia)), input, probe }, secure_rects)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (hook_active, should_abort, pointer_observer);
        (
            Backends {
                capture: Box::new(WindowsCapture),
                ax: Box::new(WindowsAccessibility),
                input: Box::new(WindowsInput),
                probe: Box::new(WindowsProcessProbe),
            },
            secure_rects,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uia_roles_security_and_windows_backends_fail_closed() {
        assert_eq!(normalize_uia_role(UIA_BUTTON_CONTROL_TYPE, None), "button");
        assert_eq!(normalize_uia_role(UIA_TEXT_CONTROL_TYPE, Some("searchbox")), "textfield");
        assert_eq!(normalize_uia_role(99999, Some("dialog")), "dialog");
        assert_eq!(normalize_uia_role(99999, None), "other");

        assert!(is_uia_element_secure(true, UIA_BUTTON_CONTROL_TYPE, Some("Submit"), None));
        assert!(is_uia_element_secure(false, UIA_EDIT_CONTROL_TYPE, Some("API Key"), None));
        assert!(is_uia_element_secure(false, UIA_COMBOBOX_CONTROL_TYPE, Some("Password"), None));
        assert!(is_uia_element_secure(false, UIA_DOCUMENT_CONTROL_TYPE, Some("Secret Key"), None));
        assert!(is_uia_element_secure(false, 50025, Some("Verification Code"), None));
        assert!(is_uia_element_secure(false, UIA_EDIT_CONTROL_TYPE, None, Some("passwordInput")));
        assert!(!is_uia_element_secure(false, UIA_EDIT_CONTROL_TYPE, Some("Search"), None));

        let b = windows_backends();
        let caps = b.input.capabilities();
        assert_eq!(caps.platform, Platform::Windows);
        assert!(!WindowsInput.capabilities().supports_physical_pointer);
        assert!(WindowsInput.physical_pointer_refusal().is_some());
        assert!(WindowsInput.execute(Mode::Drive, &[]).is_err());
        assert_eq!(WindowsInput.execute(Mode::DryRun, &[]).unwrap(), ObservedVia::DryRun);
        #[cfg(not(target_os = "windows"))]
        {
            assert!(b.ax.is_focused_secure().is_err());
            assert!(!caps.supports_physical_pointer);
            assert!(b.input.physical_pointer_refusal().is_some());
            assert!(b.capture.grab(CaptureScope::FullScreen).is_err());
            assert!(b.input.execute(Mode::Drive, &[]).is_err());
        }
        assert_eq!(b.input.execute(Mode::DryRun, &[]).unwrap(), ObservedVia::DryRun);
    }
}
