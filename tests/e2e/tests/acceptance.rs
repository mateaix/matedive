use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::header::CONTENT_TYPE;
use axum::response::IntoResponse;
use axum::routing::post;
use chrono::Utc;
use dive_action::fake_backends;
use dive_governance::{
    AuditSink, GovernanceServerConfig, LocalGovernance, PolicyBundle, RemoteTaskIngress,
    compute_hmac_signature, spawn_governance_http,
};
use dive_mcp::{McpServerConfig, spawn_mcp_http};
use dive_model::{LocalDecider, OpenAIProvider, ProviderConfig, ProviderKind};
use dive_protocol::{Command, Mode, Platform, parse_combo};
use dive_runtime::{Brain, RunStatus, Session, SessionMcpHandler};
use dive_safety::Verdict;
use serde_json::{Value, json};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

struct MockLlmState {
    calls: AtomicUsize,
}

fn sse_body(content: &str) -> String {
    let chunk = json!({
        "id": "chatcmpl-e2e",
        "object": "chat.completion.chunk",
        "choices": [{
            "index": 0,
            "delta": { "content": content },
            "finish_reason": null
        }]
    });
    let stop = json!({
        "id": "chatcmpl-e2e",
        "object": "chat.completion.chunk",
        "choices": [{
            "index": 0,
            "delta": {},
            "finish_reason": "stop"
        }]
    });
    format!("data: {chunk}\n\ndata: {stop}\n\ndata: [DONE]\n\n")
}

async fn mock_chat_completions(
    State(state): State<Arc<MockLlmState>>,
    _body: Bytes,
) -> impl IntoResponse {
    let n = state.calls.fetch_add(1, Ordering::SeqCst);
    let reply = match n {
        0 => "type #1 \"matedive e2e\"\npress #2\n",
        1 => "done \"fixture task complete\"\n",
        _ => "type \"r\\m -rf /tmp/e2e\"\n",
    };
    ([(CONTENT_TYPE, "text/event-stream")], sse_body(reply))
}

async fn spawn_mock_openai() -> (String, Arc<MockLlmState>, tokio::task::JoinHandle<()>) {
    let state = Arc::new(MockLlmState { calls: AtomicUsize::new(0) });
    let app = Router::new()
        .route("/v1/chat/completions", post(mock_chat_completions))
        .with_state(state.clone());
    let listener =
        tokio::net::TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
            .await
            .unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}/v1"), state, handle)
}

#[tokio::test]
async fn e2e_closed_loop_http_sse_fixture_app_and_safety() {
    let (base_url, mock_state, server) = spawn_mock_openai().await;

    let gov = Arc::new(LocalGovernance::new(None));
    let session = Arc::new(Session::new(fake_backends(), gov.clone()));

    let provider = Arc::new(
        OpenAIProvider::new(ProviderConfig {
            kind: ProviderKind::OpenaiCompat,
            model: "e2e-fixture".into(),
            base_url: Some(base_url),
            api_key: None,
            timeout_secs: 10,
            coordinate_space: None,
            tuning: dive_model::TuningProfile::default(),
            vision_max_edge: None,
            prompt_caching: true,
        })
        .unwrap(),
    );
    let brain = Brain::new(session.clone(), provider, 4).with_decider(Arc::new(LocalDecider));

    // 1. Channel 1 instant command makes zero LLM HTTP calls
    let instant = brain.run("scroll down").await.unwrap();
    assert!(instant.used_instant_channel);
    assert_eq!(instant.status, RunStatus::Completed);
    assert_eq!(mock_state.calls.load(Ordering::SeqCst), 0);

    // 2. Channel 3 multi-turn streaming SSE execution completes cleanly in 2 turns
    let rep = brain.run("type matedive e2e into field 1 and submit").await.unwrap();
    assert!(!rep.used_instant_channel);
    assert_eq!(rep.status, RunStatus::Completed);
    assert_eq!(rep.turns, 2);
    assert_eq!(rep.records.len(), 3);
    assert!(mock_state.calls.load(Ordering::SeqCst) >= 2);

    // 3. Obfuscated hard-deny from streaming SSE is blocked (turn #3 returns r\m -rf)
    let deny_rep = brain.run("attempt dangerous shell command").await.unwrap();
    assert_eq!(deny_rep.status, RunStatus::Denied);
    assert_eq!(mock_state.calls.load(Ordering::SeqCst), 3);
    assert!(!deny_rep.records[0].executed);

    // 4. Mode enforcement: Guide denies mutating actions; Drive denied without consent
    session.set_mode(Mode::Guide).await.unwrap();
    let click =
        Command::Click { x: 50.0, y: 50.0, button: dive_protocol::MouseButton::Left, count: 1 };
    let guide_rec = session.dispatch(click, Some("e2e-guide".into())).await;
    assert!(matches!(guide_rec.verdict, Verdict::Deny { .. }));
    assert!(!guide_rec.executed);
    assert!(session.set_mode(Mode::Drive).await.is_err());
    session.set_mode(Mode::DryRun).await.unwrap();

    // 5. Privacy guard: keep_local blocks non-loopback cloud provider and writes audit event
    session.set_keep_local(true);
    let cloud = Arc::new(
        OpenAIProvider::new(ProviderConfig {
            kind: ProviderKind::Openai,
            model: "gpt-4o".into(),
            base_url: None,
            api_key: None,
            timeout_secs: 5,
            coordinate_space: None,
            tuning: dive_model::TuningProfile::default(),
            vision_max_edge: None,
            prompt_caching: true,
        })
        .unwrap(),
    );
    let cloud_brain = Brain::new(session.clone(), cloud, 2).with_decider(Arc::new(LocalDecider));
    let cloud_rep = cloud_brain.run("send screenshot to cloud").await.unwrap();
    assert_eq!(cloud_rep.status, RunStatus::Denied);
    let audits = gov.recent(50).await;
    assert!(audits.iter().any(|e| e.event_type == "egress.blocked"));
    session.set_keep_local(false);

    // 6. ApprovalStore round-trip: Confirm approved executes; hard-Deny stays denied even if approved
    let quit = Command::Press { combo: parse_combo("cmd+q", Platform::Macos).unwrap() };
    assert!(session.queue_approval("e2e-ok".into(), quit, "quit shortcut".into(), 60));
    let ok_rec = session.resolve_approval("e2e-ok", true).await.unwrap();
    assert_eq!(ok_rec.verdict, Verdict::Allow);
    assert!(ok_rec.executed);

    let bad = Command::Type { text: "rm -rf /tmp/never".into() };
    assert!(session.queue_approval("e2e-deny".into(), bad, "danger".into(), 60));
    let bad_rec = session.resolve_approval("e2e-deny", true).await.unwrap();
    assert!(matches!(bad_rec.verdict, Verdict::Deny { .. }));
    assert!(!bad_rec.executed);

    // 7. Emergency stop trips kill switch, cancels pending approval, and blocks dispatches
    let wait_cmd = Command::Wait { ms: 10 };
    assert!(session.queue_approval("e2e-cancel".into(), wait_cmd, "pending".into(), 60));
    session.emergency_stop("e2e emergency stop").await;
    assert!(session.kill_switch.is_killed());
    assert!(session.resolve_approval("e2e-cancel", true).await.is_err());
    let stopped = session.dispatch(Command::Wait { ms: 10 }, Some("e2e-stopped".into())).await;
    assert!(matches!(stopped.verdict, Verdict::Deny { .. }));
    assert!(!stopped.executed);

    let final_audits = gov.recent(100).await;
    assert!(final_audits.iter().any(|e| e.event_type == "command.approved_executed"));
    assert!(final_audits.iter().any(|e| e.event_type == "session.emergency_stop"));

    server.abort();
}

#[tokio::test]
async fn e2e_cross_plane_governance_and_mcp_servers() {
    let gov = Arc::new(LocalGovernance::new(None));
    let session = Arc::new(Session::new(fake_backends(), gov.clone()));
    let handler = Arc::new(SessionMcpHandler::new(session.clone(), Arc::new(LocalDecider)));

    let gov_token = "e2e-gov-bearer-token-0123456789ab".to_string();
    let gov_hmac = "e2e-gov-hmac-secret-0123456789abc".to_string();
    let mcp_token = "e2e-mcp-bearer-token-0123456789ab".to_string();

    let (gov_addr, gov_handle) = spawn_governance_http(
        GovernanceServerConfig {
            bind: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            bearer_token: gov_token.clone(),
            hmac_secret: Some(gov_hmac.clone()),
        },
        gov.clone(),
    )
    .await
    .unwrap();
    let (mcp_addr, mcp_handle) = spawn_mcp_http(
        McpServerConfig {
            bind: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            bearer_token: mcp_token.clone(),
        },
        handler,
    )
    .await
    .unwrap();

    let client =
        reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(5)).build().unwrap();
    let gov_base = format!("http://{gov_addr}/v1/governance");
    let mcp_url = format!("http://{mcp_addr}/mcp");

    // 1. Control-plane pushes signed policy tightening over governance HTTP API
    let policy_body = serde_json::to_vec(&PolicyBundle {
        policy_id: "e2e-corp-strict".into(),
        version: 2,
        allowed_modes: vec![Mode::DryRun, Mode::Guide],
        allowed_providers: Some(vec!["ollama".into()]),
        extra_deny_substrings: vec!["corp-blocked-cmd".into()],
        require_confirm_for_all_mutations: false,
        allow_drive_mode: false,
        max_actions_per_minute: 30,
    })
    .unwrap();
    let ts = Utc::now().timestamp();
    let sig = compute_hmac_signature(&gov_hmac, ts, &policy_body);
    let pol_resp = client
        .post(format!("{gov_base}/policy"))
        .bearer_auth(&gov_token)
        .header("Content-Type", "application/json")
        .header("X-MateDive-Timestamp", ts.to_string())
        .header("X-MateDive-Signature", sig)
        .body(policy_body)
        .send()
        .await
        .unwrap();
    assert_eq!(pol_resp.status(), reqwest::StatusCode::OK);

    // 2. MCP matedive_act respects tightened extra_deny_substrings
    let act_resp: Value = client
        .post(&mcp_url)
        .bearer_auth(&mcp_token)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "matedive_act",
                "arguments": { "lines": ["type \"corp-blocked-cmd\""] }
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let act_text = act_resp["result"]["content"][0]["text"].as_str().unwrap();
    let act_json: Value = serde_json::from_str(act_text).unwrap();
    assert_eq!(act_json["results"][0]["executed"], false);
    assert!(act_json["results"][0]["verdict"]["Deny"].is_object());

    // 3. MCP matedive_set_mode blocks mode excluded by remote policy
    let mode_resp: Value = client
        .post(&mcp_url)
        .bearer_auth(&mcp_token)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "matedive_set_mode",
                "arguments": { "mode": "background" }
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(mode_resp["result"]["isError"], true);

    // 4. MCP matedive_decide blocks LocalDecider (`local`) under allowed_providers: ["ollama"]
    let dec_resp: Value = client
        .post(&mcp_url)
        .bearer_auth(&mcp_token)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "matedive_decide",
                "arguments": {
                    "text": "rate action",
                    "questions": [{ "name": "risk", "instructions": "0..1" }]
                }
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(dec_resp["result"]["isError"], true);

    // 5. Governance /audits reflects both command.evaluated and egress.blocked events
    let audits_json: Value = client
        .get(format!("{gov_base}/audits?limit=20"))
        .bearer_auth(&gov_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let events = audits_json["events"].as_array().unwrap();
    assert!(events.iter().any(|e| e["event_type"] == "command.evaluated"));
    assert!(events.iter().any(|e| e["event_type"] == "egress.blocked"));

    // 6. Governance /tasks enqueues remote task consumed by RemoteTaskIngress::next_task
    let task_body = serde_json::to_vec(&json!({
        "task_id": "e2e-task-1",
        "prompt": "summarize active window",
        "requested_mode": "dry-run",
        "issuer": "mategovern-e2e",
        "created_at": Utc::now().to_rfc3339(),
        "correlation_id": "corr-e2e"
    }))
    .unwrap();
    let task_sig = compute_hmac_signature(&gov_hmac, ts, &task_body);
    let task_resp = client
        .post(format!("{gov_base}/tasks"))
        .bearer_auth(&gov_token)
        .header("Content-Type", "application/json")
        .header("X-MateDive-Timestamp", ts.to_string())
        .header("X-MateDive-Signature", task_sig)
        .body(task_body)
        .send()
        .await
        .unwrap();
    assert_eq!(task_resp.status(), reqwest::StatusCode::ACCEPTED);
    let dequeued = gov.next_task().await.unwrap();
    assert_eq!(dequeued.task_id, "e2e-task-1");

    gov_handle.abort();
    mcp_handle.abort();
}

#[cfg(target_os = "macos")]
#[test]
fn e2e_macos_host_perception_probe() {
    use dive_action::ProcessProbe;
    use dive_macos::permissions::check_permissions;
    use dive_macos::process::MacProcessProbe;
    use dive_macos::windows::list_onscreen_windows;

    let start_us = MacProcessProbe.start_time_us(std::process::id());
    assert!(start_us.is_some_and(|t| t > 0), "expected positive process start timestamp");

    let _perms = check_permissions();
    let _windows = list_onscreen_windows();
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn e2e_macos_fixture_app_lifecycle_and_safety() {
    use dive_action::{AccessibilityBackend, ProcessProbe};
    use dive_capture::{CaptureBackend, CaptureScope, TargetBinding};
    use dive_macos::ax::MacAccessibility;
    use dive_macos::capture::MacCapture;
    use dive_macos::permissions::check_permissions;
    use dive_macos::process::MacProcessProbe;
    use dive_macos::windows::list_onscreen_windows;
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command as ProcCommand, Stdio};
    use std::sync::mpsc;

    struct ChildGuard(Child);
    impl Drop for ChildGuard {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let bin = env!("CARGO_BIN_EXE_fixture_app");
    let child = ProcCommand::new(bin)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn fixture_app");
    // Wrap in ChildGuard immediately so even a panic taking stdout cannot orphan the GUI process.
    let mut guard = ChildGuard(child);
    let stdout = guard.0.stdout.take().expect("fixture_app stdout");

    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });

    let ready_line = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("fixture_app failed to emit READY within 10s");
    let pid: u32 = ready_line
        .trim()
        .strip_prefix("READY pid=")
        .and_then(|rest| rest.split_whitespace().next())
        .expect("unexpected READY marker")
        .parse()
        .expect("invalid fixture_app pid");
    eprintln!("fixture_app stdout: {}", ready_line.trim());

    let start_time_us = MacProcessProbe
        .start_time_us(pid)
        .expect("expected valid start_time_us for live fixture_app");
    assert!(start_time_us > 0);

    let secure_rects = Arc::new(parking_lot::Mutex::new(Vec::new()));
    let ax = MacAccessibility::new(secure_rects.clone());
    let cap = MacCapture::new(secure_rects);
    let binding = TargetBinding { pid, start_time_us };
    let wrong_binding = TargetBinding { pid, start_time_us: start_time_us.saturating_add(1) };

    let perms = check_permissions();
    // Verify PID-reuse rejection specifically (not vacuously satisfied by missing TCC).
    let wrong_err = cap
        .grab(CaptureScope::Private(wrong_binding))
        .expect_err("wrong PID start_time_us binding must fail closed");
    if perms.screen_recording {
        assert!(
            wrong_err.contains("PID")
                || wrong_err.contains("reused")
                || wrong_err.contains("exited"),
            "expected PID-reuse error, got: {wrong_err}"
        );
    }

    // Always verify user-takeover blocks further dispatch on a live Session.
    let session = Session::new(fake_backends(), Arc::new(LocalGovernance::new(None)));
    session.trigger_user_takeover();
    let rec = session.dispatch(Command::Wait { ms: 10 }, None).await;
    assert!(!rec.executed);
    assert!(matches!(rec.verdict, Verdict::Deny { .. }));

    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    let mut fx_wins;
    loop {
        fx_wins = list_onscreen_windows().into_iter().filter(|w| w.pid == pid).collect::<Vec<_>>();
        if !fx_wins.is_empty() || std::time::Instant::now() >= deadline {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let locked = dive_macos::window::is_screen_locked();
    if !perms.accessibility || !perms.screen_recording || fx_wins.is_empty() || locked {
        if !perms.accessibility {
            assert!(ax.elements(CaptureScope::Private(binding)).is_empty());
        }
        if !perms.screen_recording {
            assert!(cap.grab(CaptureScope::Private(binding)).is_err());
        }
        eprintln!(
            "fixture_app live window note: accessibility={} screen_recording={} onscreen_wins={} screen_locked={} (fail-closed checks verified; live AXPress + JPEG mask require an unlocked interactive desktop Space)",
            perms.accessibility,
            perms.screen_recording,
            fx_wins.len(),
            locked
        );
        return;
    }

    // With full TCC permissions AND an onscreen FixtureApp window, verify real AX traversal,
    // password pruning into secure_rects, zero secret leak, masked Private capture, and AXPress delivery.
    let ax_deadline = std::time::Instant::now() + Duration::from_secs(3);
    let mut els;
    let mut sec_rects;
    loop {
        els = ax.elements(CaptureScope::Private(binding));
        sec_rects = ax.secure_rects(CaptureScope::Private(binding));
        if !sec_rects.is_empty() && els.iter().any(|e| e.display_name() == Some("Fixture Submit")) {
            break;
        }
        if std::time::Instant::now() >= ax_deadline {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        els.iter().all(|e| {
            !e.is_secure_field()
                && e.display_name() != Some("Fixture Secret")
                && e.title.as_deref().is_none_or(|s| !s.contains("TOPSECRET-12345"))
                && e.value.as_deref().is_none_or(|s| !s.contains("TOPSECRET-12345"))
                && e.label.as_deref().is_none_or(|s| !s.contains("TOPSECRET-12345"))
        }),
        "NSSecureTextField or its value must never appear in AX element list"
    );
    assert!(
        !sec_rects.is_empty(),
        "expected NSSecureTextField rect to be recorded in secure_rects (saw {} elements)",
        els.len()
    );
    let frame = cap
        .grab(CaptureScope::Private(binding))
        .expect("live Private capture failed despite screen_recording permission");
    assert!(!frame.jpeg.is_empty());
    // Decode JPEG and verify the center of each projected secure_rect is masked black (luma <= 20).
    if let Some(disp) = frame.display.as_ref()
        && let Some(mapping) = dive_protocol::Mapping::new(disp.clone(), frame.width, frame.height)
    {
        let decoded = image::load_from_memory_with_format(&frame.jpeg, image::ImageFormat::Jpeg)
            .expect("decode captured JPEG")
            .to_rgb8();
        for sr in &sec_rects {
            let shot = mapping.rect_to_shot(*sr);
            let cx = (shot.x + shot.w / 2.0).round() as i64;
            let cy = (shot.y + shot.h / 2.0).round() as i64;
            if cx >= 0 && cy >= 0 && (cx as u32) < decoded.width() && (cy as u32) < decoded.height()
            {
                let px = decoded.get_pixel(cx as u32, cy as u32);
                assert!(
                    px[0] <= 20 && px[1] <= 20 && px[2] <= 20,
                    "expected masked black pixel at secure rect center ({cx},{cy}), got {px:?}"
                );
            }
        }
    }

    let submit = els
        .iter()
        .find(|e| e.display_name() == Some("Fixture Submit"))
        .expect("expected Fixture Submit button in live AX tree");
    ax.perform_press(submit.n).expect("AXPress Fixture Submit failed");
    let submitted_line = rx
        .recv_timeout(Duration::from_secs(2))
        .expect("fixture_app did not emit SUBMITTED: after AXPress");
    assert!(submitted_line.starts_with("SUBMITTED:"), "unexpected output: {submitted_line}");
}

#[tokio::test]
async fn e2e_r15_to_r19_steering_takeover_tutoring_and_live_tools() {
    use dive_protocol::{CoordinateSpace, DrawShape, command::ParseContext, command::parse_line};
    use dive_runtime::HarnessEvent;

    // 1. Mid-flight steering redirects an active HTTP SSE run safely
    let state = Arc::new(MockLlmState { calls: AtomicUsize::new(0) });
    let app = Router::new()
        .route(
            "/v1/chat/completions",
            post(|State(s): State<Arc<MockLlmState>>, body: Bytes| async move {
                let n = s.calls.fetch_add(1, Ordering::SeqCst);
                let text = String::from_utf8_lossy(&body);
                let reply = match n {
                    0 => "move 120 140\nwait 150\nmove 200 220\n",
                    _ => {
                        assert!(
                            text.contains("switch to summary"),
                            "expected mid-flight steering directive in follow-up turn"
                        );
                        "step 1 120 140 \"Start\"\nanswer \"Summary ready\" keep\ndone \"steered\"\n"
                    }
                };
                ([(CONTENT_TYPE, "text/event-stream")], sse_body(reply))
            }),
        )
        .with_state(state.clone());
    let listener =
        tokio::net::TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
            .await
            .unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let gov = Arc::new(LocalGovernance::new(None));
    let session = Arc::new(Session::new(fake_backends(), gov));
    let provider = Arc::new(
        OpenAIProvider::new(ProviderConfig {
            kind: ProviderKind::OpenaiCompat,
            model: "e2e-r20".into(),
            base_url: Some(format!("http://{addr}/v1")),
            api_key: None,
            timeout_secs: 10,
            coordinate_space: None,
            tuning: dive_model::TuningProfile::default(),
            vision_max_edge: None,
            prompt_caching: true,
        })
        .unwrap(),
    );
    let sess_obs = session.clone();
    let injected = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let inj_obs = injected.clone();
    let board = Arc::new(parking_lot::Mutex::new(dive_overlay::DrawBoard::new()));
    let board_obs = board.clone();
    let observer: dive_runtime::HarnessObserver = Arc::new(move |ev| match ev {
        HarnessEvent::CommandEvaluated { summary, .. } => {
            if summary.contains("move") && !inj_obs.swap(true, Ordering::SeqCst) {
                let _ = sess_obs.steer("switch to summary");
            }
        }
        HarnessEvent::DrawRequested { cmd } => {
            let _ = board_obs.lock().add(cmd, &[]);
        }
        _ => {}
    });
    let brain = Brain::new(session.clone(), provider, 4)
        .with_decider(Arc::new(LocalDecider))
        .with_observer(observer);
    let rep = brain.run("move cursor across form").await.unwrap();
    assert_eq!(rep.status, RunStatus::Completed);
    assert!(injected.load(Ordering::SeqCst));
    assert!(state.calls.load(Ordering::SeqCst) >= 2);
    // Tutoring Step badge + kept Answer card rendered onto DrawBoard, then Step fades via TTL
    {
        let mut b = board.lock();
        assert!(b.items().iter().any(|i| i.shape == DrawShape::Step && i.step_number == Some(1)));
        assert!(b.items().iter().any(|i| i.shape == DrawShape::Answer && i.keep));
        for _ in 0..180 {
            let _ = b.step_with_dirty(0.05);
        }
        assert!(b.items().iter().all(|i| i.shape != DrawShape::Step));
        assert!(b.items().iter().any(|i| i.shape == DrawShape::Answer && i.keep));
    }

    // 2. Takeover preserves redacted paused prompt; resume consumes it; kill switch clears both
    session.set_paused_prompt(Some("review invoice sk-9876543210abcdefghijklmnop".into()));
    session.trigger_user_takeover();
    let st = session.status().await;
    assert!(st.user_interrupted && st.has_paused_task);
    assert!(!st.paused_prompt_preview.as_deref().unwrap().contains("sk-9876543210"));
    session.clear_interrupt();
    assert!(session.status().await.paused_prompt_preview.is_none());
    assert!(session.take_paused_prompt().is_some());
    session.set_paused_prompt(Some("draft reply".into()));
    session.trigger_user_takeover();
    session.emergency_stop_sync("e2e kill");
    let st_killed = session.status().await;
    assert!(st_killed.killed && !st_killed.user_interrupted && !st_killed.has_paused_task);

    // 3. Channel 2 Live exposes all 9 tools and protocol rejects invalid tutoring draw args
    let tool_names: Vec<String> = dive_live::live_tool_declarations()
        .into_iter()
        .filter_map(|v| v.get("name").and_then(Value::as_str).map(str::to_owned))
        .collect();
    assert_eq!(tool_names.len(), 9);
    for expected in [
        "matedive_observe",
        "matedive_act",
        "matedive_find",
        "matedive_draw",
        "matedive_check",
        "matedive_task",
        "matedive_point",
        "matedive_set_mode",
        "matedive_stop",
    ] {
        assert!(tool_names.iter().any(|n| n == expected), "missing live tool {expected}");
    }
    let ctx = ParseContext {
        frame_width: 1280,
        frame_height: 800,
        space: CoordinateSpace::Pixel,
        platform: Platform::Macos,
        elements: &[],
    };
    assert!(parse_line("step 100 10 10 \"bad\"", &ctx).is_err());
    assert!(parse_line("highlight 10 20", &ctx).is_err());

    // 4. Voice VAD trims outer silence while preserving mid-sentence pause between clauses
    let rate = 16_000usize;
    let tone = |ms: usize| -> Vec<u8> {
        let count = (rate * ms) / 1000;
        let mut out = Vec::with_capacity(count * 2);
        for i in 0..count {
            let v = ((i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 0.5 * 32767.0)
                as i16;
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    };
    let mut pcm = vec![0u8; rate * 2];
    pcm.extend_from_slice(&tone(240));
    pcm.extend_from_slice(&vec![0u8; (rate * 7 / 10) * 2]);
    pcm.extend_from_slice(&tone(240));
    pcm.extend_from_slice(&vec![0u8; rate * 3]);
    let (trimmed, reason) = dive_voice::trim_silence_with_vad(&pcm, rate as u32);
    assert_eq!(reason, Some("hangover"));
    assert!(trimmed.len() >= (rate * 115 / 100) * 2 && trimmed.len() < pcm.len());

    // 5. Command::Task enforces built-in hard-deny AND governance extra_deny_substrings at SafetyGate
    {
        let gov_t = Arc::new(LocalGovernance::new(None));
        let sess_t = Arc::new(Session::new(fake_backends(), gov_t.clone()));
        let rec_builtin = sess_t
            .dispatch(
                Command::Task { op: dive_protocol::TaskOp::Delegate, text: "rm -rf /tmp/x".into() },
                Some("r20-task-deny".into()),
            )
            .await;
        assert!(matches!(rec_builtin.verdict, Verdict::Deny { .. }));
        assert!(!rec_builtin.executed);
        let bundle = PolicyBundle {
            policy_id: "r20-deny".into(),
            version: 1,
            allowed_modes: vec![Mode::DryRun, Mode::Guide, Mode::Background],
            allow_drive_mode: false,
            require_confirm_for_all_mutations: false,
            max_actions_per_minute: 60,
            extra_deny_substrings: vec!["corp-blocked".into()],
            allowed_providers: None,
        };
        dive_governance::PolicyEngine::apply_remote_policy(gov_t.as_ref(), bundle).await.unwrap();
        let rec_policy = sess_t
            .dispatch(
                Command::Task {
                    op: dive_protocol::TaskOp::Add,
                    text: "export corp-blocked sheet".into(),
                },
                Some("r20-policy-deny".into()),
            )
            .await;
        assert!(matches!(rec_policy.verdict, Verdict::Deny { .. }));
        assert!(!rec_policy.executed);
    }

    srv.abort();
}
