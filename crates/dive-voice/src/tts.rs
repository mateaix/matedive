use crate::stt::{
    SttSecret, build_audio_client, read_bounded, read_error_snippet, scrub_secret,
    validate_http_url,
};
use async_trait::async_trait;
use dive_protocol::Locale;
use parking_lot::Mutex;
use serde_json::json;
use std::process::Child;
use thiserror::Error;
use url::Url;

const MAX_TTS_CHARS: usize = 500;
const MAX_TTS_PCM_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum TtsError {
    #[error("TTS error: {0}")]
    Failed(String),
}

#[async_trait]
pub trait TtsProvider: Send + Sync {
    fn name(&self) -> &str;
    async fn synthesize(&self, text: &str, locale: Locale) -> Result<Vec<u8>, TtsError>;
}

/// Strips control chars, Unicode bidi/zero-width chars, and macOS `say(1)` inline
/// `[[...]]` speech directives, collapsing whitespace before capping length.
pub fn sanitize_tts_text(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_control()
                || matches!(
                    c,
                    '\u{200b}'..='\u{200f}'
                        | '\u{2028}'..='\u{202e}'
                        | '\u{2060}'..='\u{2069}'
                        | '\u{feff}'
                )
            {
                ' '
            } else {
                c
            }
        })
        .collect();
    let no_directives = cleaned.replace("[[", " ").replace("]]", " ");
    no_directives
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_TTS_CHARS)
        .collect()
}

/// Instant-interruptible local OS speech synthesizer.
/// On macOS uses `/usr/bin/say -- <text>` (preventing flag injection) and kills any
/// active child immediately on `stop()` or `Drop` (barge-in / kill-switch).
#[derive(Default)]
pub struct NativeTts {
    child: Mutex<Option<Child>>,
}

impl NativeTts {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_speaking(&self) -> bool {
        let mut slot = self.child.lock();
        if let Some(ch) = slot.as_mut() {
            match ch.try_wait() {
                Ok(None) => return true,
                _ => {
                    *slot = None;
                }
            }
        }
        false
    }

    pub fn speak(&self, raw: &str) -> Result<(), TtsError> {
        let text = sanitize_tts_text(raw);
        let mut slot = self.child.lock();
        if let Some(mut prev) = slot.take() {
            let _ = prev.kill();
            let _ = prev.wait();
        }
        if text.is_empty() {
            return Ok(());
        }
        #[cfg(target_os = "macos")]
        {
            let child = std::process::Command::new("/usr/bin/say")
                .arg("--")
                .arg(&text)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .map_err(|e| TtsError::Failed(format!("failed to invoke /usr/bin/say: {e}")))?;
            *slot = Some(child);
            Ok(())
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = text;
            Err(TtsError::Failed("native TTS unavailable on this platform".to_string()))
        }
    }

    pub fn stop(&self) {
        if let Some(mut child) = self.child.lock().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for NativeTts {
    fn drop(&mut self) {
        self.stop();
    }
}

/// OpenAI-compatible streaming/binary TTS adapter returning 24kHz PCM16 LE mono bytes.
pub struct OpenAITtsProvider {
    name: String,
    model: String,
    voice: String,
    endpoint: Url,
    api_key: Option<String>,
    client: reqwest::Client,
}

impl OpenAITtsProvider {
    pub fn new(
        base_url: Option<&str>,
        model: impl Into<String>,
        voice: impl Into<String>,
        api_key: Option<SttSecret>,
        timeout_secs: u64,
    ) -> Result<Self, TtsError> {
        let model = model.into().trim().to_string();
        if model.is_empty() {
            return Err(TtsError::Failed("TTS model name must not be empty".to_string()));
        }
        let base_raw = base_url
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("https://api.openai.com/v1");
        let base = validate_http_url(base_raw).map_err(TtsError::Failed)?;
        let endpoint = Url::parse(&format!("{}/audio/speech", base.as_str().trim_end_matches('/')))
            .map_err(|_| TtsError::Failed("invalid TTS endpoint URL".to_string()))?;
        let client = build_audio_client(&endpoint, timeout_secs).map_err(TtsError::Failed)?;
        let api_key = api_key.as_ref().filter(|k| !k.is_empty()).map(|k| k.expose().to_string());
        Ok(Self {
            name: format!("openai-tts:{model}"),
            model,
            voice: voice.into().trim().to_string(),
            endpoint,
            api_key,
            client,
        })
    }
}

#[async_trait]
impl TtsProvider for OpenAITtsProvider {
    fn name(&self) -> &str {
        &self.name
    }

    async fn synthesize(&self, text: &str, _locale: Locale) -> Result<Vec<u8>, TtsError> {
        let clean = sanitize_tts_text(text);
        if clean.is_empty() {
            return Ok(Vec::new());
        }
        let body = json!({
            "model": self.model,
            "input": clean,
            "voice": if self.voice.is_empty() { "alloy" } else { &self.voice },
            "response_format": "pcm"
        });
        let mut req = self.client.post(self.endpoint.clone()).json(&body);
        if let Some(key) = &self.api_key {
            req = req.bearer_auth(key);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| TtsError::Failed(scrub_secret(&e.to_string(), self.api_key.as_deref())))?;
        let status = resp.status();
        if status.is_redirection() {
            return Err(TtsError::Failed(format!("HTTP {} redirect blocked", status.as_u16())));
        }
        if !status.is_success() {
            let err = read_error_snippet(resp).await;
            let scrubbed: String =
                scrub_secret(&err, self.api_key.as_deref()).chars().take(240).collect();
            return Err(TtsError::Failed(format!("HTTP {}: {scrubbed}", status.as_u16())));
        }
        read_bounded(resp, MAX_TTS_PCM_BYTES)
            .await
            .map_err(|e| TtsError::Failed(scrub_secret(&e, self.api_key.as_deref())))
    }
}
