//! Windows platform adapter: pure cross-tested Win32 virtual key table
//! (adapted from MIT-licensed Voice-control-agent via Freefall) and capability descriptor.

use dive_protocol::Platform;

pub const WINDOWS_DRIVE_TYPE_CHAR_LIMIT: usize = 1000;

pub fn platform() -> Platform {
    Platform::Windows
}

/// Maps canonical MateDive key names to Win32 Virtual-Key codes (`VK_*`).
pub fn virtual_key(canonical: &str) -> Option<u16> {
    if canonical.len() == 1 {
        let b = canonical.as_bytes()[0];
        if b.is_ascii_lowercase() {
            return Some((b - b'a' + 0x41) as u16);
        }
        if b.is_ascii_digit() {
            return Some(b as u16);
        }
    }
    Some(match canonical {
        "delete" => 0x08,        // VK_BACK
        "tab" => 0x09,           // VK_TAB
        "return" => 0x0D,        // VK_RETURN
        "shift" => 0x10,         // VK_SHIFT
        "control" => 0x11,       // VK_CONTROL
        "option" => 0x12,        // VK_MENU
        "escape" => 0x1B,        // VK_ESCAPE
        "space" => 0x20,         // VK_SPACE
        "pageup" => 0x21,        // VK_PRIOR
        "pagedown" => 0x22,      // VK_NEXT
        "end" => 0x23,           // VK_END
        "home" => 0x24,          // VK_HOME
        "left" => 0x25,          // VK_LEFT
        "up" => 0x26,            // VK_UP
        "right" => 0x27,         // VK_RIGHT
        "down" => 0x28,          // VK_DOWN
        "forwarddelete" => 0x2E, // VK_DELETE
        "command" => 0x5B,       // VK_LWIN
        _ => return None,
    })
}

pub fn capabilities() -> &'static [&'static str] {
    &["ax.elements", "ax.query"]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_windows_vk_codes() {
        assert_eq!(virtual_key("a"), Some(0x41));
        assert_eq!(virtual_key("return"), Some(0x0D));
        assert_eq!(virtual_key("forwarddelete"), Some(0x2E));
    }
}
