use crate::config::{
    ProviderConfig, build_http_client, classify_http_error, read_error_snippet, scrub_secret,
};
use crate::{Provider, ProviderError, ProviderStream, Role, StreamChunk, StreamRequest};
use async_trait::async_trait;
use base64::Engine;
use dive_protocol::CoordinateSpace;
use serde_json::{Value, json};
use url::Url;

const ANTHROPIC_VERSION: &str = "2023-06-01";

/// Streaming adapter for Anthropic Messages API (`/v1/messages`).
pub struct AnthropicProvider {
    name: String,
    model: String,
    endpoint: Url,
    api_key: Option<String>,
    coord_space: CoordinateSpace,
    client: reqwest::Client,
}

impl AnthropicProvider {
    pub fn new(cfg: ProviderConfig) -> Result<Self, ProviderError> {
        let base = cfg.validate_url()?;
        let base_str = base.as_str().trim_end_matches('/');
        let endpoint_str = if base_str.ends_with("/v1") {
            format!("{base_str}/messages")
        } else {
            format!("{base_str}/v1/messages")
        };
        let endpoint = Url::parse(&endpoint_str)
            .map_err(|_| ProviderError::Fatal("invalid Anthropic endpoint URL".to_string()))?;
        let client = build_http_client(&endpoint, cfg.effective_timeout_secs())?;
        let model = cfg.model.trim().to_string();
        let api_key =
            cfg.api_key.as_ref().filter(|k| !k.is_empty()).map(|k| k.expose().to_string());
        Ok(Self {
            name: format!("anthropic:{model}"),
            model,
            endpoint,
            api_key,
            coord_space: cfg.effective_coordinate_space(),
            client,
        })
    }

    fn build_payload(&self, req: &StreamRequest) -> Value {
        let mut system_parts = Vec::new();
        let non_system: Vec<_> = req
            .messages
            .iter()
            .filter(|m| {
                if m.role == Role::System {
                    system_parts.push(m.content.as_str());
                    false
                } else {
                    true
                }
            })
            .collect();
        let last_user_idx = non_system.iter().rposition(|m| m.role == Role::User);
        let mut messages = Vec::with_capacity(non_system.len());
        for (idx, msg) in non_system.iter().enumerate() {
            let role = match msg.role {
                Role::User => "user",
                Role::Assistant => "assistant",
                Role::System => continue,
            };
            if Some(idx) == last_user_idx && !req.images.is_empty() {
                let mut content = Vec::with_capacity(req.images.len() + 1);
                for img in &req.images {
                    let b64 = base64::engine::general_purpose::STANDARD.encode(&img.jpeg);
                    content.push(json!({
                        "type": "image",
                        "source": {
                            "type": "base64",
                            "media_type": "image/jpeg",
                            "data": b64
                        }
                    }));
                }
                content.push(json!({ "type": "text", "text": msg.content }));
                messages.push(json!({ "role": role, "content": content }));
            } else {
                messages.push(json!({ "role": role, "content": msg.content }));
            }
        }
        let mut payload = json!({
            "model": self.model,
            "max_tokens": req.max_tokens.max(1),
            "stream": true,
            "messages": messages,
        });
        if !system_parts.is_empty() {
            payload["system"] = json!(system_parts.join("\n\n"));
        }
        payload
    }
}

#[async_trait]
impl Provider for AnthropicProvider {
    fn name(&self) -> &str {
        &self.name
    }

    fn coordinate_space(&self) -> CoordinateSpace {
        self.coord_space
    }

    fn endpoint_url(&self) -> Option<&str> {
        Some(self.endpoint.as_str())
    }

    async fn stream(&self, req: StreamRequest) -> Result<ProviderStream, ProviderError> {
        let mut http = self
            .client
            .post(self.endpoint.clone())
            .header("anthropic-version", ANTHROPIC_VERSION)
            .json(&self.build_payload(&req));
        if let Some(key) = &self.api_key {
            http = http.header("x-api-key", key);
        }
        let resp = http.send().await.map_err(|e| {
            let msg = scrub_secret(&e.to_string(), self.api_key.as_deref());
            ProviderError::Transient(format!("request failed: {msg}"))
        })?;
        let status = resp.status();
        if !status.is_success() {
            let body = read_error_snippet(resp).await;
            return Err(classify_http_error(status, &body, self.api_key.as_deref()));
        }

        let api_key = self.api_key.clone();
        let err_key = api_key.clone();
        Ok(crate::openai::sse_unfold_stream(resp, api_key, move |ev, state| {
            let v: Value = serde_json::from_str(&ev.data).map_err(|_| {
                ProviderError::Fatal("malformed JSON in Anthropic SSE chunk".to_string())
            })?;
            let kind = ev.event.as_deref().or_else(|| v.get("type").and_then(Value::as_str));
            let mut out = Vec::new();
            match kind {
                Some("content_block_delta") => {
                    if let Some(delta) = v.get("delta")
                        && delta.get("type").and_then(Value::as_str) == Some("text_delta")
                        && let Some(text) = delta.get("text").and_then(Value::as_str)
                        && !text.is_empty()
                    {
                        out.push(StreamChunk::Plain(text.to_string()));
                    }
                }
                Some("message_delta") => {
                    if v.get("delta").and_then(|d| d.get("stop_reason")).and_then(Value::as_str)
                        == Some("max_tokens")
                    {
                        state.truncated = true;
                    }
                }
                Some("message_stop") => {
                    state.saw_terminal = true;
                    state.finished = true;
                    out.push(StreamChunk::Done { truncated: state.truncated });
                }
                Some("error") => {
                    let err_type =
                        v.get("error").and_then(|e| e.get("type")).and_then(Value::as_str);
                    let msg = v
                        .get("error")
                        .and_then(|e| e.get("message"))
                        .and_then(Value::as_str)
                        .unwrap_or("anthropic stream error");
                    let clean = scrub_secret(msg, err_key.as_deref());
                    return if matches!(
                        err_type,
                        Some(
                            "authentication_error"
                                | "permission_error"
                                | "invalid_request_error"
                                | "not_found_error"
                        )
                    ) {
                        Err(ProviderError::Fatal(clean))
                    } else {
                        Err(ProviderError::Transient(clean))
                    };
                }
                _ => {}
            }
            Ok(out)
        }))
    }
}
