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
        pcm.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32).collect();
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
        use futures_util::{SinkExt, StreamExt};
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
            let (mut tx, mut rx) = ws.split();
            // Receive session.update, audio, cancel, function_call_output, response.create
            let mut received = Vec::new();
            for _ in 0..5 {
                if let Some(Ok(Message::Text(t))) = rx.next().await {
                    received.push(t.to_string());
                }
            }
            tx.send(Message::Text("{\"type\":\"response.cancelled\"}".into())).await.unwrap();
            tx.send(Message::Text("{\"type\":\"response.audio.delta\",\"delta\":\"AAAA\"}".into()))
                .await
                .unwrap();
            tx.send(Message::Text("{\"type\":\"response.done\"}".into())).await.unwrap();
            (seen_auth, seen_beta, received)
        });

        let mut cfg = LiveConfig::new(LiveKind::OpenaiRealtime, "gpt-realtime");
        cfg.url = Some(format!("ws://{addr}/v1/realtime"));
        cfg.api_key = Some(LiveSecret::new("sk-rt-test-1111"));
        let backend = OpenAIRealtimeBackend::connect(cfg).await.unwrap();
        assert!(backend.endpoint_url().is_some());
        assert!(!backend.supports_delta_crop());
        let mut events = backend.take_events().unwrap();
        backend.send_audio(&vec![0u8; 320], 16_000).await.unwrap();
        backend.interrupt().await.unwrap();
        backend
            .send_tool_result("call-1", "matedive_observe", &serde_json::json!({ "ok": true }))
            .await
            .unwrap();

        assert_eq!(events.recv().await.unwrap(), LiveEvent::Interrupted);
        assert!(matches!(events.recv().await.unwrap(), LiveEvent::AudioOut { .. }));
        assert_eq!(events.recv().await.unwrap(), LiveEvent::TurnComplete);
        backend.close().await.unwrap();

        let (auth, beta, received) = srv.await.unwrap();
        assert_eq!(auth, "Bearer sk-rt-test-1111");
        assert_eq!(beta, "realtime=v1");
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
        assert!(received[2].contains("response.cancel"));
        assert!(received[3].contains("function_call_output"));
        assert!(received[4].contains("response.create"));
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
}
