use dive_protocol::{Command, Platform, parse_combo, resolve_app_alias};

pub const NOTCH_PX: f64 = 120.0;

/// Channel 1: deterministic zero-LLM instant command grammar.
/// Returns a typed `Command` that still flows through `SafetyGate` and `Governance`.
pub fn match_instant(
    raw: &str,
    platform: Platform,
    center_x: f64,
    center_y: f64,
) -> Option<Command> {
    let text = raw.trim();
    if text.is_empty() {
        return None;
    }
    let lower = text.to_ascii_lowercase();

    if lower == "scroll down" {
        return Some(Command::Scroll { x: center_x, y: center_y, dx: 0.0, dy: NOTCH_PX });
    }
    if lower == "scroll up" {
        return Some(Command::Scroll { x: center_x, y: center_y, dx: 0.0, dy: -NOTCH_PX });
    }
    if lower == "page down" {
        return Some(Command::Scroll { x: center_x, y: center_y, dx: 0.0, dy: NOTCH_PX * 4.0 });
    }
    if lower == "page up" {
        return Some(Command::Scroll { x: center_x, y: center_y, dx: 0.0, dy: -NOTCH_PX * 4.0 });
    }
    if lower == "next tab" {
        let combo = parse_combo("ctrl+tab", platform).ok()?;
        return Some(Command::Press { combo });
    }
    if lower == "previous tab" || lower == "prev tab" {
        let combo = parse_combo("ctrl+shift+tab", platform).ok()?;
        return Some(Command::Press { combo });
    }
    if lower == "zoom in" {
        let chord = if platform == Platform::Macos { "cmd+=" } else { "ctrl+=" };
        return Some(Command::Press { combo: parse_combo(chord, platform).ok()? });
    }
    if lower == "zoom out" {
        let chord = if platform == Platform::Macos { "cmd+-" } else { "ctrl+-" };
        return Some(Command::Press { combo: parse_combo(chord, platform).ok()? });
    }
    if lower == "undo" {
        let chord = if platform == Platform::Macos { "cmd+z" } else { "ctrl+z" };
        return Some(Command::Press { combo: parse_combo(chord, platform).ok()? });
    }
    if lower.starts_with("open ") {
        let target = text[5..].trim().trim_matches('"');
        if !target.is_empty()
            && target.split_whitespace().count() <= 4
            && let Ok(resolved) = resolve_app_alias(target, platform)
        {
            return Some(Command::Open { target: resolved });
        }
    }
    if let Some(rest) = lower.strip_prefix("press ")
        && let Ok(combo) = parse_combo(rest.trim(), platform)
    {
        return Some(Command::Press { combo });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_instant_commands_without_llm() {
        assert!(matches!(
            match_instant("scroll down", Platform::Macos, 640.0, 400.0),
            Some(Command::Scroll { dy: 120.0, .. })
        ));
        assert!(matches!(
            match_instant("Open Safari", Platform::Macos, 640.0, 400.0),
            Some(Command::Open { ref target }) if target == "Safari"
        ));
        assert!(matches!(
            match_instant("open vscode", Platform::Macos, 640.0, 400.0),
            Some(Command::Open { ref target }) if target == "Visual Studio Code"
        ));
        assert!(matches!(
            match_instant("open 微信", Platform::Macos, 640.0, 400.0),
            Some(Command::Open { ref target }) if target == "WeChat"
        ));
        assert!(matches!(
            match_instant("open settings", Platform::Macos, 640.0, 400.0),
            Some(Command::Open { ref target }) if target == "System Settings"
        ));
        assert!(matches!(
            match_instant("open settings", Platform::Windows, 640.0, 400.0),
            Some(Command::Open { ref target }) if target == "Settings"
        ));
        assert!(matches!(
            match_instant("open https://example.com", Platform::Macos, 640.0, 400.0),
            Some(Command::Open { ref target }) if target == "https://example.com"
        ));
        assert!(matches!(
            match_instant("open \"vs code\"", Platform::Macos, 640.0, 400.0),
            Some(Command::Open { ref target }) if target == "Visual Studio Code"
        ));
        assert!(matches!(
            match_instant("open ｃｈｒｏｍｅ", Platform::Macos, 640.0, 400.0),
            Some(Command::Open { ref target }) if target == "Google Chrome"
        ));
        assert!(
            match_instant("open one two three four five", Platform::Macos, 640.0, 400.0).is_none()
        );
        assert!(match_instant("open file:///etc/passwd", Platform::Macos, 640.0, 400.0).is_none());
        assert!(match_instant("open -a Terminal", Platform::Macos, 640.0, 400.0).is_none());
        assert!(
            match_instant("summarize my inbox emails", Platform::Macos, 640.0, 400.0).is_none()
        );
    }
}
