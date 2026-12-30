//! Live Win32 input injection (`SendInput`), cached UIPI integrity gate, hardware scan
//! codes, surrogate-pair-atomic abortable typing, clipboard readback (password-manager &
//! concealed format guarded), `ShellExecuteW` app/URL opener with Win32 launch mapping,
//! and `GetProcessTimes` process probe for crash-safe `HeldJournal` recovery.

use crate::{WINDOWS_DRIVE_TYPE_CHAR_LIMIT, capture, elevation, keys};
use dive_action::{
    AccessibilityBackend, HeldState, InputBackend, PlannedEvent, PlatformCapabilities,
    PointerObservation, PointerObserver, ProcessProbe,
};
use dive_protocol::{Mode, MouseButton, ObservedVia, Platform, Point, links::validate_open_target};
use std::ffi::OsStr;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use unicode_normalization::UnicodeNormalization;
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, FILETIME, GetLastError, HANDLE, HWND, POINT, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_MANDATORY_LABEL,
    TOKEN_QUERY, TokenIntegrityLevel,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW,
};
use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetProcessTimes, OpenProcess, OpenProcessToken,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
    MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK,
    MOUSEEVENTF_WHEEL, MOUSEINPUT, MapVirtualKeyW, SendInput,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GetAncestor, GetClassNameW, GetForegroundWindow, GetSystemMetrics,
    GetWindowThreadProcessId, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN, SW_SHOWNORMAL, WindowFromPoint,
};

/// Synthetic event marker stamped into `MOUSEINPUT.dwExtraInfo` and `KEYBDINPUT.dwExtraInfo`
/// so low-level hooks ignore MateDive's own injected events.
pub const WINDOWS_EVENT_TAG: usize = 0x4D44_5645; // "MDVE"

const CF_UNICODETEXT: u32 = 13;
const WHEEL_DELTA: i32 = 120;
// Win11 Notepad drops/repeats characters on fast VK_UNICODE bursts; other apps handle 2ms cleanly.
const UNICODE_CHAR_PACING_NOTEPAD: Duration = Duration::from_millis(15);
const UNICODE_CHAR_PACING_DEFAULT: Duration = Duration::from_millis(2);

/// Callback consulted between typed characters so kill-switch / takeover stops typing immediately.
pub type AbortCheck = Arc<dyn Fn() -> bool + Send + Sync>;

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

enum TargetIntegrity {
    Known(u32),
    AccessDenied,
    Unreadable,
}

fn read_token_integrity_rid(process: HANDLE) -> TargetIntegrity {
    let mut token: HANDLE = null_mut();
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 || token.is_null() {
        return if unsafe { GetLastError() } == ERROR_ACCESS_DENIED {
            TargetIntegrity::AccessDenied
        } else {
            TargetIntegrity::Unreadable
        };
    }
    let _tok_guard = OwnedHandle(token);

    let mut needed = 0u32;
    let _ = unsafe { GetTokenInformation(token, TokenIntegrityLevel, null_mut(), 0, &mut needed) };
    let needed_usize = needed as usize;
    if needed_usize < size_of::<TOKEN_MANDATORY_LABEL>() || needed_usize > 4096 {
        return TargetIntegrity::Unreadable;
    }
    // Use `Vec<u64>` so buffer is guaranteed >= 8-byte aligned for `TOKEN_MANDATORY_LABEL`.
    let mut aligned_buf = vec![0u64; needed_usize.div_ceil(size_of::<u64>())];
    if unsafe {
        GetTokenInformation(
            token,
            TokenIntegrityLevel,
            aligned_buf.as_mut_ptr().cast(),
            needed,
            &mut needed,
        )
    } == 0
    {
        return TargetIntegrity::Unreadable;
    }
    if (needed as usize) < size_of::<TOKEN_MANDATORY_LABEL>() {
        return TargetIntegrity::Unreadable;
    }
    let tml = unsafe { &*(aligned_buf.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()) };
    if tml.Label.Sid.is_null() {
        return TargetIntegrity::Unreadable;
    }
    let count_ptr = unsafe { GetSidSubAuthorityCount(tml.Label.Sid) };
    if count_ptr.is_null() {
        return TargetIntegrity::Unreadable;
    }
    let count = unsafe { *count_ptr };
    if count == 0 {
        return TargetIntegrity::Unreadable;
    }
    let rid_ptr = unsafe { GetSidSubAuthority(tml.Label.Sid, u32::from(count - 1)) };
    if rid_ptr.is_null() {
        return TargetIntegrity::Unreadable;
    }
    TargetIntegrity::Known(unsafe { *rid_ptr })
}

/// Returns the current process's mandatory integrity RID (cached once per process lifetime).
pub fn current_process_integrity_rid() -> Option<u32> {
    static CALLER_RID: OnceLock<Option<u32>> = OnceLock::new();
    *CALLER_RID.get_or_init(|| {
        let proc = unsafe { GetCurrentProcess() };
        match read_token_integrity_rid(proc) {
            TargetIntegrity::Known(rid) => Some(rid),
            TargetIntegrity::AccessDenied | TargetIntegrity::Unreadable => None,
        }
    })
}

fn target_hwnd_integrity(hwnd: HWND) -> TargetIntegrity {
    if hwnd.is_null() {
        return TargetIntegrity::Unreadable;
    }
    let mut pid = 0u32;
    let _tid = unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    if pid == 0 {
        return TargetIntegrity::Unreadable;
    }
    let proc = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if proc.is_null() {
        return if unsafe { GetLastError() } == ERROR_ACCESS_DENIED {
            TargetIntegrity::AccessDenied
        } else {
            TargetIntegrity::Unreadable
        };
    }
    let _proc_guard = OwnedHandle(proc);
    read_token_integrity_rid(proc)
}

fn check_hwnd_uipi_gate(hwnd: HWND, last_ok_hwnd: &mut Option<HWND>) -> Result<(), String> {
    if hwnd.is_null() {
        *last_ok_hwnd = None;
        return Err("UIPI check failed closed: no target window (secure desktop or locked)".into());
    }
    if *last_ok_hwnd == Some(hwnd) {
        return Ok(());
    }
    let caller = current_process_integrity_rid();
    let target = match target_hwnd_integrity(hwnd) {
        TargetIntegrity::Known(rid) => Some(rid),
        TargetIntegrity::AccessDenied => {
            *last_ok_hwnd = None;
            return Err(
                "UIPI blocks input across integrity boundary (target window is elevated or protected)"
                    .to_string(),
            );
        }
        TargetIntegrity::Unreadable => None,
    };
    match elevation::evaluate_integrity_gate(caller, target)? {
        elevation::IntegrityDecision::Permitted => {
            *last_ok_hwnd = Some(hwnd);
            Ok(())
        }
        elevation::IntegrityDecision::UnknownBestEffort => {
            *last_ok_hwnd = None;
            Err("UIPI check failed closed: target or caller integrity level unreadable".to_string())
        }
    }
}

fn check_foreground_uipi_gate(last_ok_hwnd: &mut Option<HWND>) -> Result<HWND, String> {
    let hwnd = unsafe { GetForegroundWindow() };
    check_hwnd_uipi_gate(hwnd, last_ok_hwnd)?;
    Ok(hwnd)
}

fn check_point_uipi_gate(x: f64, y: f64, last_ok_hwnd: &mut Option<HWND>) -> Result<(), String> {
    if !x.is_finite() || !y.is_finite() {
        return Err("pointer coordinates must be finite".to_string());
    }
    let pt = POINT { x: x.round() as i32, y: y.round() as i32 };
    let hwnd = unsafe { WindowFromPoint(pt) };
    let root = if hwnd.is_null() { null_mut() } else { unsafe { GetAncestor(hwnd, GA_ROOT) } };
    let target = if root.is_null() { hwnd } else { root };
    check_hwnd_uipi_gate(target, last_ok_hwnd)
}

fn is_extended_vk(vk: u16) -> bool {
    // Arrows, Home/End, PageUp/PageDown, Insert, Delete, R-Ctrl, R-Alt, L/R-Win
    matches!(vk, 0x21..=0x28 | 0x2D | 0x2E | 0x5B | 0x5C | 0xA3 | 0xA5)
}

fn is_notepad_hwnd(hwnd: HWND) -> bool {
    if hwnd.is_null() {
        return false;
    }
    let mut cls = [0u16; 64];
    let len = unsafe { GetClassNameW(hwnd, cls.as_mut_ptr(), cls.len() as i32) };
    if len <= 0 {
        return false;
    }
    String::from_utf16_lossy(&cls[..len as usize]).eq_ignore_ascii_case("Notepad")
}

fn normalize_virtual_desktop(x: f64, y: f64) -> Result<(i32, i32), String> {
    if !x.is_finite() || !y.is_finite() {
        return Err("pointer coordinates must be finite".to_string());
    }
    let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
    let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };
    if vw <= 1 || vh <= 1 {
        return Err("virtual screen metrics unavailable".to_string());
    }
    let nx =
        (((x - f64::from(vx)) * 65535.0) / f64::from(vw - 1)).round().clamp(0.0, 65535.0) as i32;
    let ny =
        (((y - f64::from(vy)) * 65535.0) / f64::from(vh - 1)).round().clamp(0.0, 65535.0) as i32;
    Ok((nx, ny))
}

fn send_inputs(inputs: &[INPUT]) -> Result<(), String> {
    if inputs.is_empty() {
        return Ok(());
    }
    let count = u32::try_from(inputs.len()).map_err(|_| "input batch too large")?;
    let sent = unsafe { SendInput(count, inputs.as_ptr(), size_of::<INPUT>() as i32) };
    if sent != count {
        return Err(format!("SendInput dispatched {sent}/{count} events"));
    }
    Ok(())
}

fn mouse_input(dx: i32, dy: i32, mouse_data: u32, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: mouse_data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: WINDOWS_EVENT_TAG,
            },
        },
    }
}

fn key_input(vk: u16, scan: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: WINDOWS_EVENT_TAG,
            },
        },
    }
}

fn button_flags(btn: MouseButton, down: bool) -> u32 {
    match (btn, down) {
        (MouseButton::Left, true) => MOUSEEVENTF_LEFTDOWN,
        (MouseButton::Left, false) => MOUSEEVENTF_LEFTUP,
        (MouseButton::Right, true) => MOUSEEVENTF_RIGHTDOWN,
        (MouseButton::Right, false) => MOUSEEVENTF_RIGHTUP,
        (MouseButton::Middle, true) => MOUSEEVENTF_MIDDLEDOWN,
        (MouseButton::Middle, false) => MOUSEEVENTF_MIDDLEUP,
    }
}

fn post_unicode_text(
    text: &str,
    initial_fg: HWND,
    should_abort: Option<&AbortCheck>,
) -> Result<(), String> {
    if text.chars().count() > WINDOWS_DRIVE_TYPE_CHAR_LIMIT {
        return Err(format!("text exceeds Windows typing limit ({WINDOWS_DRIVE_TYPE_CHAR_LIMIT})"));
    }
    let pacing = if is_notepad_hwnd(initial_fg) {
        UNICODE_CHAR_PACING_NOTEPAD
    } else {
        UNICODE_CHAR_PACING_DEFAULT
    };
    let mut utf16_buf = [0u16; 2];
    for ch in text.chars() {
        if let Some(abort) = should_abort
            && abort()
        {
            return Err("typing aborted (kill-switch or user takeover)".to_string());
        }
        if unsafe { GetForegroundWindow() } != initial_fg {
            return Err("typing aborted: foreground window changed mid-input".to_string());
        }
        let units = ch.encode_utf16(&mut utf16_buf);
        if units.len() == 1 {
            let pair = [
                key_input(0, units[0], KEYEVENTF_UNICODE),
                key_input(0, units[0], KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
            ];
            send_inputs(&pair)?;
        } else {
            // Send surrogate pairs (e.g. emoji) atomically in a single SendInput batch.
            let batch = [
                key_input(0, units[0], KEYEVENTF_UNICODE),
                key_input(0, units[1], KEYEVENTF_UNICODE),
                key_input(0, units[0], KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
                key_input(0, units[1], KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
            ];
            send_inputs(&batch)?;
        }
        std::thread::sleep(pacing);
    }
    Ok(())
}

fn post_key_edge(canonical: &str, down: bool) -> Result<(), String> {
    let vk = keys::virtual_key(canonical)
        .ok_or_else(|| format!("unmapped Windows virtual key: {canonical}"))?;
    let scan = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) } as u16;
    let mut flags = 0u32;
    if is_extended_vk(vk) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if !down {
        flags |= KEYEVENTF_KEYUP;
    }
    send_inputs(&[key_input(vk, scan, flags)])
}

fn open_target_shell_execute(raw: &str) -> Result<(), String> {
    let folded: String = raw.trim().nfkc().collect();
    validate_open_target(&folded).map_err(|e| format!("open target denied: {e}"))?;
    let launch = capture::resolve_windows_shell_target(&folded);
    let op = to_wide_null("open");
    let target = to_wide_null(launch);
    let rc = unsafe {
        ShellExecuteW(null_mut(), op.as_ptr(), target.as_ptr(), null(), null(), SW_SHOWNORMAL)
    };
    // ShellExecuteW returns > 32 on success.
    if (rc as isize) <= 32 {
        return Err(format!("ShellExecuteW failed (code={})", rc as isize));
    }
    Ok(())
}

struct ClipboardGuard;

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

struct GlobalLockGuard(*mut core::ffi::c_void);

impl Drop for GlobalLockGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = GlobalUnlock(self.0);
            }
        }
    }
}

fn has_concealed_clipboard_format() -> bool {
    const EXCLUDED_FORMATS: [&str; 3] = [
        "ExcludeClipboardContentFromMonitorProcessing",
        "CanIncludeInClipboardHistory",
        "Clipboard Viewer Ignore",
    ];
    for name in EXCLUDED_FORMATS {
        let wide = to_wide_null(name);
        let fmt = unsafe { RegisterClipboardFormatW(wide.as_ptr()) };
        if fmt != 0 && unsafe { IsClipboardFormatAvailable(fmt) } != 0 {
            return true;
        }
    }
    false
}

/// Truncates `text` to at most `max_bytes` on a UTF-8 char boundary.
pub fn truncate_utf8_bytes(text: &str, max_bytes: usize) -> String {
    let mut end = text.len().min(max_bytes);
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

/// Live Windows `InputBackend` backed by `SendInput`, cached UIPI checks, `ShellExecuteW`,
/// and privacy-gated `CF_UNICODETEXT` clipboard readback.
pub struct LiveWindowsInput {
    hook_active: Arc<AtomicBool>,
    ax: Option<Arc<dyn AccessibilityBackend>>,
    should_abort: Option<AbortCheck>,
    pointer_observer: Option<PointerObserver>,
}

impl Default for LiveWindowsInput {
    fn default() -> Self {
        Self::new(Arc::new(AtomicBool::new(false)), None)
    }
}

impl LiveWindowsInput {
    pub fn new(hook_active: Arc<AtomicBool>, ax: Option<Arc<dyn AccessibilityBackend>>) -> Self {
        Self::with_hooks(hook_active, ax, None, None)
    }

    pub fn with_abort(
        hook_active: Arc<AtomicBool>,
        ax: Option<Arc<dyn AccessibilityBackend>>,
        should_abort: Option<AbortCheck>,
    ) -> Self {
        Self::with_hooks(hook_active, ax, should_abort, None)
    }

    pub fn with_hooks(
        hook_active: Arc<AtomicBool>,
        ax: Option<Arc<dyn AccessibilityBackend>>,
        should_abort: Option<AbortCheck>,
        pointer_observer: Option<PointerObserver>,
    ) -> Self {
        Self { hook_active, ax, should_abort, pointer_observer }
    }
}

impl InputBackend for LiveWindowsInput {
    fn capabilities(&self) -> PlatformCapabilities {
        PlatformCapabilities {
            platform: Platform::Windows,
            supports_background_click: self.ax.is_some(),
            supports_window_activation: false,
            supports_physical_pointer: true,
            supports_clipboard_readback: self.ax.is_some(),
            supports_global_input_tap: self.hook_active.load(Ordering::SeqCst),
            supports_window_capture: false,
            display_server: Some("win32".to_string()),
        }
    }

    fn execute(&self, mode: Mode, events: &[PlannedEvent]) -> Result<ObservedVia, String> {
        match mode {
            Mode::DryRun => Ok(ObservedVia::DryRun),
            Mode::Guide => Ok(ObservedVia::Overlay),
            Mode::Background => {
                let ax = self
                    .ax
                    .as_ref()
                    .ok_or("windows UIA backend unavailable for background mode")?;
                for ev in events {
                    match ev {
                        PlannedEvent::ElementPress { n } => ax.perform_press(*n)?,
                        PlannedEvent::ElementFocus { n } => ax.perform_focus(*n)?,
                        PlannedEvent::ElementType { n, text, .. } => {
                            ax.perform_type(*n, text.as_str())?
                        }
                        PlannedEvent::OpenTarget { target } => open_target_shell_execute(target)?,
                        PlannedEvent::WaitMs { ms } => {
                            std::thread::sleep(Duration::from_millis((*ms).min(10_000)));
                        }
                        PlannedEvent::Noop => {}
                        _ => {
                            return Err(
                                "background mode allows only semantic UIA actions on Windows"
                                    .to_string(),
                            );
                        }
                    }
                }
                Ok(ObservedVia::AxPress)
            }
            Mode::Drive => {
                let mut last_ok_hwnd: Option<HWND> = None;
                let mut pressed_btn: Option<(f64, f64, MouseButton)> = None;
                for ev in events {
                    match ev {
                        PlannedEvent::Move { x, y } => {
                            check_point_uipi_gate(*x, *y, &mut last_ok_hwnd)?;
                            let (nx, ny) = normalize_virtual_desktop(*x, *y)?;
                            send_inputs(&[mouse_input(
                                nx,
                                ny,
                                0,
                                MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                            )])?;
                            if let Some(obs) = &self.pointer_observer
                                && !obs(Point::new(*x, *y), PointerObservation::Move)
                            {
                                return Err(
                                    "input aborted (kill-switch or user takeover)".to_string()
                                );
                            }
                        }
                        PlannedEvent::MouseDown { x, y, button } => {
                            if self.should_abort.as_ref().is_some_and(|f| f()) {
                                return Err(
                                    "input aborted (kill-switch or user takeover)".to_string()
                                );
                            }
                            check_point_uipi_gate(*x, *y, &mut last_ok_hwnd)?;
                            let (nx, ny) = normalize_virtual_desktop(*x, *y)?;
                            let move_ev = mouse_input(
                                nx,
                                ny,
                                0,
                                MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                            );
                            let down_ev = mouse_input(0, 0, 0, button_flags(*button, true));
                            send_inputs(&[move_ev, down_ev])?;
                            pressed_btn = Some((*x, *y, *button));
                            if let Some(obs) = &self.pointer_observer {
                                let _ = obs(Point::new(*x, *y), PointerObservation::ClickDown);
                            }
                        }
                        PlannedEvent::MouseDrag { x, y, button: _ } => {
                            if self.should_abort.as_ref().is_some_and(|f| f()) {
                                if let Some((ox, oy, btn)) = pressed_btn.take()
                                    && let Ok((onx, ony)) = normalize_virtual_desktop(ox, oy)
                                {
                                    let _ = send_inputs(&[
                                        mouse_input(
                                            onx,
                                            ony,
                                            0,
                                            MOUSEEVENTF_MOVE
                                                | MOUSEEVENTF_ABSOLUTE
                                                | MOUSEEVENTF_VIRTUALDESK,
                                        ),
                                        mouse_input(0, 0, 0, button_flags(btn, false)),
                                    ]);
                                    if let Some(obs) = &self.pointer_observer {
                                        let _ = obs(Point::new(ox, oy), PointerObservation::Move);
                                    }
                                }
                                return Err(
                                    "input aborted (kill-switch or user takeover)".to_string()
                                );
                            }
                            check_point_uipi_gate(*x, *y, &mut last_ok_hwnd)?;
                            let (nx, ny) = normalize_virtual_desktop(*x, *y)?;
                            send_inputs(&[mouse_input(
                                nx,
                                ny,
                                0,
                                MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                            )])?;
                            if let Some(obs) = &self.pointer_observer {
                                let _ = obs(Point::new(*x, *y), PointerObservation::Move);
                            }
                        }
                        PlannedEvent::MouseUp { x, y, button } => {
                            let (nx, ny) = normalize_virtual_desktop(*x, *y)?;
                            let move_ev = mouse_input(
                                nx,
                                ny,
                                0,
                                MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                            );
                            let up_ev = mouse_input(0, 0, 0, button_flags(*button, false));
                            send_inputs(&[move_ev, up_ev])?;
                            pressed_btn = None;
                            if let Some(obs) = &self.pointer_observer {
                                let _ = obs(Point::new(*x, *y), PointerObservation::Move);
                            }
                        }
                        PlannedEvent::Scroll { x, y, dx_lines, dy_lines } => {
                            if self.should_abort.as_ref().is_some_and(|f| f()) {
                                return Err(
                                    "input aborted (kill-switch or user takeover)".to_string()
                                );
                            }
                            check_point_uipi_gate(*x, *y, &mut last_ok_hwnd)?;
                            let (nx, ny) = normalize_virtual_desktop(*x, *y)?;
                            let mut batch = vec![mouse_input(
                                nx,
                                ny,
                                0,
                                MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                            )];
                            if *dy_lines != 0 {
                                let delta = dy_lines.saturating_mul(-WHEEL_DELTA) as u32;
                                batch.push(mouse_input(0, 0, delta, MOUSEEVENTF_WHEEL));
                            }
                            if *dx_lines != 0 {
                                let delta = dx_lines.saturating_mul(WHEEL_DELTA) as u32;
                                batch.push(mouse_input(0, 0, delta, MOUSEEVENTF_HWHEEL));
                            }
                            send_inputs(&batch)?;
                            if let Some(obs) = &self.pointer_observer {
                                let _ = obs(
                                    Point::new(*x, *y),
                                    PointerObservation::Scroll {
                                        dx_lines: *dx_lines,
                                        dy_lines: *dy_lines,
                                    },
                                );
                            }
                        }
                        PlannedEvent::TypeChunk { text, .. } => {
                            let fg = check_foreground_uipi_gate(&mut last_ok_hwnd)?;
                            post_unicode_text(text.as_str(), fg, self.should_abort.as_ref())?;
                        }
                        PlannedEvent::KeyPress { combo } => {
                            let _fg = check_foreground_uipi_gate(&mut last_ok_hwnd)?;
                            let mut pressed_mods: Vec<&str> =
                                Vec::with_capacity(combo.modifiers.len());
                            let res = (|| -> Result<(), String> {
                                for m in &combo.modifiers {
                                    post_key_edge(m, true)?;
                                    pressed_mods.push(m.as_str());
                                }
                                post_key_edge(&combo.key, true)?;
                                let _ = post_key_edge(&combo.key, false);
                                Ok(())
                            })();
                            for m in pressed_mods.into_iter().rev() {
                                let _ = post_key_edge(m, false);
                            }
                            res?;
                        }
                        PlannedEvent::KeyDown { key } => {
                            let _fg = check_foreground_uipi_gate(&mut last_ok_hwnd)?;
                            post_key_edge(key, true)?;
                        }
                        PlannedEvent::KeyUp { key } => {
                            post_key_edge(key, false)?;
                        }
                        PlannedEvent::ElementPress { n } => {
                            let ax = self.ax.as_ref().ok_or("windows UIA backend unavailable")?;
                            ax.perform_press(*n)?;
                        }
                        PlannedEvent::ElementFocus { n } => {
                            let ax = self.ax.as_ref().ok_or("windows UIA backend unavailable")?;
                            ax.perform_focus(*n)?;
                        }
                        PlannedEvent::ElementType { n, text, .. } => {
                            let ax = self.ax.as_ref().ok_or("windows UIA backend unavailable")?;
                            ax.perform_type(*n, text.as_str())?;
                        }
                        PlannedEvent::OpenTarget { target } => {
                            open_target_shell_execute(target)?;
                        }
                        PlannedEvent::WaitMs { ms } => {
                            std::thread::sleep(Duration::from_millis((*ms).min(10_000)));
                        }
                        PlannedEvent::Noop => {}
                    }
                }
                Ok(ObservedVia::HidEvents)
            }
        }
    }

    fn release_all(&self, held: &mut HeldState) {
        for ev in held.let_go_events() {
            match ev {
                PlannedEvent::MouseUp { x, y, button } => {
                    if let Ok((nx, ny)) = normalize_virtual_desktop(x, y) {
                        let _ = send_inputs(&[
                            mouse_input(
                                nx,
                                ny,
                                0,
                                MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                            ),
                            mouse_input(0, 0, 0, button_flags(button, false)),
                        ]);
                    }
                }
                PlannedEvent::KeyUp { key } => {
                    let _ = post_key_edge(&key, false);
                }
                _ => {}
            }
        }
    }

    fn read_clipboard_text(
        &self,
        ax: &dyn AccessibilityBackend,
        max_bytes: usize,
    ) -> Result<Option<String>, String> {
        // Fail closed if focused element is secure or cannot be queried.
        if ax.is_focused_secure()? {
            return Err("focused UI element is secure or sensitive".to_string());
        }
        if max_bytes == 0 {
            return Ok(Some(String::new()));
        }
        if unsafe { OpenClipboard(null_mut()) } == 0 {
            return Err("OpenClipboard failed".to_string());
        }
        let _cb = ClipboardGuard;
        if has_concealed_clipboard_format() {
            return Err("clipboard contains concealed or password-manager data".to_string());
        }
        if unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT) } == 0 {
            return Ok(None);
        }
        let handle = unsafe { GetClipboardData(CF_UNICODETEXT) };
        if handle.is_null() {
            return Ok(None);
        }
        let global_bytes = unsafe { GlobalSize(handle) };
        let global_units = global_bytes / size_of::<u16>();
        if global_units == 0 {
            return Ok(Some(String::new()));
        }
        let ptr = unsafe { GlobalLock(handle) };
        if ptr.is_null() {
            return Err("GlobalLock failed on clipboard handle".to_string());
        }
        let _lock = GlobalLockGuard(handle);
        let wide_ptr = ptr.cast::<u16>();
        let max_units = max_bytes.saturating_mul(2).clamp(1, 262_144).min(global_units);
        let mut len = 0usize;
        while len < max_units {
            if unsafe { *wide_ptr.add(len) } == 0 {
                break;
            }
            len += 1;
        }
        let units = unsafe { std::slice::from_raw_parts(wide_ptr, len) };
        let decoded = String::from_utf16_lossy(units);
        Ok(Some(truncate_utf8_bytes(&decoded, max_bytes)))
    }
}

/// Checks whether `pid` is alive on Windows, treating `ERROR_ACCESS_DENIED` as alive
/// (matching Unix `EPERM` semantics) so crash-recovery never assumes an elevated/protected PID died.
pub fn is_pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if handle.is_null() {
        return unsafe { GetLastError() } == ERROR_ACCESS_DENIED;
    }
    let _guard = OwnedHandle(handle);
    unsafe { WaitForSingleObject(handle, 0) == WAIT_TIMEOUT }
}

/// Live Windows `ProcessProbe` reading process creation time in microseconds via `GetProcessTimes`.
/// Checks liveness via `WaitForSingleObject(handle, 0) == WAIT_TIMEOUT` so exited processes
/// with open handles are never reported as alive.
#[derive(Default)]
pub struct LiveWindowsProcessProbe;

impl ProcessProbe for LiveWindowsProcessProbe {
    fn start_time_us(&self, pid: u32) -> Option<i64> {
        if pid == 0 {
            return None;
        }
        let handle =
            unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, pid) };
        if handle.is_null() {
            return None;
        }
        let _guard = OwnedHandle(handle);
        if unsafe { WaitForSingleObject(handle, 0) } != WAIT_TIMEOUT {
            return None;
        }
        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        if unsafe { GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) } == 0
        {
            return None;
        }
        let ticks_100ns =
            (u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime);
        if ticks_100ns == 0 {
            return None;
        }
        // Convert 100ns intervals since 1601-01-01 to Unix epoch microseconds.
        const WINDOWS_TO_UNIX_EPOCH_100NS: u64 = 116_444_736_000_000_000;
        let unix_100ns = ticks_100ns.saturating_sub(WINDOWS_TO_UNIX_EPOCH_100NS);
        i64::try_from(unix_100ns / 10).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncates_utf8_cleanly_and_marks_extended_keys() {
        assert_eq!(truncate_utf8_bytes("hello", 3), "hel");
        assert_eq!(truncate_utf8_bytes("你好世界", 5), "你");
        assert!(is_extended_vk(0x25));
        assert!(is_extended_vk(0x2E));
        assert!(!is_extended_vk(0x41));
    }
}
