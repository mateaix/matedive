use crate::audio::encode_wav_pcm16;
use crate::{SttError, SttProvider, clean_transcript};
use async_trait::async_trait;
use reqwest::multipart::{Form, Part};
use serde_json::Value;
use std::fmt;
use std::time::Duration;
use url::{Host, Url};

pub const MAX_STT_SECS: f64 = 60.0;
const MAX_STT_JSON_BYTES: usize = 256 * 1024;
const MAX_ERR_BYTES: usize = 16 * 1024;

/// Opaque secret wrapper for STT/TTS API keys; never prints plaintext and cannot be serialized.
#[derive(Clone, PartialEq, Eq)]
pub struct SttSecret(String);

impl SttSecret {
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

impl fmt::Debug for SttSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl fmt::Display for SttSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

#[derive(Debug, Clone)]
pub struct OpenAISttConfig {
    pub base_url: Option<String>,
    pub model: String,
    pub api_key: Option<SttSecret>,
    pub language: Option<String>,
    pub timeout_secs: u64,
}

impl OpenAISttConfig {
    pub fn effective_base_url(&self) -> &str {
        self.base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("https://api.openai.com/v1")
    }

    pub fn from_env() -> Option<Self> {
        let model = std::env::var("MATEDIVE_STT_MODEL").ok().filter(|s| !s.trim().is_empty())?;
        let base_url = std::env::var("MATEDIVE_STT_URL").ok().filter(|s| !s.trim().is_empty());
        let api_key = std::env::var("MATEDIVE_STT_API_KEY")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(SttSecret::new);
        Some(Self {
            base_url,
            model: model.trim().to_string(),
            api_key,
            language: None,
            timeout_secs: 60,
        })
    }
}

pub(crate) fn is_loopback_host(host: &Host<&str>) -> bool {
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

pub(crate) fn validate_http_url(raw: &str) -> Result<Url, String> {
    let url = Url::parse(raw.trim()).map_err(|_| "invalid audio endpoint URL".to_string())?;
    let scheme = url.scheme();
    if scheme != "https" && scheme != "http" {
        return Err(format!("unsupported URL scheme: {scheme}"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("audio endpoint URL must not contain credentials".to_string());
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err("audio endpoint URL must not contain query or fragment".to_string());
    }
    let host = url.host().ok_or_else(|| "audio endpoint URL missing host".to_string())?;
    let blocked = match &host {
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
    };
    if blocked {
        return Err("audio endpoint URL cannot target link-local or metadata host".to_string());
    }
    if scheme == "http" && !is_loopback_host(&host) {
        return Err("plaintext http:// is only allowed for loopback hosts".to_string());
    }
    Ok(url)
}

pub(crate) fn build_audio_client(url: &Url, timeout_secs: u64) -> Result<reqwest::Client, String> {
    let mut b = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(timeout_secs.clamp(5, 180)));
    if url.host().as_ref().is_some_and(is_loopback_host) {
        b = b.no_proxy();
    }
    b.build().map_err(|e| format!("failed to build HTTP client: {e}"))
}

pub(crate) fn scrub_secret(msg: &str, secret: Option<&str>) -> String {
    let mut out = msg.to_string();
    if let Some(sec) = secret
        && sec.len() >= 4
    {
        out = out.replace(sec, "[REDACTED]");
    }
    for prefix in [
        "bearer ",
        "authorization:",
        "x-api-key:",
        "x-goog-api-key:",
        "access_token=",
        "api_key=",
        "key=",
    ] {
        let mut from = 0usize;
        while from < out.len() {
            let Some(rel) = out[from..].to_ascii_lowercase().find(prefix) else {
                break;
            };
            let mut start = from + rel + prefix.len();
            while start < out.len() && matches!(out.as_bytes()[start], b' ' | b'\t') {
                start += 1;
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

pub(crate) async fn read_bounded(
    mut resp: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
        if buf.len().saturating_add(chunk.len()) > limit {
            return Err("response body exceeded safety limit".to_string());
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

pub(crate) async fn read_error_snippet(mut resp: reqwest::Response) -> String {
    let mut buf = Vec::new();
    while buf.len() < MAX_ERR_BYTES {
        match resp.chunk().await {
            Ok(Some(c)) => {
                let take = c.len().min(MAX_ERR_BYTES - buf.len());
                buf.extend_from_slice(&c[..take]);
                if take < c.len() {
                    break;
                }
            }
            _ => break,
        }
    }
    String::from_utf8_lossy(&buf).to_string()
}

/// OpenAI-compatible multipart STT adapter (`/audio/transcriptions`), compatible with
/// OpenAI Whisper, local whisper.cpp server, Faster-Whisper, and Speaches.
pub struct OpenAISttProvider {
    name: String,
    model: String,
    endpoint: Url,
    api_key: Option<String>,
    language: Option<String>,
    is_local: bool,
    client: reqwest::Client,
}

impl OpenAISttProvider {
    pub fn new(cfg: OpenAISttConfig) -> Result<Self, SttError> {
        let model = cfg.model.trim().to_string();
        if model.is_empty() {
            return Err(SttError::Failed("STT model name must not be empty".to_string()));
        }
        let base = validate_http_url(cfg.effective_base_url()).map_err(SttError::Failed)?;
        let is_local = base.host().as_ref().is_some_and(is_loopback_host);
        let endpoint =
            Url::parse(&format!("{}/audio/transcriptions", base.as_str().trim_end_matches('/')))
                .map_err(|_| SttError::Failed("invalid STT endpoint URL".to_string()))?;
        let client = build_audio_client(&endpoint, cfg.timeout_secs).map_err(SttError::Failed)?;
        let api_key =
            cfg.api_key.as_ref().filter(|k| !k.is_empty()).map(|k| k.expose().to_string());
        Ok(Self {
            name: format!("openai-stt:{model}"),
            model,
            endpoint,
            api_key,
            language: cfg.language,
            is_local,
            client,
        })
    }
}

#[async_trait]
impl SttProvider for OpenAISttProvider {
    fn name(&self) -> &str {
        &self.name
    }

    fn is_local(&self) -> bool {
        self.is_local
    }

    async fn transcribe(&self, pcm16_le: &[u8], sample_rate: u32) -> Result<String, SttError> {
        self.transcribe_with_language(pcm16_le, sample_rate, None).await
    }

    async fn transcribe_with_language(
        &self,
        pcm16_le: &[u8],
        sample_rate: u32,
        language: Option<&str>,
    ) -> Result<String, SttError> {
        if sample_rate == 0 {
            return Err(SttError::Failed("invalid sample rate 0".to_string()));
        }
        let secs = (pcm16_le.len() / 2) as f64 / sample_rate as f64;
        if secs > MAX_STT_SECS {
            return Err(SttError::AudioTooLong(secs));
        }
        if pcm16_le.len() < 2 {
            return Ok(String::new());
        }

        let wav = encode_wav_pcm16(pcm16_le, sample_rate);
        let file_part = Part::bytes(wav)
            .file_name("speech.wav")
            .mime_str("audio/wav")
            .map_err(|_| SttError::Failed("invalid audio MIME type".to_string()))?;
        let mut form = Form::new().text("model", self.model.clone()).part("file", file_part);
        let self_lang = self.language.as_deref().map(str::trim).filter(|s| !s.is_empty());
        let hint_lang = language.map(str::trim).filter(|s| !s.is_empty());
        if let Some(lang) = self_lang.or(hint_lang) {
            form = form.text("language", lang.to_string());
        }

        let mut req = self.client.post(self.endpoint.clone()).multipart(form);
        if let Some(key) = &self.api_key {
            req = req.bearer_auth(key);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| SttError::Failed(scrub_secret(&e.to_string(), self.api_key.as_deref())))?;
        let status = resp.status();
        if status.is_redirection() {
            return Err(SttError::Failed(format!("HTTP {} redirect blocked", status.as_u16())));
        }
        if !status.is_success() {
            let body = read_error_snippet(resp).await;
            let scrubbed: String =
                scrub_secret(&body, self.api_key.as_deref()).chars().take(240).collect();
            return Err(SttError::Failed(format!("HTTP {}: {scrubbed}", status.as_u16())));
        }
        let bytes = read_bounded(resp, MAX_STT_JSON_BYTES)
            .await
            .map_err(|e| SttError::Failed(scrub_secret(&e, self.api_key.as_deref())))?;
        let v: Value = serde_json::from_slice(&bytes)
            .map_err(|_| SttError::Failed("invalid JSON from STT endpoint".to_string()))?;
        let text = v.get("text").and_then(Value::as_str).unwrap_or("");
        Ok(clean_transcript(text))
    }
}
