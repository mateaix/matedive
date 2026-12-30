use crate::ax::MacAccessibility;
use crate::permissions::check_permissions;
use crate::process::MacProcessProbe;
use crate::windows::{list_onscreen_windows, occluding_owner_at_point, window_id_at_point};
use dive_action::{
    AccessibilityBackend, HeldState, InputBackend, PlannedEvent, PlatformCapabilities, ProcessProbe,
};
use dive_capture::{CaptureScope, TargetBinding};
#[cfg(any(target_os = "macos", test))]
use dive_protocol::MouseButton;
use dive_protocol::Point;
use dive_protocol::{Mode, ObservedVia, Platform};
use dive_safety::EVENT_TAG;
use parking_lot::Mutex;
use std::sync::Arc;

/// Live HID pointer observation kind forwarded from `MacInput` to the overlay AI cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerObservation {
    Move,
    ClickDown,
    Scroll { dx_lines: i32, dy_lines: i32 },
}

/// Optional callback invoked with global Quartz logical coordinates and observation kind
/// during live `Mode::Drive` HID pointer events so the AI cursor tracks OS motion in lockstep.
/// Returning `false` aborts any remaining `Move` glide steps immediately (e.g. kill-switch or takeover).
pub type PointerObserver = Arc<dyn Fn(Point, PointerObservation) -> bool + Send + Sync>;

/// Optional abort predicate polled during typing, dragging, and `WaitMs` delays
/// so kill-switch or user takeover aborts long-running input batches promptly.
pub type AbortCheck = Arc<dyn Fn() -> bool + Send + Sync>;

/// Segment produced when splitting macOS typed text so `\n`/`\r`/`\t` are posted
/// as real virtual key events instead of ignored Unicode control characters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeSegment<'a> {
    Text(&'a str),
    Return,
    Tab,
}

/// Splits `run` into UTF-8 slices whose UTF-16 encoded length never exceeds `limit` units,
/// preserving surrogate pairs (e.g. emoji) intact.
fn chunk_utf16_safe(run: &str, limit: usize) -> Vec<&str> {
    let cap = limit.max(2);
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut units = 0usize;
    for (idx, ch) in run.char_indices() {
        let len = ch.len_utf16();
        if units > 0 && units + len > cap {
            out.push(&run[start..idx]);
            start = idx;
            units = 0;
        }
        units += len;
    }
    if start < run.len() {
        out.push(&run[start..]);
    }
    out
}

/// Splits `text` into text runs, `Return` (`\n`, `\r`, or `\r\n`), and `Tab` (`\t`).
pub fn split_macos_type_segments(text: &str) -> Vec<TypeSegment<'_>> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\r' => {
                if i > start {
                    out.push(TypeSegment::Text(&text[start..i]));
                }
                out.push(TypeSegment::Return);
                i += if i + 1 < bytes.len() && bytes[i + 1] == b'\n' { 2 } else { 1 };
                start = i;
            }
            b'\n' => {
                if i > start {
                    out.push(TypeSegment::Text(&text[start..i]));
                }
                out.push(TypeSegment::Return);
                i += 1;
                start = i;
            }
            b'\t' => {
                if i > start {
                    out.push(TypeSegment::Text(&text[start..i]));
                }
                out.push(TypeSegment::Tab);
                i += 1;
                start = i;
            }
            _ => i += 1,
        }
    }
    if start < text.len() {
        out.push(TypeSegment::Text(&text[start..]));
    }
    out
}

/// Native macOS input executor supporting:
/// - `DryRun` (no OS calls)
/// - `Guide` (no OS input calls)
/// - `Background` (AX-first + `CGEventPostToPid` with fields 91 & 92, fails closed if window missing)
/// - `Drive` (HID posting with non-zero-layer occlusion check, frontmost check for keys, and 20-UTF16 chunking)
pub struct MacInput {
    ax: Arc<MacAccessibility>,
    target: Mutex<CaptureScope>,
    last_mouse_down_mode: Mutex<Option<(Mode, Option<TargetBinding>)>>,
    pointer_observer: Option<PointerObserver>,
    should_abort: Option<AbortCheck>,
}

impl MacInput {
    pub fn new(ax: Arc<MacAccessibility>) -> Self {
        Self {
            ax,
            target: Mutex::new(CaptureScope::FullScreen),
            last_mouse_down_mode: Mutex::new(None),
            pointer_observer: None,
            should_abort: None,
        }
    }

    pub fn with_pointer_observer(mut self, observer: PointerObserver) -> Self {
        self.pointer_observer = Some(observer);
        self
    }

    pub fn with_abort(mut self, abort: AbortCheck) -> Self {
        self.should_abort = Some(abort);
        self
    }
}

impl InputBackend for MacInput {
    fn set_target(&self, scope: CaptureScope) {
        *self.target.lock() = scope;
    }

    fn capabilities(&self) -> PlatformCapabilities {
        let is_macos = cfg!(target_os = "macos");
        PlatformCapabilities {
            platform: Platform::Macos,
            supports_background_click: is_macos,
            // No NSRunningApplication/window-activation implementation exists yet on macOS.
            supports_window_activation: false,
            supports_physical_pointer: is_macos,
            supports_clipboard_readback: is_macos,
            supports_global_input_tap: is_macos,
            supports_window_capture: is_macos,
            display_server: if is_macos { Some("quartz".to_string()) } else { None },
        }
    }

    fn execute(&self, mode: Mode, events: &[PlannedEvent]) -> Result<ObservedVia, String> {
        match mode {
            Mode::DryRun => return Ok(ObservedVia::DryRun),
            Mode::Guide => return Ok(ObservedVia::Overlay),
            Mode::Background | Mode::Drive => {}
        }
        let scope = *self.target.lock();

        if crate::window::is_screen_locked() {
            return Err("screen is locked; refusing input".to_string());
        }

        if let CaptureScope::Private(binding) = scope {
            let live = MacProcessProbe.start_time_us(binding.pid);
            if live != Some(binding.start_time_us) {
                return Err("target process exited or PID was reused".to_string());
            }
        }

        let needs_cg_events = events.iter().any(|ev| {
            !matches!(
                ev,
                PlannedEvent::OpenTarget { .. } | PlannedEvent::WaitMs { .. } | PlannedEvent::Noop
            )
        });
        if needs_cg_events && !check_permissions().post_events {
            return Err("accessibility / post-event permission required".to_string());
        }

        #[cfg(target_os = "macos")]
        {
            use objc2_core_graphics::{CGEventFlags, CGEventSource, CGEventSourceStateID};
            let shared_src = CGEventSource::new(CGEventSourceStateID::Private)
                .ok_or("failed to create private CGEventSource")?;
            CGEventSource::set_user_data(Some(&shared_src), EVENT_TAG);
            CGEventSource::set_local_events_suppression_interval(Some(&shared_src), 0.0);
            let mut held_flags = CGEventFlags::empty();

            match mode {
                Mode::Background => {
                    let CaptureScope::Private(binding) = scope else {
                        return Err("no_target_app".to_string());
                    };
                    let mut wins = list_onscreen_windows();
                    let click_states = compute_click_states(events);
                    let mut used_ax = false;
                    for (idx, ev) in events.iter().enumerate() {
                        if let Some(abort) = &self.should_abort
                            && abort()
                        {
                            return Err("input aborted (kill-switch or user takeover)".to_string());
                        }
                        let next_is_mouse_down =
                            matches!(events.get(idx + 1), Some(PlannedEvent::MouseDown { .. }));
                        match ev {
                            PlannedEvent::ElementPress { n } => {
                                self.ax.perform_press(*n)?;
                                used_ax = true;
                            }
                            PlannedEvent::ElementFocus { n } => {
                                self.ax.perform_focus(*n)?;
                                used_ax = true;
                            }
                            PlannedEvent::ElementType { n, text, .. } => {
                                self.ax.perform_type(*n, text.as_str())?;
                                used_ax = true;
                            }
                            other => {
                                post_cg_event(
                                    &shared_src,
                                    &mut held_flags,
                                    other,
                                    Some((binding.pid, &wins)),
                                    click_states[idx],
                                    next_is_mouse_down,
                                    false,
                                    false,
                                    false,
                                    None,
                                    self.should_abort.as_ref(),
                                    None,
                                )?;
                                if matches!(
                                    other,
                                    PlannedEvent::OpenTarget { .. } | PlannedEvent::WaitMs { .. }
                                ) {
                                    wins = list_onscreen_windows();
                                }
                                match other {
                                    PlannedEvent::MouseDown { .. } => {
                                        *self.last_mouse_down_mode.lock() =
                                            Some((Mode::Background, Some(binding)));
                                    }
                                    PlannedEvent::MouseUp { .. } => {
                                        *self.last_mouse_down_mode.lock() = None;
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                    Ok(if used_ax { ObservedVia::AxPress } else { ObservedVia::PidEvents })
                }
                Mode::Drive => {
                    let mut wins = list_onscreen_windows();
                    let own_pid = std::process::id();
                    let click_states = compute_click_states(events);
                    let typing_guard = match scope {
                        CaptureScope::Private(binding) => {
                            Some((Some(binding.pid), self.ax.as_ref()))
                        }
                        CaptureScope::FullScreen => Some((None, self.ax.as_ref())),
                    };
                    for (idx, ev) in events.iter().enumerate() {
                        if let Some(abort) = &self.should_abort
                            && abort()
                        {
                            return Err("input aborted (kill-switch or user takeover)".to_string());
                        }
                        let next_is_mouse_down =
                            matches!(events.get(idx + 1), Some(PlannedEvent::MouseDown { .. }));
                        if let CaptureScope::Private(binding) = scope {
                            if let Some(pt) = event_point(ev) {
                                if let Some(owner) =
                                    occluding_owner_at_point(&wins, binding.pid, own_pid, pt)
                                {
                                    return Err(format!("off_target_window (occluded by {owner})"));
                                }
                            } else if matches!(
                                ev,
                                PlannedEvent::TypeChunk { .. }
                                    | PlannedEvent::KeyPress { .. }
                                    | PlannedEvent::KeyDown { .. }
                                    | PlannedEvent::KeyUp { .. }
                            ) {
                                // Prevent keystrokes leaking into foreign apps in Private Drive.
                                let front_pid = crate::process::frontmost_app().map(|a| a.pid);
                                if front_pid != Some(binding.pid) {
                                    return Err(
                                        "background_focus (target app not frontmost)".to_string()
                                    );
                                }
                            }
                        }
                        match ev {
                            PlannedEvent::ElementPress { n } => self.ax.perform_press(*n)?,
                            PlannedEvent::ElementFocus { n } => self.ax.perform_focus(*n)?,
                            PlannedEvent::ElementType { n, text, .. } => {
                                self.ax.perform_type(*n, text.as_str())?
                            }
                            other => {
                                post_cg_event(
                                    &shared_src,
                                    &mut held_flags,
                                    other,
                                    None,
                                    click_states[idx],
                                    next_is_mouse_down,
                                    matches!(scope, CaptureScope::FullScreen),
                                    false,
                                    matches!(scope, CaptureScope::FullScreen),
                                    self.pointer_observer.as_ref(),
                                    self.should_abort.as_ref(),
                                    typing_guard,
                                )?;
                                if matches!(
                                    other,
                                    PlannedEvent::OpenTarget { .. } | PlannedEvent::WaitMs { .. }
                                ) {
                                    wins = list_onscreen_windows();
                                }
                                match other {
                                    PlannedEvent::MouseDown { .. } => {
                                        *self.last_mouse_down_mode.lock() =
                                            Some((Mode::Drive, None));
                                    }
                                    PlannedEvent::MouseUp { .. } => {
                                        *self.last_mouse_down_mode.lock() = None;
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                    Ok(ObservedVia::HidEvents)
                }
                Mode::DryRun | Mode::Guide => unreachable!(),
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (
                self.ax.as_ref(),
                events,
                window_id_at_point,
                occluding_owner_at_point,
                list_onscreen_windows,
                EVENT_TAG,
            );
            Err("macOS input unavailable on this OS".into())
        }
    }

    fn release_all(&self, held: &mut HeldState) {
        let evs = held.let_go_events();
        let mouse_down_info = self.last_mouse_down_mode.lock().take();
        #[cfg(target_os = "macos")]
        {
            let scope = *self.target.lock();
            let pid_is_live = |binding: TargetBinding| {
                binding.pid > 0
                    && binding.pid <= i32::MAX as u32
                    && MacProcessProbe.start_time_us(binding.pid) == Some(binding.start_time_us)
            };
            let pid_alive = match scope {
                CaptureScope::FullScreen => false,
                CaptureScope::Private(binding) => pid_is_live(binding),
            };
            let origin = match mouse_down_info {
                Some((Mode::Drive, _)) => MouseDownOrigin::Hid,
                Some((Mode::Background, Some(down_binding))) => {
                    if pid_is_live(down_binding) {
                        MouseDownOrigin::BackgroundLive(down_binding.pid)
                    } else {
                        MouseDownOrigin::BackgroundDead
                    }
                }
                _ => MouseDownOrigin::Unknown,
            };
            let plan = release_plan_for_scope(scope, &evs, pid_alive, origin);
            let wins = if plan.iter().any(|(_, pid)| pid.is_some()) {
                list_onscreen_windows()
            } else {
                Vec::new()
            };
            use objc2_core_graphics::{CGEventFlags, CGEventSource, CGEventSourceStateID};
            if let Some(src) = CGEventSource::new(CGEventSourceStateID::Private) {
                CGEventSource::set_user_data(Some(&src), EVENT_TAG);
                CGEventSource::set_local_events_suppression_interval(Some(&src), 0.0);
                let mut held_flags = CGEventFlags::empty();
                for (ev, pid_opt) in &plan {
                    let _ = post_cg_event(
                        &src,
                        &mut held_flags,
                        ev,
                        pid_opt.map(|p| (p, wins.as_slice())),
                        0,
                        false,
                        false,
                        true,
                        false,
                        None,
                        None,
                        None,
                    );
                }
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (evs, mouse_down_info);
        }
    }

    fn read_clipboard_text(
        &self,
        ax: &dyn AccessibilityBackend,
        max_bytes: usize,
    ) -> Result<Option<String>, String> {
        if ax.is_focused_secure()? {
            return Err("refusing clipboard readback while secure field is focused".to_string());
        }
        crate::clipboard::read_pasteboard_text_macos(max_bytes)
    }
}

/// Tracks the originating mode/PID for an active `MouseDown` during cleanup.
#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MouseDownOrigin {
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Unknown,
    Hid,
    BackgroundLive(u32),
    BackgroundDead,
}

/// Builds a safe release plan for `scope`:
/// - `FullScreen`: release everything on global HID (`None`), except when `origin` is a
///   recorded `Background` drag (`BackgroundLive(pid)` releases on `pid`, `BackgroundDead` drops).
/// - `Private(binding)`:
///   - `KeyUp`: emit on target PID only when `pid_alive`, and ALWAYS emit on global HID (`None`)
///     so both `Background` and `Private Drive` modifiers release cleanly.
///   - `MouseUp`:
///     - `Hid` -> emit on global HID (`None`) using current cursor location (no warp).
///     - `BackgroundLive(orig_pid)` -> emit ONLY on `orig_pid` even if `set_target` switched mid-drag.
///     - `BackgroundDead` -> drop unconditionally (never fall back to a different live target).
///     - `Unknown` -> emit on current `binding.pid` only when `safe_pid`.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn release_plan_for_scope(
    scope: CaptureScope,
    evs: &[PlannedEvent],
    pid_alive: bool,
    origin: MouseDownOrigin,
) -> Vec<(PlannedEvent, Option<u32>)> {
    let valid_pid = |pid: u32| pid > 0 && pid <= i32::MAX as u32;
    match scope {
        CaptureScope::FullScreen => evs
            .iter()
            .filter_map(|ev| match (ev, origin) {
                (PlannedEvent::MouseUp { .. }, MouseDownOrigin::BackgroundLive(orig_pid)) => {
                    valid_pid(orig_pid).then(|| (ev.clone(), Some(orig_pid)))
                }
                (PlannedEvent::MouseUp { .. }, MouseDownOrigin::BackgroundDead) => None,
                _ => Some((ev.clone(), None)),
            })
            .collect(),
        CaptureScope::Private(binding) => {
            let safe_pid = pid_alive && valid_pid(binding.pid);
            let mut out = Vec::new();
            for ev in evs {
                match ev {
                    PlannedEvent::KeyUp { .. } => {
                        if safe_pid {
                            out.push((ev.clone(), Some(binding.pid)));
                        }
                        out.push((ev.clone(), None));
                    }
                    PlannedEvent::MouseUp { .. } => match origin {
                        MouseDownOrigin::Hid => {
                            out.push((ev.clone(), None));
                        }
                        MouseDownOrigin::BackgroundLive(orig_pid) => {
                            if valid_pid(orig_pid) {
                                out.push((ev.clone(), Some(orig_pid)));
                            }
                        }
                        MouseDownOrigin::BackgroundDead => {}
                        MouseDownOrigin::Unknown => {
                            if safe_pid {
                                out.push((ev.clone(), Some(binding.pid)));
                            }
                        }
                    },
                    _ => {}
                }
            }
            out
        }
    }
}

#[cfg(target_os = "macos")]
fn event_point(ev: &PlannedEvent) -> Option<Point> {
    match ev {
        PlannedEvent::Move { x, y }
        | PlannedEvent::MouseDown { x, y, .. }
        | PlannedEvent::MouseDrag { x, y, .. }
        | PlannedEvent::MouseUp { x, y, .. }
        | PlannedEvent::Scroll { x, y, .. } => Some(Point::new(*x, *y)),
        _ => None,
    }
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn macos_open_args(target: &str) -> Result<Vec<String>, String> {
    let resolved = dive_protocol::resolve_app_alias(target.trim(), Platform::Macos)
        .map_err(|e| format!("invalid open target: {e}"))?;
    let lower = resolved.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
    {
        Ok(vec!["--".to_string(), resolved])
    } else {
        // Note: on macOS `/usr/bin/open`, `-a` consumes the very next argument as the app name,
        // so placing `"--"` after `"-a"` treats `"--"` as the app and the app name as a file path.
        // `resolve_app_alias` -> `validate_open_target` already rejects leading `-`, `/`, `\`, `~`,
        // `.`, and control chars (both raw and NFKC-folded).
        Ok(vec!["-a".to_string(), resolved])
    }
}

/// Converts MateDive line deltas (positive `dy` = scroll down, positive `dx` = scroll right)
/// into macOS CoreGraphics `(wheel1, wheel2)` units (negative `wheel1` = scroll down).
#[cfg(any(target_os = "macos", test))]
pub(crate) fn macos_scroll_wheel_deltas(dx_lines: i32, dy_lines: i32) -> (i32, i32) {
    (dy_lines.saturating_neg(), dx_lines.saturating_neg())
}

/// Computes `CGEventField::MouseEventClickState` for each planned event in a batch so
/// consecutive clicks at the same `(x, y, button)` report click states `1, 1, 2, 2, ...`.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn compute_click_states(events: &[PlannedEvent]) -> Vec<i64> {
    let mut out = Vec::with_capacity(events.len());
    let mut last_click: Option<(f64, f64, MouseButton, i64)> = None;
    let mut pending_down: Option<(f64, f64, MouseButton, i64)> = None;
    let same_pt = |ax: f64, ay: f64, bx: f64, by: f64| {
        (ax - bx).abs() < f64::EPSILON && (ay - by).abs() < f64::EPSILON
    };
    for ev in events {
        match ev {
            PlannedEvent::Move { x, y } => {
                if let Some((lx, ly, _, _)) = last_click
                    && !same_pt(*x, *y, lx, ly)
                {
                    last_click = None;
                }
                out.push(0);
            }
            PlannedEvent::MouseDown { x, y, button } => {
                let state = match last_click {
                    Some((lx, ly, lb, prev)) if lb == *button && same_pt(*x, *y, lx, ly) => {
                        prev.saturating_add(1)
                    }
                    _ => 1,
                };
                last_click = Some((*x, *y, *button, state));
                pending_down = Some((*x, *y, *button, state));
                out.push(state);
            }
            PlannedEvent::MouseUp { x, y, button } => {
                let state = match pending_down.take() {
                    Some((dx, dy, db, st)) if db == *button && same_pt(*x, *y, dx, dy) => st,
                    _ => 1,
                };
                out.push(state);
            }
            _ => {
                last_click = None;
                pending_down = None;
                out.push(0);
            }
        }
    }
    out
}

#[cfg(target_os = "macos")]
#[allow(clippy::too_many_arguments)]
fn post_cg_event(
    src: &objc2_core_graphics::CGEventSource,
    held_flags: &mut objc2_core_graphics::CGEventFlags,
    ev: &PlannedEvent,
    pid_target: Option<(u32, &[crate::windows::WindowInfo])>,
    click_state: i64,
    next_is_mouse_down: bool,
    activate_foreground: bool,
    is_cleanup: bool,
    allow_glide: bool,
    pointer_observer: Option<&PointerObserver>,
    should_abort: Option<&AbortCheck>,
    typing_guard: Option<(Option<u32>, &MacAccessibility)>,
) -> Result<(), String> {
    match ev {
        PlannedEvent::WaitMs { ms } => {
            let mut rem = (*ms).min(30_000);
            while rem > 0 {
                if let Some(abort) = should_abort
                    && abort()
                {
                    return Err("wait aborted (kill-switch or user takeover)".to_string());
                }
                let chunk = rem.min(50);
                std::thread::sleep(std::time::Duration::from_millis(chunk));
                rem -= chunk;
            }
            return Ok(());
        }
        PlannedEvent::OpenTarget { target } => {
            let args = macos_open_args(target)?;
            let status = std::process::Command::new("/usr/bin/open")
                .args(&args)
                .status()
                .map_err(|e| format!("failed to launch open: {e}"))?;
            if !status.success() {
                return Err(format!("open exited with status {status}"));
            }
            if activate_foreground
                && args.first().map(String::as_str) == Some("-a")
                && let Some(app_name) = args.get(1)
            {
                let _ = crate::process::activate_launched_app_by_name(app_name);
            }
            return Ok(());
        }
        PlannedEvent::Noop
        | PlannedEvent::ElementPress { .. }
        | PlannedEvent::ElementFocus { .. }
        | PlannedEvent::ElementType { .. } => return Ok(()),
        _ => {}
    }

    use crate::{
        CG_EVENT_WINDOW_UNDER_POINTER, CG_EVENT_WINDOW_UNDER_POINTER_HANDLING, virtual_keycode,
    };
    use objc2_core_foundation::CGPoint;
    use objc2_core_graphics::{
        CGEvent, CGEventField, CGEventFlags, CGEventTapLocation, CGEventType, CGMouseButton,
        CGScrollEventUnit,
    };

    let modifier_flag = |key: &str| -> Option<CGEventFlags> {
        Some(match key {
            "command" => CGEventFlags::MaskCommand,
            "shift" => CGEventFlags::MaskShift,
            "option" => CGEventFlags::MaskAlternate,
            "control" => CGEventFlags::MaskControl,
            _ => return None,
        })
    };

    let send = |cg_ev: &CGEvent, pt: Option<Point>| -> Result<(), String> {
        CGEvent::set_integer_value_field(Some(cg_ev), CGEventField::EventSourceUserData, EVENT_TAG);
        if let Some((pid, wins)) = pid_target {
            if let Some(p) = pt {
                if let Some(wid) = window_id_at_point(wins, pid, p) {
                    CGEvent::set_integer_value_field(
                        Some(cg_ev),
                        CGEventField(CG_EVENT_WINDOW_UNDER_POINTER),
                        wid as i64,
                    );
                    CGEvent::set_integer_value_field(
                        Some(cg_ev),
                        CGEventField(CG_EVENT_WINDOW_UNDER_POINTER_HANDLING),
                        wid as i64,
                    );
                } else if !is_cleanup {
                    return Err("off_target_window".to_string());
                }
            }
            #[link(name = "CoreGraphics", kind = "framework")]
            unsafe extern "C" {
                fn CGEventPostToPid(pid: i32, event: *const std::ffi::c_void);
            }
            let raw_ev: *const std::ffi::c_void = (cg_ev as *const CGEvent).cast();
            unsafe { CGEventPostToPid(pid as i32, raw_ev) };
        } else {
            CGEvent::post(CGEventTapLocation::HIDEventTap, Some(cg_ev));
        }
        Ok(())
    };

    let map_btn = |b: MouseButton| match b {
        MouseButton::Left => (
            CGMouseButton::Left,
            CGEventType::LeftMouseDown,
            CGEventType::LeftMouseDragged,
            CGEventType::LeftMouseUp,
        ),
        MouseButton::Right => (
            CGMouseButton::Right,
            CGEventType::RightMouseDown,
            CGEventType::RightMouseDragged,
            CGEventType::RightMouseUp,
        ),
        MouseButton::Middle => (
            CGMouseButton::Center,
            CGEventType::OtherMouseDown,
            CGEventType::OtherMouseDragged,
            CGEventType::OtherMouseUp,
        ),
    };

    let sync_obs = if pid_target.is_none() && !is_cleanup { pointer_observer } else { None };
    match ev {
        PlannedEvent::Move { x, y } => {
            let mut glided = false;
            if allow_glide
                && let Some(obs) = sync_obs
                && let Some(cur) = crate::window::current_mouse_location_quartz()
                && cur.x.is_finite()
                && cur.y.is_finite()
                && x.is_finite()
                && y.is_finite()
            {
                let d = ((x - cur.x).powi(2) + (y - cur.y).powi(2)).sqrt();
                if d > 12.0 {
                    glided = true;
                    if !obs(cur, PointerObservation::Move) {
                        return Err("interrupted during pointer glide".to_string());
                    }
                    let steps = ((d / 80.0).round() as usize).clamp(6, 12);
                    for i in 1..=steps {
                        let t = i as f64 / steps as f64;
                        let ease = 1.0 - (1.0 - t).powi(3);
                        let px = cur.x + (x - cur.x) * ease;
                        let py = cur.y + (y - cur.y) * ease;
                        let pt = Point::new(px, py);
                        if !obs(pt, PointerObservation::Move) {
                            return Err("interrupted during pointer glide".to_string());
                        }
                        if let Some(e) = CGEvent::new_mouse_event(
                            Some(src),
                            CGEventType::MouseMoved,
                            CGPoint::new(px, py),
                            CGMouseButton::Left,
                        ) {
                            CGEvent::set_flags(Some(&e), *held_flags);
                            send(&e, Some(pt))?;
                        }
                        if i < steps {
                            std::thread::sleep(std::time::Duration::from_millis(10));
                        }
                    }
                    if next_is_mouse_down {
                        std::thread::sleep(std::time::Duration::from_millis(8));
                    }
                }
            }
            if !glided
                && let Some(e) = CGEvent::new_mouse_event(
                    Some(src),
                    CGEventType::MouseMoved,
                    CGPoint::new(*x, *y),
                    CGMouseButton::Left,
                )
            {
                CGEvent::set_flags(Some(&e), *held_flags);
                send(&e, Some(Point::new(*x, *y)))?;
                if let Some(obs) = sync_obs {
                    let _ = obs(Point::new(*x, *y), PointerObservation::Move);
                }
                if next_is_mouse_down {
                    std::thread::sleep(std::time::Duration::from_millis(8));
                }
            }
        }
        PlannedEvent::MouseDown { x, y, button } => {
            let (mb, down, _, _) = map_btn(*button);
            if let Some(e) = CGEvent::new_mouse_event(Some(src), down, CGPoint::new(*x, *y), mb) {
                CGEvent::set_flags(Some(&e), *held_flags);
                if click_state >= 1 {
                    CGEvent::set_integer_value_field(
                        Some(&e),
                        CGEventField::MouseEventClickState,
                        click_state,
                    );
                }
                send(&e, Some(Point::new(*x, *y)))?;
                if let Some(obs) = sync_obs {
                    let _ = obs(Point::new(*x, *y), PointerObservation::ClickDown);
                }
                std::thread::sleep(std::time::Duration::from_millis(12));
            }
        }
        PlannedEvent::MouseDrag { x, y, button } => {
            if let Some(abort) = should_abort
                && abort()
            {
                return Err("drag aborted (kill-switch or user takeover)".to_string());
            }
            let (mb, _, drag, _) = map_btn(*button);
            if let Some(e) = CGEvent::new_mouse_event(Some(src), drag, CGPoint::new(*x, *y), mb) {
                CGEvent::set_flags(Some(&e), *held_flags);
                send(&e, Some(Point::new(*x, *y)))?;
                if let Some(obs) = sync_obs {
                    let _ = obs(Point::new(*x, *y), PointerObservation::Move);
                }
                std::thread::sleep(std::time::Duration::from_millis(12));
            }
        }
        PlannedEvent::MouseUp { x, y, button } => {
            let (mb, _, _, up) = map_btn(*button);
            let target_pt = if is_cleanup && pid_target.is_none() {
                CGEvent::new(None)
                    .map(|cur| CGEvent::location(Some(&cur)))
                    .unwrap_or_else(|| CGPoint::new(*x, *y))
            } else {
                CGPoint::new(*x, *y)
            };
            if let Some(e) = CGEvent::new_mouse_event(Some(src), up, target_pt, mb) {
                CGEvent::set_flags(Some(&e), *held_flags);
                if click_state >= 1 {
                    CGEvent::set_integer_value_field(
                        Some(&e),
                        CGEventField::MouseEventClickState,
                        click_state,
                    );
                }
                send(&e, Some(Point::new(target_pt.x, target_pt.y)))?;
                if let Some(obs) = sync_obs {
                    let _ = obs(Point::new(target_pt.x, target_pt.y), PointerObservation::Move);
                }
                if !is_cleanup {
                    std::thread::sleep(std::time::Duration::from_millis(18));
                }
            }
        }
        PlannedEvent::Scroll { x, y, dx_lines, dy_lines } => {
            let (wheel1, wheel2) = macos_scroll_wheel_deltas(*dx_lines, *dy_lines);
            if let Some(e) = CGEvent::new_scroll_wheel_event2(
                Some(src),
                CGScrollEventUnit::Line,
                2,
                wheel1,
                wheel2,
                0,
            ) {
                CGEvent::set_flags(Some(&e), *held_flags);
                CGEvent::set_location(Some(&e), CGPoint::new(*x, *y));
                send(&e, Some(Point::new(*x, *y)))?;
                if let Some(obs) = sync_obs {
                    let _ = obs(
                        Point::new(*x, *y),
                        PointerObservation::Scroll { dx_lines: *dx_lines, dy_lines: *dy_lines },
                    );
                }
            }
        }
        PlannedEvent::TypeChunk { text, .. } => {
            let check_guards = |idx: usize| -> Result<(), String> {
                if let Some(abort) = should_abort
                    && abort()
                {
                    return Err("typing aborted (kill-switch or user takeover)".to_string());
                }
                if idx > 0
                    && let Some((target_pid_opt, ax)) = typing_guard
                {
                    if let Some(target_pid) = target_pid_opt
                        && crate::process::frontmost_app().map(|a| a.pid) != Some(target_pid)
                    {
                        return Err("typing aborted: target app lost focus mid-input".to_string());
                    }
                    match ax.is_focused_secure() {
                        Ok(false) => {}
                        Ok(true) => {
                            return Err(
                                "typing aborted: focus moved to secure field mid-input".to_string()
                            );
                        }
                        Err(err) => {
                            return Err(format!(
                                "typing aborted: cannot verify non-secure focus mid-input ({err})"
                            ));
                        }
                    }
                }
                Ok(())
            };
            let mut seg_idx = 0usize;
            for seg in split_macos_type_segments(text.as_str()) {
                match seg {
                    TypeSegment::Return => {
                        check_guards(seg_idx)?;
                        seg_idx += 1;
                        for down in [true, false] {
                            if let Some(e) = CGEvent::new_keyboard_event(Some(src), 36, down) {
                                CGEvent::set_flags(Some(&e), *held_flags);
                                send(&e, None)?;
                            }
                        }
                        std::thread::sleep(std::time::Duration::from_millis(8));
                    }
                    TypeSegment::Tab => {
                        check_guards(seg_idx)?;
                        seg_idx += 1;
                        for down in [true, false] {
                            if let Some(e) = CGEvent::new_keyboard_event(Some(src), 48, down) {
                                CGEvent::set_flags(Some(&e), *held_flags);
                                send(&e, None)?;
                            }
                        }
                        std::thread::sleep(std::time::Duration::from_millis(8));
                    }
                    TypeSegment::Text(run) => {
                        for chunk_str in chunk_utf16_safe(run, dive_action::UTF16_CHUNK_LIMIT) {
                            check_guards(seg_idx)?;
                            seg_idx += 1;
                            let utf16: Vec<u16> = chunk_str.encode_utf16().collect();
                            for down in [true, false] {
                                if let Some(e) = CGEvent::new_keyboard_event(Some(src), 0, down) {
                                    CGEvent::set_flags(Some(&e), *held_flags);
                                    unsafe {
                                        CGEvent::keyboard_set_unicode_string(
                                            Some(&e),
                                            utf16.len() as u64,
                                            utf16.as_ptr(),
                                        );
                                    }
                                    send(&e, None)?;
                                }
                            }
                            std::thread::sleep(std::time::Duration::from_millis(8));
                        }
                    }
                }
            }
        }
        PlannedEvent::KeyPress { combo } => {
            let kc = virtual_keycode(&combo.key)
                .ok_or_else(|| format!("unknown macOS keycode for `{}`", combo.key))?;
            let mut flags = *held_flags;
            for m in &combo.modifiers {
                if let Some(f) = modifier_flag(m.as_str()) {
                    flags |= f;
                }
            }
            for down in [true, false] {
                if let Some(e) = CGEvent::new_keyboard_event(Some(src), kc, down) {
                    CGEvent::set_flags(Some(&e), flags);
                    send(&e, None)?;
                    std::thread::sleep(std::time::Duration::from_millis(if down {
                        10
                    } else {
                        15
                    }));
                }
            }
        }
        PlannedEvent::KeyDown { key } => {
            if let Some(f) = modifier_flag(key.as_str()) {
                *held_flags |= f;
            }
            if let Some(kc) = virtual_keycode(key)
                && let Some(e) = CGEvent::new_keyboard_event(Some(src), kc, true)
            {
                CGEvent::set_flags(Some(&e), *held_flags);
                send(&e, None)?;
            }
        }
        PlannedEvent::KeyUp { key } => {
            if let Some(f) = modifier_flag(key.as_str()) {
                held_flags.remove(f);
            }
            if let Some(kc) = virtual_keycode(key)
                && let Some(e) = CGEvent::new_keyboard_event(Some(src), kc, false)
            {
                CGEvent::set_flags(Some(&e), *held_flags);
                send(&e, None)?;
            }
        }
        PlannedEvent::WaitMs { .. }
        | PlannedEvent::OpenTarget { .. }
        | PlannedEvent::Noop
        | PlannedEvent::ElementPress { .. }
        | PlannedEvent::ElementFocus { .. }
        | PlannedEvent::ElementType { .. } => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{compute_click_states, macos_open_args, macos_scroll_wheel_deltas};
    use dive_action::PlannedEvent;
    use dive_protocol::MouseButton;

    #[test]
    fn macos_open_args_builds_valid_argv_and_rejects_flags() {
        assert_eq!(macos_open_args("Calculator").unwrap(), vec!["-a", "Calculator"]);
        assert_eq!(macos_open_args("Google Chrome").unwrap(), vec!["-a", "Google Chrome"]);
        assert_eq!(macos_open_args("MateClaw").unwrap(), vec!["-a", "MateClaw"]);
        assert_eq!(
            macos_open_args("https://example.com").unwrap(),
            vec!["--", "https://example.com"]
        );
        assert_eq!(
            macos_open_args("https\u{FF1A}//example.com").unwrap(),
            vec!["--", "https://example.com"]
        );
        assert_eq!(
            macos_open_args("mailto:a@b.com?subject=Hi").unwrap(),
            vec!["--", "mailto:a@b.com?subject=Hi"]
        );
        assert!(macos_open_args("-a Terminal").is_err());
        assert!(macos_open_args("--help").is_err());
        assert!(macos_open_args("file:///etc/passwd").is_err());
        assert!(macos_open_args("/bin/sh").is_err());
    }

    #[test]
    fn macos_scroll_wheel_deltas_matches_coregraphics_sign() {
        assert_eq!(macos_scroll_wheel_deltas(0, 6), (-6, 0));
        assert_eq!(macos_scroll_wheel_deltas(0, -6), (6, 0));
        assert_eq!(macos_scroll_wheel_deltas(3, 0), (0, -3));
        assert_eq!(macos_scroll_wheel_deltas(i32::MIN, i32::MIN), (i32::MAX, i32::MAX));
    }

    #[test]
    fn compute_click_states_tracks_single_double_triple_and_resets() {
        let single = vec![
            PlannedEvent::Move { x: 10.0, y: 20.0 },
            PlannedEvent::MouseDown { x: 10.0, y: 20.0, button: MouseButton::Left },
            PlannedEvent::MouseUp { x: 10.0, y: 20.0, button: MouseButton::Left },
        ];
        assert_eq!(compute_click_states(&single), vec![0, 1, 1]);

        let double = vec![
            PlannedEvent::Move { x: 10.0, y: 20.0 },
            PlannedEvent::MouseDown { x: 10.0, y: 20.0, button: MouseButton::Left },
            PlannedEvent::MouseUp { x: 10.0, y: 20.0, button: MouseButton::Left },
            PlannedEvent::MouseDown { x: 10.0, y: 20.0, button: MouseButton::Left },
            PlannedEvent::MouseUp { x: 10.0, y: 20.0, button: MouseButton::Left },
        ];
        assert_eq!(compute_click_states(&double), vec![0, 1, 1, 2, 2]);

        let triple = vec![
            PlannedEvent::Move { x: 10.0, y: 20.0 },
            PlannedEvent::MouseDown { x: 10.0, y: 20.0, button: MouseButton::Left },
            PlannedEvent::MouseUp { x: 10.0, y: 20.0, button: MouseButton::Left },
            PlannedEvent::MouseDown { x: 10.0, y: 20.0, button: MouseButton::Left },
            PlannedEvent::MouseUp { x: 10.0, y: 20.0, button: MouseButton::Left },
            PlannedEvent::MouseDown { x: 10.0, y: 20.0, button: MouseButton::Left },
            PlannedEvent::MouseUp { x: 10.0, y: 20.0, button: MouseButton::Left },
        ];
        assert_eq!(compute_click_states(&triple), vec![0, 1, 1, 2, 2, 3, 3]);

        let distinct = vec![
            PlannedEvent::Move { x: 10.0, y: 20.0 },
            PlannedEvent::MouseDown { x: 10.0, y: 20.0, button: MouseButton::Left },
            PlannedEvent::MouseUp { x: 10.0, y: 20.0, button: MouseButton::Left },
            PlannedEvent::Move { x: 50.0, y: 60.0 },
            PlannedEvent::MouseDown { x: 50.0, y: 60.0, button: MouseButton::Left },
            PlannedEvent::MouseUp { x: 50.0, y: 60.0, button: MouseButton::Left },
        ];
        assert_eq!(compute_click_states(&distinct), vec![0, 1, 1, 0, 1, 1]);

        let drag = vec![
            PlannedEvent::Move { x: 10.0, y: 20.0 },
            PlannedEvent::MouseDown { x: 10.0, y: 20.0, button: MouseButton::Left },
            PlannedEvent::MouseDrag { x: 30.0, y: 40.0, button: MouseButton::Left },
            PlannedEvent::MouseUp { x: 30.0, y: 40.0, button: MouseButton::Left },
            PlannedEvent::MouseDown { x: 30.0, y: 40.0, button: MouseButton::Right },
            PlannedEvent::MouseUp { x: 30.0, y: 40.0, button: MouseButton::Right },
        ];
        assert_eq!(compute_click_states(&drag), vec![0, 1, 0, 1, 1, 1]);
    }

    #[test]
    fn release_plan_for_private_scope_releases_keys_without_global_mouse_warp() {
        use super::{CaptureScope, MouseDownOrigin, release_plan_for_scope};
        let evs = vec![
            PlannedEvent::KeyUp { key: "command".into() },
            PlannedEvent::MouseUp { x: 120.0, y: 240.0, button: MouseButton::Left },
            PlannedEvent::Move { x: 50.0, y: 60.0 },
        ];
        let full =
            release_plan_for_scope(CaptureScope::FullScreen, &evs, false, MouseDownOrigin::Hid);
        assert_eq!(full.len(), 3);
        assert!(full.iter().all(|(_, pid)| pid.is_none()));

        let binding = dive_capture::TargetBinding { pid: 4242, start_time_us: 0 };
        // Background mouse hold with live PID: releases keys on PID+HID, mouse on PID only.
        let bg_plan = release_plan_for_scope(
            CaptureScope::Private(binding),
            &evs,
            true,
            MouseDownOrigin::BackgroundLive(4242),
        );
        assert_eq!(
            bg_plan,
            vec![
                (PlannedEvent::KeyUp { key: "command".into() }, Some(4242)),
                (PlannedEvent::KeyUp { key: "command".into() }, None),
                (
                    PlannedEvent::MouseUp { x: 120.0, y: 240.0, button: MouseButton::Left },
                    Some(4242),
                ),
            ]
        );
        // Private Drive mouse hold: releases mouse on global HID (using current cursor loc on macOS).
        let drive_plan = release_plan_for_scope(
            CaptureScope::Private(binding),
            &evs,
            true,
            MouseDownOrigin::Hid,
        );
        assert_eq!(
            drive_plan,
            vec![
                (PlannedEvent::KeyUp { key: "command".into() }, Some(4242)),
                (PlannedEvent::KeyUp { key: "command".into() }, None),
                (PlannedEvent::MouseUp { x: 120.0, y: 240.0, button: MouseButton::Left }, None),
            ]
        );
        // Dead/reused PID: skips PID-targeted posts completely, still releases global HID key.
        let dead_plan = release_plan_for_scope(
            CaptureScope::Private(binding),
            &evs,
            false,
            MouseDownOrigin::BackgroundDead,
        );
        assert_eq!(dead_plan, vec![(PlannedEvent::KeyUp { key: "command".into() }, None)]);
    }

    #[test]
    fn release_plan_mid_drag_target_switch_releases_original_pid() {
        use super::{CaptureScope, MouseDownOrigin, release_plan_for_scope};
        let evs = vec![PlannedEvent::MouseUp { x: 10.0, y: 20.0, button: MouseButton::Left }];
        let other = dive_capture::TargetBinding { pid: 9002, start_time_us: 1 };

        // Private(A=4242) -> Private(B=9002) mid-drag with A alive: MouseUp still goes to A (4242).
        let switched_private = release_plan_for_scope(
            CaptureScope::Private(other),
            &evs,
            true,
            MouseDownOrigin::BackgroundLive(4242),
        );
        assert_eq!(
            switched_private,
            vec![(
                PlannedEvent::MouseUp { x: 10.0, y: 20.0, button: MouseButton::Left },
                Some(4242),
            )]
        );

        // Private(A=4242) -> Private(B=9002) mid-drag with A DEAD/reused and B alive:
        // MouseUp MUST be dropped, never delivered to unrelated target B.
        let switched_dead = release_plan_for_scope(
            CaptureScope::Private(other),
            &evs,
            true,
            MouseDownOrigin::BackgroundDead,
        );
        assert!(switched_dead.is_empty());

        // Private(A=4242) -> FullScreen mid-drag with A alive: MouseUp still goes to A (4242).
        let switched_full = release_plan_for_scope(
            CaptureScope::FullScreen,
            &evs,
            false,
            MouseDownOrigin::BackgroundLive(4242),
        );
        assert_eq!(
            switched_full,
            vec![(
                PlannedEvent::MouseUp { x: 10.0, y: 20.0, button: MouseButton::Left },
                Some(4242),
            )]
        );

        // Private(A=4242) -> FullScreen mid-drag with A DEAD: dropped, never global HID.
        let switched_full_dead = release_plan_for_scope(
            CaptureScope::FullScreen,
            &evs,
            false,
            MouseDownOrigin::BackgroundDead,
        );
        assert!(switched_full_dead.is_empty());
    }

    #[test]
    fn split_macos_type_segments_preserves_returns_and_tabs() {
        use super::{TypeSegment, split_macos_type_segments};
        assert_eq!(
            split_macos_type_segments("ab\r\ncd\tef\ngh\r"),
            vec![
                TypeSegment::Text("ab"),
                TypeSegment::Return,
                TypeSegment::Text("cd"),
                TypeSegment::Tab,
                TypeSegment::Text("ef"),
                TypeSegment::Return,
                TypeSegment::Text("gh"),
                TypeSegment::Return,
            ]
        );
        assert!(split_macos_type_segments("").is_empty());
        // Surrogate-pair emoji (2 UTF-16 units) must never split across the 20-unit boundary.
        let s = format!("{}🚀z", "a".repeat(19));
        let chunks = super::chunk_utf16_safe(&s, 20);
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0].len(), 19);
        assert_eq!(chunks[1], "🚀z");
    }
}
