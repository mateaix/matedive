//! Low-level Win32 physical input takeover & double-Escape kill-switch hooks
//! (`WH_MOUSE_LL` + `WH_KEYBOARD_LL`) running on a dedicated message-loop thread.

use crate::win_input::WINDOWS_EVENT_TAG;
use dive_safety::InterruptAction;
use parking_lot::Mutex;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, HHOOK, KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT,
    PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SetWindowsHookExW, TranslateMessage,
    UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MBUTTONDOWN,
    WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_QUIT, WM_RBUTTONDOWN, WM_SYSKEYDOWN,
    WM_XBUTTONDOWN,
};

const MOVE_DEADBAND_PX: u32 = 12;
const DOUBLE_ESC_WINDOW: Duration = Duration::from_millis(1_000);

pub type WindowsHookCallback = Arc<dyn Fn(InterruptAction) + Send + Sync>;

struct HookShared {
    agent_busy: Arc<AtomicBool>,
    callback: WindowsHookCallback,
    last_esc: Mutex<Option<Instant>>,
    last_pt: Mutex<Option<(i32, i32)>>,
}

static HOOK_STATE: OnceLock<Mutex<Option<Arc<HookShared>>>> = OnceLock::new();

fn hook_slot() -> &'static Mutex<Option<Arc<HookShared>>> {
    HOOK_STATE.get_or_init(|| Mutex::new(None))
}

unsafe extern "system" fn mouse_ll_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if code >= 0 && lparam != 0 {
            let info = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
            // Clone & drop the MutexGuard IMMEDIATELY before invoking callbacks or locking state
            // to eliminate deadlock / re-entrancy hazards.
            let state = hook_slot().lock().clone();
            if let Some(state) = state {
                let is_own_synthetic = info.dwExtraInfo == WINDOWS_EVENT_TAG;
                let msg = wparam as u32;
                if is_own_synthetic {
                    if msg == WM_MOUSEMOVE {
                        *state.last_pt.lock() = Some((info.pt.x, info.pt.y));
                    }
                    return;
                }
                let triggered = match msg {
                    WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN
                    | WM_MOUSEWHEEL | WM_MOUSEHWHEEL => true,
                    WM_MOUSEMOVE => {
                        let mut last = state.last_pt.lock();
                        let moved = match *last {
                            Some((lx, ly)) => {
                                info.pt.x.abs_diff(lx) > MOVE_DEADBAND_PX
                                    || info.pt.y.abs_diff(ly) > MOVE_DEADBAND_PX
                            }
                            None => false,
                        };
                        if moved || last.is_none() {
                            *last = Some((info.pt.x, info.pt.y));
                        }
                        moved
                    }
                    _ => false,
                };
                if triggered && state.agent_busy.load(Ordering::SeqCst) {
                    (state.callback)(InterruptAction::Interrupt);
                }
            }
        }
    }));
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

unsafe extern "system" fn keyboard_ll_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if code >= 0 && lparam != 0 {
            let info = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
            // Only filter MateDive's own injected events (`WINDOWS_EVENT_TAG`). Remote/assistive
            // input (RDP, On-Screen Keyboard, Voice Access) remains able to trigger Esc ×2 stop.
            if info.dwExtraInfo == WINDOWS_EVENT_TAG {
                return;
            }
            let msg = wparam as u32;
            if msg != WM_KEYDOWN && msg != WM_SYSKEYDOWN {
                return;
            }
            // Drop MutexGuard IMMEDIATELY before invoking callback.
            let state = hook_slot().lock().clone();
            if let Some(state) = state {
                if info.vkCode == u32::from(VK_ESCAPE) {
                    let now = Instant::now();
                    let mut last = state.last_esc.lock();
                    let is_double =
                        last.is_some_and(|t| now.duration_since(t) <= DOUBLE_ESC_WINDOW);
                    if is_double {
                        *last = None;
                        drop(last);
                        (state.callback)(InterruptAction::KillAll);
                    } else {
                        *last = Some(now);
                        drop(last);
                        if state.agent_busy.load(Ordering::SeqCst) {
                            (state.callback)(InterruptAction::Interrupt);
                        }
                    }
                } else if state.agent_busy.load(Ordering::SeqCst) {
                    (state.callback)(InterruptAction::Interrupt);
                }
            }
        }
    }));
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

struct HookGuard(HHOOK);

impl Drop for HookGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = UnhookWindowsHookEx(self.0);
            }
        }
    }
}

/// Handle managing the lifetime of the Windows low-level takeover & double-Esc kill-switch hooks.
pub struct WindowsInputHookHandle {
    thread_id: Arc<AtomicU32>,
    active: Arc<AtomicBool>,
    aborted: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl WindowsInputHookHandle {
    pub fn start(
        agent_busy: Arc<AtomicBool>,
        active_flag: Arc<AtomicBool>,
        callback: WindowsHookCallback,
    ) -> Result<Self, String> {
        let shared = Arc::new(HookShared {
            agent_busy,
            callback,
            last_esc: Mutex::new(None),
            last_pt: Mutex::new(None),
        });
        {
            let mut slot = hook_slot().lock();
            if slot.is_some() {
                return Err("windows input hooks are already active".to_string());
            }
            *slot = Some(shared);
        }

        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<u32, String>>();
        let thread_id = Arc::new(AtomicU32::new(0));
        let aborted = Arc::new(AtomicBool::new(false));
        let tid_out = thread_id.clone();
        let active_clone = active_flag.clone();
        let aborted_clone = aborted.clone();

        let join = thread::Builder::new()
            .name("matedive-win-hooks".to_string())
            .spawn(move || {
                if aborted_clone.load(Ordering::SeqCst) {
                    return;
                }
                let tid = unsafe { GetCurrentThreadId() };
                // Force creation of this thread's Win32 message queue before signaling ready.
                let mut msg = MSG::default();
                unsafe {
                    let _ = PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
                }
                let hmod = unsafe { GetModuleHandleW(std::ptr::null()) };
                let mouse = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_ll_proc), hmod, 0) };
                if mouse.is_null() {
                    *hook_slot().lock() = None;
                    let _ = ready_tx.send(Err("SetWindowsHookExW(WH_MOUSE_LL) failed".to_string()));
                    return;
                }
                let _mouse_guard = HookGuard(mouse);
                let kb =
                    unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_ll_proc), hmod, 0) };
                if kb.is_null() {
                    *hook_slot().lock() = None;
                    let _ =
                        ready_tx.send(Err("SetWindowsHookExW(WH_KEYBOARD_LL) failed".to_string()));
                    return;
                }
                let _kb_guard = HookGuard(kb);

                tid_out.store(tid, Ordering::SeqCst);
                if aborted_clone.load(Ordering::SeqCst) {
                    *hook_slot().lock() = None;
                    return;
                }
                active_clone.store(true, Ordering::SeqCst);
                let _ = ready_tx.send(Ok(tid));

                loop {
                    let rc = unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
                    if rc <= 0 || aborted_clone.load(Ordering::SeqCst) {
                        break;
                    }
                    unsafe {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                active_clone.store(false, Ordering::SeqCst);
                *hook_slot().lock() = None;
            })
            .map_err(|e| {
                *hook_slot().lock() = None;
                format!("failed to spawn windows hook thread: {e}")
            })?;

        match ready_rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok(_tid)) => Ok(Self { thread_id, active: active_flag, aborted, join: Some(join) }),
            Ok(Err(err)) => {
                let _ = join.join();
                Err(err)
            }
            Err(_) => {
                aborted.store(true, Ordering::SeqCst);
                active_flag.store(false, Ordering::SeqCst);
                let tid = thread_id.load(Ordering::SeqCst);
                if tid != 0 {
                    unsafe {
                        let _ = PostThreadMessageW(tid, WM_QUIT, 0, 0);
                    }
                }
                *hook_slot().lock() = None;
                Err("windows hook thread startup timed out".to_string())
            }
        }
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }
}

impl Drop for WindowsInputHookHandle {
    fn drop(&mut self) {
        self.aborted.store(true, Ordering::SeqCst);
        let tid = self.thread_id.load(Ordering::SeqCst);
        if tid != 0 {
            unsafe {
                let _ = PostThreadMessageW(tid, WM_QUIT, 0, 0);
            }
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
        self.active.store(false, Ordering::SeqCst);
        *hook_slot().lock() = None;
    }
}
