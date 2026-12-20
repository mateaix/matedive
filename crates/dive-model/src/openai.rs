use crate::config::{
    ProviderConfig, ProviderKind, build_http_client, classify_http_error, read_error_snippet,
    scrub_secret,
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

/// Streaming adapter for OpenAI Cloud and OpenAI-compatible servers
/// (Ollama, LM Studio, vLLM, OpenRouter, DeepSeek, Groq).
pub struct OpenAIProvider {
    name: String,
    model: String,
    endpoint: Url,
    api_key: Option<String>,
    coord_space: CoordinateSpace,
    client: reqwest::Client,
}

impl OpenAIProvider {
    pub fn new(cfg: ProviderConfig) -> Result<Self, ProviderError> {
        let base = cfg.validate_url()?;
        let base_str = base.as_str().trim_end_matches('/');
        let endpoint = Url::parse(&format!("{base_str}/chat/completions"))
            .map_err(|_| ProviderError::Fatal("invalid OpenAI endpoint URL".to_string()))?;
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
            api_key,
            coord_space: cfg.effective_coordinate_space(),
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
        json!({
            "model": self.model,
            "messages": messages,
            "max_tokens": req.max_tokens.max(1),
            "stream": true
        })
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
