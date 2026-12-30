//! macOS native perception & execution crate:
//! - `process`: `MacProcessProbe` (`sysctl p_starttime`) & `frontmost_app`
//! - `permissions`: non-prompting TCC checks & allowlisted System Settings URLs
//! - `windows`: `CGWindowListCopyWindowInfo`, window-under-pointer (fields 91/92), occlusion guard
//! - `capture`: ScreenCaptureKit (`SCScreenshotManager`) + `ChangeGate` + password masking
//! - `ax`: `AXUIElement` traversal with RAII `AxRef`, secure-field pruning & staleness re-check
//! - `input`: `CGEvent` / `CGEventPostToPid` (fields 91/92, `EVENT_TAG`, 20-UTF16 chunking)
//! - `tap`: listen-only `CGEventTap` feeding `dive_safety::InputArbiter` (double-Esc kill switch)
//! - `window`: transparent all-spaces overlay `NSWindow` config & notch-safe positioning

pub mod ax;
pub mod capture;
pub mod clipboard;
pub mod input;
pub mod permissions;
pub mod process;
pub mod speech;
pub mod tap;
pub mod window;
pub mod windows;

pub use ax::MacAccessibility;
pub use capture::MacCapture;
pub use clipboard::{
    MAX_CLIPBOARD_BYTES, is_concealed_pasteboard_type, read_pasteboard_text_macos,
    truncate_utf8_bytes,
};
pub use input::{AbortCheck, MacInput, PointerObservation, PointerObserver};
pub use permissions::{
    MacPermissions, MicAuthStatus, app_bundle_from_exe, begin_app_bundle_drag, check_permissions,
    current_app_bundle_path, microphone_auth_status, privacy_pane_url, request_permission_for_pane,
    reveal_app_in_finder,
};
pub use process::{
    FrontmostApp, MacProcessProbe, activate_app_pid, frontmost_app, yield_focus_to_foreign_app,
};
pub use speech::{
    MacSpeechSession, SpeechAuthStatus, request_speech_authorization, speech_auth_status,
    speech_locale_identifier,
};
pub use tap::{
    BareModifierTrigger, DoubleModifierDetector, MacInputTap, ModifierFlags, SummonCallback,
    TapCallback,
};
pub use window::{
    OverlayLayer, current_mouse_location_quartz, notch_safe_panel_origin, quartz_to_appkit_y,
};
pub use windows::{
    WindowInfo, dock_origin_around_rect, list_onscreen_windows, occluding_owner_at_point,
    system_settings_window_bounds, target_app_bounds, topmost_foreign_app_pid, window_id_at_point,
};

use dive_action::Backends;
use dive_protocol::{Platform, Rect};
use parking_lot::Mutex;
use std::sync::Arc;

/// Private CGEvent integer fields required so `CGEventPostToPid` routes mouse
/// events to inactive AppKit windows in Background mode.
pub const CG_EVENT_WINDOW_UNDER_POINTER: u32 = 91;
pub const CG_EVENT_WINDOW_UNDER_POINTER_HANDLING: u32 = 92;

pub fn platform() -> Platform {
    Platform::Macos
}

/// Constructs a complete macOS native `Backends` bundle sharing a live `secure_rects` table
/// between `MacAccessibility` and `MacCapture` so password fields are masked before JPEG encoding.
pub fn mac_backends() -> (Backends, Arc<Mutex<Vec<Rect>>>) {
    mac_backends_with_pointer_observer(None)
}

/// Constructs macOS native `Backends` with an optional live HID `PointerObserver`
/// so the overlay AI cursor stays lockstep-aligned with physical mouse motion.
pub fn mac_backends_with_pointer_observer(
    pointer_observer: Option<PointerObserver>,
) -> (Backends, Arc<Mutex<Vec<Rect>>>) {
    mac_backends_with_hooks(pointer_observer, None)
}

/// Constructs macOS native `Backends` with optional live HID `PointerObserver` and
/// abort predicate polled during typing, dragging, and `WaitMs` delays.
pub fn mac_backends_with_hooks(
    pointer_observer: Option<PointerObserver>,
    should_abort: Option<AbortCheck>,
) -> (Backends, Arc<Mutex<Vec<Rect>>>) {
    let secure_rects = Arc::new(Mutex::new(Vec::new()));
    let capture = MacCapture::new(secure_rects.clone());
    let ax = Arc::new(MacAccessibility::new(secure_rects.clone()));
    let mut input = MacInput::new(ax.clone());
    if let Some(obs) = pointer_observer {
        input = input.with_pointer_observer(obs);
    }
    if let Some(abort) = should_abort {
        input = input.with_abort(abort);
    }

    struct SharedAx(Arc<MacAccessibility>);
    impl dive_action::AccessibilityBackend for SharedAx {
        fn elements(&self, scope: dive_capture::CaptureScope) -> Vec<dive_protocol::AxElement> {
            self.0.elements(scope)
        }
        fn secure_rects(&self, scope: dive_capture::CaptureScope) -> Vec<Rect> {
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

    let backends = Backends {
        capture: Box::new(capture),
        ax: Box::new(SharedAx(ax)),
        input: Box::new(input),
        probe: Box::new(MacProcessProbe),
    };
    (backends, secure_rects)
}

/// Maps canonical MateDive key names to macOS Carbon/Quartz virtual keycodes.
pub fn virtual_keycode(canonical: &str) -> Option<u16> {
    Some(match canonical {
        "a" => 0,
        "s" => 1,
        "d" => 2,
        "f" => 3,
        "h" => 4,
        "g" => 5,
        "z" => 6,
        "x" => 7,
        "c" => 8,
        "v" => 9,
        "b" => 11,
        "q" => 12,
        "w" => 13,
        "e" => 14,
        "r" => 15,
        "y" => 16,
        "t" => 17,
        "1" => 18,
        "2" => 19,
        "3" => 20,
        "4" => 21,
        "6" => 22,
        "5" => 23,
        "=" => 24,
        "9" => 25,
        "7" => 26,
        "-" => 27,
        "8" => 28,
        "0" => 29,
        "]" => 30,
        "o" => 31,
        "u" => 32,
        "[" => 33,
        "i" => 34,
        "p" => 35,
        "return" => 36,
        "l" => 37,
        "j" => 38,
        "'" => 39,
        "k" => 40,
        ";" => 41,
        "\\" => 42,
        "," => 43,
        "/" => 44,
        "n" => 45,
        "m" => 46,
        "." => 47,
        "tab" => 48,
        "space" => 49,
        "`" => 50,
        "delete" => 51,
        "escape" => 53,
        "command" => 55,
        "shift" => 56,
        "capslock" => 57,
        "option" => 58,
        "control" => 59,
        "forwarddelete" => 117,
        "home" => 115,
        "end" => 119,
        "pageup" => 116,
        "pagedown" => 121,
        "left" => 123,
        "right" => 124,
        "down" => 125,
        "up" => 126,
        "help" => 114,
        "f1" => 122,
        "f2" => 120,
        "f3" => 99,
        "f4" => 118,
        "f5" => 96,
        "f6" => 97,
        "f7" => 98,
        "f8" => 100,
        "f9" => 101,
        "f10" => 109,
        "f11" => 103,
        "f12" => 111,
        "f13" => 105,
        "f14" => 107,
        "f15" => 113,
        "f16" => 106,
        "f17" => 64,
        "f18" => 79,
        "f19" => 80,
        "f20" => 90,
        _ => return None,
    })
}

/// Capabilities supported natively on macOS.
pub fn capabilities() -> &'static [&'static str] {
    &["ax.elements", "ax.query", "draw", "draw.visible", "live", "voice.out"]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keycode_table_contains_escape_and_return() {
        assert_eq!(virtual_keycode("escape"), Some(53));
        assert_eq!(virtual_keycode("return"), Some(36));
        assert_eq!(virtual_keycode("space"), Some(49));
        assert_eq!(virtual_keycode("f1"), Some(122));
        assert_eq!(virtual_keycode("f5"), Some(96));
        assert_eq!(virtual_keycode("f12"), Some(111));
        assert_eq!(virtual_keycode("f20"), Some(90));
        assert_eq!(virtual_keycode("help"), Some(114));
    }
}
