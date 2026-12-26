//! Runtime safety guards preventing runaway repeat clicks, stalled loops, and budget overruns.

use dive_protocol::{AxElement, Command, KeyCombo};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};

pub const DEFAULT_REPEAT_ACTION_LIMIT: usize = 4;
pub const DEFAULT_REPEAT_BATCH_LIMIT: usize = 3;
pub const DEFAULT_PROGRESSIVE_NAV_WARN_TURNS: usize = 16;
pub const DEFAULT_PROGRESSIVE_NAV_HARD_LIMIT: usize = 128;
pub const DEFAULT_REPEAT_CLICK_TOLERANCE_PX: f64 = 8.0;
pub const DEFAULT_PROGRESS_STALL_LIMIT: u32 = 3;
const MAX_BATCH_HISTORY: usize = 8;
const MAX_SENT_KEYS: usize = 64;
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

fn fnv1a_64_hex(s: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

fn bucket_px(v: f64) -> i64 {
    if !v.is_finite() {
        return i64::MIN;
    }
    (v / DEFAULT_REPEAT_CLICK_TOLERANCE_PX).floor() as i64
}

fn batch_command_fingerprint(cmd: &Command) -> String {
    match cmd {
        Command::Move { x, y } => format!("move({},{})", bucket_px(*x), bucket_px(*y)),
        Command::Click { x, y, button, count } => {
            format!("click({},{},{button:?},x{count})", bucket_px(*x), bucket_px(*y))
        }
        Command::DoubleClick { x, y } => format!("double({},{})", bucket_px(*x), bucket_px(*y)),
        Command::Drag { x1, y1, x2, y2 } => {
            format!(
                "drag({},{},{},{})",
                bucket_px(*x1),
                bucket_px(*y1),
                bucket_px(*x2),
                bucket_px(*y2)
            )
        }
        Command::Scroll { x, y, dx, dy } => {
            format!("scroll({},{},{dx:.0},{dy:.0})", bucket_px(*x), bucket_px(*y))
        }
        Command::Press { combo } => format!("press({})", combo.canonical()),
        Command::ElementPress { n } => format!("el_press(#{n})"),
        Command::ElementFocus { n } => format!("el_focus(#{n})"),
        // Never retain raw typed text in batch fingerprints.
        Command::Type { text } => {
            format!("type(len={},h={})", text.chars().count(), fnv1a_64_hex(text))
        }
        Command::ElementType { n, text } => {
            format!("el_type(#{n},len={},h={})", text.chars().count(), fnv1a_64_hex(text))
        }
        Command::Open { target } => format!("open(h={})", fnv1a_64_hex(target)),
        Command::Hold { target } => format!("hold({target:?})"),
        Command::Release { target } => format!("release({target:?})"),
        Command::Copy { rect } => {
            format!(
                "copy({},{},{},{})",
                bucket_px(rect.x),
                bucket_px(rect.y),
                bucket_px(rect.w),
                bucket_px(rect.h)
            )
        }
        other => format!("{other:?}"),
    }
}

/// Returns `true` for unmodified, non-activating, non-printable keyboard navigation / scroll
/// actions that legitimately repeat while the screen keeps advancing (e.g. 2048 arrow moves,
/// multi-screen scrolling, paging). Excludes activating keys (`space`, `tab`, `return`) and
/// printable letters (`wasd`, `hjkl`).
pub fn is_progressive_nav_command(cmd: &Command) -> bool {
    match cmd {
        Command::Scroll { .. } => true,
        Command::Press { combo } => {
            combo.modifiers.is_empty()
                && matches!(
                    combo.key.as_str(),
                    "up" | "down" | "left" | "right" | "pageup" | "pagedown" | "home" | "end"
                )
        }
        _ => false,
    }
}

/// Outcome of evaluating a turn's mutating actions in `BatchRepeatGuard`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchLoopVerdict {
    Continue,
    WarnLoop,
    Stuck,
}

/// Detects repeated multi-command turn batches (`[A, A, A]`) and 2-turn oscillating loops
/// (`[A, B, A, B]` where `A != B`) without storing raw typed text.
/// Unmodified navigation/scroll turns that produce observable screen/AX progress are tracked
/// separately with a higher warn/hard ceiling so games (e.g. 2048) and multi-screen scrolling
/// do not trip false-positive `Stuck` stops.
#[derive(Debug)]
pub struct BatchRepeatGuard {
    history: VecDeque<String>,
    progressive_nav_streak: usize,
    progressive_nav_hard_limit: Option<usize>,
}

impl Default for BatchRepeatGuard {
    fn default() -> Self {
        Self {
            history: VecDeque::new(),
            progressive_nav_streak: 0,
            progressive_nav_hard_limit: Some(DEFAULT_PROGRESSIVE_NAV_HARD_LIMIT),
        }
    }
}

impl BatchRepeatGuard {
    pub fn new() -> Self {
        Self::default()
    }

    /// Overrides the hard consecutive limit for advancing unmodified navigation/scroll turns.
    /// Defaults to `Some(DEFAULT_PROGRESSIVE_NAV_HARD_LIMIT)` so long games/scrolling run smoothly
    /// while unattended animated pages cannot loop forever.
    pub fn with_progressive_nav_hard_limit(mut self, limit: Option<usize>) -> Self {
        self.progressive_nav_hard_limit = limit;
        self
    }

    pub fn reset(&mut self) {
        self.history.clear();
        self.progressive_nav_streak = 0;
    }

    /// Evaluates a turn's executed mutating commands alongside whether the turn made observable
    /// screen/AX progress. Emits `WarnLoop` one turn before hard-stopping on `Stuck`.
    pub fn evaluate_turn(&mut self, cmds: &[Command], progressed: bool) -> BatchLoopVerdict {
        let mut mutating = Vec::new();
        let mut parts = Vec::new();
        for cmd in cmds {
            if cmd.is_mutating() {
                parts.push(batch_command_fingerprint(cmd));
                mutating.push(cmd);
            }
        }
        if mutating.is_empty() {
            return BatchLoopVerdict::Continue;
        }
        if progressed && mutating.iter().all(|c| is_progressive_nav_command(c)) {
            self.progressive_nav_streak = self.progressive_nav_streak.saturating_add(1);
            self.history.clear();
            if let Some(limit) = self.progressive_nav_hard_limit
                && self.progressive_nav_streak >= limit
            {
                return BatchLoopVerdict::Stuck;
            }
            if self.progressive_nav_streak.is_multiple_of(DEFAULT_PROGRESSIVE_NAV_WARN_TURNS) {
                return BatchLoopVerdict::WarnLoop;
            }
            return BatchLoopVerdict::Continue;
        }

        self.progressive_nav_streak = 0;
        let sig = parts.join(";");
        if self.history.len() >= MAX_BATCH_HISTORY {
            self.history.pop_front();
        }
        self.history.push_back(sig);

        let len = self.history.len();
        if len >= DEFAULT_REPEAT_BATCH_LIMIT {
            let tail = &self.history[len - 1];
            let all_same =
                (2..=DEFAULT_REPEAT_BATCH_LIMIT).all(|offset| self.history[len - offset] == *tail);
            if all_same {
                return BatchLoopVerdict::Stuck;
            }
        }
        if len >= 4 {
            let a1 = &self.history[len - 4];
            let b1 = &self.history[len - 3];
            let a2 = &self.history[len - 2];
            let b2 = &self.history[len - 1];
            if a1 != b1 && a1 == a2 && b1 == b2 {
                return BatchLoopVerdict::Stuck;
            }
        }
        if len >= 3 {
            let a1 = &self.history[len - 3];
            let b1 = &self.history[len - 2];
            let a2 = &self.history[len - 1];
            if a1 != b1 && a1 == a2 {
                return BatchLoopVerdict::WarnLoop;
            }
        }
        if len >= 2 && self.history[len - 2] == self.history[len - 1] {
            return BatchLoopVerdict::WarnLoop;
        }
        BatchLoopVerdict::Continue
    }

    /// Records a turn's executed commands (filtering to mutating commands only) and returns
    /// `true` when either 3 consecutive identical batches or an `[A, B, A, B]` oscillation occurs.
    pub fn record_turn_and_blocks(&mut self, cmds: &[Command]) -> bool {
        matches!(self.evaluate_turn(cmds, false), BatchLoopVerdict::Stuck)
    }
}

pub(crate) fn merge_held_modifiers(combo: &KeyCombo, held_keys: &[String]) -> KeyCombo {
    let mut modifiers = combo.modifiers.clone();
    for m in dive_protocol::keys::MODIFIER_ORDER {
        if held_keys.iter().any(|k| k == m) && !modifiers.iter().any(|x| x == m) {
            modifiers.push((*m).to_string());
        }
    }
    modifiers.sort_by_key(|m| {
        dive_protocol::keys::MODIFIER_ORDER.iter().position(|x| x == m).unwrap_or(usize::MAX)
    });
    KeyCombo { modifiers, key: combo.key.clone() }
}

fn is_send_shortcut(combo: &KeyCombo) -> bool {
    matches!(
        combo.canonical().as_str(),
        "command+return" | "shift+command+d" | "control+return" | "option+s"
    )
}

fn is_return_combo(combo: &KeyCombo) -> bool {
    combo.key == "return" || matches!(combo.canonical().as_str(), "control+m" | "control+j")
}

fn element_all_labels(el: &AxElement) -> Vec<&str> {
    [
        el.title.as_deref(),
        el.label.as_deref(),
        el.placeholder.as_deref(),
        el.help.as_deref(),
        el.id.as_deref(),
        el.ancestor.as_deref(),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .collect()
}

/// Prevents accidental double-sends across turns (e.g. a model retrying `Send` or `cmd+return`
/// after not noticing the first message already went through). Never stores raw typed text.
#[derive(Debug, Default)]
pub struct SendGuard {
    first_send_turn: Option<u32>,
    sent_keys: Vec<String>,
    typed_in_message_field: bool,
    typed_in_search_field: bool,
    typed_in_unnamed_field: bool,
}

impl SendGuard {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    fn classify_newline_element(n: u32, elements: &[AxElement]) -> Option<String> {
        match elements.iter().find(|e| e.n == n) {
            Some(el) => {
                let labels = element_all_labels(el);
                // Chat composers often expose AXTextArea/TextArea/Document; message labels win.
                if labels.iter().copied().any(dive_safety::is_message_field_label) {
                    Some(format!("newline_type(#{n})"))
                } else if dive_safety::is_multiline_text_role(&el.role)
                    || labels.iter().copied().any(dive_safety::is_search_label)
                {
                    None
                } else {
                    Some(format!("newline_type(#{n})"))
                }
            }
            None => Some(format!("newline_type(#{n})")),
        }
    }

    fn classify_send(
        &self,
        cmd: &Command,
        elements: &[AxElement],
        held_keys: &[String],
    ) -> Option<String> {
        self.classify_send_with_target(cmd, elements, held_keys, None)
    }

    fn classify_send_with_target(
        &self,
        cmd: &Command,
        elements: &[AxElement],
        held_keys: &[String],
        fallback_target_n: Option<u32>,
    ) -> Option<String> {
        match cmd {
            Command::Press { combo } => {
                let effective = merge_held_modifiers(combo, held_keys);
                if is_send_shortcut(&effective) {
                    return Some(format!("press({})", effective.canonical()));
                }
                if is_return_combo(&effective) {
                    if self.typed_in_search_field && !self.typed_in_message_field {
                        return None;
                    }
                    if self.typed_in_message_field {
                        return Some("return(message)".to_string());
                    }
                    if self.typed_in_unnamed_field {
                        return Some("return(unnamed)".to_string());
                    }
                }
                None
            }
            Command::ElementType { n, text } if text.contains('\n') || text.contains('\r') => {
                Self::classify_newline_element(*n, elements)
            }
            Command::Type { text } if text.contains('\n') || text.contains('\r') => {
                if let Some(target_n) = fallback_target_n {
                    Self::classify_newline_element(target_n, elements)
                } else if !self.typed_in_search_field {
                    // Fail closed: line breaks in unnamed/message/freshly-clicked fields may send.
                    Some("newline_type(focused)".to_string())
                } else {
                    None
                }
            }
            Command::ElementPress { n } => {
                let el = elements.iter().find(|e| e.n == *n)?;
                // Do not short-circuit on primary `is_backs_out` so secondary metadata
                // like `label="Cancel & Send"` cannot bypass SendGuard.
                if element_all_labels(el).into_iter().any(dive_safety::is_send_label) {
                    Some(format!("el_press(#{n})"))
                } else {
                    None
                }
            }
            Command::Click { x, y, .. } | Command::DoubleClick { x, y } => {
                let pt = dive_protocol::Point::new(*x, *y);
                let Ok(hits) = dive_safety::resolve_click_candidates(pt, elements) else {
                    return None;
                };
                if hits.is_empty() {
                    return None;
                }
                let smallest = hits[0];
                if dive_safety::should_walk_enclosing_interactive(smallest) {
                    for anc in &hits[1..] {
                        if dive_safety::is_interactive_click_role(&anc.role)
                            && element_all_labels(anc).into_iter().any(dive_safety::is_send_label)
                        {
                            return Some(format!("el_press(#{})", anc.n));
                        }
                    }
                }
                if element_all_labels(smallest).into_iter().any(dive_safety::is_send_label) {
                    return Some(format!("el_press(#{})", smallest.n));
                }
                None
            }
            _ => None,
        }
    }

    /// Returns a confirmation reason when executing `cmd` would repeat a send action after an
    /// earlier turn already sent or repeat the exact same send key within the current turn.
    pub fn should_confirm_repeat_send(
        &self,
        turn: u32,
        cmd: &Command,
        elements: &[AxElement],
        held_keys: &[String],
    ) -> Option<String> {
        let key = self.classify_send(cmd, elements, held_keys)?;
        let earlier_turn_sent = self.first_send_turn.is_some_and(|t| t < turn);
        let same_key_sent = self.sent_keys.iter().any(|k| k == &key);
        if earlier_turn_sent || same_key_sent {
            Some(
                "repeating a send action after an earlier send already executed; confirm before sending again"
                    .to_string(),
            )
        } else {
            None
        }
    }

    /// Updates typing/send state after an executed command.
    pub fn note_executed(
        &mut self,
        turn: u32,
        cmd: &Command,
        elements: &[AxElement],
        held_keys: &[String],
    ) {
        self.note_executed_with_target(turn, cmd, elements, held_keys, None);
    }

    /// Updates typing/send state after an executed command, allowing callers such as
    /// Branch B (`AXSetValue` -> `ElementFocus + Type` fallback) to preserve target element
    /// search/message semantics.
    pub fn note_executed_with_target(
        &mut self,
        turn: u32,
        cmd: &Command,
        elements: &[AxElement],
        held_keys: &[String],
        fallback_target_n: Option<u32>,
    ) {
        if let Some(key) =
            self.classify_send_with_target(cmd, elements, held_keys, fallback_target_n)
        {
            if self.first_send_turn.is_none() {
                self.first_send_turn = Some(turn);
            }
            if !self.sent_keys.iter().any(|k| k == &key) && self.sent_keys.len() < MAX_SENT_KEYS {
                self.sent_keys.push(key);
            }
            self.typed_in_message_field = false;
            self.typed_in_search_field = false;
            self.typed_in_unnamed_field = false;
            return;
        }
        let classify_target_el = |this: &mut Self, target_n: u32| {
            if let Some(el) = elements.iter().find(|e| e.n == target_n) {
                let labels = element_all_labels(el);
                if labels.iter().copied().any(dive_safety::is_search_label) {
                    this.typed_in_search_field = true;
                    this.typed_in_message_field = false;
                    this.typed_in_unnamed_field = false;
                } else if labels.iter().copied().any(dive_safety::is_message_field_label) {
                    this.typed_in_message_field = true;
                    this.typed_in_search_field = false;
                    this.typed_in_unnamed_field = false;
                } else {
                    this.typed_in_search_field = false;
                    this.typed_in_message_field = false;
                    this.typed_in_unnamed_field = true;
                }
            } else {
                this.typed_in_search_field = false;
                this.typed_in_message_field = false;
                this.typed_in_unnamed_field = true;
            }
        };
        match cmd {
            Command::ElementType { n, .. } => classify_target_el(self, *n),
            Command::Type { .. } => {
                if let Some(target_n) = fallback_target_n {
                    classify_target_el(self, target_n);
                } else {
                    self.typed_in_search_field = false;
                    self.typed_in_message_field = false;
                    self.typed_in_unnamed_field = true;
                }
            }
            Command::Click { .. }
            | Command::DoubleClick { .. }
            | Command::Drag { .. }
            | Command::ElementFocus { .. } => {
                self.typed_in_message_field = false;
                self.typed_in_search_field = false;
                self.typed_in_unnamed_field = false;
            }
            Command::Press { combo } if combo.key == "tab" => {
                self.typed_in_message_field = false;
                self.typed_in_search_field = false;
                self.typed_in_unnamed_field = false;
            }
            _ => {}
        }
    }
}

const MAX_RETYPE_FPS_PER_TURN: usize = 32;

/// Detects when the model types the exact same non-empty text as the immediately preceding turn
/// and tries to finish with `done` (a common sign the field now holds duplicate text).
/// Stores only length + 64-bit FNV-1a fingerprints, never raw typed text.
#[derive(Debug, Default)]
pub struct RetypeGuard {
    prev_turn_fps: Vec<String>,
    cur_turn_fps: Vec<String>,
}

impl RetypeGuard {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn note_typed(&mut self, text: &str) {
        let trimmed = text.trim();
        if trimmed.is_empty() || self.cur_turn_fps.len() >= MAX_RETYPE_FPS_PER_TURN {
            return;
        }
        let fp = format!("len={},h={}", trimmed.chars().count(), fnv1a_64_hex(trimmed));
        if !self.cur_turn_fps.iter().any(|existing| existing == &fp) {
            self.cur_turn_fps.push(fp);
        }
    }

    pub fn repeats_previous_turn_typing(&self) -> bool {
        !self.cur_turn_fps.is_empty()
            && !self.prev_turn_fps.is_empty()
            && self.cur_turn_fps.iter().any(|fp| self.prev_turn_fps.contains(fp))
    }

    pub fn finish_turn(&mut self) {
        self.prev_turn_fps = std::mem::take(&mut self.cur_turn_fps);
    }

    pub fn reset(&mut self) {
        self.prev_turn_fps.clear();
        self.cur_turn_fps.clear();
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

    #[test]
    fn batch_repeat_guard_catches_identical_and_oscillating_batches_without_leaking_text() {
        let secret = "super-secret-password-value";
        let fp = batch_command_fingerprint(&Command::Type { text: secret.into() });
        assert!(!fp.contains(secret));
        assert!(fp.starts_with("type(len="));

        // 3 consecutive identical multi-step batches
        let mut g = BatchRepeatGuard::new();
        let batch_a = vec![
            Command::Click { x: 100.0, y: 100.0, button: MouseButton::Left, count: 1 },
            Command::Press {
                combo: dive_protocol::parse_combo("return", dive_protocol::Platform::Macos)
                    .unwrap(),
            },
        ];
        let batch_a_near = vec![
            Command::Click { x: 102.0, y: 98.0, button: MouseButton::Left, count: 1 },
            Command::Press {
                combo: dive_protocol::parse_combo("return", dive_protocol::Platform::Macos)
                    .unwrap(),
            },
        ];
        assert!(!g.record_turn_and_blocks(&batch_a));
        assert!(!g.record_turn_and_blocks(&[])); // non-mutating turn ignored
        assert!(!g.record_turn_and_blocks(&batch_a_near));
        assert!(g.record_turn_and_blocks(&batch_a));

        // 2-turn oscillation [A, B, A, B]
        g.reset();
        let batch_b = vec![click(300.0, 300.0, MouseButton::Left, 1)];
        assert!(!g.record_turn_and_blocks(&batch_a));
        assert!(!g.record_turn_and_blocks(&batch_b));
        assert!(!g.record_turn_and_blocks(&batch_a));
        assert!(g.record_turn_and_blocks(&batch_b));
    }

    #[test]
    fn progressive_nav_guard_allows_advancing_2048_loops_and_blocks_stalled_or_non_nav() {
        let down = vec![Command::Press {
            combo: dive_protocol::parse_combo("down", dive_protocol::Platform::Macos).unwrap(),
        }];
        let left = vec![Command::Press {
            combo: dive_protocol::parse_combo("left", dive_protocol::Platform::Macos).unwrap(),
        }];
        let cmd_down = [Command::Press {
            combo: dive_protocol::parse_combo("command+down", dive_protocol::Platform::Macos)
                .unwrap(),
        }];
        let scroll = [Command::Scroll { x: 400.0, y: 400.0, dx: 0.0, dy: -200.0 }];
        let click_a = vec![click(100.0, 100.0, MouseButton::Left, 1)];
        let click_b = vec![click(200.0, 200.0, MouseButton::Left, 1)];

        assert!(is_progressive_nav_command(&down[0]));
        assert!(is_progressive_nav_command(&left[0]));
        assert!(is_progressive_nav_command(&scroll[0]));
        assert!(!is_progressive_nav_command(&cmd_down[0]));
        assert!(!is_progressive_nav_command(&click_a[0]));
        for blocked_key in ["space", "tab", "return", "w", "a", "s", "d", "h", "j", "k", "l"] {
            let cmd = Command::Press {
                combo: dive_protocol::parse_combo(blocked_key, dive_protocol::Platform::Macos)
                    .unwrap(),
            };
            assert!(
                !is_progressive_nav_command(&cmd),
                "{blocked_key} must not be classified as progressive nav"
            );
        }

        // Default guard runs smoothly past 16 and 64 turns, warns every 16 turns, and caps at 128.
        let mut g = BatchRepeatGuard::new();
        for turn in 1..=DEFAULT_PROGRESSIVE_NAV_HARD_LIMIT {
            let cmd = if turn % 2 == 1 { &down } else { &left };
            let v = g.evaluate_turn(cmd, true);
            if turn == DEFAULT_PROGRESSIVE_NAV_HARD_LIMIT {
                assert_eq!(v, BatchLoopVerdict::Stuck);
            } else if turn % DEFAULT_PROGRESSIVE_NAV_WARN_TURNS == 0 {
                assert_eq!(v, BatchLoopVerdict::WarnLoop, "expected WarnLoop on turn {turn}");
            } else {
                assert_eq!(v, BatchLoopVerdict::Continue, "unexpected verdict on turn {turn}");
            }
        }

        // Explicit opt-out (`None`) runs past the default hard limit when requested.
        let mut g_unbounded = BatchRepeatGuard::new().with_progressive_nav_hard_limit(None);
        for turn in 1..=(DEFAULT_PROGRESSIVE_NAV_HARD_LIMIT + 16) {
            let cmd = if turn % 2 == 1 { &down } else { &left };
            let v = g_unbounded.evaluate_turn(cmd, true);
            if turn % DEFAULT_PROGRESSIVE_NAV_WARN_TURNS == 0 {
                assert_eq!(v, BatchLoopVerdict::WarnLoop, "expected WarnLoop on turn {turn}");
            } else {
                assert_eq!(v, BatchLoopVerdict::Continue, "unexpected verdict on turn {turn}");
            }
        }

        // Stalled nav (progressed = false) still warns on [A, B, A] and blocks on [A, B, A, B].
        g.reset();
        assert_eq!(g.evaluate_turn(&down, false), BatchLoopVerdict::Continue);
        assert_eq!(g.evaluate_turn(&left, false), BatchLoopVerdict::Continue);
        assert_eq!(g.evaluate_turn(&down, false), BatchLoopVerdict::WarnLoop);
        assert_eq!(g.evaluate_turn(&left, false), BatchLoopVerdict::Stuck);

        // Pointer click oscillation still warns on [A, B, A] and blocks on [A, B, A, B] even with progress.
        g.reset();
        assert_eq!(g.evaluate_turn(&click_a, true), BatchLoopVerdict::Continue);
        assert_eq!(g.evaluate_turn(&click_b, true), BatchLoopVerdict::Continue);
        assert_eq!(g.evaluate_turn(&click_a, true), BatchLoopVerdict::WarnLoop);
        assert_eq!(g.evaluate_turn(&click_b, true), BatchLoopVerdict::Stuck);
    }

    #[test]
    fn send_guard_allows_first_send_and_confirms_repeat_but_skips_search_return() {
        let mut g = SendGuard::new();
        let els = vec![
            AxElement {
                n: 1,
                role: "AXTextField".into(),
                title: Some("Message".into()),
                label: None,
                placeholder: None,
                id: None,
                value: None,
                help: None,
                ancestor: None,
                dialog: None,
                frame: dive_protocol::Rect::new(0.0, 0.0, 200.0, 30.0),
                enabled: true,
                layer: None,
            },
            AxElement {
                n: 2,
                role: "AXButton".into(),
                title: Some("Send".into()),
                label: None,
                placeholder: None,
                id: None,
                value: None,
                help: None,
                ancestor: None,
                dialog: None,
                frame: dive_protocol::Rect::new(210.0, 0.0, 60.0, 30.0),
                enabled: true,
                layer: None,
            },
            AxElement {
                n: 3,
                role: "AXSearchField".into(),
                title: Some("Search chats".into()),
                label: None,
                placeholder: None,
                id: None,
                value: None,
                help: None,
                ancestor: None,
                dialog: None,
                frame: dive_protocol::Rect::new(0.0, 40.0, 200.0, 30.0),
                enabled: true,
                layer: None,
            },
        ];
        let ret = Command::Press {
            combo: dive_protocol::parse_combo("return", dive_protocol::Platform::Macos).unwrap(),
        };
        let type_msg = Command::ElementType { n: 1, text: "hi".into() };
        let press_send = Command::ElementPress { n: 2 };
        let type_search = Command::ElementType { n: 3, text: "alice".into() };

        // Turn 1: typing into message + return is allowed once
        assert!(g.should_confirm_repeat_send(1, &type_msg, &els, &[]).is_none());
        g.note_executed(1, &type_msg, &els, &[]);
        assert!(g.should_confirm_repeat_send(1, &ret, &els, &[]).is_none());
        g.note_executed(1, &ret, &els, &[]);

        // Turn 2: pressing Send again MUST confirm
        assert!(g.should_confirm_repeat_send(2, &press_send, &els, &[]).is_some());

        // Turn 2: Return inside search field does NOT trigger repeat-send
        g.note_executed(2, &type_search, &els, &[]);
        assert!(g.should_confirm_repeat_send(2, &ret, &els, &[]).is_none());

        // Reset clears send history (e.g. after user steering)
        g.reset();
        assert!(g.should_confirm_repeat_send(3, &press_send, &els, &[]).is_none());

        // Unnamed `type` + `return` records send on Turn 1 and confirms on Turn 2.
        let raw_type = Command::Type { text: "hello".into() };
        g.note_executed(1, &raw_type, &els, &[]);
        assert!(g.should_confirm_repeat_send(1, &ret, &els, &[]).is_none());
        g.note_executed(1, &ret, &els, &[]);
        g.note_executed(2, &raw_type, &els, &[]);
        assert!(g.should_confirm_repeat_send(2, &ret, &els, &[]).is_some());

        // Search -> Tab -> Return does NOT stay stuck in search-exempt state.
        g.note_executed(2, &type_search, &els, &[]);
        let tab = Command::Press {
            combo: dive_protocol::parse_combo("tab", dive_protocol::Platform::Macos).unwrap(),
        };
        g.note_executed(2, &tab, &els, &[]);
        assert!(g.should_confirm_repeat_send(2, &ret, &els, &[]).is_none());

        // Held modifier `command` + `return` merges to `command+return` send shortcut.
        g.reset();
        let held_cmd = vec!["command".to_string()];
        assert!(g.should_confirm_repeat_send(1, &ret, &els, &held_cmd).is_none());
        g.note_executed(1, &ret, &els, &held_cmd);
        assert!(g.should_confirm_repeat_send(2, &ret, &els, &held_cmd).is_some());

        // Branch B fallback preserves search-field semantics via `fallback_target_n`.
        g.reset();
        g.note_executed_with_target(1, &raw_type, &els, &[], Some(3));
        assert!(g.should_confirm_repeat_send(1, &ret, &els, &[]).is_none());
        g.note_executed(1, &ret, &els, &[]);
        g.note_executed_with_target(2, &raw_type, &els, &[], Some(3));
        assert!(g.should_confirm_repeat_send(2, &ret, &els, &[]).is_none());

        // Search -> unnamed ElementType / raw Type MUST clear search exemption.
        g.reset();
        g.note_executed(1, &type_search, &els, &[]);
        g.note_executed(1, &raw_type, &els, &[]);
        assert!(g.should_confirm_repeat_send(1, &ret, &els, &[]).is_none());
        g.note_executed(1, &ret, &els, &[]);
        g.note_executed(2, &raw_type, &els, &[]);
        assert!(g.should_confirm_repeat_send(2, &ret, &els, &[]).is_some());

        // Clicking an unnamed child AXImage inside a "Send" AXButton shares `el_press(#N)` key.
        g.reset();
        let nested = vec![
            AxElement {
                n: 20,
                role: "AXButton".into(),
                title: Some("Send".into()),
                label: None,
                placeholder: None,
                id: None,
                value: None,
                help: None,
                ancestor: None,
                dialog: None,
                frame: dive_protocol::Rect::new(100.0, 100.0, 80.0, 40.0),
                enabled: true,
                layer: None,
            },
            AxElement {
                n: 21,
                role: "AXImage".into(),
                title: None,
                label: None,
                placeholder: None,
                id: None,
                value: None,
                help: None,
                ancestor: None,
                dialog: None,
                frame: dive_protocol::Rect::new(130.0, 110.0, 20.0, 20.0),
                enabled: true,
                layer: None,
            },
        ];
        let click_icon = Command::Click {
            x: 140.0,
            y: 120.0,
            button: dive_protocol::MouseButton::Left,
            count: 1,
        };
        let press_outer = Command::ElementPress { n: 20 };
        assert!(g.should_confirm_repeat_send(1, &click_icon, &nested, &[]).is_none());
        g.note_executed(1, &click_icon, &nested, &[]);
        assert!(g.should_confirm_repeat_send(1, &press_outer, &nested, &[]).is_some());

        // Same-turn collision: clicking a "Send" child AXStaticText (#22) inside "Send" AXButton (#20)
        // prefers outer interactive key `el_press(#20)`.
        g.reset();
        let mut nested_labeled = nested;
        nested_labeled.push(AxElement {
            n: 22,
            role: "AXStaticText".into(),
            title: Some("Send".into()),
            label: None,
            placeholder: None,
            id: None,
            value: None,
            help: None,
            ancestor: None,
            dialog: None,
            frame: dive_protocol::Rect::new(110.0, 110.0, 30.0, 20.0),
            enabled: true,
            layer: None,
        });
        let click_label = Command::Click {
            x: 120.0,
            y: 120.0,
            button: dive_protocol::MouseButton::Left,
            count: 1,
        };
        assert!(g.should_confirm_repeat_send(1, &click_label, &nested_labeled, &[]).is_none());
        g.note_executed(1, &click_label, &nested_labeled, &[]);
        assert!(g.should_confirm_repeat_send(1, &press_outer, &nested_labeled, &[]).is_some());
    }

    #[test]
    fn retype_guard_detects_consecutive_identical_typing_without_storing_plaintext() {
        let mut g = RetypeGuard::new();
        let secret = "top-secret-phrase-xyz";
        g.note_typed(secret);
        assert!(g.cur_turn_fps.iter().all(|fp| !fp.contains(secret)));
        assert!(!g.repeats_previous_turn_typing());
        g.finish_turn();

        // Consecutive turn typing same text triggers.
        g.note_typed(secret);
        assert!(g.repeats_previous_turn_typing());
        g.finish_turn();

        // Non-typing turn clears previous typing history.
        g.finish_turn();
        g.note_typed(secret);
        assert!(!g.repeats_previous_turn_typing());

        // Reset clears all history.
        g.finish_turn();
        g.reset();
        g.note_typed(secret);
        assert!(!g.repeats_previous_turn_typing());
    }

    #[test]
    fn send_guard_catches_embedded_newline_and_exempts_textarea_and_search() {
        let mk_el = |n: u32, role: &str, title: &str| AxElement {
            n,
            role: role.into(),
            title: Some(title.into()),
            label: None,
            placeholder: None,
            id: None,
            value: None,
            help: None,
            ancestor: None,
            dialog: None,
            frame: dive_protocol::Rect::new(0.0, 0.0, 200.0, 32.0),
            enabled: true,
            layer: None,
        };
        let els = vec![
            mk_el(1, "AXTextField", "Message"),
            mk_el(2, "AXTextArea", "Notes"),
            mk_el(3, "AXSearchField", "Search"),
        ];

        // 1. Single-line message field with embedded newline counts as a send.
        let mut g = SendGuard::new();
        let el_nl = Command::ElementType { n: 1, text: "hello\n".into() };
        assert!(g.should_confirm_repeat_send(1, &el_nl, &els, &[]).is_none());
        g.note_executed(1, &el_nl, &els, &[]);
        // Repeat in turn 2 must require confirmation.
        assert!(g.should_confirm_repeat_send(2, &el_nl, &els, &[]).is_some());
        // No raw text retained in sent_keys.
        assert!(g.sent_keys.iter().all(|k| !k.contains("hello")));

        // 2. Focused Type with embedded newline after typing in message field counts as a send.
        let mut g2 = SendGuard::new();
        let msg_type = Command::ElementType { n: 1, text: "draft".into() };
        g2.note_executed(1, &msg_type, &els, &[]);
        let raw_nl = Command::Type { text: "send now\r\n".into() };
        assert!(g2.should_confirm_repeat_send(1, &raw_nl, &els, &[]).is_none());
        g2.note_executed(1, &raw_nl, &els, &[]);
        assert!(g2.should_confirm_repeat_send(2, &raw_nl, &els, &[]).is_some());

        // 3. AXTextArea (non-message) and Search fields are exempt from embedded-newline send classification.
        let mut g3 = SendGuard::new();
        let area_nl = Command::ElementType { n: 2, text: "line1\nline2".into() };
        g3.note_executed(1, &area_nl, &els, &[]);
        assert!(g3.should_confirm_repeat_send(2, &area_nl, &els, &[]).is_none());

        let search_nl = Command::ElementType { n: 3, text: "query\n".into() };
        g3.note_executed(1, &search_nl, &els, &[]);
        assert!(g3.should_confirm_repeat_send(2, &search_nl, &els, &[]).is_none());

        // 4. AXTextArea labeled "Message" (chat composer) MUST NOT be exempt.
        let composer = vec![mk_el(4, "AXTextArea", "Message")];
        let mut g4 = SendGuard::new();
        let comp_nl = Command::ElementType { n: 4, text: "hi\n".into() };
        g4.note_executed(1, &comp_nl, &composer, &[]);
        assert!(g4.should_confirm_repeat_send(2, &comp_nl, &composer, &[]).is_some());

        // 5. Turn-1 Type with newline in a freshly clicked unnamed box records send and blocks Turn 2.
        let mut g5 = SendGuard::new();
        let click = Command::Click {
            x: 100.0,
            y: 100.0,
            button: dive_protocol::MouseButton::Left,
            count: 1,
        };
        g5.note_executed(1, &click, &els, &[]);
        let unnamed_nl = Command::Type { text: "ping\n".into() };
        assert!(g5.should_confirm_repeat_send(1, &unnamed_nl, &els, &[]).is_none());
        g5.note_executed(1, &unnamed_nl, &els, &[]);
        assert!(g5.should_confirm_repeat_send(2, &unnamed_nl, &els, &[]).is_some());

        // 6. Branch B fallback_target_n classifies against target element identically to ElementType.
        let mut g6 = SendGuard::new();
        g6.note_executed_with_target(1, &unnamed_nl, &composer, &[], Some(4));
        assert!(g6.should_confirm_repeat_send(2, &comp_nl, &composer, &[]).is_some());
        let mut g7 = SendGuard::new();
        g7.note_executed_with_target(1, &unnamed_nl, &els, &[], Some(2));
        assert!(g7.should_confirm_repeat_send(2, &area_nl, &els, &[]).is_none());
    }
}
