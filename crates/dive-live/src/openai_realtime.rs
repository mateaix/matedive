use crate::config::{LiveConfig, MAX_LIVE_MSG_BYTES, scrub_live_secret};
use crate::{LiveBackend, LiveError, LiveEvent, Usage, resample_pcm16};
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

/// Maximum number of image conversation items retained in OpenAI Realtime context.
/// Every image item stays in the 128K context and is re-billed on subsequent turns, so
/// older items are evicted atomically via `conversation.item.delete`.
const MAX_IMAGE_ITEMS: usize = 2;

#[derive(Default)]
struct ImageHistory {
    seq: u64,
    items: Vec<String>,
    crops_since_full: usize,
}

/// Full-duplex WebSocket adapter for the OpenAI Realtime API (`24kHz` PCM16 mono).
/// Credentials are transmitted strictly via `Authorization: Bearer` header.
pub struct OpenAIRealtimeBackend {
    name: String,
    endpoint: String,
    tx: mpsc::Sender<Vec<Message>>,
    rx: Mutex<Option<mpsc::Receiver<LiveEvent>>>,
    image_state: Mutex<ImageHistory>,
    image_send_lock: tokio::sync::Mutex<()>,
    reader_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    writer_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    api_key: Option<String>,
}

impl OpenAIRealtimeBackend {
    pub async fn connect(cfg: LiveConfig) -> Result<Self, LiveError> {
        let model = cfg.validate_model_name()?;
        let mut url = cfg.validate_ws_url()?;
        let endpoint_clean = url.as_str().to_string();
        if !url.query_pairs().any(|(k, _)| k == "model") {
            url.query_pairs_mut().append_pair("model", &model);
        }
        let api_key =
            cfg.api_key.as_ref().filter(|k| !k.is_empty()).map(|k| k.expose().to_string());

        let mut req = url
            .as_str()
            .into_client_request()
            .map_err(|_| LiveError::Backend("failed to build Realtime WS request".into()))?;
        req.headers_mut().insert("OpenAI-Beta", HeaderValue::from_static("realtime=v1"));
        if let Some(key) = &api_key {
            let val = HeaderValue::from_str(&format!("Bearer {key}"))
                .map_err(|_| LiveError::Backend("invalid API key header characters".into()))?;
            req.headers_mut().insert("Authorization", val);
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
                        for ev in parse_realtime_event(&txt, key_for_reader.as_deref()) {
                            let _ = ev_tx.send(ev).await;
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

        let tools: Vec<Value> = crate::live_tool_declarations()
            .into_iter()
            .map(|t| {
                json!({
                    "type": "function",
                    "name": t["name"],
                    "description": t["description"],
                    "parameters": t["parameters"]
                })
            })
            .collect();
        let session_update = json!({
            "type": "session.update",
            "session": {
                "modalities": ["text", "audio"],
                "instructions": cfg.system_instruction.unwrap_or_else(|| "You are MateDive, a concise Computer Use Agent.".into()),
                "voice": cfg.voice.unwrap_or_else(|| "alloy".into()),
                "input_audio_format": "pcm16",
                "output_audio_format": "pcm16",
                "turn_detection": { "type": "server_vad" },
                "tools": tools
            }
        });
        let session_update_str = session_update.to_string();
        if session_update_str.len() > MAX_LIVE_MSG_BYTES {
            return Err(LiveError::Backend("session.update exceeded live message size cap".into()));
        }
        out_tx
            .send(vec![Message::Text(session_update_str.into())])
            .await
            .map_err(|_| LiveError::NotConnected)?;

        Ok(Self {
            name: format!("openai-realtime:{model}"),
            endpoint: endpoint_clean,
            tx: out_tx,
            rx: Mutex::new(Some(ev_rx)),
            image_state: Mutex::new(ImageHistory::default()),
            image_send_lock: tokio::sync::Mutex::new(()),
            reader_task: Mutex::new(Some(reader_task)),
            writer_task: Mutex::new(Some(writer_task)),
            api_key,
        })
    }

    pub fn take_events(&self) -> Option<mpsc::Receiver<LiveEvent>> {
        self.rx.lock().take()
    }

    pub async fn send_image(&self, jpeg: &[u8]) -> Result<(), LiveError> {
        self.send_image_with_caption(jpeg, None).await
    }

    pub async fn commit_audio(&self) -> Result<(), LiveError> {
        self.send_json(json!({ "type": "input_audio_buffer.commit" })).await
    }

    pub async fn interrupt(&self) -> Result<(), LiveError> {
        self.send_json(json!({ "type": "response.cancel" })).await
    }

    fn closed_err(&self) -> LiveError {
        LiveError::Backend(scrub_live_secret("live send closed", self.api_key.as_deref()))
    }

    async fn send_json(&self, val: Value) -> Result<(), LiveError> {
        self.send_json_batch(vec![val]).await
    }

    async fn send_json_batch(&self, vals: Vec<Value>) -> Result<(), LiveError> {
        let mut msgs = Vec::with_capacity(vals.len());
        for val in vals {
            let text = val.to_string();
            if text.len() > MAX_LIVE_MSG_BYTES {
                return Err(LiveError::Backend("live message exceeded size cap".into()));
            }
            msgs.push(Message::Text(text.into()));
        }
        self.tx.send(msgs).await.map_err(|_| self.closed_err())
    }
}

fn parse_realtime_event(raw: &str, secret: Option<&str>) -> Vec<LiveEvent> {
    let Ok(v) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    let Some(typ) = v.get("type").and_then(Value::as_str) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    match typ {
        "input_audio_buffer.speech_started" => out.push(LiveEvent::Activity { active: true }),
        "input_audio_buffer.speech_stopped" => out.push(LiveEvent::Activity { active: false }),
        "conversation.item.input_audio_transcription.delta" => {
            if let Some(t) = v.get("delta").and_then(Value::as_str) {
                out.push(LiveEvent::TranscriptIn {
                    text: scrub_live_secret(t, secret),
                    is_final: false,
                });
            }
        }
        "conversation.item.input_audio_transcription.completed" => {
            if let Some(t) = v.get("transcript").and_then(Value::as_str) {
                out.push(LiveEvent::TranscriptIn {
                    text: scrub_live_secret(t, secret),
                    is_final: true,
                });
            }
        }
        "response.audio_transcript.delta"
        | "response.output_audio_transcript.delta"
        | "response.output_text.delta" => {
            if let Some(t) = v.get("delta").and_then(Value::as_str) {
                out.push(LiveEvent::TranscriptOut { text: scrub_live_secret(t, secret) });
            }
        }
        "response.audio.delta" | "response.output_audio.delta" => {
            if let Some(b64) = v.get("delta").and_then(Value::as_str)
                && let Ok(pcm) = base64::engine::general_purpose::STANDARD.decode(b64)
            {
                out.push(LiveEvent::AudioOut { pcm_24k: Bytes::from(pcm) });
            }
        }
        "response.function_call_arguments.done" => {
            if let (Some(call_id), Some(name)) =
                (v.get("call_id").and_then(Value::as_str), v.get("name").and_then(Value::as_str))
            {
                out.push(LiveEvent::ToolCall {
                    call_id: call_id.to_string(),
                    name: name.to_string(),
                    args: v
                        .get("arguments")
                        .and_then(Value::as_str)
                        .and_then(|s| serde_json::from_str(s).ok())
                        .unwrap_or(Value::Null),
                });
            }
        }
        "response.cancelled" => out.push(LiveEvent::Interrupted),
        "response.done" => {
            if let Some(resp) = v.get("response") {
                if resp.get("status").and_then(Value::as_str) == Some("cancelled") {
                    out.push(LiveEvent::Interrupted);
                }
                if let Some(u) = resp.get("usage") {
                    let in_details = u
                        .get("input_token_details")
                        .and_then(Value::as_object)
                        .filter(|m| !m.is_empty());
                    let out_details = u
                        .get("output_token_details")
                        .and_then(Value::as_object)
                        .filter(|m| !m.is_empty());
                    let in_text = in_details
                        .and_then(|d| d.get("text_tokens"))
                        .and_then(Value::as_u64)
                        .unwrap_or_else(|| {
                            if in_details.is_none() {
                                u.get("input_tokens").and_then(Value::as_u64).unwrap_or(0)
                            } else {
                                0
                            }
                        });
                    let out_text = out_details
                        .and_then(|d| d.get("text_tokens"))
                        .and_then(Value::as_u64)
                        .unwrap_or_else(|| {
                            if out_details.is_none() {
                                u.get("output_tokens").and_then(Value::as_u64).unwrap_or(0)
                            } else {
                                0
                            }
                        });
                    out.push(LiveEvent::Usage(Usage {
                        in_text,
                        in_audio: in_details
                            .and_then(|d| d.get("audio_tokens"))
                            .and_then(Value::as_u64)
                            .unwrap_or(0),
                        in_image: in_details
                            .and_then(|d| d.get("image_tokens"))
                            .and_then(Value::as_u64)
                            .unwrap_or(0),
                        out_text,
                        out_audio: out_details
                            .and_then(|d| d.get("audio_tokens"))
                            .and_then(Value::as_u64)
                            .unwrap_or(0),
                    }));
                }
            }
            out.push(LiveEvent::TurnComplete);
        }
        "error" => {
            let msg = v
                .get("error")
                .and_then(|e| e.get("message"))
                .and_then(Value::as_str)
                .unwrap_or("realtime error");
            out.push(LiveEvent::Error(scrub_live_secret(msg, secret)));
        }
        _ => {}
    }
    out
}

#[async_trait]
impl LiveBackend for OpenAIRealtimeBackend {
    fn name(&self) -> &str {
        &self.name
    }

    fn endpoint_url(&self) -> Option<&str> {
        Some(&self.endpoint)
    }

    fn max_fps(&self) -> f32 {
        // Every frame is stored as a separate conversation item billed on each reply.
        0.5
    }

    fn audio_rate(&self) -> u32 {
        24_000
    }

    fn full_duplex(&self) -> bool {
        true
    }

    fn supports_delta_crop(&self) -> bool {
        true
    }

    fn accepts_delta_crop(&self) -> bool {
        let state = self.image_state.lock();
        !state.items.is_empty() && state.crops_since_full + 1 < MAX_IMAGE_ITEMS
    }

    fn take_events(&self) -> Option<mpsc::Receiver<LiveEvent>> {
        self.rx.lock().take()
    }

    async fn send_audio(&self, pcm: &[u8], rate: u32) -> Result<(), LiveError> {
        let converted = resample_pcm16(pcm, rate, 24_000);
        let b64 = base64::engine::general_purpose::STANDARD.encode(&converted);
        self.send_json(json!({ "type": "input_audio_buffer.append", "audio": b64 })).await
    }

    async fn send_text(&self, text: &str) -> Result<(), LiveError> {
        self.send_json_batch(vec![
            json!({
                "type": "conversation.item.create",
                "item": {
                    "type": "message",
                    "role": "user",
                    "content": [{ "type": "input_text", "text": text }]
                }
            }),
            json!({ "type": "response.create" }),
        ])
        .await
    }

    async fn send_image(&self, jpeg: &[u8]) -> Result<(), LiveError> {
        self.send_image_with_caption(jpeg, None).await
    }

    async fn send_image_with_caption(
        &self,
        jpeg: &[u8],
        caption: Option<&str>,
    ) -> Result<(), LiveError> {
        if jpeg.is_empty() {
            return Err(LiveError::Backend("image payload is empty".into()));
        }
        let caption_opt = caption.filter(|s| !s.trim().is_empty());
        let is_crop = caption_opt.is_some();
        // Pre-check base64 + raw caption length before scrubbing, encoding, or reserving a slot.
        let est_b64 = jpeg.len().div_ceil(3).saturating_mul(4);
        let caption_len = caption_opt.map_or(0, str::len);
        if est_b64 >= MAX_LIVE_MSG_BYTES
            || caption_len >= MAX_LIVE_MSG_BYTES
            || est_b64.saturating_add(caption_len) >= MAX_LIVE_MSG_BYTES
        {
            return Err(LiveError::Backend("image payload exceeded live message size cap".into()));
        }
        let b64 = base64::engine::general_purpose::STANDARD.encode(jpeg);
        let mut content = Vec::with_capacity(2);
        if let Some(note) = caption_opt {
            let safe_note = scrub_live_secret(note, self.api_key.as_deref());
            content.push(json!({ "type": "input_text", "text": safe_note }));
        }
        content.push(json!({
            "type": "input_image",
            "image_url": format!("data:image/jpeg;base64,{b64}")
        }));

        // Serialize reserve().await + image_state transition + permit.send() so concurrent
        // callers can never invert create/delete FIFO wire ordering on the mpsc channel.
        let _send_guard = self.image_send_lock.lock().await;
        let next_seq = self.image_state.lock().seq.saturating_add(1);
        let item_id = format!("img_{next_seq:06}");
        let create_str = json!({
            "type": "conversation.item.create",
            "item": {
                "id": item_id,
                "type": "message",
                "role": "user",
                "content": content
            }
        })
        .to_string();
        if create_str.len() > MAX_LIVE_MSG_BYTES {
            return Err(LiveError::Backend("live message exceeded size cap".into()));
        }

        let permit = self.tx.reserve().await.map_err(|_| self.closed_err())?;
        let msgs = {
            let mut state = self.image_state.lock();
            state.seq = next_seq;
            let mut batch = Vec::with_capacity(MAX_IMAGE_ITEMS + 1);
            batch.push(Message::Text(create_str.into()));
            // When rebasing onto a fresh full frame after dependent crops, retire crops
            // in reverse order before their base image so no orphan crop remains in context.
            let rebase = state.crops_since_full > 0 && !is_crop;
            while !state.items.is_empty() && (rebase || state.items.len() >= MAX_IMAGE_ITEMS) {
                let old_id = if rebase {
                    state.items.pop().expect("non-empty checked above")
                } else {
                    state.items.remove(0)
                };
                let del = json!({
                    "type": "conversation.item.delete",
                    "item_id": old_id
                });
                batch.push(Message::Text(del.to_string().into()));
            }
            state.items.push(item_id);
            state.crops_since_full = if is_crop { state.crops_since_full + 1 } else { 0 };
            batch
        };
        permit.send(msgs);
        Ok(())
    }

    async fn send_tool_result(
        &self,
        call_id: &str,
        _name: &str,
        output: &Value,
    ) -> Result<(), LiveError> {
        self.send_json_batch(vec![
            json!({
                "type": "conversation.item.create",
                "item": {
                    "type": "function_call_output",
                    "call_id": call_id,
                    "output": serde_json::to_string(output).unwrap_or_else(|_| "{}".into())
                }
            }),
            json!({ "type": "response.create" }),
        ])
        .await
    }

    async fn interrupt(&self) -> Result<(), LiveError> {
        OpenAIRealtimeBackend::interrupt(self).await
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

impl Drop for OpenAIRealtimeBackend {
    fn drop(&mut self) {
        self.shutdown_sync();
    }
}
