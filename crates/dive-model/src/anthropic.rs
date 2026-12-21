use crate::catalog::matches_trusted_origin;
use crate::config::{
    ProviderConfig, TuningProfile, build_http_client, classify_http_error, read_error_snippet,
    scrub_secret,
};
use crate::{Provider, ProviderError, ProviderStream, Role, StreamChunk, StreamRequest};
use async_trait::async_trait;
use base64::Engine;
use dive_protocol::CoordinateSpace;
use serde_json::{Value, json};
use url::Url;

const ANTHROPIC_VERSION: &str = "2023-06-01";
const ANTHROPIC_THINKING_BUDGET: u32 = 1024;

fn model_supports_thinking(model: &str) -> bool {
    let lower = model.to_ascii_lowercase();
    lower.contains("claude-3-7")
        || lower.contains("claude-sonnet-4")
        || lower.contains("claude-opus-4")
        || lower.contains("claude-haiku-4")
        || lower.contains("claude-4")
}

/// Streaming adapter for Anthropic Messages API (`/v1/messages`).
pub struct AnthropicProvider {
    name: String,
    model: String,
    endpoint: Url,
    is_official_anthropic: bool,
    api_key: Option<String>,
    coord_space: CoordinateSpace,
    tuning: TuningProfile,
    vision_max_edge: u32,
    prompt_caching: bool,
    client: reqwest::Client,
}

impl AnthropicProvider {
    pub fn new(cfg: ProviderConfig) -> Result<Self, ProviderError> {
        let base = cfg.validate_url()?;
        let base_str = base.as_str().trim_end_matches('/');
        let is_official_anthropic = matches_trusted_origin(base_str, "https://api.anthropic.com");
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
            is_official_anthropic,
            api_key,
            coord_space: cfg.effective_coordinate_space(),
            tuning: cfg.tuning,
            vision_max_edge: cfg.effective_vision_max_edge(),
            prompt_caching: cfg.prompt_caching,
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
        let enable_thinking =
            self.tuning.thinking_enabled() && model_supports_thinking(&self.model);
        let max_tokens = if enable_thinking {
            req.max_tokens.max(ANTHROPIC_THINKING_BUDGET + 1024)
        } else {
            req.max_tokens.max(1)
        };
        let mut payload = json!({
            "model": self.model,
            "max_tokens": max_tokens,
            "stream": true,
            "messages": messages,
        });
        if enable_thinking {
            payload["thinking"] = json!({
                "type": "enabled",
                "budget_tokens": ANTHROPIC_THINKING_BUDGET
            });
        }
        if !system_parts.is_empty() {
            let sys_text = system_parts.join("\n\n");
            if self.prompt_caching && self.is_official_anthropic {
                payload["system"] = json!([{
                    "type": "text",
                    "text": sys_text,
                    "cache_control": { "type": "ephemeral" }
                }]);
            } else {
                payload["system"] = json!(sys_text);
            }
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

    fn vision_max_edge(&self) -> Option<u32> {
        Some(self.vision_max_edge)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Message, ProviderKind};

    fn sample_req() -> StreamRequest {
        StreamRequest {
            messages: vec![
                Message { role: Role::System, content: "sys".into() },
                Message { role: Role::User, content: "go".into() },
            ],
            images: vec![],
            max_tokens: 256,
        }
    }

    #[test]
    fn anthropic_payload_gates_prompt_caching_and_thinking() {
        let mut cfg = ProviderConfig::new(ProviderKind::Anthropic, "claude-sonnet-4-5");
        cfg.tuning = TuningProfile::Detailed;
        let p = AnthropicProvider::new(cfg).unwrap();
        assert_eq!(p.vision_max_edge(), Some(1568));
        let payload = p.build_payload(&sample_req());
        assert_eq!(payload["system"][0]["cache_control"]["type"], "ephemeral");
        assert_eq!(payload["thinking"]["type"], "enabled");
        assert_eq!(payload["thinking"]["budget_tokens"], 1024);
        assert!(payload["max_tokens"].as_u64().unwrap() >= 2048);

        // Older non-thinking model omits `thinking`, and prompt_caching=false emits bare string.
        let mut old = ProviderConfig::new(ProviderKind::Anthropic, "claude-3-haiku-20240307");
        old.tuning = TuningProfile::Detailed;
        old.prompt_caching = false;
        let p_old = AnthropicProvider::new(old).unwrap();
        let payload_old = p_old.build_payload(&sample_req());
        assert_eq!(payload_old["system"], "sys");
        assert!(payload_old.get("thinking").is_none());
    }
}
