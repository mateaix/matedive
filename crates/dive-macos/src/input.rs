use crate::ax::MacAccessibility;
use crate::permissions::check_permissions;
use crate::process::MacProcessProbe;
use crate::windows::{list_onscreen_windows, occluding_owner_at_point, window_id_at_point};
use dive_action::{
    AccessibilityBackend, HeldState, InputBackend, PlannedEvent, PlatformCapabilities, ProcessProbe,
};
use dive_capture::CaptureScope;
use dive_protocol::{Mode, MouseButton, ObservedVia, Platform, Point};
use dive_safety::EVENT_TAG;
use parking_lot::Mutex;
use std::sync::Arc;

/// Native macOS input executor supporting:
/// - `DryRun` (no OS calls)
/// - `Guide` (no OS input calls)
/// - `Background` (AX-first + `CGEventPostToPid` with fields 91 & 92, fails closed if window missing)
/// - `Drive` (HID posting with non-zero-layer occlusion check, frontmost check for keys, and 20-UTF16 chunking)
pub struct MacInput {
    ax: Arc<MacAccessibility>,
    target: Mutex<CaptureScope>,
}

impl MacInput {
    pub fn new(ax: Arc<MacAccessibility>) -> Self {
        Self { ax, target: Mutex::new(CaptureScope::FullScreen) }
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
            match mode {
                Mode::Background => {
                    let CaptureScope::Private(binding) = scope else {
                        return Err("no_target_app".to_string());
                    };
                    let wins = list_onscreen_windows();
                    let mut used_ax = false;
                    for ev in events {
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
                                post_cg_event(other, Some((binding.pid, &wins)))?;
                            }
                        }
                    }
                    Ok(if used_ax { ObservedVia::AxPress } else { ObservedVia::PidEvents })
                }
                Mode::Drive => {
                    let wins = list_onscreen_windows();
                    let own_pid = std::process::id();
                    for ev in events {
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
                            other => post_cg_event(other, None)?,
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
        #[cfg(target_os = "macos")]
        {
            // Never warp the user's real HID cursor when cleaning up a Private/Background target.
            if matches!(*self.target.lock(), CaptureScope::Private(_)) {
                return;
            }
            for ev in &evs {
                let _ = post_cg_event(ev, None);
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = evs;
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

#[cfg(target_os = "macos")]
fn post_cg_event(
    ev: &PlannedEvent,
    pid_target: Option<(u32, &[crate::windows::WindowInfo])>,
) -> Result<(), String> {
    match ev {
        PlannedEvent::WaitMs { ms } => {
            std::thread::sleep(std::time::Duration::from_millis((*ms).min(30_000)));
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
        CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID,
        CGEventTapLocation, CGEventType, CGMouseButton, CGScrollEventUnit,
    };

    let src = CGEventSource::new(CGEventSourceStateID::Private)
        .ok_or("failed to create private CGEventSource")?;
    CGEventSource::set_user_data(Some(&src), EVENT_TAG);
    CGEventSource::set_local_events_suppression_interval(Some(&src), 0.0);

    let send = |cg_ev: &CGEvent, pt: Option<Point>| -> Result<(), String> {
        CGEvent::set_integer_value_field(Some(cg_ev), CGEventField::EventSourceUserData, EVENT_TAG);
        if let Some((pid, wins)) = pid_target {
            if let Some(p) = pt {
                let Some(wid) = window_id_at_point(wins, pid, p) else {
                    return Err("off_target_window".to_string());
                };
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

    match ev {
        PlannedEvent::Move { x, y } => {
            if let Some(e) = CGEvent::new_mouse_event(
                Some(&src),
                CGEventType::MouseMoved,
                CGPoint::new(*x, *y),
                CGMouseButton::Left,
            ) {
                send(&e, Some(Point::new(*x, *y)))?;
            }
        }
        PlannedEvent::MouseDown { x, y, button } => {
            let (mb, down, _, _) = map_btn(*button);
            if let Some(e) = CGEvent::new_mouse_event(Some(&src), down, CGPoint::new(*x, *y), mb) {
                send(&e, Some(Point::new(*x, *y)))?;
            }
        }
        PlannedEvent::MouseDrag { x, y, button } => {
            let (mb, _, drag, _) = map_btn(*button);
            if let Some(e) = CGEvent::new_mouse_event(Some(&src), drag, CGPoint::new(*x, *y), mb) {
                send(&e, Some(Point::new(*x, *y)))?;
                std::thread::sleep(std::time::Duration::from_millis(12));
            }
        }
        PlannedEvent::MouseUp { x, y, button } => {
            let (mb, _, _, up) = map_btn(*button);
            if let Some(e) = CGEvent::new_mouse_event(Some(&src), up, CGPoint::new(*x, *y), mb) {
                send(&e, Some(Point::new(*x, *y)))?;
            }
        }
        PlannedEvent::Scroll { x, y, dx_lines, dy_lines } => {
            if let Some(e) = CGEvent::new_scroll_wheel_event2(
                Some(&src),
                CGScrollEventUnit::Line,
                2,
                *dy_lines,
                *dx_lines,
                0,
            ) {
                CGEvent::set_location(Some(&e), CGPoint::new(*x, *y));
                send(&e, Some(Point::new(*x, *y)))?;
            }
        }
        PlannedEvent::TypeChunk { text, .. } => {
            let utf16: Vec<u16> = text.as_str().encode_utf16().collect();
            for chunk in utf16.chunks(dive_action::UTF16_CHUNK_LIMIT) {
                for down in [true, false] {
                    if let Some(e) = CGEvent::new_keyboard_event(Some(&src), 0, down) {
                        unsafe {
                            CGEvent::keyboard_set_unicode_string(
                                Some(&e),
                                chunk.len() as u64,
                                chunk.as_ptr(),
                            );
                        }
                        send(&e, None)?;
                    }
                }
            }
        }
        PlannedEvent::KeyPress { combo } => {
            let kc = virtual_keycode(&combo.key)
                .ok_or_else(|| format!("unknown macOS keycode for `{}`", combo.key))?;
            let mut flags = CGEventFlags::empty();
            for m in &combo.modifiers {
                match m.as_str() {
                    "command" => flags |= CGEventFlags::MaskCommand,
                    "shift" => flags |= CGEventFlags::MaskShift,
                    "option" => flags |= CGEventFlags::MaskAlternate,
                    "control" => flags |= CGEventFlags::MaskControl,
                    _ => {}
                }
            }
            for down in [true, false] {
                if let Some(e) = CGEvent::new_keyboard_event(Some(&src), kc, down) {
                    CGEvent::set_flags(Some(&e), flags);
                    send(&e, None)?;
                }
            }
        }
        PlannedEvent::KeyDown { key } => {
            if let Some(kc) = virtual_keycode(key)
                && let Some(e) = CGEvent::new_keyboard_event(Some(&src), kc, true)
            {
                send(&e, None)?;
            }
        }
        PlannedEvent::KeyUp { key } => {
            if let Some(kc) = virtual_keycode(key)
                && let Some(e) = CGEvent::new_keyboard_event(Some(&src), kc, false)
            {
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
    use super::macos_open_args;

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
}
