//! Fail-closed safety gate, linear-time shell de-obfuscation & deny rules,
//! multilingual homoglyph risk detection, human-interrupt & double-Esc kill switch,
//! credential redaction, single-agent acting lock, and egress allowlists.

pub mod acting;
pub mod deny;
pub mod egress;
pub mod gate;
pub mod interrupt;
pub mod private_fs;
pub mod redact;
pub mod risk;

pub use acting::{ActingLock, ActingLockError};
pub use deny::{DenyMatch, check_text_deny, is_invisible_char, normalize_unix, normalize_windows};
pub use egress::{EgressError, EgressPolicy};
pub use gate::{
    GateConfig, GateContext, SafetyGate, Verdict, is_interactive_click_role,
    is_multiline_text_role, is_text_input_role, resolve_click_candidates,
    should_walk_enclosing_interactive,
};
pub use interrupt::{
    EVENT_TAG, InputArbiter, InterruptAction, KillSwitch, PointerTolerance, UserInputEvent,
    escape_keycode_for,
};
pub use redact::{error_text, redact};
pub use risk::{
    is_always_ask_target, is_backs_out, is_message_field_label, is_risky, is_search_label,
    is_send_label, is_sensitive_field, risk_score, strip_invisible_and_fold_homoglyphs,
};
