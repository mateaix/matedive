use crate::deny::{DenyMatch, check_text_deny};
use crate::risk::{is_backs_out, is_risky, is_sensitive_field};
use dive_protocol::{AxElement, Command, KeyCombo, Mode, validate_open_target};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

const TYPED_LINE_CAP: usize = 4000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Verdict {
    Allow,
    Confirm { reason: String },
    Deny { reason: String },
}

#[derive(Debug, Clone)]
pub struct GateConfig {
    pub confirmations_enabled: bool,
    pub require_confirm_for_all_mutations: bool,
    pub extra_deny_substrings: Vec<String>,
    pub allow_drive_mode: bool,
}

impl Default for GateConfig {
    fn default() -> Self {
        Self {
            confirmations_enabled: true,
            require_confirm_for_all_mutations: false,
            extra_deny_substrings: Vec::new(),
            allow_drive_mode: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct GateContext<'a> {
    pub mode: Mode,
    pub drive_consent: bool,
    pub private_capture: bool,
    pub elements: &'a [AxElement],
    pub held_keys: &'a [String],
}

/// Fail-closed safety gate enforcing mode restrictions, hard-deny obfuscation rules,
/// cross-command `TypedLine` assembly, close/quit protection, and multilingual risk checks.
pub struct SafetyGate {
    typed_line: Mutex<String>,
    typed_overflow: Mutex<bool>,
}

impl Default for SafetyGate {
    fn default() -> Self {
        Self::new()
    }
}

impl SafetyGate {
    pub fn new() -> Self {
        Self { typed_line: Mutex::new(String::new()), typed_overflow: Mutex::new(false) }
    }

    pub fn reset_typed_line(&self) {
        self.typed_line.lock().clear();
        *self.typed_overflow.lock() = false;
    }

    fn append_typed(&self, text: &str) {
        let mut buf = self.typed_line.lock();
        if buf.len() + text.len() > TYPED_LINE_CAP {
            *self.typed_overflow.lock() = true;
            buf.clear();
        } else {
            buf.push_str(text);
        }
    }

    pub fn evaluate(&self, cmd: &Command, ctx: &GateContext<'_>, cfg: &GateConfig) -> Verdict {
        // 1. Mode guards
        if ctx.mode == Mode::Guide && !cmd.is_guide_allowed() {
            return Verdict::Deny {
                reason: "mutating commands are disabled in Guide mode".to_string(),
            };
        }
        if ctx.mode == Mode::Drive && (!ctx.drive_consent || !cfg.allow_drive_mode) {
            return Verdict::Deny {
                reason: "Drive mode lacks consent or policy permission".to_string(),
            };
        }

        // 2. Hard-deny checks on typed text & open targets
        match cmd {
            Command::Type { text } | Command::ElementType { text, .. } => {
                if let Some(m) = check_text_deny(text, &cfg.extra_deny_substrings) {
                    return deny_match_to_verdict(m);
                }
                if let Command::ElementType { n, .. } = cmd
                    && let Some(el) = ctx.elements.iter().find(|e| e.n == *n)
                {
                    if el.is_secure_field() {
                        return Verdict::Deny {
                            reason: "refusing to type into secure password field".to_string(),
                        };
                    }
                    if let Some(name) = el.display_name()
                        && is_sensitive_field(name)
                    {
                        return Verdict::Confirm {
                            reason: format!("sensitive field target: {name}"),
                        };
                    }
                }
                if text.contains('\n') || text.contains('\r') {
                    // Check assembled typed_line + new text BEFORE confirming/allowing on newline!
                    let overflow = *self.typed_overflow.lock();
                    let mut assembled = self.typed_line.lock().clone();
                    self.reset_typed_line();
                    if overflow {
                        return Verdict::Confirm {
                            reason: "typed line buffer exceeded cap before newline".to_string(),
                        };
                    }
                    assembled.push_str(text);
                    if let Some(m) = check_text_deny(&assembled, &cfg.extra_deny_substrings) {
                        return deny_match_to_verdict(m);
                    }
                    return self.maybe_confirm(cfg, "multiline text submits line break");
                }
                self.append_typed(text);
                if cfg.require_confirm_for_all_mutations {
                    return Verdict::Confirm {
                        reason: "policy requires confirmation for mutations".to_string(),
                    };
                }
                if ctx.held_keys.iter().any(|k| k == "command" || k == "control") {
                    return Verdict::Confirm {
                        reason: "typing while modifier key is held".to_string(),
                    };
                }
                Verdict::Allow
            }
            Command::Open { target } => {
                if let Err(err) = validate_open_target(target) {
                    return Verdict::Deny { reason: format!("invalid open target: {err}") };
                }
                if let Some(m) = check_text_deny(target, &cfg.extra_deny_substrings) {
                    return deny_match_to_verdict(m);
                }
                if cfg.require_confirm_for_all_mutations {
                    let base = target.split(['?', '#']).next().unwrap_or("");
                    return Verdict::Confirm {
                        reason: format!("policy confirm: open {}", crate::redact(base, &[])),
                    };
                }
                Verdict::Allow
            }
            Command::Press { combo } => {
                // Merge held modifiers so `hold command` + `press w` cannot bypass shortcut guards.
                let effective = merge_held_modifiers(combo, ctx.held_keys);
                let combo = &effective;
                // Always confirm quit/close even when confirmations are turned off!
                if is_close_combo(combo) {
                    return Verdict::Confirm {
                        reason: format!("close/quit shortcut: {}", combo.canonical()),
                    };
                }
                if ctx.mode == Mode::Background && is_global_combo(combo) {
                    return Verdict::Deny {
                        reason: format!(
                            "global shortcut blocked in Background mode: {}",
                            combo.canonical()
                        ),
                    };
                }
                if ctx.private_capture && ctx.mode == Mode::Drive && is_screenshot_combo(combo) {
                    return Verdict::Deny {
                        reason: "screenshot shortcut blocked in Private Drive mode".to_string(),
                    };
                }
                if combo.key == "delete" {
                    self.typed_line.lock().pop();
                }
                if is_line_submit_combo(combo) {
                    let overflow = *self.typed_overflow.lock();
                    let assembled = self.typed_line.lock().clone();
                    self.reset_typed_line();
                    if overflow {
                        return Verdict::Confirm {
                            reason: "typed line buffer exceeded cap before submit".to_string(),
                        };
                    }
                    if let Some(m) = check_text_deny(&assembled, &cfg.extra_deny_substrings) {
                        return deny_match_to_verdict(m);
                    }
                }
                if is_delete_combo(combo) || is_send_combo(combo) {
                    return Verdict::Confirm {
                        reason: format!("sensitive shortcut: {}", combo.canonical()),
                    };
                }
                if cfg.require_confirm_for_all_mutations {
                    return Verdict::Confirm {
                        reason: format!("policy confirm: press {}", combo.canonical()),
                    };
                }
                Verdict::Allow
            }
            Command::ElementFocus { n } => {
                if let Some(el) = ctx.elements.iter().find(|e| e.n == *n) {
                    if el.is_secure_field() {
                        return Verdict::Deny {
                            reason: "refusing to focus secure password field".to_string(),
                        };
                    }
                    if let Some(name) = el.display_name()
                        && is_sensitive_field(name)
                    {
                        return Verdict::Confirm {
                            reason: format!("sensitive field target: {name}"),
                        };
                    }
                }
                if cfg.require_confirm_for_all_mutations {
                    return Verdict::Confirm { reason: format!("policy confirm: focus #{n}") };
                }
                Verdict::Allow
            }
            Command::ElementPress { n } => {
                if let Some(el) = ctx.elements.iter().find(|e| e.n == *n) {
                    if el.is_secure_field() {
                        return Verdict::Deny { reason: "cannot press secure field".to_string() };
                    }
                    let name = el.display_name().unwrap_or("");
                    if !is_backs_out(name) && is_risky(name) {
                        return Verdict::Confirm { reason: format!("risky element: {name}") };
                    }
                    if let Some(dialog) = el.dialog.as_deref()
                        && !is_backs_out(name)
                        && is_risky(dialog)
                    {
                        return Verdict::Confirm {
                            reason: "action inside sensitive dialog".to_string(),
                        };
                    }
                }
                if cfg.require_confirm_for_all_mutations {
                    return Verdict::Confirm { reason: format!("policy confirm: press #{n}") };
                }
                Verdict::Allow
            }
            Command::Draw(d) => {
                if let Some(text) = d.text.as_deref()
                    && let Some(m) = check_text_deny(text, &cfg.extra_deny_substrings)
                {
                    return deny_match_to_verdict(m);
                }
                Verdict::Allow
            }
            Command::Task {
                op: dive_protocol::TaskOp::Add | dive_protocol::TaskOp::Delegate,
                text,
            }
            | Command::Note { text } => {
                if let Some(m) = check_text_deny(text, &cfg.extra_deny_substrings) {
                    return deny_match_to_verdict(m);
                }
                Verdict::Allow
            }
            Command::Copy { .. } => {
                if ctx.mode == Mode::DryRun {
                    Verdict::Allow
                } else {
                    // Always require explicit user approval before reading system clipboard,
                    // even when confirmations are turned off (prevents silent exfiltration).
                    Verdict::Confirm {
                        reason: "reading system clipboard requires user approval".to_string(),
                    }
                }
            }
            _ => {
                if cmd.is_mutating() && cfg.require_confirm_for_all_mutations {
                    Verdict::Confirm {
                        reason: "policy requires confirmation for mutations".to_string(),
                    }
                } else {
                    Verdict::Allow
                }
            }
        }
    }

    fn maybe_confirm(&self, cfg: &GateConfig, reason: &str) -> Verdict {
        if cfg.confirmations_enabled || cfg.require_confirm_for_all_mutations {
            Verdict::Confirm { reason: reason.to_string() }
        } else {
            Verdict::Allow
        }
    }
}

fn deny_match_to_verdict(m: DenyMatch) -> Verdict {
    match m {
        DenyMatch::HardDeny(r) => Verdict::Deny { reason: r },
        DenyMatch::RequireConfirm(r) => Verdict::Confirm { reason: r },
    }
}

fn merge_held_modifiers(combo: &KeyCombo, held_keys: &[String]) -> KeyCombo {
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

fn is_line_submit_combo(c: &KeyCombo) -> bool {
    c.key == "return" || matches!(c.canonical().as_str(), "control+m" | "control+j")
}

fn is_close_combo(c: &KeyCombo) -> bool {
    let k = c.canonical();
    matches!(
        k.as_str(),
        "command+q"
            | "shift+command+q"
            | "command+w"
            | "shift+command+w"
            | "option+command+w"
            | "option+f4"
            | "control+f4"
            | "control+q"
            | "control+w"
    )
}

fn is_delete_combo(c: &KeyCombo) -> bool {
    let k = c.canonical();
    matches!(
        k.as_str(),
        "command+delete" | "shift+command+delete" | "option+command+delete" | "shift+forwarddelete"
    )
}

fn is_send_combo(c: &KeyCombo) -> bool {
    let k = c.canonical();
    matches!(k.as_str(), "command+return" | "shift+command+d" | "control+return" | "option+s")
}

fn is_global_combo(c: &KeyCombo) -> bool {
    let k = c.canonical();
    matches!(
        k.as_str(),
        "command+space"
            | "command+tab"
            | "control+command+q"
            | "shift+command+q"
            | "option+command+escape"
    )
}

fn is_screenshot_combo(c: &KeyCombo) -> bool {
    let k = c.canonical();
    matches!(
        k.as_str(),
        "shift+command+3"
            | "shift+command+4"
            | "shift+command+5"
            | "control+shift+command+3"
            | "control+shift+command+4"
            | "control+shift+command+5"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use dive_protocol::{Platform, Rect, parse_combo};

    fn ctx<'a>(mode: Mode, elements: &'a [AxElement]) -> GateContext<'a> {
        GateContext { mode, drive_consent: false, private_capture: false, elements, held_keys: &[] }
    }

    #[test]
    fn catches_split_command_typed_line_on_return() {
        let gate = SafetyGate::new();
        let cfg = GateConfig::default();
        let c = ctx(Mode::DryRun, &[]);
        assert_eq!(gate.evaluate(&Command::Type { text: "su".into() }, &c, &cfg), Verdict::Allow);
        assert_eq!(
            gate.evaluate(&Command::Type { text: "do ls".into() }, &c, &cfg),
            Verdict::Allow
        );
        let ret = Command::Press { combo: parse_combo("return", Platform::Macos).unwrap() };
        assert!(matches!(gate.evaluate(&ret, &c, &cfg), Verdict::Deny { .. }));

        // Split newline bypass must still hard-deny even when confirmations are off
        let no_confirm = GateConfig { confirmations_enabled: false, ..GateConfig::default() };
        assert_eq!(
            gate.evaluate(&Command::Type { text: "su".into() }, &c, &no_confirm),
            Verdict::Allow
        );
        assert!(matches!(
            gate.evaluate(&Command::Type { text: "do ls\n".into() }, &c, &no_confirm),
            Verdict::Deny { .. }
        ));

        // Open target validation enforced in SafetyGate
        assert!(matches!(
            gate.evaluate(&Command::Open { target: "file:///etc/passwd".into() }, &c, &cfg),
            Verdict::Deny { .. }
        ));
    }

    #[test]
    fn catches_backspace_and_ctrl_m_bypass() {
        let gate = SafetyGate::new();
        let cfg = GateConfig::default();
        let c = ctx(Mode::DryRun, &[]);
        assert_eq!(gate.evaluate(&Command::Type { text: "sux".into() }, &c, &cfg), Verdict::Allow);
        let del = Command::Press { combo: parse_combo("delete", Platform::Macos).unwrap() };
        assert_eq!(gate.evaluate(&del, &c, &cfg), Verdict::Allow);
        assert_eq!(
            gate.evaluate(&Command::Type { text: "do ls".into() }, &c, &cfg),
            Verdict::Allow
        );
        let ctrl_m = Command::Press { combo: parse_combo("ctrl+m", Platform::Macos).unwrap() };
        assert!(matches!(gate.evaluate(&ctrl_m, &c, &cfg), Verdict::Deny { .. }));
    }

    #[test]
    fn enforces_guide_mode_and_always_confirms_quit() {
        let gate = SafetyGate::new();
        let cfg = GateConfig { confirmations_enabled: false, ..GateConfig::default() };
        assert!(matches!(
            gate.evaluate(
                &Command::Click {
                    x: 10.0,
                    y: 10.0,
                    button: dive_protocol::MouseButton::Left,
                    count: 1
                },
                &ctx(Mode::Guide, &[]),
                &cfg
            ),
            Verdict::Deny { .. }
        ));
        let quit = Command::Press { combo: parse_combo("cmd+q", Platform::Macos).unwrap() };
        assert!(matches!(
            gate.evaluate(&quit, &ctx(Mode::DryRun, &[]), &cfg),
            Verdict::Confirm { .. }
        ));
    }

    #[test]
    fn confirms_risky_element_but_allows_cancel() {
        let gate = SafetyGate::new();
        let cfg = GateConfig::default();
        let els = vec![
            AxElement {
                n: 1,
                role: "AXButton".into(),
                title: Some("S\u{0435}nd".into()),
                label: None,
                placeholder: None,
                id: None,
                value: None,
                help: None,
                ancestor: None,
                dialog: None,
                frame: Rect::new(0.0, 0.0, 50.0, 20.0),
                enabled: true,
                layer: None,
            },
            AxElement {
                n: 2,
                role: "AXButton".into(),
                title: Some("Cancel".into()),
                label: None,
                placeholder: None,
                id: None,
                value: None,
                help: None,
                ancestor: None,
                dialog: Some("Delete this file?".into()),
                frame: Rect::new(60.0, 0.0, 50.0, 20.0),
                enabled: true,
                layer: Some(dive_protocol::AxLayer::Dialog),
            },
        ];
        assert!(matches!(
            gate.evaluate(&Command::ElementPress { n: 1 }, &ctx(Mode::DryRun, &els), &cfg),
            Verdict::Confirm { .. }
        ));
        assert_eq!(
            gate.evaluate(&Command::ElementPress { n: 2 }, &ctx(Mode::DryRun, &els), &cfg),
            Verdict::Allow
        );
    }

    #[test]
    fn element_focus_denies_secure_field_and_confirms_sensitive_field() {
        let gate = SafetyGate::new();
        let cfg = GateConfig::default();
        let els = vec![
            AxElement {
                n: 1,
                role: "AXSecureTextField".into(),
                title: Some("Password".into()),
                label: None,
                placeholder: None,
                id: None,
                value: None,
                help: None,
                ancestor: None,
                dialog: None,
                frame: Rect::new(0.0, 0.0, 120.0, 24.0),
                enabled: true,
                layer: None,
            },
            AxElement {
                n: 2,
                role: "AXTextField".into(),
                title: Some("API Key".into()),
                label: None,
                placeholder: None,
                id: None,
                value: None,
                help: None,
                ancestor: None,
                dialog: None,
                frame: Rect::new(0.0, 30.0, 120.0, 24.0),
                enabled: true,
                layer: None,
            },
            AxElement {
                n: 3,
                role: "AXTextField".into(),
                title: Some("Search".into()),
                label: None,
                placeholder: None,
                id: None,
                value: None,
                help: None,
                ancestor: None,
                dialog: None,
                frame: Rect::new(0.0, 60.0, 120.0, 24.0),
                enabled: true,
                layer: None,
            },
        ];
        let mut c = ctx(Mode::Drive, &els);
        c.drive_consent = true;
        assert!(matches!(
            gate.evaluate(&Command::ElementFocus { n: 1 }, &c, &cfg),
            Verdict::Deny { .. }
        ));
        assert!(matches!(
            gate.evaluate(&Command::ElementFocus { n: 2 }, &c, &cfg),
            Verdict::Confirm { .. }
        ));
        assert_eq!(gate.evaluate(&Command::ElementFocus { n: 3 }, &c, &cfg), Verdict::Allow);
    }

    #[test]
    fn copy_requires_approval_in_live_modes_even_when_confirmations_off() {
        let gate = SafetyGate::new();
        let cfg = GateConfig { confirmations_enabled: false, ..GateConfig::default() };
        let copy = Command::Copy { rect: Rect::new(10.0, 10.0, 80.0, 40.0) };

        assert_eq!(gate.evaluate(&copy, &ctx(Mode::DryRun, &[]), &cfg), Verdict::Allow);
        assert!(matches!(gate.evaluate(&copy, &ctx(Mode::Guide, &[]), &cfg), Verdict::Deny { .. }));
        assert!(matches!(
            gate.evaluate(&copy, &ctx(Mode::Background, &[]), &cfg),
            Verdict::Confirm { .. }
        ));
        let mut drive_ctx = ctx(Mode::Drive, &[]);
        drive_ctx.drive_consent = true;
        assert!(matches!(gate.evaluate(&copy, &drive_ctx, &cfg), Verdict::Confirm { .. }));
    }

    #[test]
    fn held_modifiers_merge_into_press_shortcut_checks() {
        let gate = SafetyGate::new();
        let cfg = GateConfig { confirmations_enabled: false, ..GateConfig::default() };
        let press_w = Command::Press { combo: KeyCombo { modifiers: vec![], key: "w".into() } };
        let held = vec!["command".to_string()];
        let mut c = ctx(Mode::Drive, &[]);
        c.drive_consent = true;
        c.held_keys = &held;
        assert!(matches!(gate.evaluate(&press_w, &c, &cfg), Verdict::Confirm { .. }));

        let press_m = Command::Press { combo: KeyCombo { modifiers: vec![], key: "m".into() } };
        let mut type_ctx = ctx(Mode::Drive, &[]);
        type_ctx.drive_consent = true;
        assert_eq!(
            gate.evaluate(&Command::Type { text: "rm ".into() }, &type_ctx, &cfg),
            Verdict::Allow
        );
        assert_eq!(
            gate.evaluate(&Command::Type { text: "-rf /tmp/x".into() }, &type_ctx, &cfg),
            Verdict::Allow
        );
        let held_ctrl = vec!["control".to_string()];
        c.held_keys = &held_ctrl;
        assert!(matches!(gate.evaluate(&press_m, &c, &cfg), Verdict::Deny { .. }));
    }
}
