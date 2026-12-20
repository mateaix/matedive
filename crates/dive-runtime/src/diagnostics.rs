//! Built-in offline self-test and secret-redacted diagnostic health report shared by
//! `matedive-cli doctor` and the desktop `run_diagnostics` Tauri command.

use crate::notes::AppNotesStore;
use chrono::Utc;
use dive_governance::{PolicyBundle, merge_policy};
use dive_mcp::is_valid_token_format;
use dive_model::ProviderKind;
use dive_protocol::{
    AxElement, Command, DrawShape, Mode, Platform, Rect, command::ParseContext, parse_line,
    resolve_app_alias,
};
use dive_safety::{
    DenyMatch, GateConfig, GateContext, SafetyGate, Verdict, check_text_deny, error_text, redact,
};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;

const MAX_DETAIL_CHARS: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiagnosticStatus {
    Pass,
    Warn,
    Fail,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticCheck {
    pub name: String,
    pub status: DiagnosticStatus,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticReport {
    pub version: String,
    pub os: String,
    pub arch: String,
    pub generated_at: String,
    pub ok: bool,
    pub checks: Vec<DiagnosticCheck>,
}

fn is_invisible_or_bidi(c: char) -> bool {
    matches!(
        c,
        '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{2069}'
            | '\u{feff}'
    )
}

fn collect_env_secrets() -> Vec<String> {
    [
        "OPENAI_API_KEY",
        "ANTHROPIC_API_KEY",
        "GEMINI_API_KEY",
        "MATEDIVE_API_KEY",
        "MATEDIVE_MCP_TOKEN",
    ]
    .into_iter()
    .filter_map(|name| std::env::var(name).ok())
    .filter(|v| v.len() >= 4)
    .collect()
}

fn sanitize_detail(raw: &str, extra_secrets: &[String]) -> String {
    let scrubbed = error_text(raw, extra_secrets);
    let mut cleaned = String::with_capacity(scrubbed.len().min(MAX_DETAIL_CHARS * 4));
    for c in scrubbed.chars() {
        if is_invisible_or_bidi(c) {
            continue;
        }
        cleaned.push(if c.is_control() { ' ' } else { c });
    }
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = collapsed.chars().take(MAX_DETAIL_CHARS).collect();
    if collapsed.chars().count() > MAX_DETAIL_CHARS {
        out.push_str("...");
    }
    out
}

fn check_protocol_parser() -> DiagnosticCheck {
    let ctx = ParseContext::new(1280, 800, Platform::Macos);
    let ok_click = matches!(
        parse_line("click 100 200", &ctx),
        Ok(Command::Click { x, y, .. }) if (x - 100.0).abs() < 0.01 && (y - 200.0).abs() < 0.01
    );
    let ok_draw = matches!(
        parse_line("circle 50 50 20", &ctx),
        Ok(Command::Draw(d)) if d.shape == DrawShape::Circle
    );
    let alias_ok =
        resolve_app_alias("vscode", Platform::Macos).as_deref() == Ok("Visual Studio Code");
    let blocked_ok = resolve_app_alias("file:///etc/passwd", Platform::Macos).is_err();
    if ok_click && ok_draw && alias_ok && blocked_ok {
        DiagnosticCheck {
            name: "protocol_parser".into(),
            status: DiagnosticStatus::Pass,
            detail: "core command parser, draw grammar, alias resolver, and scheme guard OK".into(),
        }
    } else {
        DiagnosticCheck {
            name: "protocol_parser".into(),
            status: DiagnosticStatus::Fail,
            detail: "protocol parser or link safety self-test failed".into(),
        }
    }
}

fn check_safety_gate() -> DiagnosticCheck {
    let ifs_denied = matches!(check_text_deny("rm$IFS-rf /", &[]), Some(DenyMatch::HardDeny(_)));
    let nul_denied =
        matches!(check_text_deny("s$'\\x00x'udo id", &[]), Some(DenyMatch::HardDeny(_)));
    let scrubbed = redact("Authorization: Bearer sk-1234567890abcdef password=hunter2", &[]);
    let redact_ok = !scrubbed.contains("sk-1234567890abcdef")
        && !scrubbed.contains("hunter2")
        && scrubbed.contains("[redacted]");
    let url_stripped = error_text("https://example.com/secret?sig=abc123", &[]);
    let url_ok = !url_stripped.contains("sig=abc123") && !url_stripped.contains("/secret");
    let gate = SafetyGate::new();
    let cfg = GateConfig::default();
    let pw_el = AxElement {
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
        frame: Rect::new(0.0, 0.0, 100.0, 24.0),
        enabled: true,
        layer: None,
    };
    let ctx = GateContext {
        mode: Mode::Drive,
        drive_consent: true,
        private_capture: false,
        elements: std::slice::from_ref(&pw_el),
        held_keys: &[],
    };
    let focus_denied =
        matches!(gate.evaluate(&Command::ElementFocus { n: 1 }, &ctx, &cfg), Verdict::Deny { .. });
    if ifs_denied && nul_denied && redact_ok && url_ok && focus_denied {
        DiagnosticCheck {
            name: "safety_gate".into(),
            status: DiagnosticStatus::Pass,
            detail: "shell de-obfuscation, secret/URL redaction, and secure-field focus guard OK"
                .into(),
        }
    } else {
        DiagnosticCheck {
            name: "safety_gate".into(),
            status: DiagnosticStatus::Fail,
            detail: format!(
                "safety self-test failed (ifs={ifs_denied} nul={nul_denied} redact={redact_ok} url={url_ok} focus={focus_denied})"
            ),
        }
    }
}

fn check_governance_policy() -> DiagnosticCheck {
    let local = PolicyBundle {
        policy_id: "local".into(),
        version: 1,
        allowed_modes: vec![Mode::DryRun, Mode::Guide],
        allowed_providers: Some(Vec::new()),
        extra_deny_substrings: vec!["forbidden-local".into()],
        require_confirm_for_all_mutations: false,
        allow_drive_mode: false,
        max_actions_per_minute: 30,
    };
    let permissive_remote = PolicyBundle {
        policy_id: "remote".into(),
        version: 2,
        allowed_modes: vec![Mode::DryRun, Mode::Guide, Mode::Background, Mode::Drive],
        allowed_providers: None,
        extra_deny_substrings: vec!["forbidden-remote".into()],
        require_confirm_for_all_mutations: true,
        allow_drive_mode: true,
        max_actions_per_minute: 999,
    };
    let merged = merge_policy(&local, &permissive_remote);
    let tightened_ok = !merged.allow_drive_mode
        && merged.allowed_modes == vec![Mode::DryRun, Mode::Guide]
        && merged.allowed_providers == Some(Vec::new())
        && merged.require_confirm_for_all_mutations
        && merged.extra_deny_substrings.iter().any(|s| s == "forbidden-local")
        && merged.extra_deny_substrings.iter().any(|s| s == "forbidden-remote")
        && merged.max_actions_per_minute == 30;
    if tightened_ok {
        DiagnosticCheck {
            name: "governance_policy".into(),
            status: DiagnosticStatus::Pass,
            detail: "monotonic policy tightening verified".into(),
        }
    } else {
        DiagnosticCheck {
            name: "governance_policy".into(),
            status: DiagnosticStatus::Fail,
            detail: "governance policy merge failed monotonic tightening check".into(),
        }
    }
}

fn check_app_notes_storage() -> DiagnosticCheck {
    let store = AppNotesStore::new();
    match store.add("diag-app", "note with password=diagsecretvalue", &[]) {
        Ok(note) if !note.text.contains("diagsecretvalue") => DiagnosticCheck {
            name: "app_notes_storage".into(),
            status: DiagnosticStatus::Pass,
            detail: "in-memory app notes redaction and sanitization OK".into(),
        },
        Ok(_) => DiagnosticCheck {
            name: "app_notes_storage".into(),
            status: DiagnosticStatus::Fail,
            detail: "app notes failed to redact embedded secret".into(),
        },
        Err(err) => DiagnosticCheck {
            name: "app_notes_storage".into(),
            status: DiagnosticStatus::Fail,
            detail: format!("app notes self-test error: {err}"),
        },
    }
}

fn is_safe_model_token(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 64
        && raw.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':'))
        && !raw.starts_with("sk-")
        && !raw.starts_with("AIza")
        && !raw.starts_with("AKIA")
}

fn check_env_providers_with(get: impl Fn(&str) -> Option<OsString>) -> DiagnosticCheck {
    let mut warn = false;
    let provider_state = match get("MATEDIVE_PROVIDER") {
        None => "unset",
        Some(os) => match os.to_str() {
            Some(s) if s.trim().is_empty() => "unset",
            Some(s) => match ProviderKind::parse(s.trim()) {
                Some(kind) => kind.as_str(),
                None => {
                    warn = true;
                    "invalid"
                }
            },
            None => {
                warn = true;
                "invalid"
            }
        },
    };
    let model_state: String = match get("MATEDIVE_MODEL") {
        None => "unset".into(),
        Some(os) => match os.to_str().map(str::trim) {
            Some("") => "unset".into(),
            Some(s) if is_safe_model_token(s) => s.to_string(),
            _ => {
                warn = true;
                "set(redacted)".into()
            }
        },
    };
    if provider_state != "unset" && provider_state != "invalid" && model_state == "unset" {
        warn = true;
    }

    let presence = |name: &str| match get(name) {
        Some(os) => match os.to_str() {
            Some(s) if s.trim().is_empty() => "unset",
            _ => "present",
        },
        None => "unset",
    };

    let mcp_tok = match get("MATEDIVE_MCP_TOKEN") {
        None => "unset",
        Some(os) => match os.to_str() {
            Some("") => "unset",
            Some(s) if is_valid_token_format(s) => "valid",
            Some(_) => {
                warn = true;
                "invalid(<32 or non-printable)"
            }
            None => {
                warn = true;
                "invalid(non-unicode)"
            }
        },
    };

    let status = if warn { DiagnosticStatus::Warn } else { DiagnosticStatus::Pass };
    DiagnosticCheck {
        name: "env_providers".into(),
        status,
        detail: format!(
            "provider:{provider_state} model:{model_state} base_url:{} matedive_key:{} openai_key:{} anthropic_key:{} gemini_key:{} mcp_token:{mcp_tok}",
            presence("MATEDIVE_BASE_URL"),
            presence("MATEDIVE_API_KEY"),
            presence("OPENAI_API_KEY"),
            presence("ANTHROPIC_API_KEY"),
            presence("GEMINI_API_KEY"),
        ),
    }
}

fn check_multi_platform_primitives() -> DiagnosticCheck {
    let owner_ok = dive_safety::private_fs::validate_private_owner(501, 501, 1).is_ok()
        && dive_safety::private_fs::validate_private_owner(502, 501, 1).is_err()
        && dive_safety::private_fs::validate_private_owner(501, 501, 2).is_err();
    let retry_ok = dive_safety::private_fs::should_retry_atomic_replace(
        std::io::ErrorKind::Other,
        Some(32),
        0,
        4,
        true,
    ) && !dive_safety::private_fs::should_retry_atomic_replace(
        std::io::ErrorKind::PermissionDenied,
        Some(5),
        0,
        4,
        false,
    );
    let judge_ok = dive_action::judge_text_write_effect("a\nb", Some(""), Some("a\rb"), false)
        == dive_action::DeliveryOutcome::Verified
        && dive_action::judge_text_write_effect("secret", Some("old"), Some("secret"), true)
            == dive_action::DeliveryOutcome::DeliveredUnverified;
    if owner_ok && retry_ok && judge_ok {
        DiagnosticCheck {
            name: "private_fs_and_delivery".into(),
            status: DiagnosticStatus::Pass,
            detail: "private_fs owner/retry policy and DeliveryOutcome reducer OK".into(),
        }
    } else {
        DiagnosticCheck {
            name: "private_fs_and_delivery".into(),
            status: DiagnosticStatus::Fail,
            detail: "multi-platform private_fs or DeliveryOutcome self-test failed".into(),
        }
    }
}

/// Runs deterministic offline self-tests and appends redacted host checks.
/// Never echoes API keys, tokens, passwords, URLs, or raw user text.
pub fn run_core_diagnostics(extra_checks: Vec<DiagnosticCheck>) -> DiagnosticReport {
    let env_secrets = collect_env_secrets();
    let mut checks = vec![
        check_protocol_parser(),
        check_safety_gate(),
        check_governance_policy(),
        check_app_notes_storage(),
        check_multi_platform_primitives(),
        check_env_providers_with(|k| std::env::var_os(k)),
    ];
    checks.extend(extra_checks);
    for c in &mut checks {
        c.name = sanitize_detail(&c.name, &env_secrets);
        c.detail = sanitize_detail(&c.detail, &env_secrets);
    }
    let ok = !checks.iter().any(|c| c.status == DiagnosticStatus::Fail);
    DiagnosticReport {
        version: env!("CARGO_PKG_VERSION").to_string(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        generated_at: Utc::now().to_rfc3339(),
        ok,
        checks,
    }
}

/// Formats a `DiagnosticReport` as a clean human-readable multi-line health summary.
pub fn format_diagnostic_text(report: &DiagnosticReport) -> String {
    let mut out = format!(
        "MateDive {} diagnostics ({}/{}) - {}\n",
        report.version,
        report.os,
        report.arch,
        if report.ok { "OK" } else { "FAILED" }
    );
    for c in &report.checks {
        let tag = match c.status {
            DiagnosticStatus::Pass => "PASS",
            DiagnosticStatus::Warn => "WARN",
            DiagnosticStatus::Fail => "FAIL",
        };
        out.push_str(&format!("[{tag}] {}: {}\n", c.name, c.detail));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn core_diagnostics_pass_redact_secrets_and_roundtrip_json() {
        let rep = run_core_diagnostics(vec![DiagnosticCheck {
            name: "host_probe".into(),
            status: DiagnosticStatus::Warn,
            detail: "sample\n\u{202e}password=supersecretvalue https://example.com/p?tok=xyz Bearer sk-1234567890abcdef".into(),
        }]);
        assert!(rep.ok);
        let probe = rep.checks.iter().find(|c| c.name == "host_probe").unwrap();
        assert!(!probe.detail.contains("supersecretvalue"));
        assert!(!probe.detail.contains("sk-1234567890abcdef"));
        assert!(!probe.detail.contains("tok=xyz"));
        assert!(!probe.detail.contains('\n'));
        assert!(!probe.detail.contains('\u{202e}'));

        let env_chk = rep.checks.iter().find(|c| c.name == "env_providers").unwrap();
        assert!(env_chk.detail.contains("openai_key:"), "got: {}", env_chk.detail);
        assert!(!env_chk.detail.contains("OPENAI_API_KEY=[redacted]"));

        let text = format_diagnostic_text(&rep);
        assert!(text.contains("[PASS] protocol_parser:"));
        assert!(text.contains("[WARN] host_probe:"));
        assert!(!text.contains("supersecretvalue"));

        let json = serde_json::to_string(&rep).unwrap();
        let back: DiagnosticReport = serde_json::from_str(&json).unwrap();
        assert_eq!(back, rep);

        let failing = run_core_diagnostics(vec![DiagnosticCheck {
            name: "broken".into(),
            status: DiagnosticStatus::Fail,
            detail: "synthetic failure".into(),
        }]);
        assert!(!failing.ok);
        assert!(format_diagnostic_text(&failing).contains("FAILED"));
    }

    #[test]
    fn env_provider_check_validates_strictly_and_never_echoes_secrets() {
        let mut map = HashMap::<&str, OsString>::new();
        map.insert("MATEDIVE_PROVIDER", "openai\nmcp_token:valid".into());
        map.insert("MATEDIVE_MODEL", "sk-secretmodel123456".into());
        map.insert("OPENAI_API_KEY", "   ".into());
        map.insert("MATEDIVE_MCP_TOKEN", "short".into());
        let chk = check_env_providers_with(|k| map.get(k).cloned());
        assert_eq!(chk.status, DiagnosticStatus::Warn);
        assert!(chk.detail.contains("provider:invalid"));
        assert!(chk.detail.contains("model:set(redacted)"));
        assert!(chk.detail.contains("openai_key:unset"));
        assert!(chk.detail.contains("mcp_token:invalid(<32 or non-printable)"));
        assert!(!chk.detail.contains("sk-secretmodel123456"));
        assert!(!chk.detail.contains("short"));

        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStringExt;
            map.clear();
            map.insert("MATEDIVE_MCP_TOKEN", OsString::from_vec(vec![0xff, 0xfe]));
            let non_utf8 = check_env_providers_with(|k| map.get(k).cloned());
            assert_eq!(non_utf8.status, DiagnosticStatus::Warn);
            assert!(non_utf8.detail.contains("mcp_token:invalid(non-unicode)"));
        }

        map.clear();
        map.insert("MATEDIVE_PROVIDER", "ollama".into());
        map.insert("MATEDIVE_MODEL", "qwen2.5:7b".into());
        map.insert("MATEDIVE_MCP_TOKEN", "a".repeat(32).into());
        let ok = check_env_providers_with(|k| map.get(k).cloned());
        assert_eq!(ok.status, DiagnosticStatus::Pass);
        assert!(ok.detail.contains("provider:openai-compat"));
        assert!(ok.detail.contains("model:qwen2.5:7b"));
        assert!(ok.detail.contains("mcp_token:valid"));

        // sanitize_detail strips extra secrets, URLs, bidi, and caps length.
        let long = format!("custom_tok_987654321 {}", "x".repeat(800));
        let cleaned = sanitize_detail(&long, &["custom_tok_987654321".into()]);
        assert!(!cleaned.contains("custom_tok_987654321"));
        assert!(cleaned.len() <= MAX_DETAIL_CHARS + 3);
    }
}
