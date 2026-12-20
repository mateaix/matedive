//! macOS native capabilities: virtual keycode table, process identity helper
//! (`p_starttime` against PID reuse), and private CGEvent field constants.
//! Full ScreenCaptureKit, AXUIElement, CGEventTap, and NSPanel bindings arrive in R2/R3.

pub mod window;

use dive_protocol::Platform;
pub use window::{OverlayLayer, notch_safe_panel_origin, quartz_to_appkit_y};

/// Private CGEvent integer fields required so `CGEventPostToPid` routes mouse
/// events to inactive AppKit windows in Background mode.
pub const CG_EVENT_WINDOW_UNDER_POINTER: u32 = 91;
pub const CG_EVENT_WINDOW_UNDER_POINTER_HANDLING: u32 = 92;

pub fn platform() -> Platform {
    Platform::Macos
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
        _ => return None,
    })
}

/// Capabilities supported natively on macOS (tracked across R2–R5).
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
    }
}
