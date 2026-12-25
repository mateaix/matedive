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

#[tokio::test]
async fn governance_http_enforces_auth_origin_hmac_and_monotonic_policy() {
    use chrono::Utc;
    use dive_governance::{
        GovernanceServerConfig, RemoteTaskIngress, compute_hmac_signature, spawn_governance_http,
    };
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};
    use std::sync::Arc;

    let gov = Arc::new(LocalGovernance::default());
    let token = "gov-bearer-token-0123456789abcdef".to_string();
    let hmac_secret = "gov-hmac-secret-9876543210abcdef".to_string();

    // Weak HMAC secret must be rejected
    assert!(
        spawn_governance_http(
            GovernanceServerConfig {
                bind: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
                bearer_token: token.clone(),
                hmac_secret: Some("short-secret".into()),
            },
            gov.clone()
        )
        .await
        .is_err()
    );

    // i64::MIN timestamp must never panic/overflow
    assert!(!dive_governance::verify_hmac_signature(
        &hmac_secret,
        i64::MIN,
        b"{}",
        &"0".repeat(64),
        Utc::now().timestamp()
    ));

    // Non-loopback bind must be rejected
    assert!(
        spawn_governance_http(
            GovernanceServerConfig {
                bind: SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0),
                bearer_token: token.clone(),
                hmac_secret: Some(hmac_secret.clone()),
            },
            gov.clone()
        )
        .await
        .is_err()
    );

    let (addr, handle) = spawn_governance_http(
        GovernanceServerConfig {
            bind: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            bearer_token: token.clone(),
            hmac_secret: Some(hmac_secret.clone()),
        },
        gov.clone(),
    )
    .await
    .unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let base = format!("http://{addr}/v1/governance");

    // 401 without bearer token
    assert_eq!(
        client.get(format!("{base}/device")).send().await.unwrap().status(),
        reqwest::StatusCode::UNAUTHORIZED
    );

    // 403 on DNS-rebinding Host header
    assert_eq!(
        client
            .get(format!("{base}/device"))
            .bearer_auth(&token)
            .header("Host", "evil.example.com")
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::FORBIDDEN
    );

    // 403 on cross-origin Origin header
    assert_eq!(
        client
            .get(format!("{base}/device"))
            .bearer_auth(&token)
            .header("Origin", "https://evil.example.com")
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::FORBIDDEN
    );

    // 200 GET /device
    let dev_resp = client.get(format!("{base}/device")).bearer_auth(&token).send().await.unwrap();
    assert_eq!(dev_resp.status(), reqwest::StatusCode::OK);

    // POST /policy with expired HMAC timestamp -> 401
    let strict_body = serde_json::to_vec(&PolicyBundle {
        policy_id: "remote-strict".into(),
        version: 2,
        allowed_modes: vec![Mode::DryRun, Mode::Guide],
        allowed_providers: None,
        extra_deny_substrings: vec!["danger-bin".into()],
        require_confirm_for_all_mutations: true,
        allow_drive_mode: false,
        max_actions_per_minute: 20,
    })
    .unwrap();
    let old_ts = Utc::now().timestamp() - 900;
    let old_sig = compute_hmac_signature(&hmac_secret, old_ts, &strict_body);
    assert_eq!(
        client
            .post(format!("{base}/policy"))
            .bearer_auth(&token)
            .header("Content-Type", "application/json")
            .header("X-MateDive-Timestamp", old_ts.to_string())
            .header("X-MateDive-Signature", old_sig)
            .body(strict_body.clone())
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::UNAUTHORIZED
    );

    // POST /policy with valid HMAC -> 200 and tightens monotonically
    let now_ts = Utc::now().timestamp();
    let good_sig = compute_hmac_signature(&hmac_secret, now_ts, &strict_body);
    let merged: PolicyBundle = client
        .post(format!("{base}/policy"))
        .bearer_auth(&token)
        .header("Content-Type", "application/json")
        .header("X-MateDive-Timestamp", now_ts.to_string())
        .header("X-MateDive-Signature", good_sig.clone())
        .body(strict_body.clone())
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!merged.allow_drive_mode);
    assert_eq!(merged.max_actions_per_minute, 20);
    assert!(merged.policy_id.len() <= 128);

    // Replaying the exact same signed POST within ±300s must fail with 401
    assert_eq!(
        client
            .post(format!("{base}/policy"))
            .bearer_auth(&token)
            .header("Content-Type", "application/json")
            .header("X-MateDive-Timestamp", now_ts.to_string())
            .header("X-MateDive-Signature", good_sig)
            .body(strict_body)
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::UNAUTHORIZED
    );

    // POST /policy with lower version (rollback) -> 400 and effective policy unchanged
    let rollback_body = serde_json::to_vec(&PolicyBundle {
        policy_id: "remote-rollback".into(),
        version: 1,
        allowed_modes: vec![Mode::DryRun],
        allowed_providers: None,
        extra_deny_substrings: vec![],
        require_confirm_for_all_mutations: true,
        allow_drive_mode: false,
        max_actions_per_minute: 5,
    })
    .unwrap();
    let rollback_sig = compute_hmac_signature(&hmac_secret, now_ts, &rollback_body);
    let rollback_resp = client
        .post(format!("{base}/policy"))
        .bearer_auth(&token)
        .header("Content-Type", "application/json")
        .header("X-MateDive-Timestamp", now_ts.to_string())
        .header("X-MateDive-Signature", rollback_sig)
        .body(rollback_body)
        .send()
        .await
        .unwrap();
    assert_eq!(rollback_resp.status(), reqwest::StatusCode::BAD_REQUEST);
    let rollback_err: Value = rollback_resp.json().await.unwrap();
    assert_eq!(rollback_err["error"], "invalid policy bundle");
    let cur_policy: PolicyBundle = client
        .get(format!("{base}/policy"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cur_policy.version, 2);

    // POST /tasks with valid HMAC and future expires_at -> 202 and queued into next_task()
    let task_val = json!({
        "task_id": "t-100",
        "prompt": "inspect status",
        "requested_mode": "dry-run",
        "issuer": "mategovern",
        "created_at": Utc::now().to_rfc3339(),
        "correlation_id": "corr-1",
        "expires_at": (Utc::now() + chrono::Duration::seconds(60)).to_rfc3339()
    });
    validate_def("RemoteTaskEnvelope", &task_val);
    let task_body = serde_json::to_vec(&task_val).unwrap();
    let task_sig = compute_hmac_signature(&hmac_secret, now_ts, &task_body);
    let task_resp = client
        .post(format!("{base}/tasks"))
        .bearer_auth(&token)
        .header("Content-Type", "application/json")
        .header("X-MateDive-Timestamp", now_ts.to_string())
        .header("X-MateDive-Signature", task_sig)
        .body(task_body)
        .send()
        .await
        .unwrap();
    assert_eq!(task_resp.status(), reqwest::StatusCode::ACCEPTED);
    assert_eq!(gov.next_task().await.unwrap().task_id, "t-100");

    // POST /tasks without expires_at remains wire- and schema-valid (backwards-compatible v1)
    let legacy_task_val = json!({
        "task_id": "t-101",
        "prompt": "legacy envelope",
        "requested_mode": "dry-run",
        "issuer": "mategovern",
        "created_at": Utc::now().to_rfc3339(),
        "correlation_id": null
    });
    validate_def("RemoteTaskEnvelope", &legacy_task_val);
    let legacy_body = serde_json::to_vec(&legacy_task_val).unwrap();
    let legacy_sig = compute_hmac_signature(&hmac_secret, now_ts, &legacy_body);
    let legacy_resp = client
        .post(format!("{base}/tasks"))
        .bearer_auth(&token)
        .header("Content-Type", "application/json")
        .header("X-MateDive-Timestamp", now_ts.to_string())
        .header("X-MateDive-Signature", legacy_sig)
        .body(legacy_body)
        .send()
        .await
        .unwrap();
    assert_eq!(legacy_resp.status(), reqwest::StatusCode::ACCEPTED);
    let dequeued_legacy = gov.next_task().await.unwrap();
    assert_eq!(dequeued_legacy.task_id, "t-101");
    assert!(
        !serde_json::to_value(&dequeued_legacy)
            .unwrap()
            .as_object()
            .unwrap()
            .contains_key("expires_at")
    );

    // POST /tasks with expired expires_at -> 400 ("task rejected")
    let expired_task_body = serde_json::to_vec(&json!({
        "task_id": "t-expired",
        "prompt": "too late",
        "requested_mode": "dry-run",
        "issuer": "mategovern",
        "created_at": Utc::now().to_rfc3339(),
        "expires_at": (Utc::now() - chrono::Duration::seconds(10)).to_rfc3339()
    }))
    .unwrap();
    let expired_sig = compute_hmac_signature(&hmac_secret, now_ts, &expired_task_body);
    let expired_resp = client
        .post(format!("{base}/tasks"))
        .bearer_auth(&token)
        .header("Content-Type", "application/json")
        .header("X-MateDive-Timestamp", now_ts.to_string())
        .header("X-MateDive-Signature", expired_sig)
        .body(expired_task_body)
        .send()
        .await
        .unwrap();
    assert_eq!(expired_resp.status(), reqwest::StatusCode::BAD_REQUEST);
    let expired_err: Value = expired_resp.json().await.unwrap();
    assert_eq!(expired_err["error"], "task rejected");

    // GET /audits -> 200
    let audits_resp =
        client.get(format!("{base}/audits?limit=10")).bearer_auth(&token).send().await.unwrap();
    assert_eq!(audits_resp.status(), reqwest::StatusCode::OK);

    // Sec-Fetch-Site defense-in-depth on both API and /health
    for site in ["cross-site", "same-site"] {
        assert_eq!(
            client
                .get(format!("{base}/device"))
                .bearer_auth(&token)
                .header("Sec-Fetch-Site", site)
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::FORBIDDEN
        );
        assert_eq!(
            client
                .get(format!("{base}/health"))
                .header("Sec-Fetch-Site", site)
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::FORBIDDEN
        );
    }
    for site in ["same-origin", "none"] {
        assert_eq!(
            client
                .get(format!("{base}/device"))
                .bearer_auth(&token)
                .header("Sec-Fetch-Site", site)
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );
    }
    // Duplicate Sec-Fetch-Site header -> 403
    let mut dup_headers = reqwest::header::HeaderMap::new();
    dup_headers.append("sec-fetch-site", "same-origin".parse().unwrap());
    dup_headers.append("sec-fetch-site", "cross-site".parse().unwrap());
    assert_eq!(
        client
            .get(format!("{base}/device"))
            .bearer_auth(&token)
            .headers(dup_headers)
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::FORBIDDEN
    );

    handle.abort();
}
