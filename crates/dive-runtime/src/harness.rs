use crate::instant::match_instant;
use crate::session::{DispatchRecord, Session};
use dive_capture::CaptureScope;
use dive_governance::PolicyEngine;
use dive_model::{Message, Provider, Role, StreamGuard, StreamRequest};
use dive_protocol::{LineParser, command::ParseContext};
use futures_util::StreamExt;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunStatus {
    Completed,
    Stopped,
    Denied,
    NeedsConfirm,
    Stuck,
}

#[derive(Debug, Clone)]
pub struct RunReport {
    pub status: RunStatus,
    pub used_instant_channel: bool,
    pub turns: u32,
    pub records: Vec<DispatchRecord>,
}

/// Rust Agent Harness orchestrating instant channel and streaming planner loop.
pub struct Brain {
    session: Arc<Session>,
    provider: Arc<dyn Provider>,
    max_turns: u32,
}

impl Brain {
    pub fn new(session: Arc<Session>, provider: Arc<dyn Provider>, max_turns: u32) -> Self {
        Self { session, provider, max_turns: max_turns.max(1) }
    }

    pub async fn run(&self, prompt: &str) -> Result<RunReport, String> {
        self.session.observe_once(CaptureScope::FullScreen)?;
        let latest = self.session.frames.latest().ok_or("no frame captured")?;
        let center_x = (latest.width / 2) as f64;
        let center_y = (latest.height / 2) as f64;

        // Channel 1: zero-LLM instant command fast path
        if let Some(cmd) = match_instant(prompt, self.session.platform, center_x, center_y) {
            let rec = self.session.dispatch(cmd, Some("instant".into())).await;
            let status = match rec.verdict {
                dive_safety::Verdict::Allow => RunStatus::Completed,
                dive_safety::Verdict::Confirm { .. } => RunStatus::NeedsConfirm,
                dive_safety::Verdict::Deny { .. } => RunStatus::Denied,
            };
            return Ok(RunReport {
                status,
                used_instant_channel: true,
                turns: 0,
                records: vec![rec],
            });
        }

        // Enforce governance provider allowlist before invoking Channel 3 planner.
        let policy = self.session.governance.effective_policy().await;
        if let Some(allowed) = &policy.allowed_providers
            && !allowed.iter().any(|p| p.eq_ignore_ascii_case(self.provider.name()))
        {
            return Ok(RunReport {
                status: RunStatus::Denied,
                used_instant_channel: false,
                turns: 0,
                records: Vec::new(),
            });
        }

        // Channel 3: streaming planner loop
        let mut records = Vec::new();
        let mut turns = 0u32;
        while turns < self.max_turns {
            if self.session.kill_switch.is_killed() {
                return Ok(RunReport {
                    status: RunStatus::Stopped,
                    used_instant_channel: false,
                    turns,
                    records,
                });
            }
            if turns > 0 {
                // Re-observe between turns so retries never act on stale frames.
                self.session.observe_once(CaptureScope::FullScreen)?;
            }
            turns += 1;

            let frame = self.session.frames.latest().ok_or("no frame")?;
            let els = self.session.elements.latest().map(|t| t.elements).unwrap_or_default();
            let req = StreamRequest {
                messages: vec![Message { role: Role::User, content: prompt.to_string() }],
                images: vec![frame.clone()],
                max_tokens: 512,
            };
            let mut stream = self.provider.stream(req).await.map_err(|e| e.to_string())?;
            let mut guard = StreamGuard::new();
            let mut parser = LineParser::new();
            let ctx = ParseContext {
                frame_width: frame.width,
                frame_height: frame.height,
                space: self.provider.coordinate_space(),
                platform: self.session.platform,
                elements: &els,
            };

            let mut parsed = Vec::new();
            while let Some(item) = stream.next().await {
                if self.session.kill_switch.is_killed() {
                    return Ok(RunReport {
                        status: RunStatus::Stopped,
                        used_instant_channel: false,
                        turns,
                        records,
                    });
                }
                let chunk = item.map_err(|e| e.to_string())?;
                if let Some(text) = guard.push(chunk) {
                    parsed.extend(parser.feed(&text, &ctx));
                }
                if guard.diverged {
                    break;
                }
            }
            if !guard.diverged {
                parsed.extend(parser.finish(guard.truncated, &ctx));
            } else {
                return Ok(RunReport {
                    status: RunStatus::Stuck,
                    used_instant_channel: false,
                    turns,
                    records,
                });
            }

            let mut done = false;
            for entry in parsed {
                let cmd = match entry {
                    Ok(c) => c,
                    Err(err) => {
                        // Fail closed on malformed/disabled/out-of-bounds commands.
                        return Err(format!("invalid model command: {err}"));
                    }
                };
                if matches!(cmd, dive_protocol::Command::Done { .. }) {
                    done = true;
                }
                let rec = self.session.dispatch(cmd, Some(format!("turn-{turns}"))).await;
                match rec.verdict {
                    dive_safety::Verdict::Deny { .. } => {
                        records.push(rec);
                        return Ok(RunReport {
                            status: RunStatus::Denied,
                            used_instant_channel: false,
                            turns,
                            records,
                        });
                    }
                    dive_safety::Verdict::Confirm { .. } => {
                        records.push(rec);
                        return Ok(RunReport {
                            status: RunStatus::NeedsConfirm,
                            used_instant_channel: false,
                            turns,
                            records,
                        });
                    }
                    dive_safety::Verdict::Allow => records.push(rec),
                }
            }

            if done {
                return Ok(RunReport {
                    status: RunStatus::Completed,
                    used_instant_channel: false,
                    turns,
                    records,
                });
            }
        }

        Ok(RunReport { status: RunStatus::Stuck, used_instant_channel: false, turns, records })
    }
}
