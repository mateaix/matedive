use crate::catalog::matches_trusted_origin;
use crate::config::{
    ProviderConfig, ProviderKind, TuningProfile, build_http_client, classify_http_error,
    read_error_snippet, scrub_secret,
};
use crate::sse::SseParser;
use crate::{Provider, ProviderError, ProviderStream, Role, StreamChunk, StreamRequest};
use async_trait::async_trait;
use base64::Engine;
use dive_protocol::CoordinateSpace;
use futures_util::{StreamExt, stream};
use serde_json::{Value, json};
use std::collections::VecDeque;
use url::Url;

fn is_openai_reasoning_model(model: &str) -> bool {
    let lower = model.trim().to_ascii_lowercase();
    if lower.starts_with("o1-mini") || lower.starts_with("o1-preview") {
        return false;
    }
    lower.starts_with("o1")
        || lower.starts_with("o3")
        || lower.starts_with("o4")
        || lower.starts_with("gpt-5")
}

fn is_local_ollama_endpoint(url: &Url) -> bool {
    crate::catalog::is_loopback_base_url(url.as_str()) && url.port() == Some(11434)
}

fn is_ollama_suppressible_thinking_model(model: &str) -> bool {
    let lower = model.trim().to_ascii_lowercase();
    lower.starts_with("gemma4") || lower.starts_with("qwen3") || lower.starts_with("gpt-oss")
}

/// Streaming adapter for OpenAI Cloud and OpenAI-compatible servers
/// (Ollama, LM Studio, vLLM, OpenRouter, DeepSeek, Groq).
pub struct OpenAIProvider {
    name: String,
    model: String,
    endpoint: Url,
    is_official_openai: bool,
    is_local_ollama: bool,
    api_key: Option<String>,
    coord_space: CoordinateSpace,
    tuning: TuningProfile,
    vision_max_edge: u32,
    prompt_caching: bool,
    client: reqwest::Client,
}

impl OpenAIProvider {
    pub fn new(cfg: ProviderConfig) -> Result<Self, ProviderError> {
        let base = cfg.validate_url()?;
        let base_str = base.as_str().trim_end_matches('/');
        let is_official_openai = cfg.kind == ProviderKind::Openai
            && matches_trusted_origin(base_str, "https://api.openai.com/v1");
        let endpoint = Url::parse(&format!("{base_str}/chat/completions"))
            .map_err(|_| ProviderError::Fatal("invalid OpenAI endpoint URL".to_string()))?;
        let is_local_ollama =
            cfg.kind == ProviderKind::OpenaiCompat && is_local_ollama_endpoint(&endpoint);
        let client = build_http_client(&endpoint, cfg.effective_timeout_secs())?;
        let prefix = match cfg.kind {
            ProviderKind::OpenaiCompat => "openai-compat",
            _ => "openai",
        };
        let model = cfg.model.trim().to_string();
        let api_key =
            cfg.api_key.as_ref().filter(|k| !k.is_empty()).map(|k| k.expose().to_string());
        Ok(Self {
            name: format!("{prefix}:{model}"),
            model,
            endpoint,
            is_official_openai,
            is_local_ollama,
            api_key,
            coord_space: cfg.effective_coordinate_space(),
            tuning: cfg.tuning,
            vision_max_edge: cfg.effective_vision_max_edge(),
            prompt_caching: cfg.prompt_caching,
            client,
        })
    }

    fn build_payload(&self, req: &StreamRequest) -> Value {
        let last_user_idx = req.messages.iter().rposition(|m| m.role == Role::User);
        let mut messages = Vec::with_capacity(req.messages.len());
        for (idx, msg) in req.messages.iter().enumerate() {
            let role = match msg.role {
                Role::System => "system",
                Role::User => "user",
                Role::Assistant => "assistant",
            };
            if Some(idx) == last_user_idx && !req.images.is_empty() {
                let mut parts = vec![json!({ "type": "text", "text": msg.content })];
                for img in &req.images {
                    let b64 = base64::engine::general_purpose::STANDARD.encode(&img.jpeg);
                    parts.push(json!({
                        "type": "image_url",
                        "image_url": { "url": format!("data:image/jpeg;base64,{b64}") }
                    }));
                }
                messages.push(json!({ "role": role, "content": parts }));
            } else {
                messages.push(json!({ "role": role, "content": msg.content }));
            }
        }
        let is_reasoning = self.is_official_openai && is_openai_reasoning_model(&self.model);
        let mut payload = json!({
            "model": self.model,
            "messages": messages,
            "stream": true
        });
        if is_reasoning {
            payload["max_completion_tokens"] = json!(req.max_tokens.max(2048));
        } else {
            payload["max_tokens"] = json!(req.max_tokens.max(1));
        }
        if self.is_official_openai {
            if self.prompt_caching {
                payload["prompt_cache_key"] = json!(format!("matedive-{}", self.model));
            }
            if is_reasoning {
                payload["reasoning_effort"] = json!(self.tuning.reasoning_effort());
            }
        } else if self.is_local_ollama
            && !self.tuning.thinking_enabled()
            && is_ollama_suppressible_thinking_model(&self.model)
        {
            payload["reasoning_effort"] = json!("none");
        }
        payload
    }
}

#[async_trait]
impl Provider for OpenAIProvider {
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
            http = http.bearer_auth(key);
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
        Ok(sse_unfold_stream(resp, api_key, |ev, state| {
            if ev.data == "[DONE]" {
                state.saw_terminal = true;
                state.finished = true;
                return Ok(vec![StreamChunk::Done { truncated: state.truncated }]);
            }
            let v: Value = serde_json::from_str(&ev.data).map_err(|_| {
                ProviderError::Fatal("malformed JSON in OpenAI SSE chunk".to_string())
            })?;
            let mut out = Vec::new();
            if let Some(choice) = v.get("choices").and_then(|c| c.get(0)) {
                if let Some(content) =
                    choice.get("delta").and_then(|d| d.get("content")).and_then(Value::as_str)
                    && !content.is_empty()
                {
                    out.push(StreamChunk::Plain(content.to_string()));
                }
                if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
                    if reason == "length" {
                        state.truncated = true;
                    }
                    state.saw_terminal = true;
                    state.finished = true;
                    out.push(StreamChunk::Done { truncated: state.truncated });
                }
            }
            Ok(out)
        }))
    }
}

pub(crate) struct SseFoldState {
    pub truncated: bool,
    pub finished: bool,
    pub saw_terminal: bool,
}

/// True incremental SSE-to-`ProviderStream` adapter using `futures_util::stream::unfold`.
/// Yields each chunk as soon as its TCP frame arrives, stops immediately on drop, and
/// marks streams that hit EOF without a terminal marker as `truncated: true` (fail-closed).
pub(crate) fn sse_unfold_stream<F>(
    resp: reqwest::Response,
    api_key: Option<String>,
    on_event: F,
) -> ProviderStream
where
    F: FnMut(crate::sse::SseEvent, &mut SseFoldState) -> Result<Vec<StreamChunk>, ProviderError>
        + Send
        + 'static,
{
    let byte_stream = Box::pin(resp.bytes_stream());
    let parser = SseParser::new();
    let queue: VecDeque<Result<StreamChunk, ProviderError>> = VecDeque::new();
    let state = SseFoldState { truncated: false, finished: false, saw_terminal: false };

    let s = stream::unfold(
        (byte_stream, parser, queue, state, false, api_key, on_event),
        |(mut bs, mut parser, mut queue, mut st, mut eof, key, mut on_event)| async move {
            loop {
                if let Some(item) = queue.pop_front() {
                    return Some((item, (bs, parser, queue, st, eof, key, on_event)));
                }
                if st.finished || eof {
                    return None;
                }
                match bs.next().await {
                    Some(Ok(bytes)) => match parser.feed(&bytes) {
                        Ok(events) => {
                            for ev in events {
                                match on_event(ev, &mut st) {
                                    Ok(chunks) => queue.extend(chunks.into_iter().map(Ok)),
                                    Err(e) => {
                                        st.finished = true;
                                        queue.push_back(Err(e));
                                        break;
                                    }
                                }
                                if st.finished {
                                    break;
                                }
                            }
                        }
                        Err(e) => {
                            st.finished = true;
                            return Some((Err(e), (bs, parser, queue, st, true, key, on_event)));
                        }
                    },
                    Some(Err(e)) => {
                        st.finished = true;
                        let msg = scrub_secret(&e.to_string(), key.as_deref());
                        return Some((
                            Err(ProviderError::Transient(format!("stream read error: {msg}"))),
                            (bs, parser, queue, st, true, key, on_event),
                        ));
                    }
                    None => {
                        eof = true;
                        match parser.finish() {
                            Ok(events) => {
                                for ev in events {
                                    match on_event(ev, &mut st) {
                                        Ok(chunks) => queue.extend(chunks.into_iter().map(Ok)),
                                        Err(e) => {
                                            st.finished = true;
                                            queue.push_back(Err(e));
                                            break;
                                        }
                                    }
                                    if st.finished {
                                        break;
                                    }
                                }
                            }
                            Err(e) => {
                                st.finished = true;
                                queue.push_back(Err(e));
                            }
                        }
                        if !st.finished {
                            st.finished = true;
                            let truncated = st.truncated || !st.saw_terminal;
                            queue.push_back(Ok(StreamChunk::Done { truncated }));
                        }
                    }
                }
            }
        },
    );
    Box::pin(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Message;

    fn sample_req() -> StreamRequest {
        StreamRequest {
            messages: vec![Message { role: Role::User, content: "go".into() }],
            images: vec![],
            max_tokens: 128,
        }
    }

    #[test]
    fn openai_payload_gates_prompt_cache_key_and_reasoning_effort() {
        let mut o3 = ProviderConfig::new(ProviderKind::Openai, "o3");
        o3.tuning = TuningProfile::Fast;
        let p_o3 = OpenAIProvider::new(o3).unwrap();
        assert_eq!(p_o3.vision_max_edge(), Some(1024));
        let body = p_o3.build_payload(&sample_req());
        assert_eq!(body["prompt_cache_key"], "matedive-o3");
        assert_eq!(body["reasoning_effort"], "low");
        let mut o3_bal = ProviderConfig::new(ProviderKind::Openai, "o3");
        o3_bal.tuning = TuningProfile::Balanced;
        assert_eq!(
            OpenAIProvider::new(o3_bal).unwrap().build_payload(&sample_req())["reasoning_effort"],
            "low"
        );
        assert!(body.get("max_tokens").is_none());
        assert!(body["max_completion_tokens"].as_u64().unwrap() >= 2048);

        // Legacy o1-mini omits reasoning_effort and uses max_tokens.
        let o1_mini =
            OpenAIProvider::new(ProviderConfig::new(ProviderKind::Openai, "o1-mini")).unwrap();
        let body_o1m = o1_mini.build_payload(&sample_req());
        assert!(body_o1m.get("reasoning_effort").is_none());
        assert!(body_o1m.get("max_tokens").is_some());

        // Official OpenAI non-reasoning model keeps prompt_cache_key but omits reasoning_effort.
        let mut gpt4o = ProviderConfig::new(ProviderKind::Openai, "gpt-4o");
        gpt4o.tuning = TuningProfile::Detailed;
        let p_4o = OpenAIProvider::new(gpt4o).unwrap();
        let body_4o = p_4o.build_payload(&sample_req());
        assert_eq!(body_4o["prompt_cache_key"], "matedive-gpt-4o");
        assert!(body_4o.get("reasoning_effort").is_none());

        // Third-party compatible proxy MUST omit both OpenAI-specific fields.
        let mut compat = ProviderConfig::new(ProviderKind::OpenaiCompat, "o3");
        compat.base_url = Some("http://127.0.0.1:11434/v1".into());
        compat.tuning = TuningProfile::Detailed;
        let p_compat = OpenAIProvider::new(compat).unwrap();
        let body_compat = p_compat.build_payload(&sample_req());
        assert!(body_compat.get("prompt_cache_key").is_none());
        assert!(body_compat.get("reasoning_effort").is_none());
    }

    #[test]
    fn ollama_suppresses_thinking_only_for_local_suppressible_models_when_not_detailed() {
        for tuning in [TuningProfile::Fast, TuningProfile::Balanced] {
            let mut cfg = ProviderConfig::new(ProviderKind::OpenaiCompat, "gemma4:latest");
            cfg.base_url = Some("http://127.0.0.1:11434/v1".into());
            cfg.tuning = tuning;
            let body = OpenAIProvider::new(cfg).unwrap().build_payload(&sample_req());
            assert_eq!(body["reasoning_effort"], "none");
        }

        // Detailed keeps full chain-of-thought.
        let mut detailed = ProviderConfig::new(ProviderKind::OpenaiCompat, "gemma4:latest");
        detailed.base_url = Some("http://127.0.0.1:11434/v1".into());
        detailed.tuning = TuningProfile::Detailed;
        assert!(
            OpenAIProvider::new(detailed)
                .unwrap()
                .build_payload(&sample_req())
                .get("reasoning_effort")
                .is_none()
        );

        // Non-thinking model on Ollama omits reasoning_effort.
        let mut non_thinking = ProviderConfig::new(ProviderKind::OpenaiCompat, "llama3.2");
        non_thinking.base_url = Some("http://127.0.0.1:11434/v1".into());
        non_thinking.tuning = TuningProfile::Balanced;
        assert!(
            OpenAIProvider::new(non_thinking)
                .unwrap()
                .build_payload(&sample_req())
                .get("reasoning_effort")
                .is_none()
        );

        // Non-Ollama endpoints (LM Studio port 1234 or remote OpenRouter) omit reasoning_effort.
        let mut lmstudio = ProviderConfig::new(ProviderKind::OpenaiCompat, "gemma4:latest");
        lmstudio.base_url = Some("http://127.0.0.1:1234/v1".into());
        lmstudio.tuning = TuningProfile::Balanced;
        assert!(
            OpenAIProvider::new(lmstudio)
                .unwrap()
                .build_payload(&sample_req())
                .get("reasoning_effort")
                .is_none()
        );

        let mut remote = ProviderConfig::new(ProviderKind::OpenaiCompat, "gemma4:latest");
        remote.base_url = Some("https://openrouter.ai/api/v1".into());
        remote.tuning = TuningProfile::Balanced;
        assert!(
            OpenAIProvider::new(remote)
                .unwrap()
                .build_payload(&sample_req())
                .get("reasoning_effort")
                .is_none()
        );
    }
}
