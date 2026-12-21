//! Dedicated STA COM worker thread for Windows UI Automation (`IUIAutomation`).
//!
//! Enforces strict traversal bounds, converts physical `CurrentBoundingRectangle` coordinates
//! into logical DIPs matching `LiveWindowsCapture`/`DisplayGeometry`, never calls
//! `ValuePattern::CurrentValue` on password/sensitive controls, validates live enabled/security/
//! staleness before every semantic action, shares discovered `secure_rects` with
//! `LiveWindowsCapture` and `AppState`, and verifies text writes via `judge_text_write_effect`.

use crate::uia::{is_uia_element_secure, normalize_uia_role};
use crate::{WINDOWS_DRIVE_TYPE_CHAR_LIMIT, win_capture, win_input::LiveWindowsProcessProbe};
use dive_action::{AccessibilityBackend, DeliveryOutcome, ProcessProbe, judge_text_write_effect};
use dive_capture::CaptureScope;
use dive_protocol::{AxElement, Rect};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern,
    IUIAutomationSelectionItemPattern, IUIAutomationTogglePattern, IUIAutomationTreeWalker,
    IUIAutomationValuePattern, UIA_InvokePatternId, UIA_SelectionItemPatternId,
    UIA_TogglePatternId, UIA_ValuePatternId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetForegroundWindow, GetWindowThreadProcessId, IsWindowVisible,
};
use windows::core::{BOOL, BSTR, Interface};

const MAX_ELEMENTS: usize = 150;
const MAX_DEPTH: usize = 10;
const MAX_NODES_VISITED: usize = 1_500;
const STALE_TOLERANCE_DIP: f64 = 2.0;
const UIA_REQUEST_TIMEOUT: Duration = Duration::from_secs(3);

enum UiaRequest {
    Snapshot {
        scope: CaptureScope,
        reply: mpsc::Sender<Result<(Vec<AxElement>, Vec<Rect>), String>>,
    },
    IsFocusedSecure {
        reply: mpsc::Sender<Result<bool, String>>,
    },
    Press {
        n: u32,
        reply: mpsc::Sender<Result<(), String>>,
    },
    Focus {
        n: u32,
        reply: mpsc::Sender<Result<(), String>>,
    },
    Type {
        n: u32,
        text: String,
        reply: mpsc::Sender<Result<(), String>>,
    },
}

struct ComInit;

impl Drop for ComInit {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

struct CachedElement {
    el: IUIAutomationElement,
    is_secure: bool,
    role: &'static str,
    name: Option<String>,
    frame: Rect,
    scale: f64,
}

fn rect_from_win_scaled(r: RECT, scale: f64) -> Rect {
    let inv = if scale.is_finite() && scale > 0.0 { 1.0 / scale } else { 1.0 };
    Rect::new(
        f64::from(r.left) * inv,
        f64::from(r.top) * inv,
        f64::from(r.right.saturating_sub(r.left).max(0)) * inv,
        f64::from(r.bottom.saturating_sub(r.top).max(0)) * inv,
    )
}

fn opt_non_empty(s: BSTR) -> Option<String> {
    let text = s.to_string();
    let trimmed = text.trim();
    if trimmed.is_empty() { None } else { Some(trimmed.to_string()) }
}

unsafe extern "system" fn find_pid_hwnd_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if lparam.0 == 0 {
            return BOOL(0);
        }
        let ctx = unsafe { &mut *(lparam.0 as *mut (u32, Option<HWND>)) };
        if !unsafe { IsWindowVisible(hwnd).as_bool() } {
            return BOOL(1);
        }
        let mut pid = 0u32;
        let _ = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid == ctx.0 {
            ctx.1 = Some(hwnd);
            return BOOL(0);
        }
        BOOL(1)
    }));
    res.unwrap_or(BOOL(0))
}

fn resolve_scope_hwnd(scope: CaptureScope) -> Result<HWND, String> {
    let own_pid = std::process::id();
    match scope {
        CaptureScope::FullScreen => {
            let hwnd = unsafe { GetForegroundWindow() };
            if hwnd.0.is_null() {
                return Err("no foreground window available for UIA".to_string());
            }
            let mut fg_pid = 0u32;
            let _ = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut fg_pid)) };
            if fg_pid == own_pid {
                return Err("foreground window belongs to MateDive itself".to_string());
            }
            Ok(hwnd)
        }
        CaptureScope::Private(binding) => {
            if binding.pid == own_pid {
                return Err("refusing to target MateDive's own process".to_string());
            }
            let live_start = LiveWindowsProcessProbe
                .start_time_us(binding.pid)
                .ok_or_else(|| format!("target pid {} is not alive or unreadable", binding.pid))?;
            if live_start != binding.start_time_us {
                return Err(format!("target pid {} identity changed (PID reused)", binding.pid));
            }
            let mut ctx: (u32, Option<HWND>) = (binding.pid, None);
            let _ = unsafe { EnumWindows(Some(find_pid_hwnd_cb), LPARAM((&raw mut ctx) as isize)) };
            ctx.1.ok_or_else(|| format!("no visible window found for pid {}", binding.pid))
        }
    }
}

struct ElementMeta {
    secure: bool,
    ct_id: i32,
    name: Option<String>,
    auto_id: Option<String>,
    help: Option<String>,
}

fn inspect_element_meta(el: &IUIAutomationElement) -> Result<ElementMeta, String> {
    let ct = unsafe { el.CurrentControlType() }
        .map_err(|e| format!("UIA CurrentControlType failed: {e}"))?;
    let is_pwd = unsafe { el.CurrentIsPassword() }
        .map(|b| b.as_bool())
        .map_err(|e| format!("UIA CurrentIsPassword failed: {e}"))?;
    let name = unsafe { el.CurrentName() }.ok().and_then(opt_non_empty);
    let auto_id = unsafe { el.CurrentAutomationId() }.ok().and_then(opt_non_empty);
    let help = unsafe { el.CurrentHelpText() }.ok().and_then(opt_non_empty);
    let secure = is_uia_element_secure(is_pwd, ct.0, name.as_deref(), auto_id.as_deref())
        || help.as_deref().is_some_and(dive_safety::is_sensitive_field);
    Ok(ElementMeta { secure, ct_id: ct.0, name, auto_id, help })
}

fn read_value_pattern_text(el: &IUIAutomationElement) -> Option<String> {
    let unk = unsafe { el.GetCurrentPattern(UIA_ValuePatternId).ok()? };
    let val_pat: IUIAutomationValuePattern = unk.cast().ok()?;
    let bstr = unsafe { val_pat.CurrentValue().ok()? };
    Some(bstr.to_string())
}

fn verify_live_element_ok(cached: &CachedElement, n: u32) -> Result<(), String> {
    if cached.is_secure {
        return Err("refusing action on secure UIA element".to_string());
    }
    let meta = inspect_element_meta(&cached.el)?;
    if meta.secure {
        return Err("refusing action on secure UIA element".to_string());
    }
    let enabled = unsafe { cached.el.CurrentIsEnabled() }
        .map(|b| b.as_bool())
        .map_err(|e| format!("UIA CurrentIsEnabled failed: {e}"))?;
    if !enabled {
        return Err(format!("UIA element #{n} is disabled"));
    }
    let live_role = normalize_uia_role(meta.ct_id, None);
    if live_role != cached.role {
        return Err(format!("UIA element #{n} is stale (role changed)"));
    }
    if meta.name != cached.name {
        return Err(format!("UIA element #{n} is stale (name changed)"));
    }
    let live_bounds = unsafe { cached.el.CurrentBoundingRectangle() }
        .map(|r| rect_from_win_scaled(r, cached.scale))
        .map_err(|e| format!("UIA CurrentBoundingRectangle failed: {e}"))?;
    if (live_bounds.x - cached.frame.x).abs() > STALE_TOLERANCE_DIP
        || (live_bounds.y - cached.frame.y).abs() > STALE_TOLERANCE_DIP
        || (live_bounds.w - cached.frame.w).abs() > STALE_TOLERANCE_DIP
        || (live_bounds.h - cached.frame.h).abs() > STALE_TOLERANCE_DIP
    {
        return Err(format!("UIA element #{n} is stale (bounds drifted)"));
    }
    Ok(())
}

fn walk_window(
    automation: &IUIAutomation,
    walker: &IUIAutomationTreeWalker,
    hwnd: HWND,
    cache: &mut HashMap<u32, CachedElement>,
) -> Result<(Vec<AxElement>, Vec<Rect>), String> {
    cache.clear();
    let scale = win_capture::window_dpi_scale(hwnd.0 as isize)?;
    let root = unsafe { automation.ElementFromHandle(hwnd) }
        .map_err(|e| format!("UIA ElementFromHandle failed: {e}"))?;

    let mut out = Vec::new();
    let mut secure = Vec::new();
    let mut stack: Vec<(IUIAutomationElement, usize)> = vec![(root, 0)];
    let mut visited = 0usize;
    let mut next_id = 1u32;

    while let Some((node, depth)) = stack.pop() {
        if visited >= MAX_NODES_VISITED || out.len() >= MAX_ELEMENTS {
            break;
        }
        visited += 1;

        let Ok(meta) = inspect_element_meta(&node) else {
            continue;
        };
        let bounds =
            unsafe { node.CurrentBoundingRectangle() }.ok().map(|r| rect_from_win_scaled(r, scale));
        if meta.secure {
            if let Some(r) = bounds
                && r.w > 0.0
                && r.h > 0.0
            {
                secure.push(r);
            }
            // Privacy invariant: NEVER descend into or read values from secure elements.
            continue;
        }

        let role = normalize_uia_role(meta.ct_id, None);
        if let Some(frame) = bounds
            && frame.w > 0.0
            && frame.h > 0.0
            && role != "other"
            && role != "window"
        {
            let enabled = unsafe { node.CurrentIsEnabled() }.map(|b| b.as_bool()).unwrap_or(false);
            let n = next_id;
            next_id = next_id.saturating_add(1);
            out.push(AxElement {
                n,
                role: role.to_string(),
                title: meta.name.clone(),
                label: meta.name.clone(),
                placeholder: None,
                id: meta.auto_id,
                value: None, // Never dump raw field contents into AX prompt snapshots.
                help: meta.help,
                ancestor: None,
                dialog: None,
                frame,
                enabled,
                layer: None,
            });
            cache.insert(
                n,
                CachedElement {
                    el: node.clone(),
                    is_secure: false,
                    role,
                    name: meta.name,
                    frame,
                    scale,
                },
            );
        }

        if depth < MAX_DEPTH {
            let mut child_opt = unsafe { walker.GetFirstChildElement(&node) }.ok();
            let mut children = Vec::new();
            while let Some(child) = child_opt {
                if visited + children.len() >= MAX_NODES_VISITED {
                    break;
                }
                let next_sib = unsafe { walker.GetNextSiblingElement(&child) }.ok();
                children.push(child);
                child_opt = next_sib;
            }
            for child in children.into_iter().rev() {
                stack.push((child, depth + 1));
            }
        }
    }

    Ok((out, secure))
}

fn run_sta_worker(rx: mpsc::Receiver<UiaRequest>) {
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    if hr.is_err() {
        return;
    }
    let _com = ComInit;

    let Ok(automation): Result<IUIAutomation, _> =
        (unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) })
    else {
        return;
    };
    let Ok(walker) = (unsafe { automation.ControlViewWalker() }) else {
        return;
    };

    // Cached COM elements stay strictly on the STA worker thread (soundness invariant).
    let mut cache: HashMap<u32, CachedElement> = HashMap::new();

    while let Ok(req) = rx.recv() {
        match req {
            UiaRequest::Snapshot { scope, reply } => {
                let res = resolve_scope_hwnd(scope)
                    .and_then(|hwnd| walk_window(&automation, &walker, hwnd, &mut cache));
                if res.is_err() {
                    cache.clear();
                }
                let _ = reply.send(res);
            }
            UiaRequest::IsFocusedSecure { reply } => {
                let res = (|| -> Result<bool, String> {
                    let focused = unsafe { automation.GetFocusedElement() }
                        .map_err(|e| format!("UIA GetFocusedElement failed: {e}"))?;
                    Ok(inspect_element_meta(&focused)?.secure)
                })();
                let _ = reply.send(res);
            }
            UiaRequest::Press { n, reply } => {
                let res = (|| -> Result<(), String> {
                    let cached = cache
                        .get(&n)
                        .ok_or_else(|| format!("unknown or stale UIA element #{n}"))?;
                    verify_live_element_ok(cached, n)?;
                    if let Ok(unk) = unsafe { cached.el.GetCurrentPattern(UIA_InvokePatternId) }
                        && let Ok(pat) = unk.cast::<IUIAutomationInvokePattern>()
                    {
                        return unsafe { pat.Invoke() }
                            .map_err(|e| format!("UIA Invoke failed: {e}"));
                    }
                    if let Ok(unk) = unsafe { cached.el.GetCurrentPattern(UIA_TogglePatternId) }
                        && let Ok(pat) = unk.cast::<IUIAutomationTogglePattern>()
                    {
                        return unsafe { pat.Toggle() }
                            .map_err(|e| format!("UIA Toggle failed: {e}"));
                    }
                    if let Ok(unk) =
                        unsafe { cached.el.GetCurrentPattern(UIA_SelectionItemPatternId) }
                        && let Ok(pat) = unk.cast::<IUIAutomationSelectionItemPattern>()
                    {
                        return unsafe { pat.Select() }
                            .map_err(|e| format!("UIA Select failed: {e}"));
                    }
                    Err(format!("element #{n} does not expose Invoke/Toggle/Select pattern"))
                })();
                let _ = reply.send(res);
            }
            UiaRequest::Focus { n, reply } => {
                let res = (|| -> Result<(), String> {
                    let cached = cache
                        .get(&n)
                        .ok_or_else(|| format!("unknown or stale UIA element #{n}"))?;
                    verify_live_element_ok(cached, n)?;
                    unsafe { cached.el.SetFocus() }.map_err(|e| format!("UIA SetFocus failed: {e}"))
                })();
                let _ = reply.send(res);
            }
            UiaRequest::Type { n, text, reply } => {
                let res = (|| -> Result<(), String> {
                    if text.chars().count() > WINDOWS_DRIVE_TYPE_CHAR_LIMIT {
                        return Err(format!(
                            "text exceeds Windows typing limit ({WINDOWS_DRIVE_TYPE_CHAR_LIMIT})"
                        ));
                    }
                    let cached = cache
                        .get(&n)
                        .ok_or_else(|| format!("unknown or stale UIA element #{n}"))?;
                    verify_live_element_ok(cached, n)?;
                    let unk = unsafe { cached.el.GetCurrentPattern(UIA_ValuePatternId) }
                        .map_err(|e| format!("element #{n} has no ValuePattern: {e}"))?;
                    let pat: IUIAutomationValuePattern =
                        unk.cast().map_err(|e| format!("ValuePattern cast failed: {e}"))?;
                    let is_ro = unsafe { pat.CurrentIsReadOnly() }
                        .map(|b| b.as_bool())
                        .map_err(|e| format!("UIA CurrentIsReadOnly failed: {e}"))?;
                    if is_ro {
                        return Err(format!("UIA element #{n} is read-only"));
                    }
                    let before = read_value_pattern_text(&cached.el);
                    let bstr = BSTR::from(text.as_str());
                    unsafe { pat.SetValue(&bstr) }
                        .map_err(|e| format!("UIA SetValue failed: {e}"))?;
                    let after = read_value_pattern_text(&cached.el);
                    match judge_text_write_effect(&text, before.as_deref(), after.as_deref(), false)
                    {
                        DeliveryOutcome::NotDelivered => {
                            Err("UIA SetValue did not persist (value unchanged)".to_string())
                        }
                        DeliveryOutcome::Verified | DeliveryOutcome::DeliveredUnverified => Ok(()),
                    }
                })();
                let _ = reply.send(res);
            }
        }
    }
}

/// Thread-safe handle to the dedicated STA COM UI Automation worker.
#[derive(Clone)]
pub struct LiveWindowsAccessibility {
    tx: mpsc::SyncSender<UiaRequest>,
    secure_rects: Arc<Mutex<Vec<Rect>>>,
}

impl LiveWindowsAccessibility {
    pub fn new(secure_rects: Arc<Mutex<Vec<Rect>>>) -> Self {
        let (tx, rx) = mpsc::sync_channel::<UiaRequest>(32);
        let _ = thread::Builder::new().name("matedive-win-uia".to_string()).spawn(move || {
            run_sta_worker(rx);
        });
        Self { tx, secure_rects }
    }

    fn send_req<T>(
        &self,
        build: impl FnOnce(mpsc::Sender<Result<T, String>>) -> UiaRequest,
    ) -> Result<T, String> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx
            .try_send(build(reply_tx))
            .map_err(|_| "UIA worker queue unavailable or full".to_string())?;
        reply_rx
            .recv_timeout(UIA_REQUEST_TIMEOUT)
            .map_err(|_| "UIA worker request timed out".to_string())?
    }

    fn snapshot(&self, scope: CaptureScope) -> Result<(Vec<AxElement>, Vec<Rect>), String> {
        match self.send_req(|reply| UiaRequest::Snapshot { scope, reply }) {
            Ok((els, sec)) => {
                *self.secure_rects.lock() = sec.clone();
                Ok((els, sec))
            }
            Err(err) => {
                self.secure_rects.lock().clear();
                Err(err)
            }
        }
    }
}

impl AccessibilityBackend for LiveWindowsAccessibility {
    fn elements(&self, scope: CaptureScope) -> Vec<AxElement> {
        self.snapshot(scope).map(|(els, _)| els).unwrap_or_default()
    }

    /// Returns cached secure rects from the latest `elements()` snapshot without re-walking
    /// UIA or mutating element handle mappings out from under an active `ElementTable`.
    fn secure_rects(&self, _scope: CaptureScope) -> Vec<Rect> {
        self.secure_rects.lock().clone()
    }

    fn is_focused_secure(&self) -> Result<bool, String> {
        self.send_req(|reply| UiaRequest::IsFocusedSecure { reply })
    }

    fn perform_press(&self, n: u32) -> Result<(), String> {
        self.send_req(|reply| UiaRequest::Press { n, reply })
    }

    fn perform_focus(&self, n: u32) -> Result<(), String> {
        self.send_req(|reply| UiaRequest::Focus { n, reply })
    }

    fn perform_type(&self, n: u32, text: &str) -> Result<(), String> {
        self.send_req(|reply| UiaRequest::Type { n, text: text.to_string(), reply })
    }
}
