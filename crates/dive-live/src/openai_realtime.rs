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

/// Full-duplex WebSocket adapter for the OpenAI Realtime API (`24kHz` PCM16 mono).
/// Credentials are transmitted strictly via `Authorization: Bearer` header.
pub struct OpenAIRealtimeBackend {
    name: String,
    endpoint: String,
    tx: mpsc::Sender<Message>,
    rx: Mutex<Option<mpsc::Receiver<LiveEvent>>>,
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

        let (out_tx, mut out_rx) = mpsc::channel::<Message>(64);
        let (ev_tx, ev_rx) = mpsc::channel::<LiveEvent>(128);

        let writer_task = tokio::spawn(async move {
            while let Some(msg) = out_rx.recv().await {
                if sink.send(msg).await.is_err() {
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
        out_tx
            .send(Message::Text(session_update.to_string().into()))
            .await
            .map_err(|_| LiveError::NotConnected)?;

        Ok(Self {
            name: format!("openai-realtime:{model}"),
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

    pub async fn commit_audio(&self) -> Result<(), LiveError> {
        self.send_json(json!({ "type": "input_audio_buffer.commit" })).await
    }

    pub async fn interrupt(&self) -> Result<(), LiveError> {
        self.send_json(json!({ "type": "response.cancel" })).await
    }

    async fn send_json(&self, val: Value) -> Result<(), LiveError> {
        self.tx.send(Message::Text(val.to_string().into())).await.map_err(|_| {
            LiveError::Backend(scrub_live_secret("live send closed", self.api_key.as_deref()))
        })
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
        "conversation.item.input_audio_transcription.completed" => {
            if let Some(t) = v.get("transcript").and_then(Value::as_str) {
                out.push(LiveEvent::TranscriptIn {
                    text: scrub_live_secret(t, secret),
                    is_final: true,
                });
            }
        }
        "response.audio_transcript.delta" => {
            if let Some(t) = v.get("delta").and_then(Value::as_str) {
                out.push(LiveEvent::TranscriptOut { text: scrub_live_secret(t, secret) });
            }
        }
        "response.audio.delta" => {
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
            if let Some(u) = v.get("response").and_then(|r| r.get("usage")) {
                out.push(LiveEvent::Usage(Usage {
                    in_text: u.get("input_tokens").and_then(Value::as_u64).unwrap_or(0),
                    in_audio: u
                        .get("input_token_details")
                        .and_then(|d| d.get("audio_tokens"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0),
                    in_image: 0,
                    out_text: u.get("output_tokens").and_then(Value::as_u64).unwrap_or(0),
                    out_audio: u
                        .get("output_token_details")
                        .and_then(|d| d.get("audio_tokens"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0),
                }));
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
        0.0
    }

    fn audio_rate(&self) -> u32 {
        24_000
    }

    fn full_duplex(&self) -> bool {
        true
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
        self.send_json(json!({
            "type": "conversation.item.create",
            "item": {
                "type": "message",
                "role": "user",
                "content": [{ "type": "input_text", "text": text }]
            }
        }))
        .await?;
        self.send_json(json!({ "type": "response.create" })).await
    }

    async fn send_tool_result(
        &self,
        call_id: &str,
        _name: &str,
        output: &Value,
    ) -> Result<(), LiveError> {
        self.send_json(json!({
            "type": "conversation.item.create",
            "item": {
                "type": "function_call_output",
                "call_id": call_id,
                "output": serde_json::to_string(output).unwrap_or_else(|_| "{}".into())
            }
        }))
        .await?;
        self.send_json(json!({ "type": "response.create" })).await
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
        let _ =
            tokio::time::timeout(Duration::from_millis(250), self.tx.send(Message::Close(None)))
                .await;
        tokio::time::sleep(Duration::from_millis(25)).await;
        self.shutdown_sync();
        Ok(())
    }
}

impl Drop for OpenAIRealtimeBackend {
    fn drop(&mut self) {
        if let Some(h) = self.writer_task.lock().take() {
            h.abort();
        }
        if let Some(h) = self.reader_task.lock().take() {
            h.abort();
        }
    }
}
