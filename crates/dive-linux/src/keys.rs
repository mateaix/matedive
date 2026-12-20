//! Complete canonical-to-X11 keysym and Linux `evdev` keycode mapping tables.

/// Maps canonical MateDive key names to X11 keysyms.
pub fn keysym(canonical: &str) -> Option<u32> {
    if canonical.len() == 1 {
        let b = canonical.as_bytes()[0];
        if b.is_ascii_alphanumeric() {
            return Some(b as u32);
        }
    }
    Some(match canonical {
        "delete" => 0xFF08,        // XK_BackSpace
        "tab" => 0xFF09,           // XK_Tab
        "return" => 0xFF0D,        // XK_Return
        "escape" => 0xFF1B,        // XK_Escape
        "space" => 0x0020,         // XK_space
        "home" => 0xFF50,          // XK_Home
        "left" => 0xFF51,          // XK_Left
        "up" => 0xFF52,            // XK_Up
        "right" => 0xFF53,         // XK_Right
        "down" => 0xFF54,          // XK_Down
        "pageup" => 0xFF55,        // XK_Page_Up
        "pagedown" => 0xFF56,      // XK_Page_Down
        "end" => 0xFF57,           // XK_End
        "printscreen" => 0xFF61,   // XK_Print
        "insert" => 0xFF63,        // XK_Insert
        "help" => 0xFF6A,          // XK_Help
        "capslock" => 0xFFE5,      // XK_Caps_Lock
        "forwarddelete" => 0xFFFF, // XK_Delete
        "shift" => 0xFFE1,         // XK_Shift_L
        "control" => 0xFFE3,       // XK_Control_L
        "option" => 0xFFE9,        // XK_Alt_L
        "command" => 0xFFEB,       // XK_Super_L
        "f1" => 0xFFBE,
        "f2" => 0xFFBF,
        "f3" => 0xFFC0,
        "f4" => 0xFFC1,
        "f5" => 0xFFC2,
        "f6" => 0xFFC3,
        "f7" => 0xFFC4,
        "f8" => 0xFFC5,
        "f9" => 0xFFC6,
        "f10" => 0xFFC7,
        "f11" => 0xFFC8,
        "f12" => 0xFFC9,
        "f13" => 0xFFCA,
        "f14" => 0xFFCB,
        "f15" => 0xFFCC,
        "f16" => 0xFFCD,
        "f17" => 0xFFCE,
        "f18" => 0xFFCF,
        "f19" => 0xFFD0,
        "f20" => 0xFFD1,
        // US-layout printable ASCII punctuation keysyms match their code point.
        "-" => 0x002D,
        "=" => 0x003D,
        "[" => 0x005B,
        "]" => 0x005D,
        "\\" => 0x005C,
        ";" => 0x003B,
        "'" => 0x0027,
        "," => 0x002C,
        "." => 0x002E,
        "/" => 0x002F,
        "`" => 0x0060,
        _ => return None,
    })
}

/// Maps canonical MateDive key names to Linux `evdev` keycodes (`KEY_*` from `input-event-codes.h`),
/// ready for Wayland EIS (`libei`) or `uinput` synthesis.
pub fn evdev_keycode(canonical: &str) -> Option<u16> {
    Some(match canonical {
        "escape" => 1,
        "1" => 2,
        "2" => 3,
        "3" => 4,
        "4" => 5,
        "5" => 6,
        "6" => 7,
        "7" => 8,
        "8" => 9,
        "9" => 10,
        "0" => 11,
        "-" => 12,
        "=" => 13,
        "delete" => 14, // KEY_BACKSPACE
        "tab" => 15,
        "q" => 16,
        "w" => 17,
        "e" => 18,
        "r" => 19,
        "t" => 20,
        "y" => 21,
        "u" => 22,
        "i" => 23,
        "o" => 24,
        "p" => 25,
        "[" => 26,
        "]" => 27,
        "return" => 28,
        "control" => 29, // KEY_LEFTCTRL
        "a" => 30,
        "s" => 31,
        "d" => 32,
        "f" => 33,
        "g" => 34,
        "h" => 35,
        "j" => 36,
        "k" => 37,
        "l" => 38,
        ";" => 39,
        "'" => 40,
        "`" => 41,
        "shift" => 42, // KEY_LEFTSHIFT
        "\\" => 43,
        "z" => 44,
        "x" => 45,
        "c" => 46,
        "v" => 47,
        "b" => 48,
        "n" => 49,
        "m" => 50,
        "," => 51,
        "." => 52,
        "/" => 53,
        "option" => 56, // KEY_LEFTALT
        "space" => 57,
        "capslock" => 58,
        "f1" => 59,
        "f2" => 60,
        "f3" => 61,
        "f4" => 62,
        "f5" => 63,
        "f6" => 64,
        "f7" => 65,
        "f8" => 66,
        "f9" => 67,
        "f10" => 68,
        "f11" => 87,
        "f12" => 88,
        "printscreen" => 99, // KEY_SYSRQ
        "home" => 102,
        "up" => 103,
        "pageup" => 104,
        "left" => 105,
        "right" => 106,
        "end" => 107,
        "down" => 108,
        "pagedown" => 109,
        "insert" => 110,
        "forwarddelete" => 111, // KEY_DELETE
        "command" => 125,       // KEY_LEFTMETA
        "help" => 138,          // KEY_HELP
        "f13" => 183,
        "f14" => 184,
        "f15" => 185,
        "f16" => 186,
        "f17" => 187,
        "f18" => 188,
        "f19" => 189,
        "f20" => 190,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_x11_keysyms_and_evdev_keycodes() {
        for ch in ('a'..='z').chain('A'..='Z').chain('0'..='9') {
            assert_eq!(keysym(&ch.to_string()), Some(ch as u32));
        }
        for n in 1..=20u32 {
            assert_eq!(keysym(&format!("f{n}")), Some(0xFFBE + (n - 1)));
            assert!(evdev_keycode(&format!("f{n}")).is_some());
        }
        for (k, sym, ev) in [
            ("delete", 0xFF08, 14),
            ("tab", 0xFF09, 15),
            ("return", 0xFF0D, 28),
            ("escape", 0xFF1B, 1),
            ("space", 0x0020, 57),
            ("home", 0xFF50, 102),
            ("left", 0xFF51, 105),
            ("up", 0xFF52, 103),
            ("right", 0xFF53, 106),
            ("down", 0xFF54, 108),
            ("pageup", 0xFF55, 104),
            ("pagedown", 0xFF56, 109),
            ("end", 0xFF57, 107),
            ("printscreen", 0xFF61, 99),
            ("insert", 0xFF63, 110),
            ("help", 0xFF6A, 138),
            ("capslock", 0xFFE5, 58),
            ("forwarddelete", 0xFFFF, 111),
            ("shift", 0xFFE1, 42),
            ("control", 0xFFE3, 29),
            ("option", 0xFFE9, 56),
            ("command", 0xFFEB, 125),
            ("-", 0x002D, 12),
            ("=", 0x003D, 13),
            ("[", 0x005B, 26),
            ("]", 0x005D, 27),
            ("\\", 0x005C, 43),
            (";", 0x003B, 39),
            ("'", 0x0027, 40),
            (",", 0x002C, 51),
            (".", 0x002E, 52),
            ("/", 0x002F, 53),
            ("`", 0x0060, 41),
        ] {
            assert_eq!(keysym(k), Some(sym), "keysym={k}");
            assert_eq!(evdev_keycode(k), Some(ev), "evdev={k}");
        }
        for bad in ["", "unknown", "super", "!", "f0", "f21"] {
            assert_eq!(keysym(bad), None, "bad keysym={bad:?}");
            assert_eq!(evdev_keycode(bad), None, "bad evdev={bad:?}");
        }
    }
}
