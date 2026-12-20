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
    if let Some(colon) = folded.find(':') {
        let prefix = &folded[..colon];
        if !prefix.is_empty()
            && prefix.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            && prefix.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        {
            let scheme = prefix.to_ascii_lowercase();
            return match scheme.as_str() {
                "http" | "https" => validate_http_url(&folded),
                "mailto" => validate_mailto_url(&folded),
                other => Err(LinkError::DisallowedScheme(other.to_string())),
            };
        }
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
}
