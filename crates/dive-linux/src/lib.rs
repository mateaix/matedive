//! Linux platform adapter: pure cross-tested X11 keysyms and display-server detection helpers.

use dive_protocol::Platform;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayServer {
    X11,
    Wayland,
    Unknown,
}

pub fn platform() -> Platform {
    Platform::Linux
}

pub fn detect_display_server(
    wayland_display: Option<&str>,
    display: Option<&str>,
) -> DisplayServer {
    if wayland_display.is_some_and(|s| !s.is_empty()) {
        DisplayServer::Wayland
    } else if display.is_some_and(|s| !s.is_empty()) {
        DisplayServer::X11
    } else {
        DisplayServer::Unknown
    }
}

/// Maps canonical MateDive key names to X11 keysyms.
pub fn keysym(canonical: &str) -> Option<u32> {
    if canonical.len() == 1 {
        let b = canonical.as_bytes()[0];
        if b.is_ascii_alphanumeric() {
            return Some(b as u32);
        }
    }
    Some(match canonical {
        "delete" => 0xFF08,
        "tab" => 0xFF09,
        "return" => 0xFF0D,
        "escape" => 0xFF1B,
        "space" => 0x0020,
        "home" => 0xFF50,
        "left" => 0xFF51,
        "up" => 0xFF52,
        "right" => 0xFF53,
        "down" => 0xFF54,
        "pageup" => 0xFF55,
        "pagedown" => 0xFF56,
        "end" => 0xFF57,
        "forwarddelete" => 0xFFFF,
        "shift" => 0xFFE1,
        "control" => 0xFFE3,
        "option" => 0xFFE9,
        "command" => 0xFFEB,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_display_server_and_keysyms() {
        assert_eq!(detect_display_server(Some("wayland-0"), None), DisplayServer::Wayland);
        assert_eq!(detect_display_server(None, Some(":0")), DisplayServer::X11);
        assert_eq!(keysym("escape"), Some(0xFF1B));
    }
}
