//! KV-cache-friendly append-only conversation memory with hysteresis block compaction.
//!
//! Inspired by MiniSkydive's append-only prefix design:
//! - Index `0` permanently pins the user's original goal (`Role::User`).
//! - Below `high_water_messages` and `high_water_chars`, turns are strictly appended
//!   without mutating any earlier message (`prefix_epoch` stays constant -> full KV-cache hit).
//! - Once either high-water mark is crossed, oldest unpinned middle `(Assistant, User)` pairs
//!   are evicted down to the low-water target and replaced with ONE compact, secret-redacted
//!   summary pair placed immediately after the pinned goal.

use dive_model::{Message, Role};

pub const DEFAULT_HIGH_WATER_MESSAGES: usize = 25; // 1 pinned goal + 12 (assistant, user) pairs
pub const DEFAULT_TARGET_MESSAGES: usize = 13; // 1 pinned goal + 1 summary pair + 5 newest pairs
pub const DEFAULT_HIGH_WATER_CHARS: usize = 48_000;
pub const DEFAULT_TARGET_CHARS: usize = 24_000;
const MAX_SUMMARY_CHARS: usize = 3_200;
const MAX_SNIPPET_CHARS: usize = 180;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextStats {
    pub kept_messages: usize,
    pub evicted_pairs: usize,
    pub compaction_events: u64,
    pub prefix_epoch: u64,
    pub estimated_chars: usize,
}

fn compact_snippet(raw: &str, max_chars: usize) -> String {
    let redacted = dive_safety::redact(raw, &[]);
    let single = redacted.split_whitespace().collect::<Vec<_>>().join(" ");
    if single.chars().count() <= max_chars {
        return single;
    }
    let keep = max_chars.saturating_sub(3);
    let mut out: String = single.chars().take(keep).collect();
    out.push_str("...");
    out
}

/// Strictly alternating `User -> Assistant -> User -> ...` turn memory with pinned goal
/// and hysteresis block compaction.
pub struct ContextMemory {
    turns: Vec<Message>,
    has_compaction_pair: bool,
    archived_lines: Vec<String>,
    high_water_messages: usize,
    target_messages: usize,
    high_water_chars: usize,
    target_chars: usize,
    evicted_pairs: usize,
    compaction_events: u64,
    prefix_epoch: u64,
}

impl ContextMemory {
    pub fn new(initial_user_goal: String) -> Self {
        Self::with_limits(
            initial_user_goal,
            DEFAULT_HIGH_WATER_MESSAGES,
            DEFAULT_TARGET_MESSAGES,
            DEFAULT_HIGH_WATER_CHARS,
            DEFAULT_TARGET_CHARS,
        )
    }

    pub fn with_limits(
        initial_user_goal: String,
        high_water_messages: usize,
        target_messages: usize,
        high_water_chars: usize,
        target_chars: usize,
    ) -> Self {
        // Ensure valid odd bounds so goal + (Assistant, User) pairs always stay well-formed.
        let high_msg = high_water_messages.max(5);
        let tgt_msg = target_messages.clamp(5, high_msg);
        let high_ch = high_water_chars.max(512);
        let tgt_ch = target_chars.clamp(256, high_ch);
        Self {
            turns: vec![Message { role: Role::User, content: initial_user_goal }],
            has_compaction_pair: false,
            archived_lines: Vec::new(),
            high_water_messages: high_msg,
            target_messages: tgt_msg,
            high_water_chars: high_ch,
            target_chars: tgt_ch,
            evicted_pairs: 0,
            compaction_events: 0,
            prefix_epoch: 0,
        }
    }

    fn total_chars(&self) -> usize {
        self.turns.iter().map(|m| m.content.len()).sum()
    }

    /// Appends one `(Assistant, User)` turn pair strictly preserving alternation.
    /// Returns `true` if a hysteresis block compaction occurred on this push.
    pub fn push_turn_pair(&mut self, assistant_content: String, user_content: String) -> bool {
        self.turns.push(Message { role: Role::Assistant, content: assistant_content });
        self.turns.push(Message { role: Role::User, content: user_content });
        self.maybe_block_compact()
    }

    fn build_compaction_pair(&self) -> (Message, Message) {
        let summary_cap = MAX_SUMMARY_CHARS.min(self.target_chars / 2).max(160);
        let mut kept: Vec<&str> = Vec::new();
        let mut used = 0usize;
        for line in self.archived_lines.iter().rev() {
            let need = line.len() + 1;
            if used + need > summary_cap && !kept.is_empty() {
                break;
            }
            kept.push(line.as_str());
            used += need;
        }
        kept.reverse();
        let assistant = Message {
            role: Role::Assistant,
            content: format!(
                "[Context compacted: {} earlier turns summarized to preserve KV-cache prefix stability.]",
                self.evicted_pairs
            ),
        };
        let user = Message {
            role: Role::User,
            content: format!("[ARCHIVED TURN SUMMARY]\n{}", kept.join("\n")),
        };
        (assistant, user)
    }

    fn maybe_block_compact(&mut self) -> bool {
        if self.turns.len() <= self.high_water_messages
            && self.total_chars() <= self.high_water_chars
        {
            return false;
        }

        // Remember and temporarily remove any previous compaction pair at indices 1..=2.
        // If no new middle pair ends up evicted, restore it verbatim so archived context
        // and `prefix_epoch` invariants are never silently broken.
        let prev_compaction = if self.has_compaction_pair && self.turns.len() >= 3 {
            let a = self.turns.remove(1);
            let u = self.turns.remove(1);
            self.has_compaction_pair = false;
            Some((a, u))
        } else {
            None
        };

        let mut evicted_any = false;
        // Preserve index 0 (pinned goal) and at least the newest (Assistant, User) pair (tail = 2).
        while (self.turns.len() + 2 > self.target_messages
            || self.total_chars() > self.target_chars)
            && self.turns.len() >= 5
        {
            let a = self.turns.remove(1);
            let u = self.turns.remove(1);
            self.evicted_pairs += 1;
            evicted_any = true;
            let a_snip = compact_snippet(&a.content, MAX_SNIPPET_CHARS);
            let u_snip = compact_snippet(&u.content, MAX_SNIPPET_CHARS);
            self.archived_lines
                .push(format!("- turn {}: action={a_snip} | obs={u_snip}", self.evicted_pairs));
        }

        // Keep archived summary history bounded in memory.
        const MAX_ARCHIVED_LINES: usize = 256;
        if self.archived_lines.len() > MAX_ARCHIVED_LINES {
            let drop_n = self.archived_lines.len() - MAX_ARCHIVED_LINES;
            self.archived_lines.drain(0..drop_n);
        }

        if evicted_any {
            let (summary_a, summary_u) = self.build_compaction_pair();
            self.turns.insert(1, summary_u);
            self.turns.insert(1, summary_a);
            self.has_compaction_pair = true;
            self.compaction_events += 1;
            self.prefix_epoch += 1;
            return true;
        }
        if let Some((prev_a, prev_u)) = prev_compaction {
            self.turns.insert(1, prev_u);
            self.turns.insert(1, prev_a);
            self.has_compaction_pair = true;
        }
        false
    }

    /// Builds the full outbound message list starting with `sys_prompt`.
    pub fn messages_with_system(&self, sys_prompt: String) -> Vec<Message> {
        self.messages_with_system_and_turn_context(sys_prompt, None)
    }

    /// Builds the outbound message list with an immutable `sys_prompt` and optional ephemeral
    /// `turn_context` (e.g. current AX elements) appended only to the final `User` message.
    /// Never mutates `self.turns`, keeping historical prefix bytes 100% KV-cache-stable.
    pub fn messages_with_system_and_turn_context(
        &self,
        sys_prompt: String,
        turn_context: Option<&str>,
    ) -> Vec<Message> {
        let mut out = Vec::with_capacity(self.turns.len() + 1);
        out.push(Message { role: Role::System, content: sys_prompt });
        out.extend(self.turns.iter().cloned());
        if let Some(ctx) = turn_context.map(str::trim).filter(|s| !s.is_empty())
            && let Some(last_user) = out.iter_mut().rev().find(|m| m.role == Role::User)
        {
            last_user.content.push_str("\n\n");
            last_user.content.push_str(ctx);
        }
        out
    }

    pub fn stats(&self) -> ContextStats {
        ContextStats {
            kept_messages: self.turns.len(),
            evicted_pairs: self.evicted_pairs,
            compaction_events: self.compaction_events,
            prefix_epoch: self.prefix_epoch,
            estimated_chars: self.total_chars(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_strict_alternation(turns: &[Message]) {
        assert!(!turns.is_empty());
        assert_eq!(turns[0].role, Role::User);
        for (i, m) in turns.iter().enumerate() {
            let expected = if i % 2 == 0 { Role::User } else { Role::Assistant };
            assert_eq!(m.role, expected, "alternation broken at index {i}");
        }
    }

    #[test]
    fn pure_append_only_below_high_water_keeps_prefix_stable() {
        let mut mem = ContextMemory::with_limits("goal".into(), 9, 5, 10_000, 5_000);
        let mut prev_prefix: Option<Vec<Message>> = None;
        for i in 1..=4 {
            assert!(!mem.push_turn_pair(format!("act {i}"), format!("obs {i}")));
            assert_eq!(mem.stats().prefix_epoch, 0);
            assert_strict_alternation(&mem.turns);
            if let Some(prev) = &prev_prefix {
                assert_eq!(&mem.turns[..prev.len()], prev.as_slice());
            }
            prev_prefix = Some(mem.turns.clone());
        }
        assert_eq!(mem.stats().kept_messages, 9);
    }

    #[test]
    fn block_compacts_at_high_water_and_resumes_append_only() {
        let mut mem = ContextMemory::with_limits("original goal".into(), 9, 7, 10_000, 5_000);
        for i in 1..=4 {
            assert!(!mem.push_turn_pair(format!("act {i}"), format!("obs {i}")));
        }
        // 5th pair pushes len from 9 -> 11 (> 9), compacting down to target=7:
        // goal (1) + summary pair (2) + 2 newest pairs (4) = 7.
        assert!(mem.push_turn_pair("act 5".into(), "obs 5".into()));
        let st = mem.stats();
        assert_eq!(st.compaction_events, 1);
        assert_eq!(st.prefix_epoch, 1);
        assert_eq!(st.kept_messages, 7);
        assert_eq!(st.evicted_pairs, 3);
        assert_eq!(mem.turns[0].content, "original goal");
        assert!(mem.turns[2].content.contains("ARCHIVED TURN SUMMARY"));
        assert!(mem.turns[2].content.contains("act 1"));
        assert_eq!(mem.turns[3].content, "act 4");
        assert_eq!(mem.turns[5].content, "act 5");
        assert_strict_alternation(&mem.turns);

        // Next turn (len 7 -> 9) stays append-only with zero mutation.
        let snapshot = mem.turns.clone();
        assert!(!mem.push_turn_pair("act 6".into(), "obs 6".into()));
        assert_eq!(mem.stats().prefix_epoch, 1);
        assert_eq!(&mem.turns[..snapshot.len()], snapshot.as_slice());
        assert_strict_alternation(&mem.turns);
    }

    #[test]
    fn char_budget_triggers_compaction_and_redacts_secrets() {
        let mut mem = ContextMemory::with_limits("goal".into(), 50, 15, 600, 320);
        let secret = "sk-proj-1234567890abcdefghijklmnop";
        let big = "x".repeat(250);
        assert!(!mem.push_turn_pair(format!("type {secret} {big}"), format!("obs {big}")));
        let compacted = mem.push_turn_pair("act 2".into(), "x".repeat(80));
        assert!(compacted);
        assert_strict_alternation(&mem.turns);
        let summary = &mem.turns[2].content;
        assert!(!summary.contains(secret), "secret leaked into summary: {summary}");
        assert!(summary.to_ascii_lowercase().contains("[redacted]"));
    }

    #[test]
    fn preserves_compaction_pair_when_no_new_eviction_occurs() {
        let mut mem = ContextMemory::with_limits("goal".into(), 5, 5, 512, 256);
        mem.push_turn_pair("a".repeat(200), "b".repeat(200));
        assert!(mem.push_turn_pair("c".repeat(200), "d".repeat(200)));
        assert_eq!(mem.stats().compaction_events, 1);
        let prev_epoch = mem.stats().prefix_epoch;
        let prev_summary = mem.turns[2].content.clone();
        // Trigger high-water with minimal extra content while only 1 live pair exists after summary.
        let compacted = mem.push_turn_pair("ok".into(), "ok".into());
        assert_eq!(mem.turns[0].content, "goal");
        if compacted {
            assert!(mem.stats().prefix_epoch > prev_epoch);
            assert!(mem.turns[2].content.contains("ARCHIVED TURN SUMMARY"));
        } else {
            assert_eq!(mem.stats().prefix_epoch, prev_epoch);
            assert_eq!(mem.turns[2].content, prev_summary);
        }
        assert_strict_alternation(&mem.turns);
    }

    #[test]
    fn ephemeral_turn_context_preserves_history_prefix_and_does_not_mutate_turns() {
        let mut mem = ContextMemory::new("goal".into());
        mem.push_turn_pair("act 1".into(), "obs 1".into());
        let before = mem.turns.clone();
        let m1 = mem.messages_with_system_and_turn_context("sys".into(), Some("<AX>v1</AX>"));
        let m2 = mem.messages_with_system_and_turn_context("sys".into(), Some("<AX>v2</AX>"));
        assert_eq!(mem.turns, before, "ephemeral context must never mutate self.turns");
        assert_eq!(m1[0].content, m2[0].content);
        assert_eq!(m1[1].content, m2[1].content);
        assert_eq!(m1[2].content, m2[2].content);
        assert!(m1.last().unwrap().content.contains("<AX>v1</AX>"));
        assert!(m2.last().unwrap().content.contains("<AX>v2</AX>"));
        assert!(!m2.last().unwrap().content.contains("<AX>v1</AX>"));
    }
}
