use regex::Regex;
use std::sync::LazyLock;

const MAX_REDACT_LEN: usize = 65_536;

static SECRET_PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    vec![
        // API key prefixes (incl. AWS access key IDs)
        Regex::new(r"\b(sk-[A-Za-z0-9_\-]{12,}|AIza[0-9A-Za-z_\-]{20,}|AKIA[0-9A-Z]{16}|xox[baprs]-[A-Za-z0-9\-]{10,}|vck_[A-Za-z0-9_\-]{12,}|gh[pousr]_[A-Za-z0-9]{20,})\b").unwrap(),
        // JWTs
        Regex::new(r"\beyJ[A-Za-z0-9_\-]{8,}\.eyJ[A-Za-z0-9_\-]{8,}\.[A-Za-z0-9_\-]{8,}\b").unwrap(),
        // Authorization / Bearer / X-API-Key / X-Goog-API-Key / Cookie headers (supports quotes)
        Regex::new(r#"(?i)((?:authorization\s*:\s*(?:bearer|basic)\s+)|(?:\bbearer\s+)|(?:x-(?:goog-)?api-key\s*:\s*)|(?:cookie\s*:\s*))(?:"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|[^\s,;]+)"#).unwrap(),
        // URL user:pass@ across schemes (http, https, ws, wss, ssh, postgres, redis, ftp)
        Regex::new(r"([a-z][a-z0-9+.\-]*://)[^/@\s:]+:[^/@\s]+@").unwrap(),
        // Query secrets
        Regex::new(r"(?i)([?&](?:api_key|apikey|token|key|sig|signature|access_token|refresh_token|client_secret|password|passwd|pwd|secret)=)[^&\s]+").unwrap(),
        // Standalone PEM private key blocks (multiline, space-folded single-line, or unclosed)
        Regex::new(r"(?is)-----BEGIN\s+[A-Z0-9 ]*PRIVATE\s+KEY-----(?:.*?-----END\s+[A-Z0-9 ]*PRIVATE\s+KEY-----|[A-Za-z0-9+/=\s:\-]{8,})").unwrap(),
        // Key-value / JSON / YAML / env secrets (prefixed, hyphenated, escaped quotes, multiline quoted)
        Regex::new(r#"(?i)((?:\b|["'])[A-Za-z0-9_\-]*(?:password|passwd|passphrase|secret|api[_-]key|apikey|private[_-]key|refresh[_-]token|access[_-]token|auth[_-]token|session[_-]token|bearer[_-]token|client[_-]secret|api[_-]secret)["']?\s*[:=]\s*|\bpwd["']?\s*[:=]\s*)(?:"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|[^\s,;&}"']+)"#).unwrap(),
    ]
});

/// Redacts API keys, JWTs, auth headers, URL credentials, query secrets, and key-value secrets.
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
            2 | 4 | 6 => re.replace_all(&out, "${1}[redacted]").into_owned(),
            3 => re.replace_all(&out, "${1}[redacted]@").into_owned(),
            _ => re.replace_all(&out, "[redacted]").into_owned(),
        };
    }
    out
}

/// Redacts secrets and truncates URLs to `scheme://host[:port]/...` for safe logging/UI.
pub fn error_text(raw: &str, extra_secrets: &[String]) -> String {
    static URL_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"((?:https?|wss?|ftp|ssh|postgres|redis)://[^/\s?#]+)[^\s]*").unwrap()
    });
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
    fn redacts_key_value_json_and_unicode_whitespace_secrets() {
        let input = concat!(
            "password=hunter2secret ",
            "PWD: 'my pass 123' ",
            "DB_PASSWORD=pg_secret_99 ",
            "{\"client-secret\": \"cs_999888\", \"refresh_token\": \"rt_abc777\"} ",
            "{\"password\": \"a\\\"bSECRET_TAIL\"} ",
            "password='it\\'s_SECRET' ",
            "private_key=\"-----BEGIN PRIVATE KEY-----\\nMIIE_BODY_XYZ\\n-----END PRIVATE KEY-----\" ",
            "x-goog-api-key:\u{00a0}goog_header_secret_987 ",
            "x-api-key: \"quoted_hdr_secret_555\" ",
            "passwd=oldpw123"
        );
        let out = redact(input, &[]);
        for secret in [
            "hunter2secret",
            "my pass 123",
            "pg_secret_99",
            "cs_999888",
            "rt_abc777",
            "bSECRET_TAIL",
            "s_SECRET",
            "MIIE_BODY_XYZ",
            "goog_header_secret_987",
            "quoted_hdr_secret_555",
            "oldpw123",
        ] {
            assert!(!out.contains(secret), "leaked secret {secret} in: {out}");
        }
        // Benign prose without assignment delimiter must remain readable.
        assert_eq!(
            redact("Enter your password to continue", &[]),
            "Enter your password to continue"
        );
    }

    #[test]
    fn redacts_standalone_pem_private_keys() {
        let rsa = "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEASecretBody123\n-----END RSA PRIVATE KEY-----";
        let openssh = "-----BEGIN OPENSSH PRIVATE KEY----- b3BlbnNzaC1rZXktdjEAAAAASecretSSH -----END OPENSSH PRIVATE KEY-----";
        let ec = "-----BEGIN EC PRIVATE KEY-----\nMHcCAQEEISecretEC\n-----END EC PRIVATE KEY-----";
        let pkcs8 = "-----BEGIN PRIVATE KEY----- MIIEvQIBADANBgSecretP8 -----END PRIVATE KEY-----";
        let unclosed = "-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgSecretUnclosed";
        for pem in [rsa, openssh, ec, pkcs8, unclosed] {
            let out = redact(pem, &[]);
            assert!(!out.contains("Secret"), "leaked PEM in: {out}");
            assert!(out.contains("[redacted]"), "missing [redacted] in: {out}");
        }
    }

    #[test]
    fn utf8_over_cap_never_panics() {
        let big = "你".repeat(22_000); // 66,000 bytes; 65,536 is mid-character
        assert!(!redact(&big, &[]).is_empty());
    }
}
