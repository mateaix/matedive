use crate::Platform;
use thiserror::Error;
use unicode_normalization::UnicodeNormalization;
use url::Url;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum LinkError {
    #[error("empty open target")]
    Empty,
    #[error("target contains control characters")]
    ControlChar,
    #[error("disallowed URL scheme: {0}")]
    DisallowedScheme(String),
    #[error("credentials in URL are not allowed")]
    CredentialsNotAllowed,
    #[error("invalid URL: {0}")]
    InvalidUrl(String),
    #[error("disallowed mailto parameter: {0}")]
    DisallowedMailtoParam(String),
    #[error("app name too long (max 60 chars)")]
    AppNameTooLong,
}

/// Validates an `open` command target: either a safe `http`/`https`/`mailto` URL
/// or a plain local app/folder name. Blocks `file:`, `javascript:`, credentials,
/// NFKC delimiter spoofing, and unexpected `mailto:` query parameters.
pub fn validate_open_target(raw: &str) -> Result<(), LinkError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(LinkError::Empty);
    }
    if trimmed.chars().any(char::is_control) {
        return Err(LinkError::ControlChar);
    }

    let folded: String = trimmed.nfkc().collect();

    // Detect scheme-like prefix even after NFKC folding (e.g. fullwidth colon `：`).
    if let Some(scheme) = has_scheme_prefix(&folded) {
        return match scheme.as_str() {
            "http" | "https" => validate_http_url(&folded),
            "mailto" => validate_mailto_url(&folded),
            other => Err(LinkError::DisallowedScheme(other.to_string())),
        };
    }

    // Plain app/folder name: reject CLI flags and filesystem paths (check both raw and NFKC-folded)
    for candidate in [trimmed, folded.as_str()] {
        if candidate.starts_with('-')
            || candidate.contains('/')
            || candidate.contains('\\')
            || candidate.starts_with('~')
            || candidate.starts_with('.')
        {
            return Err(LinkError::InvalidUrl("invalid app name (path or flag)".to_string()));
        }
    }
    if trimmed.chars().count() > 60 {
        return Err(LinkError::AppNameTooLong);
    }
    Ok(())
}

fn validate_http_url(raw: &str) -> Result<(), LinkError> {
    let parsed = Url::parse(raw).map_err(|e| LinkError::InvalidUrl(e.to_string()))?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(LinkError::CredentialsNotAllowed);
    }
    if parsed.host_str().is_none_or(str::is_empty) {
        return Err(LinkError::InvalidUrl("missing host".to_string()));
    }
    if let Some(port) = parsed.port()
        && port == 0
    {
        return Err(LinkError::InvalidUrl("invalid port 0".to_string()));
    }
    Ok(())
}

fn validate_mailto_url(raw: &str) -> Result<(), LinkError> {
    let parsed = Url::parse(raw).map_err(|e| LinkError::InvalidUrl(e.to_string()))?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(LinkError::CredentialsNotAllowed);
    }
    for (k, _) in parsed.query_pairs() {
        let key = k.to_ascii_lowercase();
        if key != "subject" && key != "body" {
            return Err(LinkError::DisallowedMailtoParam(key));
        }
    }
    Ok(())
}

fn has_scheme_prefix(folded: &str) -> Option<String> {
    let colon = folded.find(':')?;
    let prefix = &folded[..colon];
    if !prefix.is_empty()
        && prefix.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && prefix.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        Some(prefix.to_ascii_lowercase())
    } else {
        None
    }
}

/// Validates an `open` command target and resolves well-known cross-app aliases
/// (e.g. `"vscode"` -> `"Visual Studio Code"`, `"微信"` -> `"WeChat"`) while leaving
/// URLs and unknown plain app names unchanged. Always runs `validate_open_target` first
/// so schemes, flags, paths, and NFKC spoofing fail closed.
pub fn resolve_app_alias(raw: &str, platform: Platform) -> Result<String, LinkError> {
    validate_open_target(raw)?;
    let trimmed = raw.trim();
    let folded: String = trimmed.nfkc().collect();
    if has_scheme_prefix(&folded).is_some() {
        return Ok(folded);
    }
    let key = folded.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    let canonical = match key.as_str() {
        "vscode" | "vs code" | "code" | "visual studio code" => Some("Visual Studio Code"),
        "chrome" | "google chrome" | "谷歌浏览器" => Some("Google Chrome"),
        "edge" | "ms edge" | "microsoft edge" => Some("Microsoft Edge"),
        "firefox" | "mozilla firefox" => Some("Firefox"),
        "brave" | "brave browser" => Some("Brave Browser"),
        "arc" => Some("Arc"),
        "safari" | "safari浏览器" if platform == Platform::Macos => Some("Safari"),
        "iterm" | "iterm2" if platform == Platform::Macos => Some("iTerm2"),
        "settings" | "system settings" | "system preferences" | "preferences" | "设置"
        | "系统设置" | "偏好设置" | "系统偏好设置"
            if platform == Platform::Macos =>
        {
            Some("System Settings")
        }
        "settings" | "system settings" | "preferences" | "设置" | "系统设置" | "偏好设置"
        | "系统偏好设置" => Some("Settings"),
        "finder" | "files" | "访达" if platform == Platform::Macos => Some("Finder"),
        "explorer" | "file explorer" | "files" | "文件资源管理器"
            if platform == Platform::Windows =>
        {
            Some("File Explorer")
        }
        "files" | "file manager" if platform == Platform::Linux => Some("Files"),
        "terminal" | "term" | "终端" => Some("Terminal"),
        "notepad" | "记事本" if platform == Platform::Windows => Some("Notepad"),
        "textedit" | "text edit" | "文本编辑" if platform == Platform::Macos => {
            Some("TextEdit")
        }
        "calc" | "calculator" | "计算器" => Some("Calculator"),
        "calendar" | "日历" if platform == Platform::Macos => Some("Calendar"),
        "mail" | "邮件" if platform == Platform::Macos => Some("Mail"),
        "notes" | "备忘录" if platform == Platform::Macos => Some("Notes"),
        "messages" | "imessage" | "信息" if platform == Platform::Macos => Some("Messages"),
        "music" | "apple music" | "音乐" if platform == Platform::Macos => Some("Music"),
        "preview" | "预览" if platform == Platform::Macos => Some("Preview"),
        "activity monitor" | "活动监视器" if platform == Platform::Macos => {
            Some("Activity Monitor")
        }
        "xcode" if platform == Platform::Macos => Some("Xcode"),
        "slack" => Some("Slack"),
        "discord" => Some("Discord"),
        "telegram" => Some("Telegram"),
        "spotify" => Some("Spotify"),
        "zoom" if platform == Platform::Macos => Some("zoom.us"),
        "zoom" => Some("Zoom"),
        "notion" => Some("Notion"),
        "obsidian" => Some("Obsidian"),
        "figma" => Some("Figma"),
        "docker" | "docker desktop" => Some("Docker"),
        "word" | "ms word" | "microsoft word" => Some("Microsoft Word"),
        "excel" | "ms excel" | "microsoft excel" => Some("Microsoft Excel"),
        "ppt" | "powerpoint" | "ms powerpoint" | "microsoft powerpoint" => {
            Some("Microsoft PowerPoint")
        }
        "outlook" | "ms outlook" | "microsoft outlook" => Some("Microsoft Outlook"),
        "teams" | "ms teams" | "microsoft teams" => Some("Microsoft Teams"),
        "wechat" | "weixin" | "微信" => Some("WeChat"),
        "dingtalk" | "钉钉" => Some("DingTalk"),
        "feishu" | "lark" | "飞书" => Some("Lark"),
        _ => None,
    };
    Ok(canonical.unwrap_or(trimmed).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_safe_targets_and_blocks_dangerous_schemes() {
        assert!(validate_open_target("Safari").is_ok());
        assert!(validate_open_target("https://example.com/docs").is_ok());
        assert!(validate_open_target("mailto:dev@example.com?subject=Hello").is_ok());

        assert_eq!(
            validate_open_target("file:///etc/passwd"),
            Err(LinkError::DisallowedScheme("file".to_string()))
        );
        assert_eq!(
            validate_open_target("javascript:alert(1)"),
            Err(LinkError::DisallowedScheme("javascript".to_string()))
        );
        // NFKC fullwidth colon spoofing
        assert_eq!(
            validate_open_target("javascript\u{FF1A}alert(1)"),
            Err(LinkError::DisallowedScheme("javascript".to_string()))
        );
        assert_eq!(
            validate_open_target("https://user:pass@example.com"),
            Err(LinkError::CredentialsNotAllowed)
        );
        assert!(matches!(validate_open_target("-a Terminal"), Err(LinkError::InvalidUrl(_))));
        assert!(matches!(validate_open_target("/bin/sh"), Err(LinkError::InvalidUrl(_))));
        assert_eq!(
            validate_open_target("mailto:a@b.com?attach=/etc/hosts"),
            Err(LinkError::DisallowedMailtoParam("attach".to_string()))
        );
    }

    #[test]
    fn resolves_cross_platform_app_aliases_and_fails_closed() {
        assert_eq!(
            resolve_app_alias("  vs   code ", Platform::Macos).unwrap(),
            "Visual Studio Code"
        );
        assert_eq!(resolve_app_alias("chrome", Platform::Linux).unwrap(), "Google Chrome");
        assert_eq!(resolve_app_alias("微信", Platform::Macos).unwrap(), "WeChat");
        assert_eq!(resolve_app_alias("计算器", Platform::Macos).unwrap(), "Calculator");
        assert_eq!(resolve_app_alias("系统设置", Platform::Macos).unwrap(), "System Settings");
        assert_eq!(resolve_app_alias("系统设置", Platform::Windows).unwrap(), "Settings");
        assert_eq!(resolve_app_alias("访达", Platform::Macos).unwrap(), "Finder");
        assert_eq!(resolve_app_alias("终端", Platform::Macos).unwrap(), "Terminal");
        assert_eq!(resolve_app_alias("settings", Platform::Macos).unwrap(), "System Settings");
        assert_eq!(resolve_app_alias("settings", Platform::Windows).unwrap(), "Settings");
        assert_eq!(resolve_app_alias("explorer", Platform::Windows).unwrap(), "File Explorer");
        assert_eq!(resolve_app_alias("files", Platform::Macos).unwrap(), "Finder");
        assert_eq!(resolve_app_alias("files", Platform::Linux).unwrap(), "Files");
        assert_eq!(resolve_app_alias("zoom", Platform::Macos).unwrap(), "zoom.us");
        assert_eq!(resolve_app_alias("zoom", Platform::Linux).unwrap(), "Zoom");
        // NFKC-folded alias still resolves safely.
        assert_eq!(resolve_app_alias("ｃｈｒｏｍｅ", Platform::Macos).unwrap(), "Google Chrome");
        // URLs (returned NFKC-folded) and unknown plain names remain unchanged.
        assert_eq!(
            resolve_app_alias("https://example.com/code", Platform::Macos).unwrap(),
            "https://example.com/code"
        );
        assert_eq!(
            resolve_app_alias("https\u{FF1A}//example.com/ok", Platform::Macos).unwrap(),
            "https://example.com/ok"
        );
        assert_eq!(
            resolve_app_alias("mailto:dev@example.com?subject=Hi", Platform::Macos).unwrap(),
            "mailto:dev@example.com?subject=Hi"
        );
        assert_eq!(resolve_app_alias("MyCustomApp", Platform::Macos).unwrap(), "MyCustomApp");
        // Dangerous targets fail closed.
        assert!(resolve_app_alias("file:///etc/passwd", Platform::Macos).is_err());
        assert!(resolve_app_alias("-a Terminal", Platform::Macos).is_err());
        assert!(resolve_app_alias("javascript\u{FF1A}alert(1)", Platform::Macos).is_err());
        assert!(resolve_app_alias("https://user:pass@example.com", Platform::Macos).is_err());
    }
}
