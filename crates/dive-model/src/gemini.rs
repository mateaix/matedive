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

/// Streaming adapter for Gemini `streamGenerateContent?alt=sse`.
/// Sends credentials via `x-goog-api-key` header (never in the query string) and
/// defaults to `CoordinateSpace::Norm1000`.
pub struct GeminiProvider {
    name: String,
    model: String,
    endpoint: Url,
    api_key: Option<String>,
    coord_space: CoordinateSpace,
    tuning: TuningProfile,
    vision_max_edge: u32,
    client: reqwest::Client,
}

fn validate_model_name(model: &str) -> Result<(), ProviderError> {
    if model.is_empty()
        || model.starts_with('.')
        || model == ".."
        || !model.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err(ProviderError::Fatal(
            "invalid Gemini model name (only [A-Za-z0-9._-] allowed, no leading dot)".to_string(),
        ));
    }
    Ok(())
}

impl GeminiProvider {
    pub fn new(cfg: ProviderConfig) -> Result<Self, ProviderError> {
        let model = cfg.model.trim().to_string();
        validate_model_name(&model)?;
        let base = cfg.validate_url()?;
        let base_str = base.as_str().trim_end_matches('/');
        let endpoint_str =
            format!("{base_str}/v1beta/models/{model}:streamGenerateContent?alt=sse");
        let endpoint = Url::parse(&endpoint_str)
            .map_err(|_| ProviderError::Fatal("invalid Gemini endpoint URL".to_string()))?;
        let client = build_http_client(&endpoint, cfg.effective_timeout_secs())?;
        let api_key =
            cfg.api_key.as_ref().filter(|k| !k.is_empty()).map(|k| k.expose().to_string());
        Ok(Self {
            name: format!("gemini:{model}"),
            model,
            endpoint,
            api_key,
            coord_space: cfg.effective_coordinate_space(),
            tuning: cfg.tuning,
            vision_max_edge: cfg.effective_vision_max_edge(),
            client,
        })
    }

    pub fn model(&self) -> &str {
        &self.model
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
        let mut contents = Vec::with_capacity(non_system.len());
        for (idx, msg) in non_system.iter().enumerate() {
            let role = match msg.role {
                Role::User => "user",
                Role::Assistant => "model",
                Role::System => continue,
            };
            let mut parts = vec![json!({ "text": msg.content })];
            if Some(idx) == last_user_idx {
                for img in &req.images {
                    let b64 = base64::engine::general_purpose::STANDARD.encode(&img.jpeg);
                    parts.push(json!({
                        "inlineData": {
                            "mimeType": "image/jpeg",
                            "data": b64
                        }
                    }));
                }
            }
            contents.push(json!({ "role": role, "parts": parts }));
        }
        let model_lower = self.model.to_ascii_lowercase();
        let thinking_budget =
            if model_lower.contains("gemini-2.5-flash") && !model_lower.contains("lite") {
                Some(match self.tuning {
                    TuningProfile::Fast | TuningProfile::Balanced => 0u32,
                    TuningProfile::Detailed => 2048u32,
                })
            } else {
                None
            };
        let max_output = match thinking_budget {
            Some(b) if b > 0 => req.max_tokens.max(b + 1024),
            _ => req.max_tokens.max(1),
        };
        let mut gen_cfg = json!({ "maxOutputTokens": max_output });
        if let Some(budget) = thinking_budget {
            gen_cfg["thinkingConfig"] = json!({ "thinkingBudget": budget });
        }
        let mut payload = json!({
            "contents": contents,
            "generationConfig": gen_cfg
        });
        if !system_parts.is_empty() {
            payload["systemInstruction"] = json!({
                "parts": [{ "text": system_parts.join("\n\n") }]
            });
        }
        payload
    }
}

#[async_trait]
impl Provider for GeminiProvider {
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
        let mut http = self.client.post(self.endpoint.clone()).json(&self.build_payload(&req));
        if let Some(key) = &self.api_key {
            http = http.header("x-goog-api-key", key);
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
        Ok(crate::openai::sse_unfold_stream(resp, api_key, |ev, state| {
            let v: Value = serde_json::from_str(&ev.data).map_err(|_| {
                ProviderError::Fatal("malformed JSON in Gemini SSE chunk".to_string())
            })?;
            let mut out = Vec::new();
            if let Some(cand) = v.get("candidates").and_then(|c| c.get(0)) {
                if let Some(parts) =
                    cand.get("content").and_then(|c| c.get("parts")).and_then(Value::as_array)
                {
                    for p in parts {
                        if p.get("thought").and_then(Value::as_bool) == Some(true) {
                            continue;
                        }
                        if let Some(t) = p.get("text").and_then(Value::as_str)
                            && !t.is_empty()
                        {
                            out.push(StreamChunk::Plain(t.to_string()));
                        }
                    }
                }
                if let Some(reason) = cand.get("finishReason").and_then(Value::as_str) {
                    state.saw_terminal = true;
                    match reason {
                        "STOP" => {}
                        "MAX_TOKENS" => state.truncated = true,
                        other => {
                            return Err(ProviderError::Fatal(format!(
                                "Gemini stream terminated with finishReason={other}"
                            )));
                        }
                    }
                }
            }
            Ok(out)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Message, ProviderKind};

    #[test]
    fn gemini_payload_sets_thinking_budget_only_on_25_flash() {
        let req = StreamRequest {
            messages: vec![Message { role: Role::User, content: "go".into() }],
            images: vec![],
            max_tokens: 128,
        };
        let mut fast = ProviderConfig::new(ProviderKind::Gemini, "gemini-2.5-flash");
        fast.tuning = TuningProfile::Fast;
        let p_fast = GeminiProvider::new(fast).unwrap();
        assert_eq!(p_fast.vision_max_edge(), Some(1024));
        assert_eq!(
            p_fast.build_payload(&req)["generationConfig"]["thinkingConfig"]["thinkingBudget"],
            0
        );

        let mut bal = ProviderConfig::new(ProviderKind::Gemini, "gemini-2.5-flash");
        bal.tuning = TuningProfile::Balanced;
        let p_bal = GeminiProvider::new(bal).unwrap();
        assert_eq!(
            p_bal.build_payload(&req)["generationConfig"]["thinkingConfig"]["thinkingBudget"],
            0
        );

        let mut det = ProviderConfig::new(ProviderKind::Gemini, "gemini-2.5-flash");
        det.tuning = TuningProfile::Detailed;
        let p_det = GeminiProvider::new(det).unwrap();
        let det_payload = p_det.build_payload(&req);
        assert_eq!(det_payload["generationConfig"]["thinkingConfig"]["thinkingBudget"], 2048);
        assert!(det_payload["generationConfig"]["maxOutputTokens"].as_u64().unwrap() >= 3072);

        let mut pro = ProviderConfig::new(ProviderKind::Gemini, "gemini-2.5-pro");
        pro.tuning = TuningProfile::Fast;
        let p_pro = GeminiProvider::new(pro).unwrap();
        assert!(p_pro.build_payload(&req)["generationConfig"].get("thinkingConfig").is_none());

        let mut lite = ProviderConfig::new(ProviderKind::Gemini, "gemini-2.5-flash-lite");
        lite.tuning = TuningProfile::Fast;
        let p_lite = GeminiProvider::new(lite).unwrap();
        assert!(p_lite.build_payload(&req)["generationConfig"].get("thinkingConfig").is_none());
    }
}
