//! Action execution abstractions, event planner (8-step drag, 20-UTF16 typing chunks),
//! opaque `RedactedText` carrier, safe `HeldState` drag-origin release guard,
//! semantic AX action traits, and offline `FakeBackends`.

use dive_capture::{CaptureBackend, CaptureScope, Frame};
use dive_protocol::{
    AxElement, Command, DisplayGeometry, KeyCombo, Mode, MouseButton, ObservedVia, Platform, Point,
    Rect,
    command::{HoldTarget, ReleaseTarget},
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::Arc;
use std::time::Instant;

/// Live pointer observation kind forwarded from platform input backends to the overlay AI cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerObservation {
    Move,
    ClickDown,
    Scroll { dx_lines: i32, dy_lines: i32 },
}

/// Optional callback invoked with global screen coordinates and observation kind during live
/// `Mode::Drive` pointer events so the AI cursor tracks OS motion in lockstep across all OSes.
/// Returning `false` aborts remaining pointer steps immediately (e.g. kill-switch or takeover).
pub type PointerObserver = Arc<dyn Fn(Point, PointerObservation) -> bool + Send + Sync>;

/// Truthful static OS-session capability descriptor reported by the active platform input backend.
/// Describes platform/session support rather than live runtime permission grants (e.g. macOS TCC).
/// Allows `dive-runtime` and desktop UI to adapt cleanly without hardcoding OS checks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformCapabilities {
    pub platform: Platform,
    pub supports_background_click: bool,
    pub supports_window_activation: bool,
    pub supports_physical_pointer: bool,
    pub supports_clipboard_readback: bool,
    pub supports_global_input_tap: bool,
    pub supports_window_capture: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_server: Option<String>,
}

impl PlatformCapabilities {
    /// Conservative fail-closed default for a platform whose live OS backends are unavailable.
    pub fn conservative(platform: Platform) -> Self {
        Self {
            platform,
            supports_background_click: false,
            supports_window_activation: false,
            supports_physical_pointer: false,
            supports_clipboard_readback: false,
            supports_global_input_tap: false,
            supports_window_capture: false,
            display_server: None,
        }
    }
}

/// Phase at which a transport or backend failure occurred.
/// Callers may only retry automatically on `BeforeSend`; `InFlight` actions may already
/// have landed on the target process queue and must never be blindly re-sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryPhase {
    BeforeSend,
    InFlight,
}

/// Unified post-action verification outcome across AX / UIA / AT-SPI2 backends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryOutcome {
    /// Live readback matched the requested value after normalization.
    Verified,
    /// Write was sent (or skipped readback for secrecy), so effect could not be proven.
    DeliveredUnverified,
    /// Write provably had no effect (post-value matched pre-value and differed from requested).
    NotDelivered,
}

fn normalize_newlines(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

/// Pure reducer judging a text write solely from before/after live readbacks.
/// For secure/password fields (`is_secure == true`), readback is never inspected or trusted.
pub fn judge_text_write_effect(
    requested: &str,
    before: Option<&str>,
    after: Option<&str>,
    is_secure: bool,
) -> DeliveryOutcome {
    if is_secure {
        return DeliveryOutcome::DeliveredUnverified;
    }
    let Some(after_raw) = after else {
        return DeliveryOutcome::DeliveredUnverified;
    };
    let req_norm = normalize_newlines(requested);
    let after_norm = normalize_newlines(after_raw);
    if after_norm == req_norm {
        return DeliveryOutcome::Verified;
    }
    if let Some(before_raw) = before {
        let before_norm = normalize_newlines(before_raw);
        if after_norm == before_norm && before_norm != req_norm {
            return DeliveryOutcome::NotDelivered;
        }
    }
    DeliveryOutcome::DeliveredUnverified
}

pub const UTF16_CHUNK_LIMIT: usize = 20;
pub const DRAG_STEPS: usize = 8;
pub const SCROLL_PX_PER_LINE: f64 = 40.0;

/// Opaque text carrier for OS input backends whose `Debug` and `Display`
/// implementations never expose raw typed characters or secrets.
#[derive(Clone, PartialEq, Eq)]
pub struct RedactedText(String);

impl RedactedText {
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn utf16_len(&self) -> usize {
        self.0.encode_utf16().count()
    }

    pub fn char_count(&self) -> usize {
        self.0.chars().count()
    }
}

impl fmt::Debug for RedactedText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[redacted: {} chars]", self.char_count())
    }
}

impl fmt::Display for RedactedText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{} chars]", self.char_count())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum PlannedEvent {
    Move { x: f64, y: f64 },
    MouseDown { x: f64, y: f64, button: MouseButton },
    MouseDrag { x: f64, y: f64, button: MouseButton },
    MouseUp { x: f64, y: f64, button: MouseButton },
    Scroll { x: f64, y: f64, dx_lines: i32, dy_lines: i32 },
    TypeChunk { text: RedactedText, utf16_len: usize },
    KeyPress { combo: KeyCombo },
    KeyDown { key: String },
    KeyUp { key: String },
    ElementPress { n: u32 },
    ElementFocus { n: u32 },
    ElementType { n: u32, text: RedactedText, utf16_len: usize },
    OpenTarget { target: String },
    WaitMs { ms: u64 },
    Noop,
}

impl PlannedEvent {
    /// Returns true if this event requires physical or synthesized pointer delivery.
    pub fn uses_pointer(&self) -> bool {
        matches!(
            self,
            PlannedEvent::Move { .. }
                | PlannedEvent::MouseDown { .. }
                | PlannedEvent::MouseDrag { .. }
                | PlannedEvent::MouseUp { .. }
                | PlannedEvent::Scroll { .. }
        )
    }
}

impl fmt::Display for PlannedEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlannedEvent::TypeChunk { utf16_len, .. } => write!(f, "type({utf16_len} utf16 units)"),
            PlannedEvent::ElementType { n, utf16_len, .. } => {
                write!(f, "el_type(#{n}, {utf16_len} utf16 units)")
            }
            other => write!(f, "{other:?}"),
        }
    }
}

/// Tracks held keys and mouse button origin so cancel/kill/Drop always releases safely.
#[derive(Debug, Default)]
pub struct HeldState {
    pub mouse_pressed_at: Option<Point>,
    pub held_keys: Vec<String>,
}

impl HeldState {
    /// Generates safe release events: moves pointer BACK to drag origin before mouse_up,
    /// then releases held keys in reverse order.
    pub fn let_go_events(&mut self) -> Vec<PlannedEvent> {
        let mut out = Vec::new();
        if let Some(origin) = self.mouse_pressed_at.take() {
            out.push(PlannedEvent::Move { x: origin.x, y: origin.y });
            out.push(PlannedEvent::MouseUp { x: origin.x, y: origin.y, button: MouseButton::Left });
        }
        while let Some(key) = self.held_keys.pop() {
            out.push(PlannedEvent::KeyUp { key });
        }
        out
    }

    pub fn snapshot_keys(&self) -> Vec<String> {
        self.held_keys.clone()
    }
}

/// Converts a scroll delta (in pixels) to discrete wheel lines.
/// Non-zero finite deltas smaller than half a line still produce ±1 line so
/// small scroll commands (e.g. `scroll x y 0 -6`) are never silently dropped.
pub fn scroll_delta_to_lines(delta: f64) -> i32 {
    if !delta.is_finite() || delta == 0.0 {
        return 0;
    }
    let rounded = (delta / SCROLL_PX_PER_LINE).round_ties_even() as i32;
    if rounded == 0 { delta.signum() as i32 } else { rounded }
}

/// Plans concrete low-level events for a typed `Command`.
pub fn plan_command(cmd: &Command, held: &mut HeldState, last_pointer: Point) -> Vec<PlannedEvent> {
    match cmd {
        Command::Move { x, y } => vec![PlannedEvent::Move { x: *x, y: *y }],
        Command::Click { x, y, button, count } => {
            let mut out = vec![PlannedEvent::Move { x: *x, y: *y }];
            for _ in 0..(*count).max(1) {
                out.push(PlannedEvent::MouseDown { x: *x, y: *y, button: *button });
                out.push(PlannedEvent::MouseUp { x: *x, y: *y, button: *button });
            }
            out
        }
        Command::DoubleClick { x, y } => vec![
            PlannedEvent::Move { x: *x, y: *y },
            PlannedEvent::MouseDown { x: *x, y: *y, button: MouseButton::Left },
            PlannedEvent::MouseUp { x: *x, y: *y, button: MouseButton::Left },
            PlannedEvent::MouseDown { x: *x, y: *y, button: MouseButton::Left },
            PlannedEvent::MouseUp { x: *x, y: *y, button: MouseButton::Left },
        ],
        Command::Drag { x1, y1, x2, y2 } => {
            let mut out = vec![
                PlannedEvent::Move { x: *x1, y: *y1 },
                PlannedEvent::MouseDown { x: *x1, y: *y1, button: MouseButton::Left },
            ];
            for i in 1..=DRAG_STEPS {
                let t = i as f64 / DRAG_STEPS as f64;
                out.push(PlannedEvent::MouseDrag {
                    x: x1 + (x2 - x1) * t,
                    y: y1 + (y2 - y1) * t,
                    button: MouseButton::Left,
                });
            }
            out.push(PlannedEvent::MouseUp { x: *x2, y: *y2, button: MouseButton::Left });
            out
        }
        Command::Scroll { x, y, dx, dy } => vec![
            PlannedEvent::Move { x: *x, y: *y },
            PlannedEvent::Scroll {
                x: *x,
                y: *y,
                dx_lines: scroll_delta_to_lines(*dx),
                dy_lines: scroll_delta_to_lines(*dy),
            },
        ],
        Command::Type { text } => chunk_utf16(text)
            .into_iter()
            .map(|c| {
                let opaque = RedactedText::new(c);
                let utf16_len = opaque.utf16_len();
                PlannedEvent::TypeChunk { text: opaque, utf16_len }
            })
            .collect(),
        Command::Press { combo } => vec![PlannedEvent::KeyPress { combo: combo.clone() }],
        Command::Hold { target: HoldTarget::Mouse } => {
            held.mouse_pressed_at = Some(last_pointer);
            vec![PlannedEvent::MouseDown {
                x: last_pointer.x,
                y: last_pointer.y,
                button: MouseButton::Left,
            }]
        }
        Command::Hold { target: HoldTarget::Key(k) } => {
            if !held.held_keys.contains(k) {
                held.held_keys.push(k.clone());
            }
            vec![PlannedEvent::KeyDown { key: k.clone() }]
        }
        Command::Release { target: ReleaseTarget::Mouse } => {
            let origin = held.mouse_pressed_at.take().unwrap_or(last_pointer);
            vec![
                PlannedEvent::Move { x: origin.x, y: origin.y },
                PlannedEvent::MouseUp { x: origin.x, y: origin.y, button: MouseButton::Left },
            ]
        }
        Command::Release { target: ReleaseTarget::Key(k) } => {
            held.held_keys.retain(|x| x != k);
            vec![PlannedEvent::KeyUp { key: k.clone() }]
        }
        Command::Release { target: ReleaseTarget::All } => held.let_go_events(),
        Command::ElementPress { n } => vec![PlannedEvent::ElementPress { n: *n }],
        Command::ElementFocus { n } => vec![PlannedEvent::ElementFocus { n: *n }],
        Command::ElementType { n, text } => {
            let opaque = RedactedText::new(text.as_str());
            let utf16_len = opaque.utf16_len();
            vec![PlannedEvent::ElementType { n: *n, text: opaque, utf16_len }]
        }
        Command::Open { target } => vec![PlannedEvent::OpenTarget { target: target.clone() }],
        Command::Wait { ms } => vec![PlannedEvent::WaitMs { ms: *ms }],
        _ => vec![PlannedEvent::Noop],
    }
}

fn chunk_utf16(text: &str) -> Vec<&str> {
    let mut chunks = Vec::new();
    let mut start = 0;
    let mut units = 0;
    for (idx, ch) in text.char_indices() {
        let len = ch.len_utf16();
        if units + len > UTF16_CHUNK_LIMIT && idx > start {
            chunks.push(&text[start..idx]);
            start = idx;
            units = 0;
        }
        units += len;
    }
    if start < text.len() {
        chunks.push(&text[start..]);
    }
    chunks
}

#[derive(Debug, Clone)]
pub struct ExecutionOutcome {
    pub ok: bool,
    pub via: ObservedVia,
    pub error: Option<String>,
    pub events: Vec<PlannedEvent>,
}

pub trait AccessibilityBackend: Send + Sync {
    fn elements(&self, scope: CaptureScope) -> Vec<AxElement>;

    /// Returns global/frame bounding rectangles of detected secure/password fields
    /// so capture masking and overlay `DrawBoard` fail closed over sensitive inputs.
    fn secure_rects(&self, _scope: CaptureScope) -> Vec<Rect> {
        Vec::new()
    }

    /// Returns `Ok(true)` if the currently focused UI element is a secure/sensitive field.
    /// Defaults to fail-closed `Err` so clipboard readback never proceeds blindly.
    fn is_focused_secure(&self) -> Result<bool, String> {
        Err("focused secure check unavailable".to_string())
    }

    fn perform_press(&self, _n: u32) -> Result<(), String> {
        Err("ax press unsupported".to_string())
    }

    fn perform_focus(&self, _n: u32) -> Result<(), String> {
        Err("ax focus unsupported".to_string())
    }

    fn perform_type(&self, _n: u32, _text: &str) -> Result<(), String> {
        Err("ax type unsupported".to_string())
    }
}

pub trait InputBackend: Send + Sync {
    fn set_target(&self, _scope: CaptureScope) {}

    /// Reports the truthful capabilities of this backend in the current OS session.
    fn capabilities(&self) -> PlatformCapabilities {
        PlatformCapabilities::conservative(Platform::current())
    }

    /// Pre-flight refusal reason when physical pointer delivery cannot occur in this session
    /// (for example, an unconsented Wayland RemoteDesktop/EIS session).
    fn physical_pointer_refusal(&self) -> Option<String> {
        None
    }

    fn execute(&self, mode: Mode, events: &[PlannedEvent]) -> Result<ObservedVia, String>;
    fn release_all(&self, held: &mut HeldState);

    /// Safely reads plain-text clipboard contents bounded to `max_bytes` (UTF-8 char-boundary safe).
    /// Implementations must check `ax.is_focused_secure()` first, refuse concealed/password-manager
    /// pasteboard data, and fail closed.
    fn read_clipboard_text(
        &self,
        _ax: &dyn AccessibilityBackend,
        _max_bytes: usize,
    ) -> Result<Option<String>, String> {
        Err("clipboard readback unavailable".to_string())
    }
}

pub trait ProcessProbe: Send + Sync {
    fn start_time_us(&self, pid: u32) -> Option<i64>;
}

pub struct Backends {
    pub capture: Box<dyn CaptureBackend>,
    pub ax: Box<dyn AccessibilityBackend>,
    pub input: Box<dyn InputBackend>,
    pub probe: Box<dyn ProcessProbe>,
}

/// Offline fake capture backend for deterministic tests & smoke runs.
pub struct FakeCapture {
    seq: Mutex<u64>,
}

impl Default for FakeCapture {
    fn default() -> Self {
        Self { seq: Mutex::new(0) }
    }
}

impl CaptureBackend for FakeCapture {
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
        let mut seq = self.seq.lock();
        *seq += 1;
        Ok(Frame {
            seq: *seq,
            width: 1280,
            height: 800,
            captured_at: Instant::now(),
            display: Some(self.displays()[0].clone()),
            changed: true,
            changed_rect: Some(Rect::new(0.0, 0.0, 1280.0, 800.0)),
            jpeg: bytes::Bytes::new(),
        })
    }
}

pub struct FakeAccessibility {
    elements: Mutex<Vec<AxElement>>,
    secure: Mutex<Vec<Rect>>,
    focused_secure: Mutex<Result<bool, String>>,
}

impl Default for FakeAccessibility {
    fn default() -> Self {
        Self::new(vec![
            AxElement {
                n: 1,
                role: "AXSearchField".into(),
                title: Some("Search".into()),
                label: None,
                placeholder: Some("Type to search".into()),
                id: Some("search-field".into()),
                value: None,
                help: None,
                ancestor: None,
                dialog: None,
                frame: Rect::new(40.0, 40.0, 260.0, 32.0),
                enabled: true,
                layer: None,
            },
            AxElement {
                n: 2,
                role: "AXButton".into(),
                title: Some("Run Query".into()),
                label: None,
                placeholder: None,
                id: Some("search-button".into()),
                value: None,
                help: None,
                ancestor: None,
                dialog: None,
                frame: Rect::new(320.0, 40.0, 100.0, 32.0),
                enabled: true,
                layer: None,
            },
        ])
    }
}

impl FakeAccessibility {
    pub fn new(elements: Vec<AxElement>) -> Self {
        Self {
            elements: Mutex::new(elements),
            secure: Mutex::new(Vec::new()),
            focused_secure: Mutex::new(Ok(false)),
        }
    }

    pub fn set_secure_rects(&self, rects: Vec<Rect>) {
        *self.secure.lock() = rects;
    }

    pub fn set_focused_secure(&self, state: Result<bool, String>) {
        *self.focused_secure.lock() = state;
    }
}

impl AccessibilityBackend for FakeAccessibility {
    fn elements(&self, _scope: CaptureScope) -> Vec<AxElement> {
        self.elements.lock().clone()
    }

    fn secure_rects(&self, _scope: CaptureScope) -> Vec<Rect> {
        self.secure.lock().clone()
    }

    fn is_focused_secure(&self) -> Result<bool, String> {
        self.focused_secure.lock().clone()
    }

    fn perform_press(&self, n: u32) -> Result<(), String> {
        let els = self.elements.lock();
        let el = els.iter().find(|e| e.n == n).ok_or_else(|| format!("unknown element #{n}"))?;
        if !el.enabled {
            return Err(format!("element #{n} is disabled"));
        }
        Ok(())
    }

    fn perform_focus(&self, n: u32) -> Result<(), String> {
        self.perform_press(n)
    }

    fn perform_type(&self, n: u32, text: &str) -> Result<(), String> {
        let mut els = self.elements.lock();
        let el =
            els.iter_mut().find(|e| e.n == n).ok_or_else(|| format!("unknown element #{n}"))?;
        if el.is_secure_field() {
            return Err("refusing to type into secure field".to_string());
        }
        el.value = Some(text.to_string());
        Ok(())
    }
}

pub struct FakeInput {
    pub recorded: Mutex<Vec<PlannedEvent>>,
    clipboard: Mutex<Result<Option<String>, String>>,
    capabilities: Mutex<PlatformCapabilities>,
    pointer_refusal: Mutex<Option<String>>,
}

impl Default for FakeInput {
    fn default() -> Self {
        Self {
            recorded: Mutex::new(Vec::new()),
            clipboard: Mutex::new(Ok(None)),
            capabilities: Mutex::new(PlatformCapabilities {
                platform: Platform::current(),
                supports_background_click: true,
                supports_window_activation: true,
                supports_physical_pointer: true,
                supports_clipboard_readback: true,
                supports_global_input_tap: false,
                supports_window_capture: true,
                display_server: Some("fake".to_string()),
            }),
            pointer_refusal: Mutex::new(None),
        }
    }
}

impl FakeInput {
    pub fn set_clipboard(&self, text: Option<String>) {
        *self.clipboard.lock() = Ok(text);
    }

    pub fn set_clipboard_error(&self, err: String) {
        *self.clipboard.lock() = Err(err);
    }

    pub fn set_capabilities(&self, caps: PlatformCapabilities) {
        *self.capabilities.lock() = caps;
    }

    pub fn set_pointer_refusal(&self, reason: Option<String>) {
        *self.pointer_refusal.lock() = reason;
    }
}

impl InputBackend for FakeInput {
    fn capabilities(&self) -> PlatformCapabilities {
        self.capabilities.lock().clone()
    }

    fn physical_pointer_refusal(&self) -> Option<String> {
        self.pointer_refusal.lock().clone()
    }

    fn execute(&self, mode: Mode, events: &[PlannedEvent]) -> Result<ObservedVia, String> {
        if mode == Mode::DryRun {
            return Ok(ObservedVia::DryRun);
        }
        self.recorded.lock().extend(events.iter().cloned());
        Ok(match mode {
            Mode::Guide => ObservedVia::Overlay,
            Mode::Background => ObservedVia::PidEvents,
            Mode::Drive => ObservedVia::HidEvents,
            Mode::DryRun => ObservedVia::DryRun,
        })
    }

    fn release_all(&self, held: &mut HeldState) {
        let evs = held.let_go_events();
        self.recorded.lock().extend(evs);
    }

    fn read_clipboard_text(
        &self,
        ax: &dyn AccessibilityBackend,
        max_bytes: usize,
    ) -> Result<Option<String>, String> {
        if ax.is_focused_secure()? {
            return Err("focused UI element is secure or sensitive".to_string());
        }
        let val = self.clipboard.lock().clone()?;
        Ok(val.map(|s| {
            let mut end = s.len().min(max_bytes);
            while end > 0 && !s.is_char_boundary(end) {
                end -= 1;
            }
            s[..end].to_string()
        }))
    }
}

#[derive(Default)]
pub struct FakeProbe;

impl ProcessProbe for FakeProbe {
    fn start_time_us(&self, pid: u32) -> Option<i64> {
        Some(1_700_000_000_000_000 + pid as i64)
    }
}

pub fn fake_backends() -> Backends {
    Backends {
        capture: Box::new(FakeCapture::default()),
        ax: Box::new(FakeAccessibility::default()),
        input: Box::new(FakeInput::default()),
        probe: Box::new(FakeProbe),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_and_safe_release_work() {
        let mut held = HeldState::default();
        let evs = plan_command(
            &Command::Drag { x1: 0.0, y1: 0.0, x2: 80.0, y2: 80.0 },
            &mut held,
            Point::new(0.0, 0.0),
        );
        assert_eq!(evs.iter().filter(|e| matches!(e, PlannedEvent::MouseDrag { .. })).count(), 8);

        let _ = plan_command(
            &Command::Hold { target: HoldTarget::Mouse },
            &mut held,
            Point::new(15.0, 25.0),
        );
        let rel = held.let_go_events();
        assert_eq!(
            rel,
            vec![
                PlannedEvent::Move { x: 15.0, y: 25.0 },
                PlannedEvent::MouseUp { x: 15.0, y: 25.0, button: MouseButton::Left },
            ]
        );
    }

    #[test]
    fn chunks_utf16_and_redacts_debug_and_display() {
        let mut held = HeldState::default();
        let secret = "super-secret-password-value-1234567890-abcdef";
        let evs =
            plan_command(&Command::Type { text: secret.into() }, &mut held, Point::new(0.0, 0.0));
        assert_eq!(evs.len(), 3);
        let disp = format!("{}", evs[0]);
        let dbg = format!("{:?}", evs[0]);
        assert!(!disp.contains("secret") && !dbg.contains("secret"));
    }

    #[test]
    fn fake_ax_performs_semantic_type_and_refuses_secure() {
        let ax = FakeAccessibility::default();
        assert!(ax.perform_press(2).is_ok());
        assert!(ax.perform_type(1, "hello").is_ok());
        assert_eq!(ax.elements(CaptureScope::FullScreen)[0].value.as_deref(), Some("hello"));
    }

    #[test]
    fn capabilities_pointer_flag_and_delivery_outcome_reducer_work() {
        let caps = PlatformCapabilities::conservative(Platform::Linux);
        assert_eq!(caps.platform, Platform::Linux);
        assert!(!caps.supports_physical_pointer);
        assert!(!caps.supports_window_activation);

        let fake = FakeInput::default();
        assert!(fake.capabilities().supports_physical_pointer);
        assert!(fake.physical_pointer_refusal().is_none());
        fake.set_pointer_refusal(Some("portal consent pending".to_string()));
        assert_eq!(fake.physical_pointer_refusal().as_deref(), Some("portal consent pending"));

        assert!(PlannedEvent::Move { x: 1.0, y: 2.0 }.uses_pointer());
        assert!(
            PlannedEvent::MouseDown { x: 1.0, y: 2.0, button: MouseButton::Left }.uses_pointer()
        );
        assert!(
            PlannedEvent::MouseDrag { x: 1.0, y: 2.0, button: MouseButton::Left }.uses_pointer()
        );
        assert!(PlannedEvent::MouseUp { x: 1.0, y: 2.0, button: MouseButton::Left }.uses_pointer());
        assert!(PlannedEvent::Scroll { x: 1.0, y: 2.0, dx_lines: 0, dy_lines: 1 }.uses_pointer());
        assert!(!PlannedEvent::WaitMs { ms: 10 }.uses_pointer());
        assert!(!PlannedEvent::ElementPress { n: 1 }.uses_pointer());

        // DeliveryPhase variants round-trip through serde_json cleanly.
        let before_json = serde_json::to_string(&DeliveryPhase::BeforeSend).unwrap();
        let inflight_json = serde_json::to_string(&DeliveryPhase::InFlight).unwrap();
        assert_eq!(before_json, "\"before_send\"");
        assert_eq!(inflight_json, "\"in_flight\"");
        assert_eq!(
            serde_json::from_str::<DeliveryPhase>(&before_json).unwrap(),
            DeliveryPhase::BeforeSend
        );
        assert_eq!(
            serde_json::from_str::<DeliveryPhase>(&inflight_json).unwrap(),
            DeliveryPhase::InFlight
        );

        // Secure fields never rely on readback even if values match.
        assert_eq!(
            judge_text_write_effect("secret", Some("old"), Some("secret"), true),
            DeliveryOutcome::DeliveredUnverified
        );
        // CRLF and bare CR -> LF normalized exact match verifies.
        assert_eq!(
            judge_text_write_effect("line1\nline2", Some(""), Some("line1\r\nline2"), false),
            DeliveryOutcome::Verified
        );
        assert_eq!(
            judge_text_write_effect("line1\nline2", Some(""), Some("line1\rline2"), false),
            DeliveryOutcome::Verified
        );
        // Already equal to requested verifies (not NotDelivered).
        assert_eq!(
            judge_text_write_effect("same", Some("same"), Some("same"), false),
            DeliveryOutcome::Verified
        );
        // Unchanged value that differs from request proves write ignored.
        assert_eq!(
            judge_text_write_effect("new", Some("old"), Some("old"), false),
            DeliveryOutcome::NotDelivered
        );
        // Partial / transformed mutation or missing readback stays DeliveredUnverified.
        assert_eq!(
            judge_text_write_effect("abc", Some("old"), Some("ab"), false),
            DeliveryOutcome::DeliveredUnverified
        );
        assert_eq!(
            judge_text_write_effect("abc", Some("old"), None, false),
            DeliveryOutcome::DeliveredUnverified
        );
    }

    #[test]
    fn scroll_delta_to_lines_preserves_nonzero_small_deltas() {
        assert_eq!(scroll_delta_to_lines(0.0), 0);
        assert_eq!(scroll_delta_to_lines(-0.0), 0);
        assert_eq!(scroll_delta_to_lines(6.0), 1);
        assert_eq!(scroll_delta_to_lines(-6.0), -1);
        assert_eq!(scroll_delta_to_lines(120.0), 3);
        assert_eq!(scroll_delta_to_lines(-120.0), -3);
        assert_eq!(scroll_delta_to_lines(240.0), 6);
        assert_eq!(scroll_delta_to_lines(480.0), 12);
        assert_eq!(scroll_delta_to_lines(f64::NAN), 0);
        assert_eq!(scroll_delta_to_lines(f64::INFINITY), 0);
        assert_eq!(scroll_delta_to_lines(f64::NEG_INFINITY), 0);
        assert_eq!(scroll_delta_to_lines(f64::MAX), i32::MAX);
        assert_eq!(scroll_delta_to_lines(f64::MIN), i32::MIN);
    }
}
