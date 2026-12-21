use dive_protocol::{Command, Platform, parse_combo, resolve_app_alias};

pub const NOTCH_PX: f64 = 120.0;

fn extract_instant_open_target<'a>(text: &'a str, lower: &str) -> Option<(&'a str, bool)> {
    let (raw, is_cjk_prefix) = if lower.starts_with("open ") {
        (text.get(5..)?, false)
    } else {
        let rest = ["请帮我打开", "帮我打开", "请打开", "打开", "启动"]
            .into_iter()
            .find_map(|prefix| text.strip_prefix(prefix))?;
        // Questions (e.g. "打开计算器？") belong to the LLM, not the instant launcher.
        if rest.trim_end().ends_with(['？', '?']) {
            return None;
        }
        (rest, true)
    };
    let trimmed = raw
        .trim()
        .trim_end_matches(['。', '！', '!', '，', ','])
        .trim()
        .trim_matches(['"', '\u{201c}', '\u{201d}'])
        .trim();
    if trimmed.is_empty() {
        return None;
    }
    let t_lower = trimmed.to_ascii_lowercase();
    let is_url = t_lower.starts_with("http://")
        || t_lower.starts_with("https://")
        || t_lower.starts_with("mailto:");
    if is_url {
        if trimmed.chars().any(char::is_whitespace) {
            return None;
        }
    } else if trimmed.split_whitespace().count() > 4
        || trimmed.chars().count() > 40
        || trimmed.chars().any(|c| matches!(c, '，' | ',' | '。' | '；' | ';' | '\n' | '\r'))
    {
        return None;
    }
    Some((trimmed, is_cjk_prefix))
}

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
    if let Some((target, is_cjk_prefix)) = extract_instant_open_target(text, &lower)
        && let Ok(resolved) = resolve_app_alias(target, platform)
    {
        let t_lower = target.to_ascii_lowercase();
        let is_url = t_lower.starts_with("http://")
            || t_lower.starts_with("https://")
            || t_lower.starts_with("mailto:");
        // For Chinese open prefixes, require non-ASCII targets to match a known app alias
        // so unpunctuated multi-clause prompts (e.g. "打开计算器然后帮我算1+2" or
        // "打开Safari搜索天气") route to the planner instead of becoming bogus app names.
        let is_unmapped_cjk = is_cjk_prefix && !is_url && !target.is_ascii() && resolved == target;
        if !is_unmapped_cjk {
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
        assert!(matches!(
            match_instant("打开计算器", Platform::Macos, 640.0, 400.0),
            Some(Command::Open { ref target }) if target == "Calculator"
        ));
        assert!(matches!(
            match_instant("请打开 计算器。", Platform::Macos, 640.0, 400.0),
            Some(Command::Open { ref target }) if target == "Calculator"
        ));
        assert!(matches!(
            match_instant("帮我打开系统设置", Platform::Macos, 640.0, 400.0),
            Some(Command::Open { ref target }) if target == "System Settings"
        ));
        assert!(matches!(
            match_instant("启动终端", Platform::Macos, 640.0, 400.0),
            Some(Command::Open { ref target }) if target == "Terminal"
        ));
        assert!(match_instant("打开 file:///etc/passwd", Platform::Macos, 640.0, 400.0).is_none());
        assert!(match_instant("打开 -a Terminal", Platform::Macos, 640.0, 400.0).is_none());
        assert!(
            match_instant("打开计算器，帮我算一下 1+2", Platform::Macos, 640.0, 400.0).is_none()
        );
        assert!(match_instant("打开计算器然后帮我算1+2", Platform::Macos, 640.0, 400.0).is_none());
        assert!(match_instant("打开终端并执行ls", Platform::Macos, 640.0, 400.0).is_none());
        assert!(match_instant("打开Safari搜索天气", Platform::Macos, 640.0, 400.0).is_none());
        assert!(match_instant("打开计算器？", Platform::Macos, 640.0, 400.0).is_none());
        assert!(matches!(
            match_instant("打开 Safari", Platform::Macos, 640.0, 400.0),
            Some(Command::Open { ref target }) if target == "Safari"
        ));
    }
}
