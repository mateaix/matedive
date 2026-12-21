//! Runtime safety guards preventing runaway repeat clicks, stalled loops, and budget overruns.

use dive_protocol::Command;
use parking_lot::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

pub const DEFAULT_REPEAT_ACTION_LIMIT: usize = 4;
pub const DEFAULT_REPEAT_CLICK_TOLERANCE_PX: f64 = 8.0;
pub const DEFAULT_PROGRESS_STALL_LIMIT: u32 = 3;
/// Conservative default tariff (micro-USD per 1,000 tokens) used for remote providers
/// when the wire stream does not report exact billing metadata.
pub const DEFAULT_REMOTE_INPUT_MICRO_PER_1K: u64 = 3_000;
pub const DEFAULT_REMOTE_OUTPUT_MICRO_PER_1K: u64 = 15_000;
pub const ESTIMATED_TOKENS_PER_IMAGE: u64 = 1_000;

/// Blocks consecutive identical or near-identical mutating commands to stop runaway click loops.
#[derive(Debug, Default)]
pub struct RepeatGuard {
    last: Option<Command>,
    streak: usize,
}

impl RepeatGuard {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn streak(&self) -> usize {
        self.streak
    }

    pub fn reset(&mut self) {
        self.last = None;
        self.streak = 0;
    }

    /// Records a mutating command and returns `true` when the consecutive repeat limit is reached.
    pub fn record_and_blocks(&mut self, cmd: &Command) -> bool {
        if self.last.as_ref().is_some_and(|prev| commands_equivalent(prev, cmd)) {
            self.streak = self.streak.saturating_add(1);
        } else {
            self.streak = 1;
        }
        self.last = Some(cmd.clone());
        self.streak >= DEFAULT_REPEAT_ACTION_LIMIT
    }
}

fn commands_equivalent(a: &Command, b: &Command) -> bool {
    match (a, b) {
        (
            Command::Click { x: ax, y: ay, button: ab, count: ac },
            Command::Click { x: bx, y: by, button: bb, count: bc },
        ) => {
            ab == bb
                && ac == bc
                && (ax - bx).abs() <= DEFAULT_REPEAT_CLICK_TOLERANCE_PX
                && (ay - by).abs() <= DEFAULT_REPEAT_CLICK_TOLERANCE_PX
        }
        (Command::DoubleClick { x: ax, y: ay }, Command::DoubleClick { x: bx, y: by }) => {
            (ax - bx).abs() <= DEFAULT_REPEAT_CLICK_TOLERANCE_PX
                && (ay - by).abs() <= DEFAULT_REPEAT_CLICK_TOLERANCE_PX
        }
        _ => a == b,
    }
}

/// Pauses an agent run after consecutive mutating turns produce zero visual or AX progress.
#[derive(Debug, Default)]
pub struct ProgressGuard {
    ineffective: u32,
}

impl ProgressGuard {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn ineffective(&self) -> u32 {
        self.ineffective
    }

    pub fn reset(&mut self) {
        self.ineffective = 0;
    }

    /// Records whether the latest mutating turn made observable screen or AX progress.
    /// Returns `true` when `DEFAULT_PROGRESS_STALL_LIMIT` consecutive ineffective turns occurred.
    pub fn record_and_blocks(&mut self, made_progress: bool) -> bool {
        if made_progress {
            self.ineffective = 0;
            false
        } else {
            self.ineffective = self.ineffective.saturating_add(1);
            self.ineffective >= DEFAULT_PROGRESS_STALL_LIMIT
        }
    }
}

/// Thread-safe session spend guard enforcing a hard micro-USD budget ceiling before paid calls.
#[derive(Debug, Default)]
pub struct BudgetGuard {
    limit_micro_usd: Mutex<Option<u64>>,
    spent_micro_usd: AtomicU64,
}

impl BudgetGuard {
    pub fn new(limit_micro_usd: Option<u64>) -> Self {
        Self { limit_micro_usd: Mutex::new(limit_micro_usd), spent_micro_usd: AtomicU64::new(0) }
    }

    pub fn set_limit_micro_usd(&self, limit: Option<u64>) {
        *self.limit_micro_usd.lock() = limit;
    }

    pub fn limit_micro_usd(&self) -> Option<u64> {
        *self.limit_micro_usd.lock()
    }

    pub fn spent_micro_usd(&self) -> u64 {
        self.spent_micro_usd.load(Ordering::SeqCst)
    }

    pub fn reset_spent(&self) {
        self.spent_micro_usd.store(0, Ordering::SeqCst);
    }

    /// Records raw micro-USD spend using saturating arithmetic.
    pub fn add_micro_usd(&self, delta: u64) -> u64 {
        let mut cur = self.spent_micro_usd.load(Ordering::SeqCst);
        loop {
            let next = cur.saturating_add(delta);
            match self.spent_micro_usd.compare_exchange(
                cur,
                next,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => return next,
                Err(actual) => cur = actual,
            }
        }
    }

    /// Estimates and records token spend from per-1k token tariffs in micro-USD.
    pub fn record_usage(
        &self,
        input_tokens: u64,
        output_tokens: u64,
        input_micro_per_1k: u64,
        output_micro_per_1k: u64,
    ) -> u64 {
        let in_cost = input_tokens.saturating_mul(input_micro_per_1k).div_ceil(1000);
        let out_cost = output_tokens.saturating_mul(output_micro_per_1k).div_ceil(1000);
        self.add_micro_usd(in_cost.saturating_add(out_cost))
    }

    /// Fails closed once cumulative session spend reaches or exceeds the configured ceiling.
    pub fn check(&self) -> Result<(), String> {
        if let Some(limit) = *self.limit_micro_usd.lock() {
            let spent = self.spent_micro_usd();
            if spent >= limit {
                return Err(format!("session budget limit reached ({spent} >= {limit} micro-USD)"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dive_protocol::MouseButton;

    fn click(x: f64, y: f64, btn: MouseButton, count: u8) -> Command {
        Command::Click { x, y, button: btn, count }
    }

    #[test]
    fn repeat_guard_blocks_on_fourth_nearby_click_and_resets_on_change() {
        let mut g = RepeatGuard::new();
        assert!(!g.record_and_blocks(&click(100.0, 200.0, MouseButton::Left, 1)));
        assert!(!g.record_and_blocks(&click(104.0, 196.0, MouseButton::Left, 1)));
        assert!(!g.record_and_blocks(&click(108.0, 204.0, MouseButton::Left, 1)));
        assert!(g.record_and_blocks(&click(104.0, 200.0, MouseButton::Left, 1)));

        // Different button resets streak.
        assert!(!g.record_and_blocks(&click(104.0, 200.0, MouseButton::Right, 1)));
        assert_eq!(g.streak(), 1);
    }

    #[test]
    fn progress_guard_blocks_after_three_ineffective_turns() {
        let mut g = ProgressGuard::new();
        assert!(!g.record_and_blocks(false));
        assert!(!g.record_and_blocks(false));
        assert!(!g.record_and_blocks(true));
        assert_eq!(g.ineffective(), 0);
        assert!(!g.record_and_blocks(false));
        assert!(!g.record_and_blocks(false));
        assert!(g.record_and_blocks(false));
    }

    #[test]
    fn budget_guard_enforces_limit_with_saturating_math() {
        let b = BudgetGuard::new(Some(1_000));
        assert!(b.check().is_ok());
        assert_eq!(b.record_usage(500, 200, 1_000, 2_000), 900);
        assert!(b.check().is_ok());
        assert_eq!(b.record_usage(100, 0, 1_000, 0), 1_000);
        assert!(b.check().is_err());

        // Saturates cleanly on overflow.
        b.add_micro_usd(u64::MAX);
        assert_eq!(b.spent_micro_usd(), u64::MAX);
        assert!(b.check().is_err());

        // Unlimited allows freely.
        b.set_limit_micro_usd(None);
        assert!(b.check().is_ok());
    }
}
