//! Model-agnostic `Provider` and `Decider` async traits, `StreamGuard` chunk
//! deduplication/divergence guard, `LocalDecider`, and offline fakes.

use async_trait::async_trait;
use dive_capture::Frame;
use dive_protocol::CoordinateSpace;
use dive_safety::risk_score;
use futures_util::Stream;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::pin::Pin;
use thiserror::Error;

pub const MAX_PENDING_CHUNKS: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: String,
}

#[derive(Debug, Clone)]
pub struct StreamRequest {
    pub messages: Vec<Message>,
    pub images: Vec<Frame>,
    pub max_tokens: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamChunk {
    Plain(String),
    Positioned { text: String, offset: usize, attempt: u32 },
    Done { truncated: bool },
}

#[derive(Debug, Error)]
pub enum ProviderError {
    #[error("transient provider error: {0}")]
    Transient(String),
    #[error("provider error: {0}")]
    Fatal(String),
}

pub type ProviderStream = Pin<Box<dyn Stream<Item = Result<StreamChunk, ProviderError>> + Send>>;

#[async_trait]
pub trait Provider: Send + Sync {
    fn name(&self) -> &str;
    fn coordinate_space(&self) -> CoordinateSpace {
        CoordinateSpace::Pixel
    }
    async fn stream(&self, req: StreamRequest) -> Result<ProviderStream, ProviderError>;
}

/// Deduplicates, reorders out-of-order chunks, and detects diverging retries.
#[derive(Debug, Default)]
pub struct StreamGuard {
    attempt: u32,
    emitted: String,
    pending: BTreeMap<usize, String>,
    pub diverged: bool,
    pub truncated: bool,
}

impl StreamGuard {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, chunk: StreamChunk) -> Option<String> {
        if self.diverged {
            return None;
        }
        match chunk {
            StreamChunk::Plain(t) => {
                self.emitted.push_str(&t);
                Some(t)
            }
            StreamChunk::Positioned { text, offset, attempt } => {
                if attempt > self.attempt {
                    self.attempt = attempt;
                    self.pending.clear();
                    if offset == 0 {
                        let overlap = self.emitted.len().min(text.len());
                        if !self.emitted.as_bytes().starts_with(&text.as_bytes()[..overlap]) {
                            self.diverged = true;
                            return None;
                        }
                        if text.len() > self.emitted.len() {
                            if !text.is_char_boundary(self.emitted.len()) {
                                self.diverged = true;
                                return None;
                            }
                            let fresh = text[self.emitted.len()..].to_string();
                            self.emitted.push_str(&fresh);
                            return Some(fresh);
                        }
                        return None;
                    }
                } else if attempt < self.attempt {
                    return None;
                }

                if offset < self.emitted.len() {
                    return None;
                }
                if offset > self.emitted.len() {
                    if self.pending.len() >= MAX_PENDING_CHUNKS {
                        self.diverged = true;
                        return None;
                    }
                    self.pending.insert(offset, text);
                    return None;
                }

                let mut out = text;
                self.emitted.push_str(&out);
                while let Some(next_chunk) = self.pending.remove(&self.emitted.len()) {
                    self.emitted.push_str(&next_chunk);
                    out.push_str(&next_chunk);
                }
                Some(out)
            }
            StreamChunk::Done { truncated } => {
                self.truncated = truncated;
                None
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuestionKind {
    Predicate,
    Choice { options: Vec<String> },
    Score { levels: u8 },
}

#[derive(Debug, Clone)]
pub struct Question {
    pub name: String,
    pub kind: QuestionKind,
    pub instructions: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AnswerValue {
    Predicate(f64),
    Choice { choice: String, confidence: f64 },
    Score(f64),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub name: String,
    pub value: AnswerValue,
    pub backend: String,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum DeciderError {
    /// Transient unavailability: safety gate may fall back to `LocalDecider`.
    #[error("decider unavailable: {0}")]
    Unavailable(String),
    /// Malformed response: safety gate MUST fail closed (ask user).
    #[error("malformed decider output: {0}")]
    Malformed(String),
}

#[async_trait]
pub trait Decider: Send + Sync {
    fn name(&self) -> &str;
    fn text_only(&self) -> bool {
        false
    }
    async fn decide(
        &self,
        questions: &[Question],
        text: &str,
        images: &[Frame],
    ) -> Result<Vec<Answer>, DeciderError>;
}

/// Zero-latency offline heuristic decider using `dive_safety::risk_score`.
pub struct LocalDecider;

#[async_trait]
impl Decider for LocalDecider {
    fn name(&self) -> &str {
        "local"
    }

    fn text_only(&self) -> bool {
        true
    }

    async fn decide(
        &self,
        questions: &[Question],
        text: &str,
        _images: &[Frame],
    ) -> Result<Vec<Answer>, DeciderError> {
        let mut answers = Vec::with_capacity(questions.len());
        for q in questions {
            let value = match &q.kind {
                QuestionKind::Predicate => AnswerValue::Predicate(0.5),
                QuestionKind::Score { .. } => AnswerValue::Score(risk_score(text)),
                QuestionKind::Choice { options } => {
                    let choice = options.first().cloned().unwrap_or_default();
                    AnswerValue::Choice { choice, confidence: 0.25 }
                }
            };
            answers.push(Answer { name: q.name.clone(), value, backend: "local".to_string() });
        }
        Ok(answers)
    }
}

/// Scripted offline provider for deterministic harness testing and smoke runs.
pub struct FakeProvider {
    name: String,
    turns: Mutex<Vec<String>>,
    index: Mutex<usize>,
}

impl FakeProvider {
    pub fn scripted(turns: Vec<String>) -> Self {
        Self { name: "fake:scripted".to_string(), turns: Mutex::new(turns), index: Mutex::new(0) }
    }
}

#[async_trait]
impl Provider for FakeProvider {
    fn name(&self) -> &str {
        &self.name
    }

    async fn stream(&self, _req: StreamRequest) -> Result<ProviderStream, ProviderError> {
        let text = {
            let turns = self.turns.lock();
            let mut idx = self.index.lock();
            let out = turns.get(*idx).cloned().unwrap_or_else(|| "done \"complete\"\n".to_string());
            *idx += 1;
            out
        };
        let chunks: Vec<Result<StreamChunk, ProviderError>> =
            vec![Ok(StreamChunk::Plain(text)), Ok(StreamChunk::Done { truncated: false })];
        Ok(Box::pin(futures_util::stream::iter(chunks)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_guard_reorders_and_halts_on_divergence() {
        let mut g = StreamGuard::new();
        assert!(
            g.push(StreamChunk::Positioned { text: "world".into(), offset: 6, attempt: 0 })
                .is_none()
        );
        let out = g.push(StreamChunk::Positioned { text: "hello ".into(), offset: 0, attempt: 0 });
        assert_eq!(out.as_deref(), Some("hello world"));

        // Diverging retry halts stream
        let _ = g.push(StreamChunk::Positioned { text: "WRONG".into(), offset: 0, attempt: 1 });
        assert!(g.diverged);

        // UTF-8 multibyte retry divergence never panics
        let mut g2 = StreamGuard::new();
        let _ =
            g2.push(StreamChunk::Positioned {
                text: "say \"你好\"".into(), offset: 0, attempt: 0
            });
        let _ =
            g2.push(StreamChunk::Positioned { text: "say \"你a".into(), offset: 0, attempt: 1 });
        assert!(g2.diverged);
    }
}
