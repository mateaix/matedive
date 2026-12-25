use crate::config::{LiveConfig, MAX_LIVE_MSG_BYTES, scrub_live_secret};
use crate::{LiveBackend, LiveError, LiveEvent, resample_pcm16};
use async_trait::async_trait;
use base64::Engine;
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_tungstenite::connect_async_with_config;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

/// Bidirectional multimodal WebSocket adapter for Gemini Live API (`16kHz` PCM16 in,
/// `24kHz` PCM16 out, JPEG screen frames). Sends credentials strictly via `x-goog-api-key`
/// header (never in the URL query string).
pub struct GeminiLiveBackend {
    name: String,
    endpoint: String,
    tx: mpsc::Sender<Vec<Message>>,
    rx: Mutex<Option<mpsc::Receiver<LiveEvent>>>,
    reader_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    writer_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    api_key: Option<String>,
}

impl GeminiLiveBackend {
    pub async fn connect(cfg: LiveConfig) -> Result<Self, LiveError> {
        let model = cfg.validate_model_name()?;
        let url = cfg.validate_ws_url()?;
        let endpoint_clean = url.as_str().to_string();
        let api_key =
            cfg.api_key.as_ref().filter(|k| !k.is_empty()).map(|k| k.expose().to_string());

        let mut req = url
            .as_str()
            .into_client_request()
            .map_err(|_| LiveError::Backend("failed to build Gemini Live WS request".into()))?;
        if let Some(key) = &api_key {
            let val = HeaderValue::from_str(key)
                .map_err(|_| LiveError::Backend("invalid API key header characters".into()))?;
            req.headers_mut().insert("x-goog-api-key", val);
        }

        let mut ws_cfg = WebSocketConfig::default();
        ws_cfg.max_message_size = Some(MAX_LIVE_MSG_BYTES);
        ws_cfg.max_frame_size = Some(MAX_LIVE_MSG_BYTES);

        let (ws_stream, _) = tokio::time::timeout(
            Duration::from_secs(15),
            connect_async_with_config(req, Some(ws_cfg), false),
        )
        .await
        .map_err(|_| LiveError::Backend("WebSocket handshake timed out".into()))?
        .map_err(|e| LiveError::Backend(scrub_live_secret(&e.to_string(), api_key.as_deref())))?;
        let (mut sink, mut stream) = ws_stream.split();

        let (out_tx, mut out_rx) = mpsc::channel::<Vec<Message>>(64);
        let (ev_tx, ev_rx) = mpsc::channel::<LiveEvent>(128);

        let writer_task = tokio::spawn(async move {
            while let Some(batch) = out_rx.recv().await {
                let mut failed = false;
                for msg in batch {
                    if sink.send(msg).await.is_err() {
                        failed = true;
                        break;
                    }
                }
                if failed {
                    break;
                }
            }
            let _ = sink.close().await;
        });

        let key_for_reader = api_key.clone();
        let reader_task = tokio::spawn(async move {
            while let Some(item) = stream.next().await {
                match item {
                    Ok(Message::Text(txt)) => {
                        if txt.len() > MAX_LIVE_MSG_BYTES {
                            let _ = ev_tx
                                .send(LiveEvent::Error("live message exceeded size cap".into()))
                                .await;
                            break;
                        }
                        for ev in parse_gemini_events(&txt, key_for_reader.as_deref()) {
                            let _ = ev_tx.send(ev).await;
                        }
                    }
                    Ok(Message::Binary(bin)) => {
                        if bin.len() > MAX_LIVE_MSG_BYTES {
                            let _ = ev_tx
                                .send(LiveEvent::Error("live frame exceeded size cap".into()))
                                .await;
                            break;
                        }
                        if let Ok(txt) = std::str::from_utf8(&bin) {
                            for ev in parse_gemini_events(txt, key_for_reader.as_deref()) {
                                let _ = ev_tx.send(ev).await;
                            }
                        }
                    }
                    Ok(Message::Close(_)) => break,
                    Ok(_) => {}
                    Err(e) => {
                        let _ = ev_tx
                            .send(LiveEvent::Error(scrub_live_secret(
                                &e.to_string(),
                                key_for_reader.as_deref(),
                            )))
                            .await;
                        break;
                    }
                }
            }
            let _ = ev_tx.send(LiveEvent::Closed).await;
        });

        let tools = crate::live_tool_declarations();
        let resumption = match cfg
            .resumption_handle
            .as_ref()
            .filter(|h| !h.is_empty() && h.expose().trim().len() <= MAX_RESUMPTION_HANDLE_BYTES)
        {
            Some(handle) => json!({ "handle": handle.expose().trim() }),
            None => json!({}),
        };
        let setup = json!({
            "setup": {
                "model": format!("models/{model}"),
                "generationConfig": {
                    "responseModalities": ["AUDIO", "TEXT"],
                    "speechConfig": {
                        "voiceConfig": {
                            "prebuiltVoiceConfig": {
                                "voiceName": cfg.voice.unwrap_or_else(|| "Puck".into())
                            }
                        }
                    }
                },
                "systemInstruction": {
                    "parts": [{ "text": cfg.system_instruction.unwrap_or_else(|| "You are MateDive, a concise Computer Use Agent.".into()) }]
                },
                "contextWindowCompression": {
                    "slidingWindow": {}
                },
                "sessionResumption": resumption,
                "tools": [{ "functionDeclarations": tools }]
            }
        });
        out_tx
            .send(vec![Message::Text(setup.to_string().into())])
            .await
            .map_err(|_| LiveError::NotConnected)?;

        Ok(Self {
            name: format!("gemini-live:{model}"),
            endpoint: endpoint_clean,
            tx: out_tx,
            rx: Mutex::new(Some(ev_rx)),
            reader_task: Mutex::new(Some(reader_task)),
            writer_task: Mutex::new(Some(writer_task)),
            api_key,
        })
    }

    pub fn take_events(&self) -> Option<mpsc::Receiver<LiveEvent>> {
        self.rx.lock().take()
    }

    pub async fn send_image(&self, jpeg: &[u8]) -> Result<(), LiveError> {
        let b64 = base64::engine::general_purpose::STANDARD.encode(jpeg);
        self.send_json(json!({
            "realtimeInput": {
                "mediaChunks": [{
                    "mimeType": "image/jpeg",
                    "data": b64
                }]
            }
        }))
        .await
    }

    async fn send_json(&self, val: Value) -> Result<(), LiveError> {
        self.tx.send(vec![Message::Text(val.to_string().into())]).await.map_err(|_| {
            LiveError::Backend(scrub_live_secret("live send closed", self.api_key.as_deref()))
        })
    }

    async fn send_json_batch(&self, vals: Vec<Value>) -> Result<(), LiveError> {
        let msgs = vals.into_iter().map(|v| Message::Text(v.to_string().into())).collect();
        self.tx.send(msgs).await.map_err(|_| {
            LiveError::Backend(scrub_live_secret("live send closed", self.api_key.as_deref()))
        })
    }
}

const MAX_RESUMPTION_HANDLE_BYTES: usize = 4096;

/// Parses protobuf-style JSON durations (`"30s"`, `"1.5s"`, `"500ms"`) into milliseconds.
fn parse_protobuf_duration_ms(raw: &str) -> Option<u64> {
    let s = raw.trim();
    if s.starts_with('+') || s.starts_with('-') {
        return None;
    }
    if let Some(ms_str) = s.strip_suffix("ms") {
        if ms_str.is_empty() || ms_str != ms_str.trim() {
            return None;
        }
        let v: f64 = ms_str.parse().ok()?;
        return (v.is_finite() && v >= 0.0).then(|| v.min(86_400_000.0).round() as u64);
    }
    if let Some(sec_str) = s.strip_suffix('s') {
        if sec_str.is_empty() || sec_str != sec_str.trim() {
            return None;
        }
        let v: f64 = sec_str.parse().ok()?;
        return (v.is_finite() && v >= 0.0).then(|| (v.min(86_400.0) * 1000.0).round() as u64);
    }
    None
}

fn parse_gemini_events(raw: &str, secret: Option<&str>) -> Vec<LiveEvent> {
    let Ok(v) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Some(err) = v.get("error") {
        let msg = err.get("message").and_then(Value::as_str).unwrap_or("gemini live error");
        out.push(LiveEvent::Error(scrub_live_secret(msg, secret)));
    }
    if let Some(sc) = v.get("serverContent") {
        if sc.get("interrupted").and_then(Value::as_bool) == Some(true) {
            out.push(LiveEvent::Interrupted);
        }
        if let Some(parts) =
            sc.get("modelTurn").and_then(|t| t.get("parts")).and_then(Value::as_array)
        {
            for p in parts {
                if let Some(t) = p.get("text").and_then(Value::as_str)
                    && !t.is_empty()
                {
                    out.push(LiveEvent::TranscriptOut { text: scrub_live_secret(t, secret) });
                }
                if let Some(inline) = p.get("inlineData")
                    && let Some(mime) = inline.get("mimeType").and_then(Value::as_str)
                    && mime.starts_with("audio/pcm")
                    && let Some(b64) = inline.get("data").and_then(Value::as_str)
                    && let Ok(pcm) = base64::engine::general_purpose::STANDARD.decode(b64)
                {
                    out.push(LiveEvent::AudioOut { pcm_24k: Bytes::from(pcm) });
                }
            }
        }
        if sc.get("turnComplete").and_then(Value::as_bool) == Some(true) {
            out.push(LiveEvent::TurnComplete);
        }
    }
    if let Some(calls) =
        v.get("toolCall").and_then(|tc| tc.get("functionCalls")).and_then(Value::as_array)
    {
        for c in calls {
            if let (Some(id), Some(name)) =
                (c.get("id").and_then(Value::as_str), c.get("name").and_then(Value::as_str))
            {
                out.push(LiveEvent::ToolCall {
                    call_id: id.to_string(),
                    name: name.to_string(),
                    args: c.get("args").cloned().unwrap_or(Value::Null),
                });
            }
        }
    }
    if let Some(ids) =
        v.get("toolCallCancellation").and_then(|tc| tc.get("ids")).and_then(Value::as_array)
    {
        let parsed: Vec<String> =
            ids.iter().filter_map(Value::as_str).map(ToString::to_string).collect();
        if !parsed.is_empty() {
            out.push(LiveEvent::ToolCancel { ids: parsed });
        }
    }
    if let Some(update) = v.get("sessionResumptionUpdate")
        && let Some(handle) = update.get("newHandle").and_then(Value::as_str)
        && !handle.trim().is_empty()
        && handle.len() <= MAX_RESUMPTION_HANDLE_BYTES
    {
        let resumable = update.get("resumable").and_then(Value::as_bool).unwrap_or(false);
        out.push(LiveEvent::SessionResumption {
            handle: crate::LiveSecret::new(handle.to_string()),
            resumable,
        });
    }
    if let Some(go_away) = v.get("goAway") {
        let time_left_ms = go_away.get("timeLeft").and_then(|tl| {
            tl.as_str()
                .and_then(parse_protobuf_duration_ms)
                .or_else(|| tl.as_u64().map(|s| s.min(86_400).saturating_mul(1000)))
        });
        out.push(LiveEvent::GoAway { time_left_ms });
    }
    out
}

#[async_trait]
impl LiveBackend for GeminiLiveBackend {
    fn name(&self) -> &str {
        &self.name
    }

    fn endpoint_url(&self) -> Option<&str> {
        Some(&self.endpoint)
    }

    fn max_fps(&self) -> f32 {
        1.0
    }

    fn audio_rate(&self) -> u32 {
        16_000
    }

    fn full_duplex(&self) -> bool {
        true
    }

    fn supports_delta_crop(&self) -> bool {
        true
    }

    fn take_events(&self) -> Option<mpsc::Receiver<LiveEvent>> {
        self.rx.lock().take()
    }

    async fn send_audio(&self, pcm: &[u8], rate: u32) -> Result<(), LiveError> {
        let converted = resample_pcm16(pcm, rate, 16_000);
        let b64 = base64::engine::general_purpose::STANDARD.encode(&converted);
        self.send_json(json!({
            "realtimeInput": {
                "mediaChunks": [{
                    "mimeType": "audio/pcm;rate=16000",
                    "data": b64
                }]
            }
        }))
        .await
    }

    async fn send_text(&self, text: &str) -> Result<(), LiveError> {
        self.send_json(json!({
            "clientContent": {
                "turns": [{
                    "role": "user",
                    "parts": [{ "text": text }]
                }],
                "turnComplete": true
            }
        }))
        .await
    }

    async fn send_image(&self, jpeg: &[u8]) -> Result<(), LiveError> {
        GeminiLiveBackend::send_image(self, jpeg).await
    }

    async fn send_image_with_caption(
        &self,
        jpeg: &[u8],
        caption: Option<&str>,
    ) -> Result<(), LiveError> {
        // Base64-encode before enqueueing and send caption + JPEG as one atomic batch
        // so concurrent senders/cancels can never interleave or emit an orphan caption.
        let b64 = base64::engine::general_purpose::STANDARD.encode(jpeg);
        let media = json!({
            "realtimeInput": {
                "mediaChunks": [{
                    "mimeType": "image/jpeg",
                    "data": b64
                }]
            }
        });
        if let Some(note) = caption.filter(|s| !s.trim().is_empty()) {
            let safe_note = scrub_live_secret(note, self.api_key.as_deref());
            let cap = json!({
                "clientContent": {
                    "turns": [{
                        "role": "user",
                        "parts": [{ "text": safe_note }]
                    }],
                    "turnComplete": false
                }
            });
            self.send_json_batch(vec![cap, media]).await
        } else {
            self.send_json(media).await
        }
    }

    async fn send_tool_result(
        &self,
        call_id: &str,
        name: &str,
        output: &Value,
    ) -> Result<(), LiveError> {
        self.send_json(json!({
            "toolResponse": {
                "functionResponses": [{
                    "id": call_id,
                    "name": name,
                    "response": { "output": output }
                }]
            }
        }))
        .await
    }

    fn shutdown_sync(&self) {
        if let Some(h) = self.writer_task.lock().take() {
            h.abort();
        }
        if let Some(h) = self.reader_task.lock().take() {
            h.abort();
        }
    }

    async fn close(&self) -> Result<(), LiveError> {
        let _ = tokio::time::timeout(
            Duration::from_millis(250),
            self.tx.send(vec![Message::Close(None)]),
        )
        .await;
        tokio::time::sleep(Duration::from_millis(25)).await;
        self.shutdown_sync();
        Ok(())
    }
}

impl Drop for GeminiLiveBackend {
    fn drop(&mut self) {
        if let Some(h) = self.writer_task.lock().take() {
            h.abort();
        }
        if let Some(h) = self.reader_task.lock().take() {
            h.abort();
        }
    }
}
