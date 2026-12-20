use dive_governance::local::apply_policy_to_gate;
use dive_governance::{
    AuditEvent, AuditSink, AuditVerdict, LocalGovernance, PolicyBundle, PolicyEngine, merge_policy,
};
use dive_protocol::Mode;
use dive_safety::GateConfig;
use serde_json::{Value, json};

fn validate_def(def: &str, val: &Value) {
    let mut schema: Value =
        serde_json::from_str(include_str!("../../../protocols/governance-spi.v1.json")).unwrap();
    schema.as_object_mut().unwrap().insert("$ref".to_string(), json!(format!("#/$defs/{def}")));
    let v = jsonschema::validator_for(&schema).unwrap();
    if let Err(err) = v.validate(val) {
        panic!("governance schema failed for {def}: {err}");
    }
}

#[tokio::test]
async fn remote_policy_can_only_tighten_local_safety() {
    let gov = LocalGovernance::default();
    let local = gov.effective_policy().await;

    let remote_strict = PolicyBundle {
        policy_id: "corp-strict".into(),
        version: 2,
        allowed_modes: vec![Mode::DryRun, Mode::Guide],
        allowed_providers: Some(vec!["ollama".into()]),
        extra_deny_substrings: vec!["secret-tool".into()],
        require_confirm_for_all_mutations: true,
        allow_drive_mode: false,
        max_actions_per_minute: 30,
    };

    let merged = gov.apply_remote_policy(remote_strict.clone()).await.unwrap();
    assert_eq!(merged.allowed_modes, vec![Mode::DryRun, Mode::Guide]);
    assert!(!merged.allow_drive_mode);
    assert!(merged.require_confirm_for_all_mutations);
    assert_eq!(merged.max_actions_per_minute, 30);
    assert!(merged.extra_deny_substrings.contains(&"secret-tool".to_string()));

    // Attempting to loosen later must NOT re-enable Drive or drop denies.
    let remote_loose = PolicyBundle {
        policy_id: "corp-loose".into(),
        version: 3,
        allowed_modes: vec![Mode::DryRun, Mode::Guide, Mode::Background, Mode::Drive],
        allowed_providers: Some(vec!["openai".into()]),
        extra_deny_substrings: vec![],
        require_confirm_for_all_mutations: false,
        allow_drive_mode: true,
        max_actions_per_minute: 999,
    };
    let still_strict = merge_policy(&merged, &remote_loose);
    assert_eq!(still_strict.allowed_providers, Some(vec![]));
    assert!(!still_strict.allow_drive_mode);
    assert!(still_strict.require_confirm_for_all_mutations);
    assert_eq!(still_strict.max_actions_per_minute, 30);
    assert!(still_strict.extra_deny_substrings.contains(&"secret-tool".to_string()));

    let gate_cfg = apply_policy_to_gate(&GateConfig::default(), &still_strict);
    assert!(!gate_cfg.allow_drive_mode);
    assert!(gate_cfg.require_confirm_for_all_mutations);

    validate_def("PolicyBundle", &serde_json::to_value(&local).unwrap());
    validate_def("PolicyBundle", &serde_json::to_value(&still_strict).unwrap());
}

#[tokio::test]
async fn audit_event_matches_schema() {
    let gov = LocalGovernance::default();
    let ev = AuditEvent {
        event_id: "e1".into(),
        timestamp: "2026-12-20T00:00:00Z".into(),
        device_id: gov.device_id(),
        subject_id: gov.subject_id(),
        event_type: "command.evaluated".into(),
        mode: Mode::DryRun,
        verdict: AuditVerdict::Allow,
        summary: "scroll down".into(),
        correlation_id: None,
    };
    validate_def("AuditEvent", &serde_json::to_value(&ev).unwrap());
    gov.record(ev.clone()).await.unwrap();
    assert_eq!(gov.recent(5).await, vec![ev]);
}
