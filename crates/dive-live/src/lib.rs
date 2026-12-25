//! Live bidirectional multimodal WebSocket backends (`OpenAIRealtimeBackend`,
//! `GeminiLiveBackend`), modality usage accounting, and PCM16 resampler
//! (24kHz wire <-> 16kHz Gemini/Qwen backends).

pub mod config;
pub mod gemini_live;
pub mod openai_realtime;

pub use config::{LiveConfig, LiveKind, LiveSecret, MAX_LIVE_MSG_BYTES, scrub_live_secret};
pub use gemini_live::GeminiLiveBackend;
pub use openai_realtime::OpenAIRealtimeBackend;

use async_trait::async_trait;
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub in_text: u64,
    pub in_audio: u64,
    pub in_image: u64,
    pub out_text: u64,
    pub out_audio: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LiveEvent {
    TranscriptIn { text: String, is_final: bool },
    TranscriptOut { text: String },
    AudioOut { pcm_24k: Bytes },
    ToolCall { call_id: String, name: String, args: serde_json::Value },
    ToolCancel { ids: Vec<String> },
    Interrupted,
    Activity { active: bool },
    TurnComplete,
    SessionResumption { handle: LiveSecret, resumable: bool },
    GoAway { time_left_ms: Option<u64> },
    Usage(Usage),
    Error(String),
    Closed,
}

#[derive(Debug, Error)]
pub enum LiveError {
    #[error("live backend not connected")]
    NotConnected,
    #[error("live backend error: {0}")]
    Backend(String),
}

#[async_trait]
pub trait LiveBackend: Send + Sync {
    fn name(&self) -> &str;
    fn endpoint_url(&self) -> Option<&str> {
        None
    }
    fn max_fps(&self) -> f32;
    fn audio_rate(&self) -> u32;
    fn full_duplex(&self) -> bool {
        false
    }
    /// Returns `true` when the backend supports attaching crop-bbox coordinate metadata
    /// alongside localized delta JPEG frames (keeping model coordinates full-frame accurate).
    fn supports_delta_crop(&self) -> bool {
        false
    }
    /// Returns `true` when the backend can accept a localized delta crop right now
    /// without evicting the base full frame out of context.
    fn accepts_delta_crop(&self) -> bool {
        self.supports_delta_crop()
    }
    fn take_events(&self) -> Option<tokio::sync::mpsc::Receiver<LiveEvent>> {
        None
    }
    async fn send_audio(&self, pcm: &[u8], rate: u32) -> Result<(), LiveError>;
    async fn send_text(&self, text: &str) -> Result<(), LiveError>;
    async fn send_image(&self, _jpeg: &[u8]) -> Result<(), LiveError> {
        Ok(())
    }
    /// Sends an image frame with an optional coordinate-context caption for localized delta crops.
    async fn send_image_with_caption(
        &self,
        jpeg: &[u8],
        _caption: Option<&str>,
    ) -> Result<(), LiveError> {
        self.send_image(jpeg).await
    }
    async fn send_tool_result(
        &self,
        _call_id: &str,
        _name: &str,
        _output: &serde_json::Value,
    ) -> Result<(), LiveError> {
        Ok(())
    }
    async fn interrupt(&self) -> Result<(), LiveError> {
        Ok(())
    }
    /// Non-blocking teardown of internal reader/writer tasks safe from `Drop` or emergency stop.
    fn shutdown_sync(&self) {}
    async fn close(&self) -> Result<(), LiveError>;
}

/// Result of a zero-media, unbilled WebSocket handshake probe for a Live backend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveProbeResult {
    pub ok: bool,
    pub status: String,
    pub stage: String,
    pub http_status: Option<u16>,
    pub latency_ms: u64,
    pub error: Option<String>,
    pub hint: Option<String>,
}

fn live_error_chain_lower(err: &dyn std::error::Error) -> String {
    let mut parts = vec![err.to_string()];
    let mut cur = err.source();
    while let Some(src) = cur {
        parts.push(src.to_string());
        cur = src.source();
    }
    parts.join(" | ").to_ascii_lowercase()
}

/// Performs a bounded (8s), zero-media WebSocket handshake check against the configured
/// Live endpoint (`OpenAI Realtime` or `Gemini Live`). Immediately closes upon upgrade so
/// no audio or video is ever streamed or billed.
pub async fn probe_live_ws(cfg: LiveConfig) -> LiveProbeResult {
    use std::time::{Duration, Instant};
    use tokio_tungstenite::connect_async_with_config;
    use tokio_tungstenite::tungstenite::Error as WsError;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use tokio_tungstenite::tungstenite::http::HeaderValue;
    use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

    let api_key = cfg.api_key.as_ref().filter(|k| !k.is_empty()).map(|k| k.expose().to_string());
    let key_ref = api_key.as_deref();

    let model = match cfg.validate_model_name() {
        Ok(m) => m,
        Err(e) => {
            return LiveProbeResult {
                ok: false,
                status: "failed".into(),
                stage: "endpoint".into(),
                http_status: None,
                latency_ms: 0,
                error: Some(scrub_live_secret(&e.to_string(), key_ref)),
                hint: Some("Check the Live model identifier.".into()),
            };
        }
    };
    let mut url = match cfg.validate_ws_url() {
        Ok(u) => u,
        Err(e) => {
            return LiveProbeResult {
                ok: false,
                status: "failed".into(),
                stage: "endpoint".into(),
                http_status: None,
                latency_ms: 0,
                error: Some(scrub_live_secret(&e.to_string(), key_ref)),
                hint: Some(
                    "Use wss:// for remote Live endpoints or ws://127.0.0.1 locally.".into(),
                ),
            };
        }
    };
    if cfg.kind == LiveKind::OpenaiRealtime && !url.query_pairs().any(|(k, _)| k == "model") {
        url.query_pairs_mut().append_pair("model", &model);
    }

    let mut req = match url.as_str().into_client_request() {
        Ok(r) => r,
        Err(_) => {
            return LiveProbeResult {
                ok: false,
                status: "failed".into(),
                stage: "endpoint".into(),
                http_status: None,
                latency_ms: 0,
                error: Some("failed to build WebSocket handshake request".into()),
                hint: Some("Verify the WebSocket URL format.".into()),
            };
        }
    };
    match cfg.kind {
        LiveKind::OpenaiRealtime => {
            req.headers_mut().insert("OpenAI-Beta", HeaderValue::from_static("realtime=v1"));
            if let Some(key) = &api_key {
                match HeaderValue::from_str(&format!("Bearer {key}")) {
                    Ok(val) => {
                        req.headers_mut().insert("Authorization", val);
                    }
                    Err(_) => {
                        return LiveProbeResult {
                            ok: false,
                            status: "failed".into(),
                            stage: "endpoint".into(),
                            http_status: None,
                            latency_ms: 0,
                            error: Some("invalid API key header characters".into()),
                            hint: Some(
                                "Remove whitespace or control characters from the key.".into(),
                            ),
                        };
                    }
                }
            }
        }
        LiveKind::GeminiLive => {
            if let Some(key) = &api_key {
                match HeaderValue::from_str(key) {
                    Ok(val) => {
                        req.headers_mut().insert("x-goog-api-key", val);
                    }
                    Err(_) => {
                        return LiveProbeResult {
                            ok: false,
                            status: "failed".into(),
                            stage: "endpoint".into(),
                            http_status: None,
                            latency_ms: 0,
                            error: Some("invalid API key header characters".into()),
                            hint: Some(
                                "Remove whitespace or control characters from the key.".into(),
                            ),
                        };
                    }
                }
            }
        }
    }

    let mut ws_cfg = WebSocketConfig::default();
    ws_cfg.max_message_size = Some(MAX_LIVE_MSG_BYTES);
    ws_cfg.max_frame_size = Some(MAX_LIVE_MSG_BYTES);

    let start = Instant::now();
    let res = tokio::time::timeout(
        Duration::from_secs(8),
        connect_async_with_config(req, Some(ws_cfg), false),
    )
    .await;
    let latency_ms = start.elapsed().as_millis() as u64;

    match res {
        Err(_) => LiveProbeResult {
            ok: false,
            status: "failed".into(),
            stage: "timeout".into(),
            http_status: None,
            latency_ms,
            error: Some("WebSocket handshake timed out".into()),
            hint: Some("Check network/proxy WebSocket support and retry.".into()),
        },
        Ok(Ok((mut ws_stream, resp))) => {
            let http_status = Some(resp.status().as_u16());
            let _ = ws_stream.close(None).await;
            LiveProbeResult {
                ok: true,
                status: "ok".into(),
                stage: "websocket".into(),
                http_status,
                latency_ms,
                error: None,
                hint: None,
            }
        }
        Ok(Err(WsError::Http(resp))) => {
            let code = resp.status().as_u16();
            let (status, hint) = match code {
                401 | 403 => (
                    "auth_required",
                    "WebSocket endpoint is reachable, but API key is missing, invalid, or lacks Live API access.",
                ),
                404 => ("failed", "Live WebSocket endpoint not found (404); verify the URL path."),
                429 => ("failed", "Rate limited or quota exhausted (429); check billing or quota."),
                500..=599 => ("failed", "Upstream Live server error; retry shortly."),
                _ => ("failed", "Server rejected the WebSocket upgrade request."),
            };
            LiveProbeResult {
                ok: false,
                status: status.into(),
                stage: "websocket".into(),
                http_status: Some(code),
                latency_ms,
                error: Some(format!("HTTP {code}")),
                hint: Some(hint.into()),
            }
        }
        Ok(Err(e)) => {
            let chain = scrub_live_secret(&live_error_chain_lower(&e), key_ref);
            let (stage, hint) = if chain.contains("dns error")
                || chain.contains("failed to lookup")
                || chain.contains("no such host")
                || chain.contains("name or service not known")
            {
                ("dns", "Hostname could not be resolved; check DNS/proxy settings.")
            } else if chain.contains("tls")
                || chain.contains("certificate")
                || chain.contains("rustls")
                || chain.contains("ssl")
                || chain.contains("invalid peer")
            {
                ("tls", "TLS handshake failed; check system certificates or proxy.")
            } else if chain.contains("connection refused")
                || chain.contains("connection reset")
                || chain.contains("connect")
            {
                ("tcp", "TCP connection refused by Live endpoint host.")
            } else {
                ("websocket", "WebSocket handshake failed; check URL and proxy support.")
            };
            LiveProbeResult {
                ok: false,
                status: "failed".into(),
                stage: stage.into(),
                http_status: None,
                latency_ms,
                error: Some(scrub_live_secret(&e.to_string(), key_ref)),
                hint: Some(hint.into()),
            }
        }
    }
}

/// Connects to the configured live multimodal WebSocket backend (`OpenAI Realtime` or `Gemini Live`).
pub async fn connect_live(cfg: LiveConfig) -> Result<std::sync::Arc<dyn LiveBackend>, LiveError> {
    match cfg.kind {
        LiveKind::OpenaiRealtime => {
            Ok(std::sync::Arc::new(OpenAIRealtimeBackend::connect(cfg).await?))
        }
        LiveKind::GeminiLive => Ok(std::sync::Arc::new(GeminiLiveBackend::connect(cfg).await?)),
    }
}

/// Returns the 9 allowlisted safe tool definitions advertised to live multimodal sessions.
pub fn live_tool_declarations() -> Vec<serde_json::Value> {
    vec![
        serde_json::json!({
            "name": "matedive_observe",
            "description": "Return latest screen frame metadata and session state (secure fields redacted).",
            "parameters": { "type": "object", "properties": {} }
        }),
        serde_json::json!({
            "name": "matedive_act",
            "description": "Parse and execute validated command lines (supports @\"target\" and @tN refs) strictly through SafetyGate.",
            "parameters": {
                "type": "object",
                "properties": { "lines": { "type": "array", "items": { "type": "string" } } },
                "required": ["lines"]
            }
        }),
        serde_json::json!({
            "name": "matedive_find",
            "description": "Locate a visible UI element by semantic label via Accessibility grounding. Returns a ref (t1, t2...) for act/draw, or found=false.",
            "parameters": {
                "type": "object",
                "properties": { "target": { "type": "string" } },
                "required": ["target"]
            }
        }),
        serde_json::json!({
            "name": "matedive_draw",
            "description": "Draw tutoring annotations on screen (circle, box, arrow, step, label, answer, clear) without acting. Supports @\"target\" and @tN refs.",
            "parameters": {
                "type": "object",
                "properties": { "lines": { "type": "array", "items": { "type": "string" } } },
                "required": ["lines"]
            }
        }),
        serde_json::json!({
            "name": "matedive_check",
            "description": "Ask the fast Decider verifier a yes/no question about the current screen (subject to egress/privacy policy).",
            "parameters": {
                "type": "object",
                "properties": { "question": { "type": "string" } },
                "required": ["question"]
            }
        }),
        serde_json::json!({
            "name": "matedive_task",
            "description": "Manage or delegate background planner tasks (delegate runs via Brain while live voice stays open).",
            "parameters": {
                "type": "object",
                "properties": {
                    "op": { "type": "string", "enum": ["delegate", "add", "status", "stop"] },
                    "text": { "type": "string" }
                },
                "required": ["op"]
            }
        }),
        serde_json::json!({
            "name": "matedive_point",
            "description": "Point to coordinates via the overlay (subject to SafetyGate).",
            "parameters": {
                "type": "object",
                "properties": {
                    "x": { "type": "number" },
                    "y": { "type": "number" },
                    "element": { "type": "integer" }
                },
                "required": ["x", "y"]
            }
        }),
        serde_json::json!({
            "name": "matedive_set_mode",
            "description": "Switch operating mode while idle (subject to Drive consent and policy).",
            "parameters": {
                "type": "object",
                "properties": { "mode": { "type": "string", "enum": ["dry-run", "guide", "background", "drive"] } },
                "required": ["mode"]
            }
        }),
        serde_json::json!({
            "name": "matedive_stop",
            "description": "Emergency stop active tasks, trigger kill switch, and release inputs.",
            "parameters": { "type": "object", "properties": {} }
        }),
    ]
}

/// Linear PCM16 little-endian mono resampler (e.g. 24kHz <-> 16kHz).
pub fn resample_pcm16(pcm: &[u8], src_rate: u32, dst_rate: u32) -> Vec<u8> {
    if src_rate == dst_rate || pcm.len() < 2 || src_rate == 0 || dst_rate == 0 {
        return pcm.to_vec();
    }
    let src_samples: Vec<f32> =
        pcm.as_chunks::<2>().0.iter().map(|&c| i16::from_le_bytes(c) as f32).collect();
    let dst_len = ((src_samples.len() as u64 * dst_rate as u64) / src_rate as u64) as usize;
    let mut out = Vec::with_capacity(dst_len * 2);
    for i in 0..dst_len {
        let pos = (i as f64 * src_rate as f64) / dst_rate as f64;
        let idx = pos.floor() as usize;
        let frac = pos - idx as f64;
        let s0 = src_samples.get(idx).copied().unwrap_or(0.0);
        let s1 = src_samples.get(idx + 1).copied().unwrap_or(s0);
        let val = (s0 as f64 + (s1 - s0) as f64 * frac).clamp(-32768.0, 32767.0).round() as i16;
        out.extend_from_slice(&val.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resamples_24k_to_16k_ratio() {
        let pcm_24k = vec![0u8; 2400 * 2];
        let pcm_16k = resample_pcm16(&pcm_24k, 24_000, 16_000);
        assert_eq!(pcm_16k.len(), 1600 * 2);
    }

    #[test]
    fn live_ws_url_validation_and_secret_redaction() {
        let mut cfg = LiveConfig::new(LiveKind::OpenaiRealtime, "gpt-realtime");
        cfg.url = Some("ws://evil.example.com/v1/realtime".into());
        assert!(cfg.validate_ws_url().is_err());

        cfg.url = Some("wss://user:pass@api.openai.com/v1/realtime".into());
        assert!(cfg.validate_ws_url().is_err());

        cfg.url = Some("wss://169.254.169.254/ws".into());
        assert!(cfg.validate_ws_url().is_err());

        cfg.url = Some("wss://api.openai.com/v1/realtime?model=../evil".into());
        assert!(cfg.validate_ws_url().is_err());

        cfg.url = Some("ws://127.0.0.1:8080/realtime".into());
        assert!(cfg.validate_ws_url().is_ok());

        let mut bad_model = LiveConfig::new(LiveKind::GeminiLive, "../evil");
        bad_model.url = Some("ws://127.0.0.1:8080/ws".into());
        assert!(bad_model.validate_model_name().is_err());

        let sec = LiveSecret::new("live-secret-9999");
        assert_eq!(format!("{sec:?}"), "[REDACTED]");
        let scrubbed = scrub_live_secret(
            "err Bearer \u{00a0}Bearer live-secret-9999 token=tok_abc",
            Some(sec.expose()),
        );
        assert!(!scrubbed.contains("live-secret-9999"));
        assert!(!scrubbed.contains("tok_abc"));
    }

    #[tokio::test]
    async fn openai_realtime_loopback_ws_protocol_and_interrupt() {
        use futures_util::StreamExt;
        use tokio::net::TcpListener;
        use tokio_tungstenite::accept_hdr_async;
        use tokio_tungstenite::tungstenite::Message;
        use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut seen_auth = String::new();
            let mut seen_beta = String::new();
            let ws = accept_hdr_async(stream, |req: &Request, resp: Response| {
                if let Some(v) = req.headers().get("authorization") {
                    seen_auth = v.to_str().unwrap_or("").to_string();
                }
                if let Some(v) = req.headers().get("openai-beta") {
                    seen_beta = v.to_str().unwrap_or("").to_string();
                }
                Ok(resp)
            })
            .await
            .unwrap();
            let (_tx, mut rx) = ws.split();
            // Receive all frames until close so we also assert no unexpected trailing messages.
            let mut received = Vec::new();
            while let Some(Ok(msg)) = rx.next().await {
                match msg {
                    Message::Text(t) => received.push(t.to_string()),
                    Message::Close(_) => break,
                    _ => {}
                }
            }
            (seen_auth, seen_beta, received)
        });

        let mut cfg = LiveConfig::new(LiveKind::OpenaiRealtime, "gpt-realtime");
        cfg.url = Some(format!("ws://{addr}/v1/realtime"));
        cfg.api_key = Some(LiveSecret::new("sk-rt-test-1111"));
        let backend = OpenAIRealtimeBackend::connect(cfg).await.unwrap();
        assert!(backend.endpoint_url().is_some());
        assert_eq!(backend.max_fps(), 0.5);
        assert!(backend.supports_delta_crop());
        assert!(!backend.accepts_delta_crop());
        let mut events = backend.take_events().unwrap();
        let _ = &mut events;
        backend.send_audio(&vec![0u8; 320], 16_000).await.unwrap();
        // Empty, oversized JPEG, and oversized caption all fail closed without advancing seq.
        assert!(backend.send_image(&[]).await.is_err());
        assert!(backend.send_image(&vec![0u8; MAX_LIVE_MSG_BYTES]).await.is_err());
        let huge_caption = "x".repeat(MAX_LIVE_MSG_BYTES);
        assert!(
            backend
                .send_image_with_caption(&[0xff, 0xd8, 0xff, 0xd9], Some(&huge_caption))
                .await
                .is_err()
        );
        // 1) Full frame -> img_000001 (enables delta crop)
        backend.send_image(&[0xff, 0xd8, 0x01, 0xd9]).await.unwrap();
        assert!(backend.accepts_delta_crop());
        // 2) Delta crop with secret in caption -> img_000002 (at keep_images=2, next must rebase)
        backend
            .send_image_with_caption(
                &[0xff, 0xd8, 0x02, 0xd9],
                Some("Delta crop [10,20,100,80] Bearer sk-rt-test-1111"),
            )
            .await
            .unwrap();
        assert!(!backend.accepts_delta_crop());
        // 3) Full-frame rebase -> img_000003 deletes img_000002 (crop) BEFORE img_000001 (base)
        backend.send_image_with_caption(&[0xff, 0xd8, 0x03, 0xd9], Some("   ")).await.unwrap();
        assert!(backend.accepts_delta_crop());
        backend.interrupt().await.unwrap();
        backend
            .send_tool_result("call-1", "matedive_observe", &serde_json::json!({ "ok": true }))
            .await
            .unwrap();
        backend.close().await.unwrap();

        let (auth, beta, received) = srv.await.unwrap();
        assert_eq!(auth, "Bearer sk-rt-test-1111");
        assert_eq!(beta, "realtime=v1");
        assert_eq!(received.len(), 10);
        assert!(received[0].contains("session.update"));
        for tool in [
            "matedive_observe",
            "matedive_act",
            "matedive_find",
            "matedive_draw",
            "matedive_check",
            "matedive_task",
            "matedive_point",
            "matedive_set_mode",
            "matedive_stop",
        ] {
            assert!(received[0].contains(tool), "missing tool {tool} in OpenAI session.update");
        }
        assert!(received[1].contains("input_audio_buffer.append"));
        use base64::Engine;
        let img1: serde_json::Value = serde_json::from_str(&received[2]).unwrap();
        assert_eq!(img1["type"], "conversation.item.create");
        assert_eq!(img1["item"]["id"], "img_000001");
        assert_eq!(img1["item"]["type"], "message");
        assert_eq!(img1["item"]["role"], "user");
        let img1_c = img1["item"]["content"].as_array().unwrap();
        assert_eq!(img1_c.len(), 1);
        assert_eq!(img1_c[0]["type"], "input_image");
        let b64_1 = img1_c[0]["image_url"]
            .as_str()
            .unwrap()
            .strip_prefix("data:image/jpeg;base64,")
            .unwrap();
        assert_eq!(
            base64::engine::general_purpose::STANDARD.decode(b64_1).unwrap(),
            vec![0xff, 0xd8, 0x01, 0xd9]
        );

        let img2: serde_json::Value = serde_json::from_str(&received[3]).unwrap();
        assert_eq!(img2["item"]["id"], "img_000002");
        assert_eq!(img2["item"]["type"], "message");
        assert_eq!(img2["item"]["role"], "user");
        let img2_c = img2["item"]["content"].as_array().unwrap();
        assert_eq!(img2_c.len(), 2);
        assert_eq!(img2_c[0]["type"], "input_text");
        let cap_text = img2_c[0]["text"].as_str().unwrap();
        assert!(cap_text.contains("Delta crop [10,20,100,80]"));
        assert!(cap_text.contains("[REDACTED]"));
        assert!(!cap_text.contains("sk-rt-test-1111"));
        let b64_2 = img2_c[1]["image_url"]
            .as_str()
            .unwrap()
            .strip_prefix("data:image/jpeg;base64,")
            .unwrap();
        assert_eq!(
            base64::engine::general_purpose::STANDARD.decode(b64_2).unwrap(),
            vec![0xff, 0xd8, 0x02, 0xd9]
        );

        let img3: serde_json::Value = serde_json::from_str(&received[4]).unwrap();
        assert_eq!(img3["item"]["id"], "img_000003");
        assert_eq!(img3["item"]["type"], "message");
        assert_eq!(img3["item"]["role"], "user");
        let img3_c = img3["item"]["content"].as_array().unwrap();
        assert_eq!(img3_c.len(), 1);
        let b64_3 = img3_c[0]["image_url"]
            .as_str()
            .unwrap()
            .strip_prefix("data:image/jpeg;base64,")
            .unwrap();
        assert_eq!(
            base64::engine::general_purpose::STANDARD.decode(b64_3).unwrap(),
            vec![0xff, 0xd8, 0x03, 0xd9]
        );

        // Reverse-order rebase eviction: crop (img_000002) deleted BEFORE base (img_000001).
        let del_crop: serde_json::Value = serde_json::from_str(&received[5]).unwrap();
        assert_eq!(del_crop["type"], "conversation.item.delete");
        assert_eq!(del_crop["item_id"], "img_000002");
        let del_base: serde_json::Value = serde_json::from_str(&received[6]).unwrap();
        assert_eq!(del_base["type"], "conversation.item.delete");
        assert_eq!(del_base["item_id"], "img_000001");

        assert!(received[7].contains("response.cancel"));
        assert!(received[8].contains("function_call_output"));
        assert!(received[9].contains("response.create"));
    }

    #[tokio::test]
    async fn openai_realtime_concurrent_images_preserve_create_before_delete_and_usage_fallback() {
        use futures_util::{SinkExt, StreamExt};
        use std::collections::HashSet;
        use std::sync::Arc;
        use tokio::net::TcpListener;
        use tokio_tungstenite::accept_async;
        use tokio_tungstenite::tungstenite::Message;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let ws = accept_async(stream).await.unwrap();
            let (mut tx, mut rx) = ws.split();
            tx.send(Message::Text("{\"type\":\"response.cancelled\"}".into())).await.unwrap();
            tx.send(Message::Text(
                "{\"type\":\"response.output_text.delta\",\"delta\":\"hi\"}".into(),
            ))
            .await
            .unwrap();
            tx.send(Message::Text(
                "{\"type\":\"conversation.item.input_audio_transcription.delta\",\"delta\":\"yo\"}"
                    .into(),
            ))
            .await
            .unwrap();
            tx.send(Message::Text(
                "{\"type\":\"response.output_audio.delta\",\"delta\":\"AAAA\"}".into(),
            ))
            .await
            .unwrap();
            tx.send(Message::Text(
                "{\"type\":\"response.done\",\"response\":{\"status\":\"cancelled\",\"usage\":{\"input_tokens\":15,\"input_token_details\":{\"text_tokens\":10,\"audio_tokens\":5,\"image_tokens\":42},\"output_tokens\":10,\"output_token_details\":{\"text_tokens\":3,\"audio_tokens\":7}}}}".into(),
            ))
            .await
            .unwrap();
            // Null / empty *_token_details must fall back to input_tokens / output_tokens.
            tx.send(Message::Text(
                "{\"type\":\"response.done\",\"response\":{\"usage\":{\"input_tokens\":21,\"input_token_details\":null,\"output_tokens\":9,\"output_token_details\":{}}}}".into(),
            ))
            .await
            .unwrap();
            let mut received = Vec::new();
            while let Some(Ok(msg)) = rx.next().await {
                match msg {
                    Message::Text(t) => received.push(t.to_string()),
                    Message::Close(_) => break,
                    _ => {}
                }
            }
            received
        });

        let mut cfg = LiveConfig::new(LiveKind::OpenaiRealtime, "gpt-realtime");
        cfg.url = Some(format!("ws://{addr}/v1/realtime"));
        cfg.api_key = Some(LiveSecret::new("sk-rt-conc-2222"));
        let backend = Arc::new(OpenAIRealtimeBackend::connect(cfg).await.unwrap());
        let mut events = backend.take_events().unwrap();

        let mut tasks = Vec::new();
        for i in 0..8u8 {
            let b = Arc::clone(&backend);
            tasks.push(tokio::spawn(async move {
                b.send_image(&[0xff, 0xd8, i, 0xd9]).await.unwrap();
            }));
        }
        for t in tasks {
            t.await.unwrap();
        }

        assert_eq!(events.recv().await.unwrap(), LiveEvent::Interrupted);
        assert_eq!(events.recv().await.unwrap(), LiveEvent::TranscriptOut { text: "hi".into() });
        assert_eq!(
            events.recv().await.unwrap(),
            LiveEvent::TranscriptIn { text: "yo".into(), is_final: false }
        );
        assert!(matches!(events.recv().await.unwrap(), LiveEvent::AudioOut { .. }));
        assert_eq!(events.recv().await.unwrap(), LiveEvent::Interrupted);
        assert_eq!(
            events.recv().await.unwrap(),
            LiveEvent::Usage(Usage {
                in_text: 10,
                in_audio: 5,
                in_image: 42,
                out_text: 3,
                out_audio: 7,
            })
        );
        assert_eq!(events.recv().await.unwrap(), LiveEvent::TurnComplete);
        assert_eq!(
            events.recv().await.unwrap(),
            LiveEvent::Usage(Usage {
                in_text: 21,
                in_audio: 0,
                in_image: 0,
                out_text: 9,
                out_audio: 0,
            })
        );
        assert_eq!(events.recv().await.unwrap(), LiveEvent::TurnComplete);
        backend.close().await.unwrap();

        let received = srv.await.unwrap();
        let mut live_ids = HashSet::new();
        let mut creates = 0usize;
        let mut deletes = 0usize;
        for raw in &received[1..] {
            let v: serde_json::Value = serde_json::from_str(raw).unwrap();
            match v["type"].as_str() {
                Some("conversation.item.create") => {
                    let id = v["item"]["id"].as_str().unwrap().to_string();
                    assert!(live_ids.insert(id), "duplicate item id created");
                    creates += 1;
                }
                Some("conversation.item.delete") => {
                    let id = v["item_id"].as_str().unwrap();
                    assert!(live_ids.remove(id), "deleted item {id} before create or twice");
                    deletes += 1;
                }
                other => panic!("unexpected frame type: {other:?}"),
            }
        }
        assert_eq!(creates, 8);
        assert_eq!(deletes, 6);
        assert_eq!(live_ids.len(), 2);
    }

    #[tokio::test]
    async fn gemini_live_loopback_ws_header_image_and_tool_cancel() {
        use futures_util::{SinkExt, StreamExt};
        use tokio::net::TcpListener;
        use tokio_tungstenite::accept_hdr_async;
        use tokio_tungstenite::tungstenite::Message;
        use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut seen_key = String::new();
            let mut uri_str = String::new();
            let ws = accept_hdr_async(stream, |req: &Request, resp: Response| {
                uri_str = req.uri().to_string();
                if let Some(v) = req.headers().get("x-goog-api-key") {
                    seen_key = v.to_str().unwrap_or("").to_string();
                }
                Ok(resp)
            })
            .await
            .unwrap();
            let (mut tx, mut rx) = ws.split();
            let mut received = Vec::new();
            for _ in 0..6 {
                if let Some(Ok(Message::Text(t))) = rx.next().await {
                    received.push(t.to_string());
                }
            }
            tx.send(Message::Text(
                "{\"serverContent\":{\"interrupted\":true,\"modelTurn\":{\"parts\":[{\"text\":\"ok\"}]},\"turnComplete\":true}}".into(),
            ))
            .await
            .unwrap();
            tx.send(Message::Text("{\"toolCallCancellation\":{\"ids\":[\"c1\"]}}".into()))
                .await
                .unwrap();
            (seen_key, uri_str, received)
        });

        let mut cfg = LiveConfig::new(LiveKind::GeminiLive, "gemini-2.5-flash");
        cfg.url = Some(format!("ws://{addr}/ws"));
        cfg.api_key = Some(LiveSecret::new("goog-live-7777"));
        let backend = GeminiLiveBackend::connect(cfg).await.unwrap();
        assert!(backend.endpoint_url().is_some());
        assert!(backend.supports_delta_crop());
        let mut events = backend.take_events().unwrap();
        backend
            .send_image_with_caption(
                &[0xff, 0xd8, 0xff, 0xd9],
                Some("Delta crop [10,20,100,80] of 1280x800 frame"),
            )
            .await
            .unwrap();
        // Whitespace-only caption sends only the JPEG media chunk (no clientContent).
        backend.send_image_with_caption(&[0xff, 0xd8, 0xff, 0xd9], Some("   ")).await.unwrap();
        backend.send_text("hello").await.unwrap();
        backend
            .send_tool_result("c1", "matedive_observe", &serde_json::json!({ "ok": true }))
            .await
            .unwrap();

        assert_eq!(events.recv().await.unwrap(), LiveEvent::Interrupted);
        assert_eq!(events.recv().await.unwrap(), LiveEvent::TranscriptOut { text: "ok".into() });
        assert_eq!(events.recv().await.unwrap(), LiveEvent::TurnComplete);
        assert_eq!(events.recv().await.unwrap(), LiveEvent::ToolCancel { ids: vec!["c1".into()] });
        backend.close().await.unwrap();

        let (key, uri, received) = srv.await.unwrap();
        assert_eq!(key, "goog-live-7777");
        assert!(!uri.contains("goog-live-7777"));
        assert!(received[0].contains("\"setup\""));
        assert!(received[0].contains("functionDeclarations"));
        assert!(received[0].contains("\"contextWindowCompression\""));
        assert!(received[0].contains("\"sessionResumption\""));
        for tool in [
            "matedive_observe",
            "matedive_act",
            "matedive_find",
            "matedive_draw",
            "matedive_check",
            "matedive_task",
            "matedive_point",
            "matedive_set_mode",
            "matedive_stop",
        ] {
            assert!(received[0].contains(tool), "missing tool {tool} in Gemini setup");
        }
        use base64::Engine;
        let cap_json: serde_json::Value = serde_json::from_str(&received[1]).unwrap();
        assert_eq!(cap_json["clientContent"]["turnComplete"], false);
        assert_eq!(cap_json["clientContent"]["turns"][0]["role"], "user");
        assert!(
            cap_json["clientContent"]["turns"][0]["parts"][0]["text"]
                .as_str()
                .unwrap()
                .contains("Delta crop [10,20,100,80]")
        );
        let img_json: serde_json::Value = serde_json::from_str(&received[2]).unwrap();
        assert_eq!(img_json["realtimeInput"]["mediaChunks"][0]["mimeType"], "image/jpeg");
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(img_json["realtimeInput"]["mediaChunks"][0]["data"].as_str().unwrap())
            .unwrap();
        assert_eq!(decoded, vec![0xff, 0xd8, 0xff, 0xd9]);
        let ws_only_img: serde_json::Value = serde_json::from_str(&received[3]).unwrap();
        assert!(ws_only_img.get("clientContent").is_none());
        assert_eq!(ws_only_img["realtimeInput"]["mediaChunks"][0]["mimeType"], "image/jpeg");
        assert!(received[4].contains("clientContent"));
        assert!(received[5].contains("toolResponse"));
    }

    #[tokio::test]
    async fn probe_live_ws_checks_upgrade_401_and_endpoint_validation() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        // 1. Valid loopback WS upgrade -> ok
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            let _ = ws.close(None).await;
        });
        let mut ok_cfg = LiveConfig::new(LiveKind::OpenaiRealtime, "gpt-4o-realtime-preview");
        ok_cfg.url = Some(format!("ws://{addr}/realtime"));
        ok_cfg.api_key = Some(LiveSecret::new("sk-live-probe-ok"));
        let res_ok = probe_live_ws(ok_cfg).await;
        assert!(res_ok.ok);
        assert_eq!(res_ok.status, "ok");
        assert_eq!(res_ok.stage, "websocket");
        assert_eq!(res_ok.http_status, Some(101));

        // 2. HTTP 401 -> auth_required, secret never leaked
        let listener_401 = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_401 = listener_401.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut sock, _) = listener_401.accept().await.unwrap();
            let mut buf = [0u8; 2048];
            let _ = sock.read(&mut buf).await;
            let _ = sock
                .write_all(
                    b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 18\r\nConnection: close\r\n\r\ninvalid sk-leak-ws",
                )
                .await;
        });
        let mut cfg_401 = LiveConfig::new(LiveKind::GeminiLive, "gemini-2.5-flash");
        cfg_401.url = Some(format!("ws://{addr_401}/ws"));
        cfg_401.api_key = Some(LiveSecret::new("sk-leak-ws"));
        let res_401 = probe_live_ws(cfg_401).await;
        assert!(!res_401.ok);
        assert_eq!(res_401.status, "auth_required");
        assert_eq!(res_401.stage, "websocket");
        assert_eq!(res_401.http_status, Some(401));
        assert!(!res_401.error.unwrap_or_default().contains("sk-leak-ws"));

        // 3. Remote plaintext ws:// rejected at endpoint stage
        let mut cfg_bad = LiveConfig::new(LiveKind::OpenaiRealtime, "gpt-4o-realtime-preview");
        cfg_bad.url = Some("ws://api.example.com/realtime".into());
        let res_bad = probe_live_ws(cfg_bad).await;
        assert!(!res_bad.ok);
        assert_eq!(res_bad.stage, "endpoint");

        // 4. Closed loopback port classifies as tcp
        let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let closed_port = closed.local_addr().unwrap().port();
        drop(closed);
        let mut cfg_tcp = LiveConfig::new(LiveKind::OpenaiRealtime, "gpt-4o-realtime-preview");
        cfg_tcp.url = Some(format!("ws://127.0.0.1:{closed_port}/realtime"));
        let res_tcp = probe_live_ws(cfg_tcp).await;
        assert!(!res_tcp.ok);
        assert_eq!(res_tcp.stage, "tcp");
    }

    #[tokio::test]
    async fn gemini_live_resumption_handle_and_go_away_events() {
        use futures_util::{SinkExt, StreamExt};
        use tokio::net::TcpListener;
        use tokio_tungstenite::accept_async;
        use tokio_tungstenite::tungstenite::Message;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let ws = accept_async(stream).await.unwrap();
            let (mut tx, mut rx) = ws.split();
            let setup_msg = match rx.next().await {
                Some(Ok(Message::Text(t))) => t.to_string(),
                other => panic!("expected setup text, got {other:?}"),
            };
            tx.send(Message::Text(
                r#"{"sessionResumptionUpdate":{"newHandle":"secret-resume-handle-999","resumable":true}}"#.into(),
            ))
            .await
            .unwrap();
            tx.send(Message::Text(r#"{"goAway":{"timeLeft":"30s"}}"#.into())).await.unwrap();
            tx.send(Message::Text(r#"{"goAway":{"timeLeft":"250ms"}}"#.into())).await.unwrap();
            setup_msg
        });

        let mut cfg = LiveConfig::new(LiveKind::GeminiLive, "gemini-2.5-flash");
        cfg.url = Some(format!("ws://{addr}/ws"));
        cfg.resumption_handle = Some(LiveSecret::new("prior-handle-xyz"));
        let backend = GeminiLiveBackend::connect(cfg).await.unwrap();
        let mut events = backend.take_events().unwrap();

        let ev_resume = events.recv().await.unwrap();
        let dbg = format!("{ev_resume:?}");
        assert!(!dbg.contains("secret-resume-handle-999"), "handle leaked in Debug: {dbg}");
        match ev_resume {
            LiveEvent::SessionResumption { handle, resumable } => {
                assert_eq!(handle.expose(), "secret-resume-handle-999");
                assert!(resumable);
            }
            other => panic!("expected SessionResumption, got {other:?}"),
        }
        assert_eq!(events.recv().await.unwrap(), LiveEvent::GoAway { time_left_ms: Some(30_000) });
        assert_eq!(events.recv().await.unwrap(), LiveEvent::GoAway { time_left_ms: Some(250) });

        backend.close().await.unwrap();
        let setup_raw = srv.await.unwrap();
        let setup_json: serde_json::Value = serde_json::from_str(&setup_raw).unwrap();
        assert_eq!(
            setup_json["setup"]["contextWindowCompression"],
            serde_json::json!({ "slidingWindow": {} })
        );
        assert_eq!(
            setup_json["setup"]["sessionResumption"],
            serde_json::json!({ "handle": "prior-handle-xyz" })
        );
    }
}
