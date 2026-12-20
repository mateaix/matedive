//! Complete canonical-to-Win32 Virtual-Key (`VK_*`) mapping table
//! (base table adapted from MIT-licensed Voice-control-agent via Freefall; see `NOTICE`).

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
        "capslock" => 0x14,      // VK_CAPITAL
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
        "printscreen" => 0x2C,   // VK_SNAPSHOT
        "insert" => 0x2D,        // VK_INSERT
        "forwarddelete" => 0x2E, // VK_DELETE
        "help" => 0x2F,          // VK_HELP
        "command" => 0x5B,       // VK_LWIN
        "f1" => 0x70,
        "f2" => 0x71,
        "f3" => 0x72,
        "f4" => 0x73,
        "f5" => 0x74,
        "f6" => 0x75,
        "f7" => 0x76,
        "f8" => 0x77,
        "f9" => 0x78,
        "f10" => 0x79,
        "f11" => 0x7A,
        "f12" => 0x7B,
        "f13" => 0x7C,
        "f14" => 0x7D,
        "f15" => 0x7E,
        "f16" => 0x7F,
        "f17" => 0x80,
        "f18" => 0x81,
        "f19" => 0x82,
        "f20" => 0x83,
        // US-layout OEM punctuation keys
        ";" => 0xBA,  // VK_OEM_1
        "=" => 0xBB,  // VK_OEM_PLUS
        "," => 0xBC,  // VK_OEM_COMMA
        "-" => 0xBD,  // VK_OEM_MINUS
        "." => 0xBE,  // VK_OEM_PERIOD
        "/" => 0xBF,  // VK_OEM_2
        "`" => 0xC0,  // VK_OEM_3
        "[" => 0xDB,  // VK_OEM_4
        "\\" => 0xDC, // VK_OEM_5
        "]" => 0xDD,  // VK_OEM_6
        "'" => 0xDE,  // VK_OEM_7
        _ => return None,
    })
}

/// Returns `true` for modifier Win32 Virtual-Key codes (Shift/Ctrl/Alt/Win, generic or L/R).
pub fn is_modifier_vk(vk: u16) -> bool {
    matches!(vk, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_all_letters_digits_function_keys_punctuation_and_modifiers() {
        for (i, ch) in ('a'..='z').enumerate() {
            assert_eq!(virtual_key(&ch.to_string()), Some(0x41 + i as u16));
        }
        for (i, ch) in ('0'..='9').enumerate() {
            assert_eq!(virtual_key(&ch.to_string()), Some(0x30 + i as u16));
        }
        for n in 1..=20u16 {
            assert_eq!(virtual_key(&format!("f{n}")), Some(0x70 + (n - 1)));
        }
        for (name, vk) in [
            ("delete", 0x08),
            ("tab", 0x09),
            ("return", 0x0D),
            ("shift", 0x10),
            ("control", 0x11),
            ("option", 0x12),
            ("capslock", 0x14),
            ("escape", 0x1B),
            ("space", 0x20),
            ("pageup", 0x21),
            ("pagedown", 0x22),
            ("end", 0x23),
            ("home", 0x24),
            ("left", 0x25),
            ("up", 0x26),
            ("right", 0x27),
            ("down", 0x28),
            ("printscreen", 0x2C),
            ("insert", 0x2D),
            ("forwarddelete", 0x2E),
            ("help", 0x2F),
            ("command", 0x5B),
            ("-", 0xBD),
            ("=", 0xBB),
            ("[", 0xDB),
            ("]", 0xDD),
            ("\\", 0xDC),
            (";", 0xBA),
            ("'", 0xDE),
            (",", 0xBC),
            (".", 0xBE),
            ("/", 0xBF),
            ("`", 0xC0),
        ] {
            assert_eq!(virtual_key(name), Some(vk), "key={name}");
        }
        for m in [0x10, 0x11, 0x12, 0x5B, 0x5C, 0xA0, 0xA5] {
            assert!(is_modifier_vk(m));
        }
        assert!(!is_modifier_vk(0x41));
        for bad in ["", "A", "f0", "f21", "unknown", "ctrl"] {
            assert_eq!(virtual_key(bad), None, "bad={bad:?}");
        }
    }
}
