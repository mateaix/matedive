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
    let lower_unicode = text.to_lowercase();
    let trimmed_punct =
        lower_unicode.strip_suffix(['。', '！', '!', '.']).unwrap_or(lower_unicode.as_str()).trim();
    if !trimmed_punct.ends_with(['?', '？']) {
        if matches!(
            trimmed_punct,
            "scroll down"
                | "向下滚动"
                | "往下滚"
                | "下にスクロール"
                | "desplazar hacia abajo"
                | "아래로 스크롤"
        ) {
            return Some(Command::Scroll { x: center_x, y: center_y, dx: 0.0, dy: NOTCH_PX });
        }
        if matches!(
            trimmed_punct,
            "scroll up"
                | "向上滚动"
                | "往上滚"
                | "上にスクロール"
                | "desplazar hacia arriba"
                | "위로 스크롤"
        ) {
            return Some(Command::Scroll { x: center_x, y: center_y, dx: 0.0, dy: -NOTCH_PX });
        }
        if matches!(
            trimmed_punct,
            "page down" | "下一页" | "向下翻页" | "次のページ" | "avanzar página" | "다음 페이지"
        ) {
            return Some(Command::Scroll { x: center_x, y: center_y, dx: 0.0, dy: NOTCH_PX * 4.0 });
        }
        if matches!(
            trimmed_punct,
            "page up" | "上一页" | "向上翻页" | "前のページ" | "retroceder página" | "이전 페이지"
        ) {
            return Some(Command::Scroll {
                x: center_x,
                y: center_y,
                dx: 0.0,
                dy: -NOTCH_PX * 4.0,
            });
        }
        if matches!(
            trimmed_punct,
            "next tab"
                | "下一个标签页"
                | "下一标签页"
                | "次のタブ"
                | "siguiente pestaña"
                | "다음 탭"
        ) {
            let combo = parse_combo("ctrl+tab", platform).ok()?;
            return Some(Command::Press { combo });
        }
        if matches!(
            trimmed_punct,
            "previous tab"
                | "prev tab"
                | "上一个标签页"
                | "上一标签页"
                | "前のタブ"
                | "pestaña anterior"
                | "이전 탭"
        ) {
            let combo = parse_combo("ctrl+shift+tab", platform).ok()?;
            return Some(Command::Press { combo });
        }
        if matches!(trimmed_punct, "zoom in" | "放大页面" | "放大" | "拡大" | "acercar" | "확대")
        {
            let chord = if platform == Platform::Macos { "cmd+=" } else { "ctrl+=" };
            return Some(Command::Press { combo: parse_combo(chord, platform).ok()? });
        }
        if matches!(trimmed_punct, "zoom out" | "缩小页面" | "缩小" | "縮小" | "alejar" | "축소")
        {
            let chord = if platform == Platform::Macos { "cmd+-" } else { "ctrl+-" };
            return Some(Command::Press { combo: parse_combo(chord, platform).ok()? });
        }
        if matches!(
            trimmed_punct,
            "undo" | "撤销" | "撤销一步" | "元に戻す" | "deshacer" | "실행 취소"
        ) {
            let chord = if platform == Platform::Macos { "cmd+z" } else { "ctrl+z" };
            return Some(Command::Press { combo: parse_combo(chord, platform).ok()? });
        }
        if matches!(trimmed_punct, "redo" | "重做" | "やり直す" | "rehacer" | "다시 실행")
        {
            let chord = if platform == Platform::Macos { "cmd+shift+z" } else { "ctrl+y" };
            return Some(Command::Press { combo: parse_combo(chord, platform).ok()? });
        }
        if matches!(
            trimmed_punct,
            "refresh"
                | "reload"
                | "reload page"
                | "refresh page"
                | "刷新"
                | "刷新页面"
                | "重新加载"
                | "再読み込み"
                | "recargar"
                | "새로고침"
                | "다시 로드"
        ) {
            let chord = if platform == Platform::Macos { "cmd+r" } else { "ctrl+r" };
            return Some(Command::Press { combo: parse_combo(chord, platform).ok()? });
        }
        if matches!(
            trimmed_punct,
            "go back"
                | "back"
                | "后退"
                | "返回上一页"
                | "戻る"
                | "atrás"
                | "volver"
                | "뒤로"
                | "뒤로 가기"
        ) {
            let chord = if platform == Platform::Macos { "cmd+[" } else { "alt+left" };
            return Some(Command::Press { combo: parse_combo(chord, platform).ok()? });
        }
        if matches!(
            trimmed_punct,
            "go forward" | "forward" | "前进" | "進む" | "adelante" | "앞으로" | "앞으로 가기"
        ) {
            let chord = if platform == Platform::Macos { "cmd+]" } else { "alt+right" };
            return Some(Command::Press { combo: parse_combo(chord, platform).ok()? });
        }
        if matches!(
            trimmed_punct,
            "new tab" | "新建标签页" | "新标签页" | "新しいタブ" | "nueva pestaña" | "새 탭"
        ) {
            let chord = if platform == Platform::Macos { "cmd+t" } else { "ctrl+t" };
            return Some(Command::Press { combo: parse_combo(chord, platform).ok()? });
        }
        if matches!(
            trimmed_punct,
            "select all" | "全选" | "すべて選択" | "seleccionar todo" | "모두 선택"
        ) {
            let chord = if platform == Platform::Macos { "cmd+a" } else { "ctrl+a" };
            return Some(Command::Press { combo: parse_combo(chord, platform).ok()? });
        }
        if matches!(trimmed_punct, "find" | "查找" | "検索" | "buscar" | "찾기") {
            let chord = if platform == Platform::Macos { "cmd+f" } else { "ctrl+f" };
            return Some(Command::Press { combo: parse_combo(chord, platform).ok()? });
        }
        if matches!(
            trimmed_punct,
            "scroll to top"
                | "go to top"
                | "top"
                | "回到顶部"
                | "滚到顶部"
                | "返回顶部"
                | "先頭へ"
                | "一番上へ"
                | "ir al inicio"
                | "맨 위로"
        ) {
            let chord = if platform == Platform::Macos { "cmd+up" } else { "ctrl+home" };
            return Some(Command::Press { combo: parse_combo(chord, platform).ok()? });
        }
        if matches!(
            trimmed_punct,
            "scroll to bottom"
                | "go to bottom"
                | "bottom"
                | "滚到底部"
                | "直达底部"
                | "回到底部"
                | "末尾へ"
                | "一番下へ"
                | "ir al final"
                | "맨 아래로"
        ) {
            let chord = if platform == Platform::Macos { "cmd+down" } else { "ctrl+end" };
            return Some(Command::Press { combo: parse_combo(chord, platform).ok()? });
        }
        if matches!(
            trimmed_punct,
            "往下多滚一点" | "向下多滚一点" | "多往下滚" | "scroll down more"
        ) {
            return Some(Command::Scroll { x: center_x, y: center_y, dx: 0.0, dy: NOTCH_PX * 3.0 });
        }
        if matches!(trimmed_punct, "往上多滚一点" | "向上多滚一点" | "多往上滚" | "scroll up more")
        {
            return Some(Command::Scroll {
                x: center_x,
                y: center_y,
                dx: 0.0,
                dy: -NOTCH_PX * 3.0,
            });
        }
        if let Some(n_str) = trimmed_punct.strip_prefix("scroll down ")
            && let Ok(n) = n_str.trim().parse::<u32>()
            && (1..=10).contains(&n)
        {
            return Some(Command::Scroll {
                x: center_x,
                y: center_y,
                dx: 0.0,
                dy: NOTCH_PX * f64::from(n),
            });
        }
        if let Some(n_str) = trimmed_punct.strip_prefix("scroll up ")
            && let Ok(n) = n_str.trim().parse::<u32>()
            && (1..=10).contains(&n)
        {
            return Some(Command::Scroll {
                x: center_x,
                y: center_y,
                dx: 0.0,
                dy: -NOTCH_PX * f64::from(n),
            });
        }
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

    #[test]
    fn matches_five_language_instant_commands_and_rejects_questions() {
        for cmd_text in
            ["向下滚动。", "往下滚", "下にスクロール", "Desplazar hacia abajo!", "아래로 스크롤"]
        {
            assert!(
                matches!(
                    match_instant(cmd_text, Platform::Macos, 100.0, 200.0),
                    Some(Command::Scroll { dy: 120.0, .. })
                ),
                "expected scroll down for {cmd_text:?}"
            );
        }
        for cmd_text in
            ["向上滚动", "往上滚", "上にスクロール", "desplazar hacia arriba", "위로 스크롤"]
        {
            assert!(matches!(
                match_instant(cmd_text, Platform::Macos, 100.0, 200.0),
                Some(Command::Scroll { dy: -120.0, .. })
            ));
        }
        for cmd_text in ["下一页", "向下翻页", "次のページ", "avanzar página", "다음 페이지"]
        {
            assert!(matches!(
                match_instant(cmd_text, Platform::Macos, 100.0, 200.0),
                Some(Command::Scroll { dy: 480.0, .. })
            ));
        }
        for cmd_text in ["上一页", "向上翻页", "前のページ", "retroceder página", "이전 페이지"]
        {
            assert!(matches!(
                match_instant(cmd_text, Platform::Macos, 100.0, 200.0),
                Some(Command::Scroll { dy: -480.0, .. })
            ));
        }
        for cmd_text in ["放大页面", "放大", "拡大", "acercar", "확대"] {
            assert!(matches!(
                match_instant(cmd_text, Platform::Macos, 100.0, 200.0),
                Some(Command::Press { .. })
            ));
        }
        for cmd_text in ["缩小页面", "缩小", "縮小", "alejar", "축소"] {
            assert!(matches!(
                match_instant(cmd_text, Platform::Windows, 100.0, 200.0),
                Some(Command::Press { .. })
            ));
        }
        for cmd_text in ["撤销", "撤销一步", "元に戻す", "deshacer", "실행 취소"] {
            assert!(matches!(
                match_instant(cmd_text, Platform::Macos, 100.0, 200.0),
                Some(Command::Press { .. })
            ));
        }
        for cmd_text in ["下一个标签页", "下一标签页", "次のタブ", "siguiente pestaña", "다음 탭"]
        {
            assert!(matches!(
                match_instant(cmd_text, Platform::Linux, 100.0, 200.0),
                Some(Command::Press { .. })
            ));
        }
        for cmd_text in ["上一个标签页", "上一标签页", "前のタブ", "pestaña anterior", "이전 탭"]
        {
            assert!(matches!(
                match_instant(cmd_text, Platform::Linux, 100.0, 200.0),
                Some(Command::Press { .. })
            ));
        }
        // Questions, hesitant ellipses, and multi-clause prompts must route to the planner.
        assert!(match_instant("向下滚动？", Platform::Macos, 100.0, 200.0).is_none());
        assert!(match_instant("undo?", Platform::Macos, 100.0, 200.0).is_none());
        assert!(match_instant("undo...", Platform::Macos, 100.0, 200.0).is_none());
        assert!(match_instant("向下滚动然后截图", Platform::Macos, 100.0, 200.0).is_none());
        assert!(match_instant("放大页面并总结", Platform::Macos, 100.0, 200.0).is_none());
        // Spanish non-ASCII uppercase folds cleanly.
        assert!(matches!(
            match_instant("AVANZAR PÁGINA", Platform::Macos, 100.0, 200.0),
            Some(Command::Scroll { dy: 480.0, .. })
        ));
        assert!(matches!(
            match_instant("SIGUIENTE PESTAÑA", Platform::Linux, 100.0, 200.0),
            Some(Command::Press { .. })
        ));
        // Expanded Round 3 instant commands.
        for cmd_text in
            ["refresh", "reload", "刷新", "刷新页面", "再読み込み", "recargar", "새로고침"]
        {
            assert!(matches!(
                match_instant(cmd_text, Platform::Macos, 100.0, 200.0),
                Some(Command::Press { .. })
            ));
        }
        for cmd_text in [
            "go back",
            "后退",
            "戻る",
            "atrás",
            "뒤로",
            "forward",
            "前进",
            "進む",
            "adelante",
            "앞으로",
        ] {
            assert!(matches!(
                match_instant(cmd_text, Platform::Macos, 100.0, 200.0),
                Some(Command::Press { .. })
            ));
        }
        for cmd_text in ["new tab", "新建标签页", "新しいタブ", "nueva pestaña", "새 탭"]
        {
            assert!(matches!(
                match_instant(cmd_text, Platform::Macos, 100.0, 200.0),
                Some(Command::Press { .. })
            ));
        }
        for cmd_text in
            ["redo", "重做", "select all", "全选", "find", "查找", "回到顶部", "滚到底部"]
        {
            assert!(matches!(
                match_instant(cmd_text, Platform::Macos, 100.0, 200.0),
                Some(Command::Press { .. })
            ));
        }
        assert!(matches!(
            match_instant("scroll down 3", Platform::Macos, 100.0, 200.0),
            Some(Command::Scroll { dy, .. }) if (dy - 360.0).abs() < 1e-6
        ));
        assert!(matches!(
            match_instant("scroll up 2", Platform::Macos, 100.0, 200.0),
            Some(Command::Scroll { dy, .. }) if (dy + 240.0).abs() < 1e-6
        ));
        assert!(matches!(
            match_instant("往下多滚一点", Platform::Macos, 100.0, 200.0),
            Some(Command::Scroll { dy, .. }) if (dy - 360.0).abs() < 1e-6
        ));
        assert!(match_instant("scroll down 99", Platform::Macos, 100.0, 200.0).is_none());
        assert!(match_instant("刷新？", Platform::Macos, 100.0, 200.0).is_none());
        assert!(match_instant("复制然后总结", Platform::Macos, 100.0, 200.0).is_none());
        assert!(match_instant("更新", Platform::Macos, 100.0, 200.0).is_none());
        assert!(match_instant("actualizar", Platform::Macos, 100.0, 200.0).is_none());
    }
}
