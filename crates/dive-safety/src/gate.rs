use crate::deny::{DenyMatch, check_text_deny};
use crate::risk::{
    is_always_ask_target, is_backs_out, is_message_field_label, is_risky, is_sensitive_field,
};
use dive_protocol::{AxElement, Command, KeyCombo, Mode, Point, validate_open_target};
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
                let mut target_is_multiline = false;
                if let Command::ElementType { n, .. } = cmd
                    && let Some(el) = ctx.elements.iter().find(|e| e.n == *n)
                {
                    if el.is_secure_field() {
                        return Verdict::Deny {
                            reason: "refusing to type into secure password field".to_string(),
                        };
                    }
                    let labels = element_candidate_texts(el);
                    // Only treat multiline roles as safe for unconfirmed newline when they are NOT
                    // chat/message composers (where Enter/Return submits the message).
                    target_is_multiline = is_multiline_text_role(&el.role)
                        && !labels.iter().copied().any(is_message_field_label);
                    for label in labels {
                        if is_sensitive_field(label) || is_always_ask_target(label) {
                            return Verdict::Confirm {
                                reason: format!("sensitive field target: {label}"),
                            };
                        }
                    }
                }
                let has_tab = text.contains('\t');
                let has_newline = text.contains('\n') || text.contains('\r');
                if has_tab || has_newline {
                    // Check assembled typed_line + new text BEFORE returning Confirm for Tab or
                    // newline so split shell commands (`rm -rf ` + `/\t\n`) always hard-deny!
                    let overflow = *self.typed_overflow.lock();
                    let mut assembled = self.typed_line.lock().clone();
                    if has_newline {
                        self.reset_typed_line();
                    } else {
                        self.append_typed(text);
                    }
                    if overflow {
                        return Verdict::Confirm {
                            reason: "typed line buffer exceeded cap before focus/line break"
                                .to_string(),
                        };
                    }
                    assembled.push_str(text);
                    if let Some(m) = check_text_deny(&assembled, &cfg.extra_deny_substrings) {
                        return deny_match_to_verdict(m);
                    }
                    if has_tab {
                        return Verdict::Confirm {
                            reason:
                                "typed text contains Tab which may shift focus to another field"
                                    .to_string(),
                        };
                    }
                    if target_is_multiline {
                        return self.maybe_confirm(cfg, "multiline text submits line break");
                    }
                    return Verdict::Confirm {
                        reason:
                            "line break in single-line or unnamed field may submit or shift focus"
                                .to_string(),
                    };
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
                    let safe = dive_protocol::command::sanitize_open_target_for_debug(target);
                    return Verdict::Confirm {
                        reason: format!("policy confirm: open {}", crate::redact(&safe, &[])),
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
                    for label in element_candidate_texts(el) {
                        if is_sensitive_field(label) || is_always_ask_target(label) {
                            return Verdict::Confirm {
                                reason: format!("sensitive field target: {label}"),
                            };
                        }
                    }
                }
                if cfg.require_confirm_for_all_mutations {
                    return Verdict::Confirm { reason: format!("policy confirm: focus #{n}") };
                }
                Verdict::Allow
            }
            Command::ElementPress { n } => {
                if let Some(el) = ctx.elements.iter().find(|e| e.n == *n)
                    && let Some(verdict) = evaluate_element_target(el)
                {
                    return verdict;
                }
                if cfg.require_confirm_for_all_mutations {
                    return Verdict::Confirm { reason: format!("policy confirm: press #{n}") };
                }
                Verdict::Allow
            }
            Command::Click { x, y, .. } | Command::DoubleClick { x, y } => {
                if let Some(verdict) = evaluate_click_point(Point::new(*x, *y), ctx.elements) {
                    return verdict;
                }
                if cfg.require_confirm_for_all_mutations {
                    return Verdict::Confirm {
                        reason: "policy requires confirmation for mutations".to_string(),
                    };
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

fn evaluate_element_target(el: &AxElement) -> Option<Verdict> {
    if el.is_secure_field() {
        return Some(Verdict::Deny { reason: "cannot press secure field".to_string() });
    }
    // Check ALL metadata fields unconditionally so a primary "Cancel" title can
    // never mask secondary risky/always-ask metadata (e.g. label="Cancel & Pay").
    for label in element_candidate_texts(el) {
        if is_always_ask_target(label) || is_risky(label) {
            return Some(Verdict::Confirm { reason: format!("risky element: {label}") });
        }
    }
    let primary = el.display_name().unwrap_or("");
    if !is_backs_out(primary)
        && let Some(dialog) = el.dialog.as_deref()
        && (is_risky(dialog) || is_always_ask_target(dialog))
    {
        return Some(Verdict::Confirm { reason: "action inside sensitive dialog".to_string() });
    }
    None
}

pub fn is_interactive_click_role(role: &str) -> bool {
    matches!(
        role,
        "AXButton"
            | "AXMenuItem"
            | "AXLink"
            | "AXCheckBox"
            | "AXRadioButton"
            | "AXSwitch"
            | "AXPopUpButton"
            | "AXTab"
            | "Button"
            | "MenuItem"
            | "Link"
            | "CheckBox"
            | "RadioButton"
            | "Switch"
            | "Tab"
    )
}

pub fn is_text_input_role(role: &str) -> bool {
    matches!(
        role,
        "AXTextField"
            | "AXTextArea"
            | "AXSearchField"
            | "AXComboBox"
            | "TextField"
            | "TextArea"
            | "SearchField"
            | "ComboBox"
            | "Document"
    )
}

/// Resolves enabled non-secure elements containing `pt` sorted smallest-area first.
/// Fails closed on non-finite coordinates or any containing secure field (enabled or disabled).
pub fn resolve_click_candidates(
    pt: Point,
    elements: &[AxElement],
) -> Result<Vec<&AxElement>, &'static str> {
    if !pt.x.is_finite() || !pt.y.is_finite() {
        return Err("non-finite click coordinate");
    }
    if elements.iter().any(|el| el.is_secure_field() && el.frame.contains(pt)) {
        return Err("cannot click secure field");
    }
    let mut hits: Vec<&AxElement> = elements
        .iter()
        .filter(|el| el.enabled && !el.is_secure_field() && el.frame.contains(pt))
        .collect();
    hits.sort_by(|a, b| {
        a.frame.area().partial_cmp(&b.frame.area()).unwrap_or(std::cmp::Ordering::Equal)
    });
    Ok(hits)
}

/// Returns `true` when clicking `el` should walk enclosing interactive ancestors
/// (non-interactive child roles such as icons/headings/cells/spans, or blank/whitespace labels).
pub fn should_walk_enclosing_interactive(el: &AxElement) -> bool {
    (!is_interactive_click_role(&el.role) && !is_text_input_role(&el.role))
        || el.display_name().is_none_or(|s| s.trim().is_empty())
}

fn evaluate_click_point(pt: Point, elements: &[AxElement]) -> Option<Verdict> {
    let hits = match resolve_click_candidates(pt, elements) {
        Ok(h) => h,
        Err(reason) => return Some(Verdict::Deny { reason: reason.to_string() }),
    };
    if hits.is_empty() {
        return None;
    }
    let smallest = hits[0];
    if let Some(v) = evaluate_element_target(smallest) {
        return Some(v);
    }
    if is_interactive_click_role(&smallest.role)
        && is_backs_out(smallest.display_name().unwrap_or(""))
    {
        return None;
    }
    if should_walk_enclosing_interactive(smallest) {
        for anc in &hits[1..] {
            if is_interactive_click_role(&anc.role)
                && let Some(v) = evaluate_element_target(anc)
            {
                return Some(v);
            }
        }
    }
    None
}

fn element_candidate_texts(el: &AxElement) -> Vec<&str> {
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

pub fn is_multiline_text_role(role: &str) -> bool {
    matches!(role, "AXTextArea" | "Document" | "TextArea")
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

    #[test]
    fn tab_and_single_line_newline_always_confirm_even_with_confirmations_off() {
        let gate = SafetyGate::new();
        let no_confirm = GateConfig { confirmations_enabled: false, ..GateConfig::default() };
        let els = vec![
            AxElement {
                n: 1,
                role: "AXTextField".into(),
                title: None,
                label: None,
                placeholder: Some("Card number".into()),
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
                role: "AXTextArea".into(),
                title: Some("Notes".into()),
                label: None,
                placeholder: None,
                id: None,
                value: None,
                help: None,
                ancestor: None,
                dialog: None,
                frame: Rect::new(0.0, 30.0, 200.0, 120.0),
                enabled: true,
                layer: None,
            },
            AxElement {
                n: 3,
                role: "AXButton".into(),
                title: None,
                label: Some("Renew plan".into()),
                placeholder: None,
                id: None,
                value: None,
                help: None,
                ancestor: None,
                dialog: None,
                frame: Rect::new(0.0, 160.0, 100.0, 30.0),
                enabled: true,
                layer: None,
            },
        ];
        let mut c = ctx(Mode::Drive, &els);
        c.drive_consent = true;

        // Placeholder metadata caught even when title/label are absent
        assert!(matches!(
            gate.evaluate(&Command::ElementType { n: 1, text: "4242".into() }, &c, &no_confirm),
            Verdict::Confirm { .. }
        ));
        // Tab focus-escape always confirms
        assert!(matches!(
            gate.evaluate(&Command::Type { text: "alice\tsecret".into() }, &c, &no_confirm),
            Verdict::Confirm { .. }
        ));
        // Hard deny still wins over Tab confirm
        assert!(matches!(
            gate.evaluate(&Command::Type { text: "sudo\tls".into() }, &c, &no_confirm),
            Verdict::Deny { .. }
        ));
        // Unknown focused field + newline always confirms
        assert!(matches!(
            gate.evaluate(&Command::Type { text: "hello\n".into() }, &c, &no_confirm),
            Verdict::Confirm { .. }
        ));
        // Explicit multiline textarea + newline respects confirmations_enabled=false
        assert_eq!(
            gate.evaluate(
                &Command::ElementType { n: 2, text: "line 1\nline 2".into() },
                &c,
                &no_confirm
            ),
            Verdict::Allow
        );
        // Payment/renewal button always confirms even with confirmations off
        assert!(matches!(
            gate.evaluate(&Command::ElementPress { n: 3 }, &c, &no_confirm),
            Verdict::Confirm { .. }
        ));

        // Split hard-deny command containing Tab + newline MUST hard-deny (never downgrade to Confirm)
        gate.reset_typed_line();
        assert_eq!(
            gate.evaluate(&Command::Type { text: "rm ".into() }, &c, &no_confirm),
            Verdict::Allow
        );
        assert!(matches!(
            gate.evaluate(&Command::Type { text: "-rf /\t\n".into() }, &c, &no_confirm),
            Verdict::Deny { .. }
        ));

        // Primary "Cancel" title cannot bypass secondary risky metadata
        let spoofed = vec![AxElement {
            n: 10,
            role: "AXButton".into(),
            title: Some("Cancel".into()),
            label: Some("Cancel & Pay $99".into()),
            placeholder: None,
            id: None,
            value: None,
            help: None,
            ancestor: None,
            dialog: None,
            frame: Rect::new(0.0, 0.0, 100.0, 30.0),
            enabled: true,
            layer: None,
        }];
        let mut sc = ctx(Mode::Drive, &spoofed);
        sc.drive_consent = true;
        assert!(matches!(
            gate.evaluate(&Command::ElementPress { n: 10 }, &sc, &no_confirm),
            Verdict::Confirm { .. }
        ));

        // Chat composer AXTextArea still confirms newline even when confirmations_enabled == false
        let chat_box = vec![AxElement {
            n: 11,
            role: "AXTextArea".into(),
            title: Some("Message composer".into()),
            label: None,
            placeholder: None,
            id: None,
            value: None,
            help: None,
            ancestor: None,
            dialog: None,
            frame: Rect::new(0.0, 0.0, 200.0, 80.0),
            enabled: true,
            layer: None,
        }];
        let mut cc = ctx(Mode::Drive, &chat_box);
        cc.drive_consent = true;
        assert!(matches!(
            gate.evaluate(&Command::ElementType { n: 11, text: "hi\n".into() }, &cc, &no_confirm),
            Verdict::Confirm { .. }
        ));
    }

    #[test]
    fn raw_click_and_double_click_enforce_element_safety_rules() {
        let gate = SafetyGate::new();
        let no_confirm = GateConfig { confirmations_enabled: false, ..GateConfig::default() };
        let elements = vec![
            AxElement {
                n: 1,
                role: "AXButton".into(),
                title: Some("Send".into()),
                label: None,
                placeholder: None,
                id: None,
                value: None,
                help: None,
                ancestor: None,
                dialog: None,
                frame: Rect::new(460.0, 480.0, 80.0, 40.0),
                enabled: true,
                layer: None,
            },
            AxElement {
                n: 2,
                role: "AXButton".into(),
                title: Some("Pay now".into()),
                label: None,
                placeholder: None,
                id: None,
                value: None,
                help: None,
                ancestor: None,
                dialog: Some("Confirm payment".into()),
                frame: Rect::new(100.0, 100.0, 200.0, 100.0),
                enabled: true,
                layer: None,
            },
            AxElement {
                n: 3,
                role: "AXButton".into(),
                title: Some("Cancel".into()),
                label: None,
                placeholder: None,
                id: None,
                value: None,
                help: None,
                ancestor: None,
                dialog: Some("Confirm payment".into()),
                frame: Rect::new(120.0, 140.0, 60.0, 30.0),
                enabled: true,
                layer: None,
            },
            AxElement {
                n: 4,
                role: "AXSecureTextField".into(),
                title: Some("Password".into()),
                label: None,
                placeholder: None,
                id: None,
                value: None,
                help: None,
                ancestor: None,
                dialog: None,
                frame: Rect::new(10.0, 10.0, 120.0, 28.0),
                enabled: true,
                layer: None,
            },
        ];
        let mut drive_ctx = ctx(Mode::Drive, &elements);
        drive_ctx.drive_consent = true;

        assert!(matches!(
            gate.evaluate(
                &Command::Click {
                    x: 500.0,
                    y: 500.0,
                    button: dive_protocol::MouseButton::Left,
                    count: 1,
                },
                &drive_ctx,
                &no_confirm
            ),
            Verdict::Confirm { .. }
        ));
        assert!(matches!(
            gate.evaluate(&Command::DoubleClick { x: 250.0, y: 150.0 }, &drive_ctx, &no_confirm),
            Verdict::Confirm { .. }
        ));
        assert_eq!(
            gate.evaluate(
                &Command::Click {
                    x: 140.0,
                    y: 155.0,
                    button: dive_protocol::MouseButton::Left,
                    count: 1,
                },
                &drive_ctx,
                &no_confirm
            ),
            Verdict::Allow
        );
        assert!(matches!(
            gate.evaluate(
                &Command::Click {
                    x: 50.0,
                    y: 20.0,
                    button: dive_protocol::MouseButton::Left,
                    count: 1,
                },
                &drive_ctx,
                &no_confirm
            ),
            Verdict::Deny { .. }
        ));
    }

    #[test]
    fn nested_passive_child_inside_risky_button_triggers_confirm_but_safe_cancel_allows() {
        let gate = SafetyGate::new();
        let no_confirm = GateConfig { confirmations_enabled: false, ..GateConfig::default() };
        let mk = |n, role: &str, title: Option<&str>, dialog: Option<&str>, frame| AxElement {
            n,
            role: role.into(),
            title: title.map(str::to_string),
            label: None,
            placeholder: None,
            id: None,
            value: None,
            help: None,
            ancestor: None,
            dialog: dialog.map(str::to_string),
            frame,
            enabled: true,
            layer: None,
        };
        let elements = vec![
            mk(1, "AXButton", Some("Send"), None, Rect::new(460.0, 480.0, 80.0, 40.0)),
            mk(2, "AXImage", None, None, Rect::new(490.0, 490.0, 20.0, 20.0)),
            mk(3, "AXButton", Some("Pay now"), None, Rect::new(300.0, 200.0, 120.0, 40.0)),
            mk(4, "AXStaticText", Some("$99"), None, Rect::new(320.0, 210.0, 40.0, 20.0)),
            mk(5, "AXButton", Some("Cancel & Pay"), None, Rect::new(100.0, 200.0, 120.0, 40.0)),
            mk(6, "AXStaticText", Some("Cancel"), None, Rect::new(110.0, 210.0, 50.0, 20.0)),
            mk(
                7,
                "AXSheet",
                Some("Delete account"),
                Some("Delete account"),
                Rect::new(0.0, 0.0, 600.0, 400.0),
            ),
            mk(
                8,
                "AXButton",
                Some("Cancel"),
                Some("Delete account"),
                Rect::new(30.0, 340.0, 80.0, 32.0),
            ),
        ];
        let mut drive_ctx = ctx(Mode::Drive, &elements);
        drive_ctx.drive_consent = true;
        let click =
            |x, y| Command::Click { x, y, button: dive_protocol::MouseButton::Left, count: 1 };

        assert!(matches!(
            gate.evaluate(&click(500.0, 500.0), &drive_ctx, &no_confirm),
            Verdict::Confirm { .. }
        ));
        assert!(matches!(
            gate.evaluate(&click(335.0, 220.0), &drive_ctx, &no_confirm),
            Verdict::Confirm { .. }
        ));
        assert!(matches!(
            gate.evaluate(&click(130.0, 220.0), &drive_ctx, &no_confirm),
            Verdict::Confirm { .. }
        ));
        assert_eq!(gate.evaluate(&click(60.0, 355.0), &drive_ctx, &no_confirm), Verdict::Allow);
    }

    #[test]
    fn unlisted_non_interactive_roles_whitespace_titles_and_nonfinite_coords_fail_closed() {
        let gate = SafetyGate::new();
        let no_confirm = GateConfig { confirmations_enabled: false, ..GateConfig::default() };
        let mk = |n, role: &str, title: Option<&str>, frame| AxElement {
            n,
            role: role.into(),
            title: title.map(str::to_string),
            label: None,
            placeholder: None,
            id: None,
            value: None,
            help: None,
            ancestor: None,
            dialog: None,
            frame,
            enabled: true,
            layer: None,
        };
        let elements = vec![
            mk(1, "AXButton", Some("Delete account"), Rect::new(0.0, 0.0, 200.0, 120.0)),
            mk(2, "AXHeading", Some("Confirm"), Rect::new(10.0, 10.0, 80.0, 24.0)),
            mk(3, "AXCell", Some("   "), Rect::new(10.0, 40.0, 80.0, 24.0)),
            mk(4, "Span", Some("Go"), Rect::new(10.0, 70.0, 40.0, 20.0)),
        ];
        let mut drive_ctx = ctx(Mode::Drive, &elements);
        drive_ctx.drive_consent = true;
        let click =
            |x, y| Command::Click { x, y, button: dive_protocol::MouseButton::Left, count: 1 };

        assert!(matches!(
            gate.evaluate(&click(40.0, 20.0), &drive_ctx, &no_confirm),
            Verdict::Confirm { .. }
        ));
        assert!(matches!(
            gate.evaluate(&click(40.0, 50.0), &drive_ctx, &no_confirm),
            Verdict::Confirm { .. }
        ));
        assert!(matches!(
            gate.evaluate(&click(20.0, 80.0), &drive_ctx, &no_confirm),
            Verdict::Confirm { .. }
        ));
        assert!(matches!(
            gate.evaluate(&click(f64::NAN, 20.0), &drive_ctx, &no_confirm),
            Verdict::Deny { .. }
        ));
        assert!(matches!(
            gate.evaluate(
                &Command::DoubleClick { x: f64::INFINITY, y: 20.0 },
                &drive_ctx,
                &no_confirm
            ),
            Verdict::Deny { .. }
        ));
    }

    #[test]
    fn click_and_double_click_deny_disabled_secure_field() {
        let gate = SafetyGate::new();
        let no_confirm = GateConfig { confirmations_enabled: false, ..GateConfig::default() };
        let elements = vec![AxElement {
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
            frame: Rect::new(10.0, 10.0, 180.0, 32.0),
            enabled: false,
            layer: None,
        }];
        let mut drive_ctx = ctx(Mode::Drive, &elements);
        drive_ctx.drive_consent = true;

        assert!(matches!(
            gate.evaluate(
                &Command::Click {
                    x: 50.0,
                    y: 24.0,
                    button: dive_protocol::MouseButton::Left,
                    count: 1
                },
                &drive_ctx,
                &no_confirm
            ),
            Verdict::Deny { .. }
        ));
        assert!(matches!(
            gate.evaluate(&Command::DoubleClick { x: 50.0, y: 24.0 }, &drive_ctx, &no_confirm),
            Verdict::Deny { .. }
        ));
    }
}
