//! Adversarial tests for Batch 1 Skydive-parity guarantees:
//! - #1: Safe intra-app action batching, mid-batch fail-closed short-circuiting (`Deny`,
//!   `NeedsConfirm`), submit deferral (`return` vs `shift+return`), and `MAX_MUTATING_PER_TURN`.
//! - #2: Concurrent multi-producer steering, `PointerTolerance` micro-jitter vs intentional
//!   takeover, and `Double-Esc` kill switch releasing held modifiers and clearing steering queue.

use dive_action::{
    AccessibilityBackend, Backends, HeldState, InputBackend, PlannedEvent, PlatformCapabilities,
};
use dive_capture::{CaptureBackend, CaptureScope, Frame, encode_rgb_jpeg};
use dive_governance::LocalGovernance;
use dive_model::FakeProvider;
use dive_protocol::{AxElement, DisplayGeometry, Mode, ObservedVia, Platform, Point, Rect};
use dive_runtime::tasks::MAX_STEER_QUEUE;
use dive_runtime::{Brain, HarnessEvent, MAX_MUTATING_PER_TURN, RunStatus, Session};
use dive_safety::{
    EVENT_TAG, InputArbiter, InterruptAction, PointerTolerance, UserInputEvent,
    interrupt::escape_keycode_for,
};
use parking_lot::Mutex;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

fn mk_el(n: u32, role: &str, title: Option<&str>, frame: Rect) -> AxElement {
    AxElement {
        n,
        role: role.to_string(),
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
    }
}

struct SequenceCapture {
    seq: AtomicU64,
}

impl CaptureBackend for SequenceCapture {
    fn displays(&self) -> Vec<DisplayGeometry> {
        vec![DisplayGeometry {
            id: 1,
            width_pt: 1280.0,
            height_pt: 800.0,
            scale: 1.0,
            origin: Point::new(0.0, 0.0),
        }]
    }

    fn grab(&self, _scope: CaptureScope) -> Result<Frame, String> {
        let seq = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        let mut rgb = vec![0u8; 64 * 40 * 3];
        // Ensure each frame differs slightly so change detection always marks it changed.
        let shade = ((seq * 19) % 250) as u8;
        for px in rgb.chunks_exact_mut(3) {
            px[0] = shade;
            px[1] = 24;
            px[2] = 48;
        }
        let jpeg = encode_rgb_jpeg(&rgb, 64, 40, 75)?;
        Ok(Frame {
            seq,
            width: 1280,
            height: 800,
            captured_at: Instant::now(),
            display: Some(self.displays()[0].clone()),
            changed: true,
            changed_rect: None,
            jpeg,
        })
    }
}

struct RecordingAx {
    elements: Mutex<Vec<AxElement>>,
    presses: Mutex<Vec<u32>>,
    types: Mutex<Vec<(u32, String)>>,
    on_press: Option<Arc<dyn Fn(u32) + Send + Sync>>,
}

impl RecordingAx {
    fn new(elements: Vec<AxElement>) -> Self {
        Self {
            elements: Mutex::new(elements),
            presses: Mutex::new(Vec::new()),
            types: Mutex::new(Vec::new()),
            on_press: None,
        }
    }

    fn with_hook(elements: Vec<AxElement>, hook: Arc<dyn Fn(u32) + Send + Sync>) -> Self {
        Self {
            elements: Mutex::new(elements),
            presses: Mutex::new(Vec::new()),
            types: Mutex::new(Vec::new()),
            on_press: Some(hook),
        }
    }
}

impl AccessibilityBackend for RecordingAx {
    fn elements(&self, _scope: CaptureScope) -> Vec<AxElement> {
        self.elements.lock().clone()
    }

    fn perform_press(&self, n: u32) -> Result<(), String> {
        self.presses.lock().push(n);
        if let Some(hook) = &self.on_press {
            hook(n);
        }
        Ok(())
    }

    fn perform_focus(&self, _n: u32) -> Result<(), String> {
        Ok(())
    }

    fn perform_type(&self, n: u32, text: &str) -> Result<(), String> {
        self.types.lock().push((n, text.to_string()));
        Ok(())
    }

    fn secure_rects(&self, _scope: CaptureScope) -> Vec<Rect> {
        Vec::new()
    }

    fn is_focused_secure(&self) -> Result<bool, String> {
        Ok(false)
    }
}

struct RecordingInput {
    ax: Arc<RecordingAx>,
    events: Mutex<Vec<String>>,
    release_calls: AtomicUsize,
}

impl RecordingInput {
    fn new(ax: Arc<RecordingAx>) -> Self {
        Self { ax, events: Mutex::new(Vec::new()), release_calls: AtomicUsize::new(0) }
    }
}

impl InputBackend for RecordingInput {
    fn capabilities(&self) -> PlatformCapabilities {
        PlatformCapabilities {
            platform: Platform::current(),
            supports_background_click: true,
            supports_window_activation: true,
            supports_physical_pointer: true,
            supports_clipboard_readback: true,
            supports_global_input_tap: false,
            supports_window_capture: true,
            display_server: Some("fake".to_string()),
        }
    }

    fn execute(&self, _mode: Mode, events: &[PlannedEvent]) -> Result<ObservedVia, String> {
        for ev in events {
            match ev {
                PlannedEvent::MouseDown { x, y, .. } => {
                    self.events.lock().push(format!("click:{x:.0},{y:.0}"));
                }
                PlannedEvent::MouseDrag { x, y, .. } => {
                    self.events.lock().push(format!("drag:{x:.0},{y:.0}"));
                }
                PlannedEvent::KeyPress { combo } => {
                    if combo.modifiers.is_empty() {
                        self.events.lock().push(format!("key:{}", combo.key));
                    } else {
                        self.events.lock().push(format!(
                            "key:{}+{}",
                            combo.modifiers.join("+"),
                            combo.key
                        ));
                    }
                }
                PlannedEvent::TypeChunk { utf16_len, .. } => {
                    self.events.lock().push(format!("type:len={utf16_len}"));
                }
                PlannedEvent::Scroll { dx_lines, dy_lines, .. } => {
                    self.events.lock().push(format!("scroll:{dx_lines},{dy_lines}"));
                }
                PlannedEvent::KeyDown { key } => {
                    self.events.lock().push(format!("key_down:{key}"));
                }
                PlannedEvent::KeyUp { key } => {
                    self.events.lock().push(format!("key_up:{key}"));
                }
                PlannedEvent::ElementPress { n } => {
                    self.ax.perform_press(*n)?;
                }
                PlannedEvent::ElementFocus { n } => {
                    self.ax.perform_focus(*n)?;
                }
                PlannedEvent::ElementType { n, text, .. } => {
                    self.ax.perform_type(*n, text.as_str())?;
                }
                PlannedEvent::Move { .. }
                | PlannedEvent::MouseUp { .. }
                | PlannedEvent::OpenTarget { .. }
                | PlannedEvent::WaitMs { .. }
                | PlannedEvent::Noop => {}
            }
        }
        Ok(ObservedVia::HidEvents)
    }

    fn release_all(&self, held: &mut HeldState) {
        self.release_calls.fetch_add(1, Ordering::SeqCst);
        held.held_keys.clear();
        held.mouse_pressed_at = None;
    }
}

fn make_backends(ax: Arc<RecordingAx>, input: Arc<RecordingInput>) -> Backends {
    struct AxWrap(Arc<RecordingAx>);
    impl AccessibilityBackend for AxWrap {
        fn elements(&self, scope: CaptureScope) -> Vec<AxElement> {
            self.0.elements(scope)
        }
        fn perform_press(&self, n: u32) -> Result<(), String> {
            self.0.perform_press(n)
        }
        fn perform_focus(&self, n: u32) -> Result<(), String> {
            self.0.perform_focus(n)
        }
        fn perform_type(&self, n: u32, text: &str) -> Result<(), String> {
            self.0.perform_type(n, text)
        }
        fn secure_rects(&self, scope: CaptureScope) -> Vec<Rect> {
            self.0.secure_rects(scope)
        }
        fn is_focused_secure(&self) -> Result<bool, String> {
            self.0.is_focused_secure()
        }
    }
    struct InWrap(Arc<RecordingInput>);
    impl InputBackend for InWrap {
        fn capabilities(&self) -> PlatformCapabilities {
            self.0.capabilities()
        }
        fn execute(&self, mode: Mode, events: &[PlannedEvent]) -> Result<ObservedVia, String> {
            self.0.execute(mode, events)
        }
        fn release_all(&self, held: &mut HeldState) {
            self.0.release_all(held);
        }
    }

    let mut b = dive_action::fake_backends();
    b.capture = Box::new(SequenceCapture { seq: AtomicU64::new(0) });
    b.ax = Box::new(AxWrap(ax));
    b.input = Box::new(InWrap(input));
    b
}

#[tokio::test]
async fn adversarial_1a_calculator_batch_executes_in_one_turn() {
    let buttons = vec![
        mk_el(1, "AXButton", Some("C"), Rect::new(20.0, 100.0, 40.0, 40.0)),
        mk_el(2, "AXButton", Some("1"), Rect::new(70.0, 100.0, 40.0, 40.0)),
        mk_el(3, "AXButton", Some("2"), Rect::new(120.0, 100.0, 40.0, 40.0)),
        mk_el(4, "AXButton", Some("3"), Rect::new(170.0, 100.0, 40.0, 40.0)),
        mk_el(5, "AXButton", Some("+"), Rect::new(220.0, 100.0, 40.0, 40.0)),
        mk_el(6, "AXButton", Some("4"), Rect::new(70.0, 150.0, 40.0, 40.0)),
        mk_el(7, "AXButton", Some("5"), Rect::new(120.0, 150.0, 40.0, 40.0)),
        mk_el(8, "AXButton", Some("6"), Rect::new(170.0, 150.0, 40.0, 40.0)),
        mk_el(9, "AXButton", Some("="), Rect::new(220.0, 150.0, 40.0, 40.0)),
    ];
    let ax = Arc::new(RecordingAx::new(buttons));
    let input = Arc::new(RecordingInput::new(ax.clone()));
    let session = Arc::new(Session::new(
        make_backends(ax.clone(), input),
        Arc::new(LocalGovernance::new(None)),
    ));
    session.set_mode_with_consent(Mode::Drive, true).await.unwrap();

    let batch = "press #1\npress #2\npress #3\npress #4\npress #5\npress #6\npress #7\npress #8\npress #9\n";
    let rep = Brain::new(
        session,
        Arc::new(FakeProvider::scripted(vec![batch.into(), "done \"579\"\n".into()])),
        6,
    )
    .with_verify_after_mutation(true)
    .with_settle_delay(Duration::ZERO)
    .run("compute 123 + 456")
    .await
    .unwrap();

    assert_eq!(rep.status, RunStatus::Completed);
    assert_eq!(rep.turns, 2);
    assert_eq!(*ax.presses.lock(), vec![1, 2, 3, 4, 5, 6, 7, 8, 9]);
}

#[tokio::test]
async fn adversarial_1b_mid_batch_deny_short_circuits_immediately() {
    let buttons = vec![
        mk_el(1, "AXButton", Some("1"), Rect::new(20.0, 100.0, 40.0, 40.0)),
        mk_el(2, "AXButton", Some("2"), Rect::new(70.0, 100.0, 40.0, 40.0)),
    ];
    let ax = Arc::new(RecordingAx::new(buttons));
    let input = Arc::new(RecordingInput::new(ax.clone()));
    let session = Arc::new(Session::new(
        make_backends(ax.clone(), input.clone()),
        Arc::new(LocalGovernance::new(None)),
    ));
    session.set_mode_with_consent(Mode::Drive, true).await.unwrap();

    let batch = "press #1\ntype \"rm -rf /\"\npress #2\n";
    let rep = Brain::new(session.clone(), Arc::new(FakeProvider::scripted(vec![batch.into()])), 4)
        .with_verify_after_mutation(true)
        .with_settle_delay(Duration::ZERO)
        .run("test mid-batch deny")
        .await
        .unwrap();

    assert_eq!(rep.status, RunStatus::Denied);
    assert_eq!(*ax.presses.lock(), vec![1], "press #2 must NEVER execute after mid-batch Deny");
    assert!(input.events.lock().is_empty(), "denied type must never reach InputBackend");
    assert!(session.held_keys_snapshot().is_empty(), "no held modifier keys may leak on Deny");
}

#[tokio::test]
async fn adversarial_1c_submit_defers_remaining_batch_but_shift_return_continues() {
    let ax = Arc::new(RecordingAx::new(Vec::new()));
    let input = Arc::new(RecordingInput::new(ax.clone()));
    let session = Arc::new(Session::new(
        make_backends(ax.clone(), input.clone()),
        Arc::new(LocalGovernance::new(None)),
    ));
    session.set_mode_with_consent(Mode::Drive, true).await.unwrap();

    let turn1 = "click 100 100\ntype \"AI news\"\npress return\nclick 300 400\n";
    let rep = Brain::new(
        session.clone(),
        Arc::new(FakeProvider::scripted(vec![turn1.into(), "done \"results shown\"\n".into()])),
        4,
    )
    .with_verify_after_mutation(true)
    .with_settle_delay(Duration::ZERO)
    .run("search AI news")
    .await
    .unwrap();

    assert_eq!(rep.status, RunStatus::Completed);
    assert_eq!(rep.turns, 2);
    let evs = input.events.lock().clone();
    assert_eq!(
        evs,
        vec!["click:100,100", "type:len=7", "key:return"],
        "click 300 400 must be deferred until after re-observation"
    );

    // shift+return inserts a newline rather than submitting and MUST NOT prematurely end the turn.
    input.events.lock().clear();
    let shift_turn = "click 120 120\npress shift+return\nclick 140 140\n";
    let rep2 = Brain::new(
        session.clone(),
        Arc::new(FakeProvider::scripted(vec![shift_turn.into(), "done \"multiline\"\n".into()])),
        4,
    )
    .with_verify_after_mutation(true)
    .with_settle_delay(Duration::ZERO)
    .run("insert newline and click")
    .await
    .unwrap();

    assert_eq!(rep2.status, RunStatus::Completed);
    assert_eq!(rep2.turns, 2);
    let evs2 = input.events.lock().clone();
    assert_eq!(
        evs2,
        vec!["click:120,120", "key:shift+return", "click:140,140"],
        "shift+return must allow subsequent intra-app clicks in the same turn"
    );

    // cmd+shift+return and control+m are submit chords and MUST defer trailing clicks.
    input.events.lock().clear();
    let cmd_shift_turn = "click 150 150\npress cmd+shift+return\nclick 180 180\n";
    let rep3 = Brain::new(
        session.clone(),
        Arc::new(FakeProvider::scripted(vec![
            cmd_shift_turn.into(),
            "done \"submitted\"\n".into(),
        ])),
        4,
    )
    .with_verify_after_mutation(true)
    .with_settle_delay(Duration::ZERO)
    .run("submit with cmd+shift+return")
    .await
    .unwrap();
    assert_eq!((rep3.status, rep3.turns), (RunStatus::Completed, 2));
    assert_eq!(
        input.events.lock().clone(),
        vec!["click:150,150", "key:shift+command+return"],
        "cmd+shift+return must defer trailing click"
    );

    input.events.lock().clear();
    let ctrl_m_turn = "click 160 160\npress ctrl+m\nclick 190 190\n";
    let rep4 = Brain::new(
        session,
        Arc::new(FakeProvider::scripted(vec![ctrl_m_turn.into(), "done \"ctrl-m\"\n".into()])),
        4,
    )
    .with_verify_after_mutation(true)
    .with_settle_delay(Duration::ZERO)
    .run("submit with ctrl+m")
    .await
    .unwrap();
    assert_eq!((rep4.status, rep4.turns), (RunStatus::Completed, 2));
    assert_eq!(
        input.events.lock().clone(),
        vec!["click:160,160", "key:control+m"],
        "control+m must defer trailing click"
    );
}

#[tokio::test]
async fn adversarial_1d_batch_cap_pauses_at_max_mutating_per_turn() {
    let buttons: Vec<AxElement> = (1..=20u32)
        .map(|n| {
            mk_el(
                n,
                "AXButton",
                Some(&format!("B{n}")),
                Rect::new((n * 30) as f64, 100.0, 24.0, 24.0),
            )
        })
        .collect();
    let ax = Arc::new(RecordingAx::new(buttons));
    let input = Arc::new(RecordingInput::new(ax.clone()));
    let session = Arc::new(Session::new(
        make_backends(ax.clone(), input),
        Arc::new(LocalGovernance::new(None)),
    ));
    session.set_mode_with_consent(Mode::Drive, true).await.unwrap();

    let batch: String = (1..=20u32).map(|n| format!("press #{n}\n")).collect();
    let rep = Brain::new(
        session,
        Arc::new(FakeProvider::scripted(vec![batch, "done \"capped\"\n".into()])),
        4,
    )
    .with_verify_after_mutation(true)
    .with_settle_delay(Duration::ZERO)
    .run("press twenty buttons")
    .await
    .unwrap();

    assert_eq!(rep.status, RunStatus::Completed);
    assert_eq!(rep.turns, 2);
    let expected: Vec<u32> = (1..=(MAX_MUTATING_PER_TURN as u32)).collect();
    assert_eq!(*ax.presses.lock(), expected);
}

#[tokio::test]
async fn adversarial_1e_mid_batch_needs_confirm_short_circuits() {
    let buttons = vec![
        mk_el(1, "AXButton", Some("Draft"), Rect::new(20.0, 100.0, 80.0, 32.0)),
        mk_el(2, "AXButton", Some("Send"), Rect::new(460.0, 480.0, 80.0, 40.0)),
        mk_el(3, "AXButton", Some("Archive"), Rect::new(600.0, 100.0, 80.0, 32.0)),
    ];
    let ax = Arc::new(RecordingAx::new(buttons));
    let input = Arc::new(RecordingInput::new(ax.clone()));
    let session = Arc::new(Session::new(
        make_backends(ax.clone(), input.clone()),
        Arc::new(LocalGovernance::new(None)),
    ));
    session.set_mode_with_consent(Mode::Drive, true).await.unwrap();

    let batch = "press #1\npress #2\npress #3\n";
    let rep = Brain::new(session.clone(), Arc::new(FakeProvider::scripted(vec![batch.into()])), 4)
        .with_verify_after_mutation(true)
        .with_settle_delay(Duration::ZERO)
        .run("draft send archive")
        .await
        .unwrap();

    assert_eq!(rep.status, RunStatus::NeedsConfirm);
    assert!(rep.pending_confirm.is_some());
    assert_eq!(*ax.presses.lock(), vec![1], "press #3 must NEVER execute after NeedsConfirm");
    assert!(input.events.lock().is_empty(), "Send press must wait for explicit approval");

    // Raw coordinate click landing on the same "Send" button in Mode::Drive must also trigger
    // NeedsConfirm and short-circuit before press #3 (P1 regression guard).
    ax.presses.lock().clear();
    input.events.lock().clear();
    let click_batch = "press #1\nclick 500 500\npress #3\n";
    let rep_click =
        Brain::new(session, Arc::new(FakeProvider::scripted(vec![click_batch.into()])), 4)
            .with_verify_after_mutation(true)
            .with_settle_delay(Duration::ZERO)
            .run("draft click send archive")
            .await
            .unwrap();
    assert_eq!(rep_click.status, RunStatus::NeedsConfirm);
    assert!(rep_click.pending_confirm.is_some());
    assert_eq!(*ax.presses.lock(), vec![1], "press #3 must NEVER execute after Send click");
    assert!(input.events.lock().is_empty(), "raw click on Send must wait for approval");

    // 2x Retina screenshot mapping: click (1000, 1000) maps to global point (500, 500) on Send.
    struct RetinaCapture;
    impl CaptureBackend for RetinaCapture {
        fn displays(&self) -> Vec<DisplayGeometry> {
            vec![DisplayGeometry {
                id: 1,
                width_pt: 1280.0,
                height_pt: 800.0,
                scale: 2.0,
                origin: Point::new(0.0, 0.0),
            }]
        }
        fn grab(&self, _scope: CaptureScope) -> Result<Frame, String> {
            let jpeg = encode_rgb_jpeg(&vec![32u8; 64 * 40 * 3], 64, 40, 75)?;
            Ok(Frame {
                seq: 1,
                width: 2560,
                height: 1600,
                captured_at: Instant::now(),
                display: Some(self.displays()[0].clone()),
                changed: true,
                changed_rect: None,
                jpeg,
            })
        }
    }
    let ax_r = Arc::new(RecordingAx::new(vec![
        mk_el(1, "AXButton", Some("Draft"), Rect::new(20.0, 100.0, 80.0, 32.0)),
        mk_el(2, "AXButton", Some("Send"), Rect::new(460.0, 480.0, 80.0, 40.0)),
        mk_el(3, "AXButton", Some("Archive"), Rect::new(600.0, 100.0, 80.0, 32.0)),
    ]));
    let input_r = Arc::new(RecordingInput::new(ax_r.clone()));
    let mut b_r = make_backends(ax_r.clone(), input_r.clone());
    b_r.capture = Box::new(RetinaCapture);
    let session_r = Arc::new(Session::new(b_r, Arc::new(LocalGovernance::new(None))));
    session_r.set_mode_with_consent(Mode::Drive, true).await.unwrap();
    let rep_retina = Brain::new(
        session_r,
        Arc::new(FakeProvider::scripted(vec!["press #1\nclick 1000 1000\npress #3\n".into()])),
        4,
    )
    .with_verify_after_mutation(true)
    .with_settle_delay(Duration::ZERO)
    .run("retina draft click send archive")
    .await
    .unwrap();
    assert_eq!(rep_retina.status, RunStatus::NeedsConfirm);
    assert_eq!(*ax_r.presses.lock(), vec![1]);
    assert!(input_r.events.lock().is_empty());
}

#[test]
fn adversarial_2a_pointer_tolerance_and_double_esc() {
    let t0 = Instant::now();
    let esc = escape_keycode_for(Platform::Macos);

    // Assistive tolerance ignores micro-jitter (< 48px) and interrupts intentional moves (>= 48px).
    let assistive = InputArbiter::for_platform(PointerTolerance::Assistive, Platform::Macos);
    // MateDive's own synthetic events are always ignored regardless of movement or key.
    assert_eq!(
        assistive
            .handle(UserInputEvent::MouseMove { x: 200.0, y: 200.0, tag: EVENT_TAG, at: t0 }, true),
        InterruptAction::Ignore
    );
    assert_eq!(
        assistive.handle(UserInputEvent::KeyDown { keycode: esc, tag: EVENT_TAG, at: t0 }, true),
        InterruptAction::Ignore
    );
    // Sub-threshold jitter: distance = sqrt(4^2 + 5^2) ≈ 6.4px < 48px
    assert_eq!(
        assistive.handle(UserInputEvent::MouseMove { x: 100.0, y: 100.0, tag: 0, at: t0 }, true),
        InterruptAction::Ignore
    );
    assert_eq!(
        assistive.handle(
            UserInputEvent::MouseMove {
                x: 104.0,
                y: 105.0,
                tag: 0,
                at: t0 + Duration::from_millis(80)
            },
            true
        ),
        InterruptAction::Ignore
    );
    assert_eq!(
        assistive.handle(
            UserInputEvent::MouseMove {
                x: 106.0,
                y: 107.0,
                tag: 0,
                at: t0 + Duration::from_millis(160)
            },
            true
        ),
        InterruptAction::Ignore
    );
    // Super-threshold intentional move: >= 48px from first retained sample
    assert_eq!(
        assistive.handle(
            UserInputEvent::MouseMove {
                x: 165.0,
                y: 100.0,
                tag: 0,
                at: t0 + Duration::from_millis(240)
            },
            true
        ),
        InterruptAction::Interrupt
    );

    // Double-Esc within 1s trips KillAll even when idle.
    let arbiter = InputArbiter::for_platform(PointerTolerance::Standard, Platform::Macos);
    assert_eq!(
        arbiter.handle(UserInputEvent::KeyDown { keycode: esc, tag: 0, at: t0 }, true),
        InterruptAction::Interrupt
    );
    assert_eq!(
        arbiter.handle(
            UserInputEvent::KeyDown { keycode: esc, tag: 0, at: t0 + Duration::from_millis(300) },
            true
        ),
        InterruptAction::KillAll
    );
    assert!(arbiter.kill_switch.is_killed());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn adversarial_2b_concurrent_steering_and_double_esc_cleanup() {
    let pressed_one = Arc::new(Notify::new());
    let release_press = Arc::new(AtomicBool::new(false));
    let steered_events = Arc::new(AtomicUsize::new(0));

    let hook_notify = pressed_one.clone();
    let hook_release = release_press.clone();
    let hook = Arc::new(move |n: u32| {
        if n == 1 {
            hook_notify.notify_waiters();
            let deadline = Instant::now() + Duration::from_secs(2);
            while !hook_release.load(Ordering::SeqCst) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    });

    let buttons = vec![
        mk_el(1, "AXButton", Some("A"), Rect::new(20.0, 100.0, 40.0, 40.0)),
        mk_el(2, "AXButton", Some("B"), Rect::new(70.0, 100.0, 40.0, 40.0)),
    ];
    let ax = Arc::new(RecordingAx::with_hook(buttons, hook));
    let input = Arc::new(RecordingInput::new(ax.clone()));
    let session = Arc::new(Session::new(
        make_backends(ax.clone(), input.clone()),
        Arc::new(LocalGovernance::new(None)),
    ));
    session.set_mode_with_consent(Mode::Drive, true).await.unwrap();

    let ev_counter = steered_events.clone();
    let observer = Arc::new(move |ev: HarnessEvent| {
        if matches!(ev, HarnessEvent::Steered { .. }) {
            ev_counter.fetch_add(1, Ordering::SeqCst);
        }
    });

    let brain_session = session.clone();
    let run_handle = tokio::spawn(async move {
        Brain::new(
            brain_session,
            Arc::new(FakeProvider::scripted(vec![
                "press #1\npress #2\n".into(),
                "done \"steered\"\n".into(),
            ])),
            4,
        )
        .with_observer(observer)
        .with_verify_after_mutation(true)
        .with_settle_delay(Duration::ZERO)
        .run("test concurrent steer")
        .await
    });

    // Wait until press #1 is actively executing inside Turn 1.
    tokio::time::timeout(Duration::from_secs(2), pressed_one.notified())
        .await
        .expect("turn 1 should execute press #1");

    // Fire 8 concurrent steer directives from parallel tasks (simulating simultaneous text + voice).
    let mut tasks = Vec::new();
    for i in 0..8 {
        let s = session.clone();
        tasks.push(tokio::spawn(async move { s.steer(&format!("steer-{i}")) }));
    }
    for t in tasks {
        let count = t.await.unwrap().expect("steer while agent busy must succeed");
        assert!((1..=MAX_STEER_QUEUE).contains(&count));
    }
    assert_eq!(session.steering.len(), 8);

    // Let press #1 complete; Turn 1 MUST short-circuit on pending steering before press #2.
    release_press.store(true, Ordering::SeqCst);
    let rep = tokio::time::timeout(Duration::from_secs(3), run_handle)
        .await
        .expect("brain run must not deadlock under concurrent steering")
        .unwrap()
        .unwrap();

    assert_eq!(rep.status, RunStatus::Completed);
    assert_eq!(*ax.presses.lock(), vec![1], "press #2 must be cancelled by pending steer");
    assert!(steered_events.load(Ordering::SeqCst) >= 1, "Steered event must be emitted");
    assert!(session.steering.is_empty(), "steering queue must be drained/cleared after run");

    // Now verify Double-Esc while holding a modifier key stops mid-batch and releases everything.
    let pressed_one_esc = Arc::new(Notify::new());
    let release_esc = Arc::new(AtomicBool::new(false));
    let hook_notify2 = pressed_one_esc.clone();
    let hook_release2 = release_esc.clone();
    let ax2 = Arc::new(RecordingAx::with_hook(
        vec![
            mk_el(1, "AXButton", Some("A"), Rect::new(20.0, 100.0, 40.0, 40.0)),
            mk_el(2, "AXButton", Some("B"), Rect::new(70.0, 100.0, 40.0, 40.0)),
        ],
        Arc::new(move |n: u32| {
            if n == 1 {
                hook_notify2.notify_waiters();
                let deadline = Instant::now() + Duration::from_secs(2);
                while !hook_release2.load(Ordering::SeqCst) && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
        }),
    ));
    let input2 = Arc::new(RecordingInput::new(ax2.clone()));
    let session2 = Arc::new(Session::new(
        make_backends(ax2.clone(), input2.clone()),
        Arc::new(LocalGovernance::new(None)),
    ));
    session2.set_mode_with_consent(Mode::Drive, true).await.unwrap();

    let s2 = session2.clone();
    let run2 = tokio::spawn(async move {
        Brain::new(
            s2,
            Arc::new(FakeProvider::scripted(vec![
                "hold cmd\npress #1\npress #2\n".into(),
                "done \"never\"\n".into(),
            ])),
            4,
        )
        .with_settle_delay(Duration::ZERO)
        .run("test double esc cleanup")
        .await
    });

    tokio::time::timeout(Duration::from_secs(2), pressed_one_esc.notified())
        .await
        .expect("turn 1 should reach press #1 with cmd held");
    assert!(session2.held_keys_snapshot().iter().any(|k| k == "command"));
    let _ = session2.steer("queued before kill");

    let arbiter = InputArbiter::for_platform(PointerTolerance::Standard, Platform::Macos);
    let esc = escape_keycode_for(Platform::Macos);
    let t0 = Instant::now();
    assert_eq!(
        arbiter.handle(UserInputEvent::KeyDown { keycode: esc, tag: 0, at: t0 }, true),
        InterruptAction::Interrupt
    );
    assert_eq!(
        arbiter.handle(
            UserInputEvent::KeyDown { keycode: esc, tag: 0, at: t0 + Duration::from_millis(120) },
            true
        ),
        InterruptAction::KillAll
    );
    session2.emergency_stop_sync("Esc pressed twice");
    release_esc.store(true, Ordering::SeqCst);

    let rep2 = tokio::time::timeout(Duration::from_secs(3), run2)
        .await
        .expect("brain run must exit promptly after double-Esc")
        .unwrap()
        .unwrap();

    assert_eq!(rep2.status, RunStatus::Stopped);
    assert_eq!(*ax2.presses.lock(), vec![1], "press #2 must NEVER execute after double-Esc");
    assert!(session2.held_keys_snapshot().is_empty(), "held cmd key must be released immediately");
    assert!(session2.steering.is_empty(), "steering queue must be cleared on double-Esc exit");
    assert!(input2.release_calls.load(Ordering::SeqCst) >= 1);
}
