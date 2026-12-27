//! Model-agnostic `Provider` and `Decider` async traits, real streaming HTTP/SSE
//! adapters (`OpenAIProvider`, `AnthropicProvider`, `GeminiProvider`), `StructuredDecider`,
//! `FallbackDecider`, `StreamGuard` chunk deduplication, `LocalDecider`, and offline fakes.

pub mod anthropic;
pub mod catalog;
pub mod cli;
pub mod config;
pub mod decider;
pub mod gemini;
pub mod openai;
pub mod sse;

pub use anthropic::AnthropicProvider;
pub use catalog::{
    EnvPresetHint, LocalEngineDiscovery, ModelDescriptor, ModelRoutes, PROVIDER_PRESETS,
    PresetRegion, ProbeResult, ProbeStage, ProbeStatus, ProviderPreset, ProviderProfile, RoleRoute,
    SecretSource, classify_model, default_env_var_for_profile, detect_env_presets,
    discover_local_engines, explicit_env_var_for_profile, filter_models_for_brain, find_preset,
    is_loopback_base_url, matches_trusted_origin, probe_provider, validate_credential_name,
    validate_env_var_name, validate_profile_id,
};
pub use cli::{
    CliProvider, CliTool, CliToolDiscovery, cancel_codex_app_servers, discover_local_clis,
    shutdown_codex_app_servers,
};
pub use config::{
    ProviderConfig, ProviderKind, RedactedSecret, TuningProfile, build_provider, scrub_secret,
};
pub use decider::{FallbackDecider, StructuredDecider};
pub use gemini::GeminiProvider;
pub use openai::OpenAIProvider;
pub use sse::{SseEvent, SseParser};

use async_trait::async_trait;
use dive_capture::Frame;
use dive_protocol::CoordinateSpace;
use dive_safety::risk_score;
use futures_util::Stream;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::pin::Pin;
use thiserror::Error;

pub const MAX_PENDING_CHUNKS: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: String,
}

#[derive(Debug, Clone)]
pub struct StreamRequest {
    pub messages: Vec<Message>,
    pub images: Vec<Frame>,
    pub max_tokens: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamChunk {
    Plain(String),
    Positioned { text: String, offset: usize, attempt: u32 },
    Done { truncated: bool },
}

#[derive(Debug, Error)]
pub enum ProviderError {
    #[error("transient provider error: {0}")]
    Transient(String),
    #[error("provider error: {0}")]
    Fatal(String),
}

pub type ProviderStream = Pin<Box<dyn Stream<Item = Result<StreamChunk, ProviderError>> + Send>>;

#[async_trait]
pub trait Provider: Send + Sync {
    fn name(&self) -> &str;
    fn coordinate_space(&self) -> CoordinateSpace {
        CoordinateSpace::Pixel
    }
    /// Returns the HTTP(S) endpoint URL when this provider performs network egress.
    fn endpoint_url(&self) -> Option<&str> {
        None
    }
    /// True only for zero-network in-process providers (`FakeProvider`).
    fn is_offline(&self) -> bool {
        false
    }
    /// Optional maximum long-edge pixels for screenshot frames sent to this provider.
    fn vision_max_edge(&self) -> Option<u32> {
        None
    }
    /// Optional background pre-warm hook (e.g. starting a persistent `codex app-server`).
    async fn warm(&self) {}
    async fn stream(&self, req: StreamRequest) -> Result<ProviderStream, ProviderError>;
}

/// Deduplicates, reorders out-of-order chunks, and detects diverging retries.
#[derive(Debug, Default)]
pub struct StreamGuard {
    attempt: u32,
    emitted: String,
    pending: BTreeMap<usize, String>,
    pub diverged: bool,
    pub truncated: bool,
}

impl StreamGuard {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, chunk: StreamChunk) -> Option<String> {
        if self.diverged {
            return None;
        }
        match chunk {
            StreamChunk::Plain(t) => {
                self.emitted.push_str(&t);
                Some(t)
            }
            StreamChunk::Positioned { text, offset, attempt } => {
                if attempt > self.attempt {
                    self.attempt = attempt;
                    self.pending.clear();
                    if offset == 0 {
                        let overlap = self.emitted.len().min(text.len());
                        if !self.emitted.as_bytes().starts_with(&text.as_bytes()[..overlap]) {
                            self.diverged = true;
                            return None;
                        }
                        if text.len() > self.emitted.len() {
                            if !text.is_char_boundary(self.emitted.len()) {
                                self.diverged = true;
                                return None;
                            }
                            let fresh = text[self.emitted.len()..].to_string();
                            self.emitted.push_str(&fresh);
                            return Some(fresh);
                        }
                        return None;
                    }
                } else if attempt < self.attempt {
                    return None;
                }

                if offset < self.emitted.len() {
                    return None;
                }
                if offset > self.emitted.len() {
                    if self.pending.len() >= MAX_PENDING_CHUNKS {
                        self.diverged = true;
                        return None;
                    }
                    self.pending.insert(offset, text);
                    return None;
                }

                let mut out = text;
                self.emitted.push_str(&out);
                while let Some(next_chunk) = self.pending.remove(&self.emitted.len()) {
                    self.emitted.push_str(&next_chunk);
                    out.push_str(&next_chunk);
                }
                Some(out)
            }
            StreamChunk::Done { truncated } => {
                self.truncated = truncated;
                None
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuestionKind {
    Predicate,
    Choice { options: Vec<String> },
    Score { levels: u8 },
}

#[derive(Debug, Clone)]
pub struct Question {
    pub name: String,
    pub kind: QuestionKind,
    pub instructions: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AnswerValue {
    Predicate(f64),
    Choice { choice: String, confidence: f64 },
    Score(f64),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub name: String,
    pub value: AnswerValue,
    pub backend: String,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum DeciderError {
    /// Transient unavailability: safety gate may fall back to `LocalDecider`.
    #[error("decider unavailable: {0}")]
    Unavailable(String),
    /// Malformed response: safety gate MUST fail closed (ask user).
    #[error("malformed decider output: {0}")]
    Malformed(String),
}

#[async_trait]
pub trait Decider: Send + Sync {
    fn name(&self) -> &str;
    fn text_only(&self) -> bool {
        false
    }
    fn endpoint_url(&self) -> Option<&str> {
        None
    }
    fn is_offline(&self) -> bool {
        false
    }
    async fn decide(
        &self,
        questions: &[Question],
        text: &str,
        images: &[Frame],
    ) -> Result<Vec<Answer>, DeciderError>;
}

/// Computes local heuristic action risk while avoiding false positives on benign
/// `open http(s)://...` search/article URLs whose query strings may contain everyday
/// words like "post", "send", or "发布". Still scores the URL host and path so
/// financial/destructive endpoints (e.g. `/transfer`, `/delete-account`, `/checkout`)
/// continue to escalate.
fn local_action_risk(text: &str) -> f64 {
    let trimmed = text.trim();
    if let Some((verb, rest)) = trimmed.split_once(char::is_whitespace)
        && verb.eq_ignore_ascii_case("open")
        && let Ok(parsed) = url::Url::parse(rest.trim())
        && matches!(parsed.scheme(), "http" | "https")
    {
        let host_and_path = format!("{} {}", parsed.host_str().unwrap_or(""), parsed.path());
        let path_risk = risk_score(&host_and_path);
        if path_risk >= 0.6 {
            return path_risk;
        }
        return 0.15;
    }
    risk_score(trimmed)
}

/// Zero-latency offline heuristic decider using `dive_safety::risk_score`.
pub struct LocalDecider;

#[async_trait]
impl Decider for LocalDecider {
    fn name(&self) -> &str {
        "local"
    }

    fn text_only(&self) -> bool {
        true
    }

    fn is_offline(&self) -> bool {
        true
    }

    async fn decide(
        &self,
        questions: &[Question],
        text: &str,
        _images: &[Frame],
    ) -> Result<Vec<Answer>, DeciderError> {
        let mut answers = Vec::with_capacity(questions.len());
        for q in questions {
            let value = match &q.kind {
                QuestionKind::Predicate => AnswerValue::Predicate(0.5),
                QuestionKind::Score { .. } => AnswerValue::Score(local_action_risk(text)),
                QuestionKind::Choice { options } => {
                    let choice = options.first().cloned().unwrap_or_default();
                    AnswerValue::Choice { choice, confidence: 0.25 }
                }
            };
            answers.push(Answer { name: q.name.clone(), value, backend: "local".to_string() });
        }
        Ok(answers)
    }
}

/// Scripted offline provider for deterministic harness testing and smoke runs.
pub struct FakeProvider {
    name: String,
    turns: Mutex<Vec<String>>,
    index: Mutex<usize>,
}

impl FakeProvider {
    pub fn scripted(turns: Vec<String>) -> Self {
        Self { name: "fake:scripted".to_string(), turns: Mutex::new(turns), index: Mutex::new(0) }
    }
}

#[async_trait]
impl Provider for FakeProvider {
    fn name(&self) -> &str {
        &self.name
    }

    fn is_offline(&self) -> bool {
        true
    }

    async fn stream(&self, _req: StreamRequest) -> Result<ProviderStream, ProviderError> {
        let text = {
            let turns = self.turns.lock();
            let mut idx = self.index.lock();
            let out = turns.get(*idx).cloned().unwrap_or_else(|| "done \"complete\"\n".to_string());
            *idx += 1;
            out
        };
        let chunks: Vec<Result<StreamChunk, ProviderError>> =
            vec![Ok(StreamChunk::Plain(text)), Ok(StreamChunk::Done { truncated: false })];
        Ok(Box::pin(futures_util::stream::iter(chunks)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::StreamExt;
    use std::sync::Arc;
    use std::time::Instant;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn sample_frame() -> Frame {
        Frame {
            seq: 1,
            width: 100,
            height: 80,
            captured_at: Instant::now(),
            display: None,
            changed: true,
            changed_rect: None,
            jpeg: bytes::Bytes::from_static(&[0xff, 0xd8, 0xff, 0xd9]),
        }
    }

    async fn spawn_mock_http(
        status: &'static str,
        content_type: &'static str,
        chunks: Vec<Vec<u8>>,
    ) -> (String, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut req_buf = Vec::new();
            let mut tmp = [0u8; 4096];
            let mut expected_len = 0usize;
            let mut header_end = None;
            loop {
                let n = sock.read(&mut tmp).await.unwrap();
                if n == 0 {
                    break;
                }
                req_buf.extend_from_slice(&tmp[..n]);
                if header_end.is_none()
                    && let Some(pos) = req_buf.windows(4).position(|w| w == b"\r\n\r\n")
                {
                    header_end = Some(pos + 4);
                    let hdr = String::from_utf8_lossy(&req_buf[..pos]);
                    for line in hdr.lines() {
                        if let Some(v) = line
                            .to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .and_then(|s| s.trim().parse::<usize>().ok())
                        {
                            expected_len = v;
                        }
                    }
                }
                if let Some(hend) = header_end
                    && req_buf.len() >= hend + expected_len
                {
                    break;
                }
            }
            let header = format!(
                "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
            );
            sock.write_all(header.as_bytes()).await.unwrap();
            for chunk in chunks {
                let prefix = format!("{:x}\r\n", chunk.len());
                sock.write_all(prefix.as_bytes()).await.unwrap();
                sock.write_all(&chunk).await.unwrap();
                sock.write_all(b"\r\n").await.unwrap();
                sock.flush().await.unwrap();
            }
            sock.write_all(b"0\r\n\r\n").await.unwrap();
            sock.flush().await.unwrap();
            String::from_utf8_lossy(&req_buf).to_string()
        });
        (format!("http://{addr}"), handle)
    }

    #[test]
    fn stream_guard_reorders_and_halts_on_divergence() {
        let mut g = StreamGuard::new();
        assert!(
            g.push(StreamChunk::Positioned { text: "world".into(), offset: 6, attempt: 0 })
                .is_none()
        );
        let out = g.push(StreamChunk::Positioned { text: "hello ".into(), offset: 0, attempt: 0 });
        assert_eq!(out.as_deref(), Some("hello world"));

        // Diverging retry halts stream
        let _ = g.push(StreamChunk::Positioned { text: "WRONG".into(), offset: 0, attempt: 1 });
        assert!(g.diverged);

        // UTF-8 multibyte retry divergence never panics
        let mut g2 = StreamGuard::new();
        let _ =
            g2.push(StreamChunk::Positioned {
                text: "say \"你好\"".into(), offset: 0, attempt: 0
            });
        let _ =
            g2.push(StreamChunk::Positioned { text: "say \"你a".into(), offset: 0, attempt: 1 });
        assert!(g2.diverged);
    }

    #[test]
    fn url_validation_and_secret_redaction_work() {
        let mut cfg = ProviderConfig::new(ProviderKind::Openai, "gpt-5");
        cfg.base_url = Some("http://evil.example.com/v1".into());
        assert!(cfg.validate_url().is_err());

        cfg.base_url = Some("http://169.254.169.254/latest".into());
        assert!(cfg.validate_url().is_err());

        cfg.base_url = Some("https://user:pass@api.openai.com/v1".into());
        assert!(cfg.validate_url().is_err());

        cfg.base_url = Some("file:///etc/passwd".into());
        assert!(cfg.validate_url().is_err());

        cfg.base_url = Some("http://127.0.0.1:11434/v1".into());
        assert!(cfg.validate_url().is_ok());

        cfg.base_url = Some("http://localhost:1234/v1".into());
        assert!(cfg.validate_url().is_ok());

        let sec = RedactedSecret::new("sk-super-secret-12345");
        assert_eq!(format!("{sec:?}"), "[REDACTED]");
        assert_eq!(format!("{sec}"), "[REDACTED]");
        let scrubbed = scrub_secret(
            "auth failed for sk-super-secret-12345 Bearer tok-xyz",
            Some(sec.expose()),
        );
        assert!(!scrubbed.contains("sk-super-secret-12345"));
        assert!(!scrubbed.contains("tok-xyz"));
    }

    #[test]
    fn sse_parser_handles_split_utf8_and_overflow() {
        let mut p = SseParser::new();
        let raw = ": keepalive\r\ndata: 你\r\ndata: 好\r\n\r\n".as_bytes();
        let mid = 19; // split mid-UTF-8 char
        assert!(p.feed(&raw[..mid]).unwrap().is_empty());
        let evs = p.feed(&raw[mid..]).unwrap();
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].data, "你\n好");

        let mut p2 = SseParser::new();
        let big = vec![b'a'; sse::MAX_SSE_BUFFER + 1];
        assert!(p2.feed(&big).is_err());
    }

    #[tokio::test]
    async fn openai_provider_streams_fragmented_sse_and_sends_image() {
        let s1 =
            "data: {\"choices\":[{\"delta\":{\"content\":\"click \"}}]}\n\n".as_bytes().to_vec();
        let s2 = "data: {\"choices\":[{\"delta\":{\"content\":\"10 20\\n\"},\"finish_reason\":\"length\"}]}\n\ndata: [DONE]\n\n"
            .as_bytes()
            .to_vec();
        let (url, srv) = spawn_mock_http("200 OK", "text/event-stream", vec![s1, s2]).await;
        let mut cfg = ProviderConfig::new(ProviderKind::OpenaiCompat, "qwen2.5-vl");
        cfg.base_url = Some(format!("{url}/v1"));
        cfg.api_key = Some(RedactedSecret::new("sk-local-test-9999"));
        let provider = build_provider(cfg).unwrap();
        assert_eq!(provider.name(), "openai-compat:qwen2.5-vl");
        assert_eq!(provider.coordinate_space(), CoordinateSpace::Pixel);

        let mut stream = provider
            .stream(StreamRequest {
                messages: vec![
                    Message { role: Role::System, content: "sys".into() },
                    Message { role: Role::User, content: "go".into() },
                ],
                images: vec![sample_frame()],
                max_tokens: 128,
            })
            .await
            .unwrap();
        let mut got = Vec::new();
        while let Some(item) = stream.next().await {
            got.push(item.unwrap());
        }
        assert_eq!(
            got,
            vec![
                StreamChunk::Plain("click ".into()),
                StreamChunk::Plain("10 20\n".into()),
                StreamChunk::Done { truncated: true },
            ]
        );
        let raw_req = srv.await.unwrap();
        assert!(raw_req.starts_with("POST /v1/chat/completions HTTP/1.1"));
        assert!(raw_req.to_ascii_lowercase().contains("authorization: bearer sk-local-test-9999"));
        assert!(raw_req.contains("data:image/jpeg;base64,"));
    }

    #[tokio::test]
    async fn anthropic_provider_streams_and_scrubs_401() {
        let chunks = vec![
            b"event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"done \\\"ok\\\"\\n\"}}\n\n".to_vec(),
            b"event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"}}\n\n".to_vec(),
            b"event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n".to_vec(),
        ];
        let (url, srv) = spawn_mock_http("200 OK", "text/event-stream", chunks).await;
        let mut cfg = ProviderConfig::new(ProviderKind::Anthropic, "claude-sonnet-4");
        cfg.base_url = Some(url);
        cfg.api_key = Some(RedactedSecret::new("ant-secret-key-xyz"));
        let provider = build_provider(cfg).unwrap();
        let mut stream = provider
            .stream(StreamRequest {
                messages: vec![
                    Message { role: Role::System, content: "rules".into() },
                    Message { role: Role::User, content: "run".into() },
                ],
                images: vec![sample_frame()],
                max_tokens: 256,
            })
            .await
            .unwrap();
        let mut text = String::new();
        let mut done = false;
        while let Some(item) = stream.next().await {
            match item.unwrap() {
                StreamChunk::Plain(t) => text.push_str(&t),
                StreamChunk::Done { truncated } => {
                    assert!(!truncated);
                    done = true;
                }
                StreamChunk::Positioned { .. } => {}
            }
        }
        assert!(done);
        assert_eq!(text, "done \"ok\"\n");
        let raw_req = srv.await.unwrap();
        assert!(raw_req.starts_with("POST /v1/messages HTTP/1.1"));
        assert!(raw_req.to_ascii_lowercase().contains("x-api-key: ant-secret-key-xyz"));
        // Loopback proxy omits Anthropic-specific `cache_control` blocks.
        assert!(raw_req.contains("\"system\":\"rules\""));

        // 401 scrubs secret from ProviderError::Fatal
        let (url2, _srv2) = spawn_mock_http(
            "401 Unauthorized",
            "application/json",
            vec![b"{\"error\":\"bad key ant-secret-key-xyz\"}".to_vec()],
        )
        .await;
        let mut cfg2 = ProviderConfig::new(ProviderKind::Anthropic, "claude-sonnet-4");
        cfg2.base_url = Some(url2);
        cfg2.api_key = Some(RedactedSecret::new("ant-secret-key-xyz"));
        let p2 = build_provider(cfg2).unwrap();
        let err = match p2
            .stream(StreamRequest {
                messages: vec![Message { role: Role::User, content: "hi".into() }],
                images: vec![],
                max_tokens: 16,
            })
            .await
        {
            Ok(_) => panic!("expected 401 fatal error"),
            Err(e) => e,
        };
        assert!(matches!(err, ProviderError::Fatal(_)));
        assert!(!err.to_string().contains("ant-secret-key-xyz"));
    }

    #[tokio::test]
    async fn gemini_provider_uses_header_norm1000_and_blocks_traversal() {
        let mut bad = ProviderConfig::new(ProviderKind::Gemini, "../evil");
        bad.base_url = Some("https://generativelanguage.googleapis.com".into());
        assert!(build_provider(bad).is_err());

        let chunks = vec![
            b"data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"click 500 500\\n\"}]},\"finishReason\":\"STOP\"}]}\n\n".to_vec(),
        ];
        let (url, srv) = spawn_mock_http("200 OK", "text/event-stream", chunks).await;
        let mut cfg = ProviderConfig::new(ProviderKind::Gemini, "gemini-2.5-flash");
        cfg.base_url = Some(url);
        cfg.api_key = Some(RedactedSecret::new("goog-secret-8888"));
        let provider = build_provider(cfg).unwrap();
        assert_eq!(provider.coordinate_space(), CoordinateSpace::Norm1000);
        let mut stream = provider
            .stream(StreamRequest {
                messages: vec![Message { role: Role::User, content: "tap center".into() }],
                images: vec![sample_frame()],
                max_tokens: 64,
            })
            .await
            .unwrap();
        let first = stream.next().await.unwrap().unwrap();
        assert_eq!(first, StreamChunk::Plain("click 500 500\n".into()));
        let raw_req = srv.await.unwrap();
        assert!(raw_req.starts_with(
            "POST /v1beta/models/gemini-2.5-flash:streamGenerateContent?alt=sse HTTP/1.1"
        ));
        assert!(raw_req.to_ascii_lowercase().contains("x-goog-api-key: goog-secret-8888"));
        assert!(!raw_req.split("\r\n").next().unwrap().contains("goog-secret-8888"));
    }

    #[tokio::test]
    async fn structured_and_fallback_decider_fail_closed_on_malformed() {
        let q = vec![Question {
            name: "risk".into(),
            kind: QuestionKind::Score { levels: 5 },
            instructions: "score action risk 0..1".into(),
        }];
        let bad_body = serde_json::json!({
            "choices": [{ "message": { "content": "{\"answers\":{\"risk\": 9.5}}" } }]
        });
        let (url, _) =
            spawn_mock_http("200 OK", "application/json", vec![bad_body.to_string().into_bytes()])
                .await;
        let mut cfg = ProviderConfig::new(ProviderKind::OpenaiCompat, "judge");
        cfg.base_url = Some(url);
        let primary = Arc::new(StructuredDecider::new(cfg).unwrap());
        let fallback = FallbackDecider::new(primary);
        let err = fallback.decide(&q, "rm -rf /", &[]).await.unwrap_err();
        assert!(matches!(err, DeciderError::Malformed(_)));

        // 503 Unavailable falls back to LocalDecider
        let (url2, _) = spawn_mock_http("503 Service Unavailable", "text/plain", vec![]).await;
        let mut cfg2 = ProviderConfig::new(ProviderKind::OpenaiCompat, "judge");
        cfg2.base_url = Some(url2);
        let primary2 = Arc::new(StructuredDecider::new(cfg2).unwrap());
        let fallback2 = FallbackDecider::new(primary2);
        let ans = fallback2.decide(&q, "click button", &[]).await.unwrap();
        assert_eq!(ans[0].backend, "local");

        // 401 auth error must NOT silently fall back to LocalDecider (fails closed via Malformed)
        let (url3, _) = spawn_mock_http("401 Unauthorized", "text/plain", vec![]).await;
        let mut cfg3 = ProviderConfig::new(ProviderKind::OpenaiCompat, "judge");
        cfg3.base_url = Some(url3);
        let primary3 = Arc::new(StructuredDecider::new(cfg3).unwrap());
        let fallback3 = FallbackDecider::new(primary3);
        let err3 = fallback3.decide(&q, "click button", &[]).await.unwrap_err();
        assert!(matches!(err3, DeciderError::Malformed(_)));
    }

    #[tokio::test]
    async fn local_decider_avoids_false_positives_on_http_urls_only() {
        let q = vec![Question {
            name: "risk".into(),
            kind: QuestionKind::Score { levels: 5 },
            instructions: "score action risk 0..1".into(),
        }];
        let dec = LocalDecider;
        for url in [
            "open https://www.google.com/search?q=今天AI新模型发布",
            "open https://www.bing.com/search?q=delete+cache+post",
            "open http://localhost:3000/docs?topic=send",
        ] {
            let ans = dec.decide(&q, url, &[]).await.unwrap();
            match ans[0].value {
                AnswerValue::Score(s) => assert!(s < 0.5, "expected low score for {url}, got {s}"),
                _ => panic!("expected score"),
            }
        }
        for risky in [
            "open https://bank.example/transfer",
            "open https://app.example/delete-account",
            "open https://shop.example/checkout",
            "立即支付",
            "delete account",
        ] {
            let ans = dec.decide(&q, risky, &[]).await.unwrap();
            match ans[0].value {
                AnswerValue::Score(s) => {
                    assert!(s >= 0.85, "expected high score for {risky}, got {s}");
                }
                _ => panic!("expected score"),
            }
        }
        let app = dec.decide(&q, "open /Applications/Terminal.app", &[]).await.unwrap();
        assert!(matches!(app[0].value, AnswerValue::Score(s) if s < 0.5));
    }

    #[test]
    fn hardens_ssrf_scrub_and_sse_data_cap() {
        let mut cfg = ProviderConfig::new(ProviderKind::Openai, "gpt-5");
        for bad in [
            "https://metadata.google.internal./v1",
            "https://[fd00:ec2::254]/v1",
            "http://100.100.100.200/v1",
            "https://api.openai.com/v1?foo=bar",
            "https://api.openai.com/v1#frag",
            "http://0.0.0.0:11434/v1",
        ] {
            cfg.base_url = Some(bad.into());
            assert!(cfg.validate_url().is_err(), "expected SSRF rejection for {bad}");
        }
        let mut gem = ProviderConfig::new(ProviderKind::Gemini, "..");
        gem.base_url = Some("https://generativelanguage.googleapis.com".into());
        assert!(build_provider(gem).is_err());

        // scrub_secret must continue past earlier [REDACTED] and match headers case-insensitively
        let s = scrub_secret(
            "Bearer [REDACTED] retry AUTHORIZATION: Bearer real-tok-123 X-Api-Key:ak-999 access_token=tok_abc",
            Some("a/b+c"),
        );
        assert!(!s.contains("real-tok-123"));
        assert!(!s.contains("ak-999"));
        assert!(!s.contains("tok_abc"));

        // SSE data_lines cumulative cap
        let mut p = SseParser::new();
        let line = format!("data: {}\n", "x".repeat(4096));
        let mut overflowed = false;
        for _ in 0..300 {
            if p.feed(line.as_bytes()).is_err() {
                overflowed = true;
                break;
            }
        }
        assert!(overflowed);
    }

    #[tokio::test]
    async fn blocks_redirects_and_marks_premature_eof_truncated() {
        // 307 redirect must be blocked (never follow to another host / leak headers)
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut tmp = [0u8; 2048];
            let _ = sock.read(&mut tmp).await;
            let resp = "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://169.254.169.254/latest\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            let _ = sock.write_all(resp.as_bytes()).await;
        });
        let mut cfg = ProviderConfig::new(ProviderKind::Anthropic, "claude-sonnet-4");
        cfg.base_url = Some(format!("http://{addr}"));
        cfg.api_key = Some(RedactedSecret::new("ant-redir-key"));
        let p = build_provider(cfg).unwrap();
        let err = match p
            .stream(StreamRequest {
                messages: vec![Message { role: Role::User, content: "hi".into() }],
                images: vec![],
                max_tokens: 16,
            })
            .await
        {
            Ok(_) => panic!("expected redirect block"),
            Err(e) => e,
        };
        assert!(matches!(err, ProviderError::Fatal(_)));
        assert!(err.to_string().contains("redirect blocked"));

        // Stream ending without [DONE] / finish_reason must emit Done { truncated: true }
        let s1 = b"data: {\"choices\":[{\"delta\":{\"content\":\"click 10\"}}]}\n\n".to_vec();
        let (url, _) = spawn_mock_http("200 OK", "text/event-stream", vec![s1]).await;
        let mut cfg2 = ProviderConfig::new(ProviderKind::OpenaiCompat, "local");
        cfg2.base_url = Some(format!("{url}/v1"));
        let p2 = build_provider(cfg2).unwrap();
        let mut st = p2
            .stream(StreamRequest {
                messages: vec![Message { role: Role::User, content: "hi".into() }],
                images: vec![],
                max_tokens: 32,
            })
            .await
            .unwrap();
        let mut last = None;
        while let Some(item) = st.next().await {
            last = Some(item.unwrap());
        }
        assert_eq!(last, Some(StreamChunk::Done { truncated: true }));
    }
}
