use crate::LiveError;
use serde::{Deserialize, Serialize};
use std::fmt;
use url::{Host, Url};

pub const MAX_LIVE_MSG_BYTES: usize = 4 * 1024 * 1024;

/// Opaque secret wrapper for live WebSocket API keys; never prints plaintext or serializes.
#[derive(Clone, PartialEq, Eq)]
pub struct LiveSecret(String);

impl LiveSecret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.trim().is_empty()
    }
}

impl fmt::Debug for LiveSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl fmt::Display for LiveSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LiveKind {
    OpenaiRealtime,
    GeminiLive,
}

impl LiveKind {
    pub fn default_ws_url(&self) -> &'static str {
        match self {
            Self::OpenaiRealtime => "wss://api.openai.com/v1/realtime",
            Self::GeminiLive => {
                "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent"
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct LiveConfig {
    pub kind: LiveKind,
    pub model: String,
    pub url: Option<String>,
    pub api_key: Option<LiveSecret>,
    pub voice: Option<String>,
    pub system_instruction: Option<String>,
    pub resumption_handle: Option<LiveSecret>,
}

impl LiveConfig {
    pub fn new(kind: LiveKind, model: impl Into<String>) -> Self {
        Self {
            kind,
            model: model.into(),
            url: None,
            api_key: None,
            voice: None,
            system_instruction: None,
            resumption_handle: None,
        }
    }

    pub fn validate_model_name(&self) -> Result<String, LiveError> {
        let model = self.model.trim();
        if model.is_empty()
            || model.starts_with('.')
            || model == ".."
            || !model.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        {
            return Err(LiveError::Backend(
                "invalid live model name (only [A-Za-z0-9._-] allowed, no leading dot)".into(),
            ));
        }
        Ok(model.to_string())
    }

    /// Validates WebSocket endpoint: requires `wss://` for remote hosts, allows `ws://`
    /// strictly on loopback (`localhost`, `127.0.0.1`, `::1`), and blocks userinfo,
    /// metadata/link-local/unspecified IPs.
    pub fn validate_ws_url(&self) -> Result<Url, LiveError> {
        let raw = self
            .url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.kind.default_ws_url());
        let url =
            Url::parse(raw).map_err(|_| LiveError::Backend("invalid WebSocket URL".into()))?;
        let scheme = url.scheme();
        if scheme != "wss" && scheme != "ws" {
            return Err(LiveError::Backend(format!("unsupported WebSocket scheme: {scheme}")));
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(LiveError::Backend("WebSocket URL must not contain credentials".into()));
        }
        if url.query().is_some() || url.fragment().is_some() {
            return Err(LiveError::Backend(
                "WebSocket URL must not contain query strings or fragments".into(),
            ));
        }
        let host =
            url.host().ok_or_else(|| LiveError::Backend("WebSocket URL missing host".into()))?;
        if is_blocked_host(&host) {
            return Err(LiveError::Backend(
                "WebSocket URL cannot target link-local or metadata host".into(),
            ));
        }
        if scheme == "ws" && !is_loopback_host(&host) {
            return Err(LiveError::Backend(
                "plaintext ws:// is only allowed for loopback hosts (localhost, 127.0.0.1, ::1)"
                    .into(),
            ));
        }
        Ok(url)
    }
}

fn is_loopback_host(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(d) => d.trim_end_matches('.').eq_ignore_ascii_case("localhost"),
        Host::Ipv4(ip) => ip.is_loopback(),
        Host::Ipv6(ip) => ip.is_loopback(),
    }
}

fn is_blocked_v4(ip: std::net::Ipv4Addr) -> bool {
    let oct = ip.octets();
    ip.is_link_local() || oct[0] == 0 || oct == [169, 254, 169, 254] || oct == [100, 100, 100, 200]
}

fn is_blocked_host(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(d) => {
            let low = d.trim_end_matches('.').to_ascii_lowercase();
            low == "metadata.google.internal" || low == "metadata.goog"
        }
        Host::Ipv4(ip) => is_blocked_v4(*ip),
        Host::Ipv6(ip) => {
            let segs = ip.segments();
            let compat = segs[0..6] == [0, 0, 0, 0, 0, 0]
                && is_blocked_v4(std::net::Ipv4Addr::new(
                    (segs[6] >> 8) as u8,
                    segs[6] as u8,
                    (segs[7] >> 8) as u8,
                    segs[7] as u8,
                ));
            let nat64 = segs[0..6] == [0x0064, 0xff9b, 0, 0, 0, 0]
                && is_blocked_v4(std::net::Ipv4Addr::new(
                    (segs[6] >> 8) as u8,
                    segs[6] as u8,
                    (segs[7] >> 8) as u8,
                    segs[7] as u8,
                ));
            ip.is_unspecified()
                || (segs[0] & 0xffc0) == 0xfe80
                || segs == [0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254]
                || ip.to_ipv4_mapped().is_some_and(is_blocked_v4)
                || compat
                || nat64
        }
    }
}

fn percent_encode_ascii(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            use std::fmt::Write;
            let _ = write!(&mut out, "%{b:02X}");
        }
    }
    out
}

pub fn scrub_live_secret(msg: &str, secret: Option<&str>) -> String {
    let mut out = msg.to_string();
    if let Some(sec) = secret
        && sec.len() >= 4
    {
        out = out.replace(sec, "[REDACTED]");
        let encoded = percent_encode_ascii(sec);
        if encoded != sec && encoded.len() >= 4 {
            out = out.replace(&encoded, "[REDACTED]");
            out = out.replace(&encoded.to_ascii_lowercase(), "[REDACTED]");
        }
    }
    for prefix in [
        "bearer ",
        "authorization:",
        "x-api-key:",
        "x-goog-api-key:",
        "access_token=",
        "api_key=",
        "token=",
        "key=",
    ] {
        let mut from = 0usize;
        while from < out.len() {
            let Some(rel) = out[from..].to_ascii_lowercase().find(prefix) else {
                break;
            };
            let mut start = from + rel + prefix.len();
            while let Some(ch) = out[start..].chars().next()
                && ch.is_whitespace()
            {
                start += ch.len_utf8();
            }
            let rest = &out[start..];
            let end_rel = rest
                .find(|c: char| {
                    c.is_whitespace() || matches!(c, '&' | '"' | '\'' | ',' | ';' | ')')
                })
                .unwrap_or(rest.len());
            if end_rel == 0 {
                let step = rest.chars().next().map_or(1, char::len_utf8);
                from = start + step;
                continue;
            }
            if &rest[..end_rel] == "[REDACTED]" {
                from = start + end_rel;
                continue;
            }
            out.replace_range(start..start + end_rel, "[REDACTED]");
            from = start + "[REDACTED]".len();
        }
    }
    out
}
