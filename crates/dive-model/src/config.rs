use crate::anthropic::AnthropicProvider;
use crate::gemini::GeminiProvider;
use crate::openai::OpenAIProvider;
use crate::{Provider, ProviderError};
use dive_protocol::CoordinateSpace;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;
use url::{Host, Url};

/// Opaque wrapper for API keys that never exposes plaintext via `Debug` or `Display`
/// and intentionally does not derive `Serialize`.
#[derive(Clone, PartialEq, Eq)]
pub struct RedactedSecret(String);

impl RedactedSecret {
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

impl fmt::Debug for RedactedSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl fmt::Display for RedactedSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProviderKind {
    Openai,
    OpenaiCompat,
    Anthropic,
    Gemini,
    Cli,
}

impl ProviderKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Openai => "openai",
            Self::OpenaiCompat => "openai-compat",
            Self::Anthropic => "anthropic",
            Self::Gemini => "gemini",
            Self::Cli => "cli",
        }
    }

    pub fn default_base_url(&self) -> &'static str {
        match self {
            Self::Openai => "https://api.openai.com/v1",
            Self::OpenaiCompat => "http://127.0.0.1:11434/v1",
            Self::Anthropic => "https://api.anthropic.com",
            Self::Gemini => "https://generativelanguage.googleapis.com",
            Self::Cli => "cli://codex",
        }
    }

    pub fn default_coordinate_space(&self) -> CoordinateSpace {
        match self {
            Self::Gemini => CoordinateSpace::Norm1000,
            Self::Openai | Self::OpenaiCompat | Self::Anthropic | Self::Cli => {
                CoordinateSpace::Pixel
            }
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "openai" => Some(Self::Openai),
            "openai-compat" | "openai_compat" | "ollama" | "lmstudio" | "vllm" | "local" => {
                Some(Self::OpenaiCompat)
            }
            "anthropic" | "claude" => Some(Self::Anthropic),
            "gemini" | "google" => Some(Self::Gemini),
            "cli" | "codex" | "codex-cli" | "claude-code" | "claude-cli" | "gemini-cli" => {
                Some(Self::Cli)
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TuningProfile {
    Fast,
    #[default]
    Balanced,
    Detailed,
}

impl TuningProfile {
    pub fn default_vision_max_edge(&self) -> u32 {
        match self {
            Self::Fast => 1024,
            Self::Balanced => 1280,
            Self::Detailed => 1568,
        }
    }

    pub fn default_timeout_secs(&self) -> u64 {
        match self {
            Self::Fast => 45,
            Self::Balanced => 90,
            Self::Detailed => 150,
        }
    }

    pub fn reasoning_effort(&self) -> &'static str {
        match self {
            Self::Fast | Self::Balanced => "low",
            Self::Detailed => "high",
        }
    }

    pub fn thinking_enabled(&self) -> bool {
        matches!(self, Self::Detailed)
    }
}

#[derive(Debug, Clone)]
pub struct ProviderConfig {
    pub kind: ProviderKind,
    pub model: String,
    pub base_url: Option<String>,
    pub api_key: Option<RedactedSecret>,
    pub timeout_secs: u64,
    pub coordinate_space: Option<CoordinateSpace>,
    pub tuning: TuningProfile,
    pub vision_max_edge: Option<u32>,
    pub prompt_caching: bool,
}

impl ProviderConfig {
    pub fn new(kind: ProviderKind, model: impl Into<String>) -> Self {
        Self {
            kind,
            model: model.into(),
            base_url: None,
            api_key: None,
            timeout_secs: 90,
            coordinate_space: None,
            tuning: TuningProfile::default(),
            vision_max_edge: None,
            prompt_caching: true,
        }
    }

    pub fn effective_vision_max_edge(&self) -> u32 {
        self.vision_max_edge
            .unwrap_or_else(|| self.tuning.default_vision_max_edge())
            .clamp(512, 2048)
    }

    pub fn effective_base_url(&self) -> &str {
        self.base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.kind.default_base_url())
    }

    pub fn effective_coordinate_space(&self) -> CoordinateSpace {
        self.coordinate_space.unwrap_or_else(|| self.kind.default_coordinate_space())
    }

    pub fn effective_timeout_secs(&self) -> u64 {
        self.timeout_secs.clamp(5, 300)
    }

    /// Validates that the configured base URL uses HTTPS for remote hosts, allows HTTP
    /// strictly on loopback hosts (`localhost`, `127.0.0.1`, `::1`), rejects userinfo,
    /// non-HTTP(S) schemes, and link-local / cloud metadata addresses (`169.254.0.0/16`).
    pub fn validate_url(&self) -> Result<Url, ProviderError> {
        let raw = self.effective_base_url();
        if self.kind == ProviderKind::Cli {
            let tool = crate::cli::CliTool::parse_uri(raw)?;
            return Url::parse(tool.uri())
                .map_err(|_| ProviderError::Fatal("invalid CLI provider URI".to_string()));
        }
        let url = Url::parse(raw)
            .map_err(|_| ProviderError::Fatal("invalid provider base URL".to_string()))?;
        let scheme = url.scheme();
        if scheme != "https" && scheme != "http" {
            return Err(ProviderError::Fatal(format!("unsupported URL scheme: {scheme}")));
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(ProviderError::Fatal(
                "provider base URL must not contain credentials".to_string(),
            ));
        }
        if url.query().is_some() || url.fragment().is_some() {
            return Err(ProviderError::Fatal(
                "provider base URL must not contain query strings or fragments".to_string(),
            ));
        }
        let host =
            url.host().ok_or_else(|| ProviderError::Fatal("provider URL missing host".into()))?;
        if is_metadata_or_link_local(&host) {
            return Err(ProviderError::Fatal(
                "provider URL cannot target link-local or metadata host".to_string(),
            ));
        }
        if scheme == "http" && !is_loopback_host(&host) {
            return Err(ProviderError::Fatal(
                "plaintext http:// is only allowed for loopback hosts (localhost, 127.0.0.1, ::1)"
                    .to_string(),
            ));
        }
        Ok(url)
    }

    /// Loads an optional `ProviderConfig` from `MATEDIVE_*` environment variables.
    pub fn from_env() -> Option<Self> {
        let kind_raw = std::env::var("MATEDIVE_PROVIDER").ok()?;
        let kind = ProviderKind::parse(&kind_raw)?;
        let model = std::env::var("MATEDIVE_MODEL").ok()?;
        if model.trim().is_empty() {
            return None;
        }
        let base_url = std::env::var("MATEDIVE_BASE_URL").ok().filter(|s| !s.trim().is_empty());
        let api_key = std::env::var("MATEDIVE_API_KEY")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(RedactedSecret::new);
        Some(Self {
            kind,
            model: model.trim().to_string(),
            base_url,
            api_key,
            timeout_secs: 90,
            coordinate_space: None,
            tuning: TuningProfile::default(),
            vision_max_edge: None,
            prompt_caching: true,
        })
    }
}

pub fn is_loopback_host(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(d) => d.trim_end_matches('.').eq_ignore_ascii_case("localhost"),
        Host::Ipv4(ip) => ip.is_loopback(),
        Host::Ipv6(ip) => ip.is_loopback(),
    }
}

fn is_blocked_v4(ip: std::net::Ipv4Addr) -> bool {
    let oct = ip.octets();
    ip.is_link_local()
        || ip.is_unspecified()
        || oct == [169, 254, 169, 254]
        || oct == [100, 100, 100, 200] // Alibaba Cloud IMDS
}

pub fn is_metadata_or_link_local(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(d) => {
            let low = d.trim_end_matches('.').to_ascii_lowercase();
            low == "metadata.google.internal" || low == "metadata.goog"
        }
        Host::Ipv4(ip) => is_blocked_v4(*ip),
        Host::Ipv6(ip) => {
            let segs = ip.segments();
            if ip.is_unspecified() {
                return true;
            }
            // fe80::/10 link-local or AWS IPv6 IMDS fd00:ec2::254
            let is_ll = (segs[0] & 0xffc0) == 0xfe80;
            let is_aws_imds = segs == [0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254];
            let mapped = ip.to_ipv4_mapped().is_some_and(is_blocked_v4);
            // IPv4-compatible (::a.b.c.d)
            let compat = segs[0..6] == [0, 0, 0, 0, 0, 0]
                && is_blocked_v4(std::net::Ipv4Addr::new(
                    (segs[6] >> 8) as u8,
                    segs[6] as u8,
                    (segs[7] >> 8) as u8,
                    segs[7] as u8,
                ));
            // NAT64 well-known prefix (64:ff9b::a.b.c.d)
            let nat64 = segs[0..6] == [0x0064, 0xff9b, 0, 0, 0, 0]
                && is_blocked_v4(std::net::Ipv4Addr::new(
                    (segs[6] >> 8) as u8,
                    segs[6] as u8,
                    (segs[7] >> 8) as u8,
                    segs[7] as u8,
                ));
            is_ll || is_aws_imds || mapped || compat || nat64
        }
    }
}

pub fn is_loopback_url(url: &Url) -> bool {
    url.host().as_ref().is_some_and(is_loopback_host)
}

pub fn is_valid_ip_literal(s: &str) -> bool {
    s.parse::<IpAddr>().is_ok()
}

/// Builds a hardened `reqwest::Client` that disables HTTP redirects (prevents SSRF
/// and cross-origin exfiltration of `x-api-key` / `x-goog-api-key` headers) and
/// bypasses proxies for loopback hosts so local Ollama / LM Studio servers work cleanly.
pub fn build_http_client(url: &Url, timeout_secs: u64) -> Result<reqwest::Client, ProviderError> {
    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .tcp_nodelay(true)
        .pool_idle_timeout(Duration::from_secs(90))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(timeout_secs.clamp(5, 300)));
    if is_loopback_url(url) {
        builder = builder.no_proxy();
    }
    builder.build().map_err(|e| ProviderError::Fatal(format!("failed to build HTTP client: {e}")))
}

/// Reads at most `limit` bytes from a `reqwest::Response` stream to prevent OOM DoS.
pub async fn read_bounded_bytes(
    mut resp: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, ProviderError> {
    let mut buf = Vec::new();
    while let Some(chunk) =
        resp.chunk().await.map_err(|e| ProviderError::Transient(format!("body read error: {e}")))?
    {
        if buf.len().saturating_add(chunk.len()) > limit {
            return Err(ProviderError::Fatal("HTTP response body exceeded safety limit".into()));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

/// Reads a bounded UTF-8 error snippet (capped at 16 KiB) without buffering giant bodies.
pub async fn read_error_snippet(mut resp: reqwest::Response) -> String {
    const MAX_ERR_BYTES: usize = 16 * 1024;
    let mut buf = Vec::new();
    while buf.len() < MAX_ERR_BYTES {
        match resp.chunk().await {
            Ok(Some(chunk)) => {
                let take = chunk.len().min(MAX_ERR_BYTES - buf.len());
                buf.extend_from_slice(&chunk[..take]);
                if take < chunk.len() {
                    break;
                }
            }
            _ => break,
        }
    }
    String::from_utf8_lossy(&buf).to_string()
}

fn percent_encode_ascii(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Removes literal and URL-encoded occurrences of `secret`, and case-insensitively
/// redacts common auth headers and query tokens without stopping at prior `[REDACTED]` values.
pub fn scrub_secret(msg: &str, secret: Option<&str>) -> String {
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
    let prefixes = [
        "authorization:",
        "x-api-key:",
        "x-goog-api-key:",
        "bearer ",
        "access_token=",
        "api_key=",
        "key=",
    ];
    for prefix in prefixes {
        let mut search_from = 0usize;
        while search_from < out.len() {
            let Some(rel_idx) = out[search_from..].to_ascii_lowercase().find(prefix) else {
                break;
            };
            let idx = search_from + rel_idx;
            let mut start = idx + prefix.len();
            while start < out.len() && matches!(out.as_bytes()[start], b' ' | b'\t') {
                start += 1;
            }
            if prefix == "authorization:"
                && out[start..].to_ascii_lowercase().starts_with("bearer ")
            {
                start += "bearer ".len();
                while start < out.len() && matches!(out.as_bytes()[start], b' ' | b'\t') {
                    start += 1;
                }
            }
            let rest = &out[start..];
            let end_rel = rest
                .find(|c: char| {
                    c.is_whitespace() || matches!(c, '&' | '"' | '\'' | ',' | ';' | ')')
                })
                .unwrap_or(rest.len());
            if end_rel == 0 {
                search_from = start.saturating_add(1);
                continue;
            }
            if &rest[..end_rel] == "[REDACTED]" {
                search_from = start + end_rel;
                continue;
            }
            out.replace_range(start..start + end_rel, "[REDACTED]");
            search_from = start + "[REDACTED]".len();
        }
    }
    out
}

/// Maps HTTP status codes to retryable `Transient` vs non-retryable `Fatal` errors.
pub fn classify_http_error(
    status: reqwest::StatusCode,
    body: &str,
    secret: Option<&str>,
) -> ProviderError {
    if status.is_redirection() {
        return ProviderError::Fatal(format!("HTTP {} redirect blocked", status.as_u16()));
    }
    let snippet: String = scrub_secret(body, secret).chars().take(240).collect();
    let msg = if snippet.is_empty() {
        format!("HTTP {}", status.as_u16())
    } else {
        format!("HTTP {}: {snippet}", status.as_u16())
    };
    if status.as_u16() == 408 || status.as_u16() == 429 || status.is_server_error() {
        ProviderError::Transient(msg)
    } else {
        ProviderError::Fatal(msg)
    }
}

pub fn build_provider(cfg: ProviderConfig) -> Result<Arc<dyn Provider>, ProviderError> {
    if cfg.model.trim().is_empty() {
        return Err(ProviderError::Fatal("provider model name must not be empty".to_string()));
    }
    match cfg.kind {
        ProviderKind::Openai | ProviderKind::OpenaiCompat => {
            Ok(Arc::new(OpenAIProvider::new(cfg)?))
        }
        ProviderKind::Anthropic => Ok(Arc::new(AnthropicProvider::new(cfg)?)),
        ProviderKind::Gemini => Ok(Arc::new(GeminiProvider::new(cfg)?)),
        ProviderKind::Cli => Ok(Arc::new(crate::cli::CliProvider::new(cfg)?)),
    }
}
