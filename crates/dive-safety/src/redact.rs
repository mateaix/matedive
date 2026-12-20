use regex::Regex;
use std::sync::LazyLock;

const MAX_REDACT_LEN: usize = 65_536;

static SECRET_PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    vec![
        // API key prefixes (incl. AWS access key IDs)
        Regex::new(r"\b(sk-[A-Za-z0-9_\-]{12,}|AIza[0-9A-Za-z_\-]{20,}|AKIA[0-9A-Z]{16}|xox[baprs]-[A-Za-z0-9\-]{10,}|vck_[A-Za-z0-9_\-]{12,}|gh[pousr]_[A-Za-z0-9]{20,})\b").unwrap(),
        // JWTs
        Regex::new(r"\beyJ[A-Za-z0-9_\-]{8,}\.eyJ[A-Za-z0-9_\-]{8,}\.[A-Za-z0-9_\-]{8,}\b").unwrap(),
        // Authorization / X-API-Key / Cookie headers
        Regex::new(r"(?i)((?:authorization\s*:\s*(?:bearer|basic)\s+)|(?:x-api-key\s*:\s*)|(?:cookie\s*:\s*))[^\s,;]+").unwrap(),
        // URL user:pass@ across schemes (http, https, ws, wss, ssh, postgres, redis, ftp)
        Regex::new(r"([a-z][a-z0-9+.\-]*://)[^/@\s:]+:[^/@\s]+@").unwrap(),
        // Query secrets
        Regex::new(r"(?i)([?&](?:api_key|apikey|token|key|sig|signature|access_token)=)[^&\s]+").unwrap(),
    ]
});

/// Redacts API keys, JWTs, auth headers, URL credentials, and query secrets.
/// Safe on arbitrary UTF-8 boundaries.
pub fn redact(raw: &str, extra_secrets: &[String]) -> String {
    let clipped = &raw[..raw.floor_char_boundary(MAX_REDACT_LEN.min(raw.len()))];
    let mut out = clipped.to_string();

    // Exact secret values (longest-first to prevent partial leaks)
    let mut sorted: Vec<&str> =
        extra_secrets.iter().map(String::as_str).filter(|s| s.len() >= 4).collect();
    sorted.sort_by_key(|s| std::cmp::Reverse(s.len()));
    for secret in sorted {
        if out.contains(secret) {
            out = out.replace(secret, "[redacted]");
        }
    }

    for (idx, re) in SECRET_PATTERNS.iter().enumerate() {
        out = match idx {
            2 | 4 => re.replace_all(&out, "${1}[redacted]").into_owned(),
            3 => re.replace_all(&out, "${1}[redacted]@").into_owned(),
            _ => re.replace_all(&out, "[redacted]").into_owned(),
        };
    }
    out
}

/// Redacts secrets and truncates URLs to `scheme://host[:port]/...` for safe logging/UI.
pub fn error_text(raw: &str, extra_secrets: &[String]) -> String {
    static URL_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(https?://[^/\s?]+)[^\s]*").unwrap());
    let redacted = redact(raw, extra_secrets);
    URL_RE.replace_all(&redacted, "${1}/...").into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_tokens_headers_and_url_credentials() {
        let input = "GET https://alice:secret123@api.example.com/v1?api_key=abc999 postgres://u:p@db Authorization: Bearer sk-1234567890abcdef AKIAIOSFODNN7EXAMPLE";
        let out = redact(input, &["my-env-secret-value".to_string()]);
        assert!(!out.contains("secret123"));
        assert!(!out.contains("abc999"));
        assert!(!out.contains("u:p@"));
        assert!(!out.contains("sk-1234567890abcdef"));
        assert!(!out.contains("AKIAIOSFODNN7EXAMPLE"));
        assert!(out.contains("[redacted]"));
    }

    #[test]
    fn utf8_over_cap_never_panics() {
        let big = "你".repeat(22_000); // 66,000 bytes; 65,536 is mid-character
        assert!(!redact(&big, &[]).is_empty());
    }
}
