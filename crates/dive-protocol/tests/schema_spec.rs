use dive_protocol::{
    AxElement, AxLayer, BrainEvent, ClientEvent, DisplayGeometry, Locale, Mode, Platform, Point,
    Rect, SafetyOutcome, WireCommand,
};
use serde_json::{Value, json};

fn load_schema() -> Value {
    let raw = include_str!("../../../protocols/matedive-protocol.v1.json");
    serde_json::from_str(raw).expect("valid JSON schema")
}

fn validate_against(schema_root: &Value, def_name: &str, instance: &Value) {
    let mut wrapped = schema_root.clone();
    wrapped
        .as_object_mut()
        .unwrap()
        .insert("$ref".to_string(), json!(format!("#/$defs/{def_name}")));
    let validator = jsonschema::validator_for(&wrapped).expect("schema compiles");
    if let Err(err) = validator.validate(instance) {
        panic!("schema validation failed for {def_name}: {err}\ninstance: {instance}");
    }
}

#[test]
fn client_events_match_json_schema() {
    let schema = load_schema();
    let events = vec![
        ClientEvent::SessionCreate {
            mode: Mode::DryRun,
            modes: vec![Mode::DryRun, Mode::Guide, Mode::Background],
            platform: Platform::Macos,
            client: Some("matedive-desktop".to_string()),
            displays: Some(vec![DisplayGeometry {
                id: 1,
                width_pt: 1512.0,
                height_pt: 982.0,
                scale: 2.0,
                origin: Point::new(0.0, 0.0),
            }]),
            target_app: Some("Safari".to_string()),
            drive_consent: Some(false),
            confirmations: Some(true),
            locale: Some(Locale::ZhCn),
            capabilities: Some(vec!["ax.elements".to_string()]),
        },
        ClientEvent::InputTextAppend { text: "scroll down".to_string(), spoken: Some(false) },
        ClientEvent::InputAudioEnd {},
        ClientEvent::AxElements {
            table: "e1".to_string(),
            frame_seq: 1,
            width: 1280,
            height: 800,
            elements: vec![AxElement {
                n: 1,
                role: "AXButton".to_string(),
                title: Some("OK".to_string()),
                label: None,
                placeholder: None,
                id: None,
                value: None,
                help: None,
                ancestor: None,
                dialog: None,
                frame: Rect::new(10.0, 20.0, 50.0, 24.0),
                enabled: true,
                layer: Some(AxLayer::Dialog),
            }],
            truncated: Some(false),
            unchanged: Some(false),
        },
        ClientEvent::ConfirmReply { confirm_id: "c1".to_string(), approved: false },
    ];
    for ev in events {
        let val = serde_json::to_value(&ev).unwrap();
        validate_against(&schema, "ClientEvent", &val);
        let decoded: ClientEvent = serde_json::from_value(val).unwrap();
        assert_eq!(decoded, ev);
    }
}

#[test]
fn brain_events_match_json_schema() {
    let schema = load_schema();
    let events = vec![
        BrainEvent::SessionCreated {
            session: "s1".to_string(),
            brain: "matedive-rust-0.1.0".to_string(),
            provider: Some("fake".to_string()),
            decider: Some("local".to_string()),
            stt: Some("off".to_string()),
            voice_local: Some(true),
        },
        BrainEvent::Commands {
            cmds: vec![WireCommand {
                cmd_id: "cmd-1".to_string(),
                line: "scroll 640 400 0 120".to_string(),
                seq: Some(1),
                frame_seq: Some(1),
                mode: Some(Mode::DryRun),
                target: Some(Point::new(640.0, 400.0)),
                ax_only: Some(false),
            }],
            turn: Some(1),
            frame_seq: Some(1),
        },
        BrainEvent::SafetyFinished {
            cmd_id: "cmd-1".to_string(),
            outcome: SafetyOutcome::Allow,
            reason: None,
            withdrawn: None,
        },
        BrainEvent::ConfirmRequest {
            confirm_id: "c1".to_string(),
            summary: "Close window".to_string(),
            countdown_s: 60,
            cmd_id: Some("cmd-2".to_string()),
        },
    ];
    for ev in events {
        let val = serde_json::to_value(&ev).unwrap();
        validate_against(&schema, "BrainEvent", &val);
        let decoded: BrainEvent = serde_json::from_value(val).unwrap();
        assert_eq!(decoded, ev);
    }
}

#[test]
fn locale_normalization_matches_five_languages() {
    assert_eq!(Locale::ALL.len(), 5);
    assert_eq!(Locale::normalize("en-US"), Some(Locale::En));
    assert_eq!(Locale::normalize("zh-Hans"), Some(Locale::ZhCn));
    assert_eq!(Locale::normalize("ja-JP"), Some(Locale::Ja));
    assert_eq!(Locale::normalize("es-MX"), Some(Locale::Es));
    assert_eq!(Locale::normalize("ko-KR"), Some(Locale::Ko));
    assert_eq!(Locale::normalize("fr-FR"), None);
}

#[test]
fn rejects_unknown_fields_on_wire_events() {
    let bad_client = json!({
        "type": "confirm.reply",
        "confirm_id": "c1",
        "approved": true,
        "unexpected_bypass": true
    });
    assert!(serde_json::from_value::<ClientEvent>(bad_client).is_err());

    let bad_brain = json!({
        "type": "confirm.request",
        "confirm_id": "c1",
        "summary": "ok",
        "countdown_s": 30,
        "extra_field": "nope"
    });
    assert!(serde_json::from_value::<BrainEvent>(bad_brain).is_err());
}
