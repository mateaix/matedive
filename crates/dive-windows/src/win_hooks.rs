//! Low-level Win32 physical input takeover & double-Escape kill-switch hooks
//! (`WH_MOUSE_LL` + `WH_KEYBOARD_LL`) running on a dedicated message-loop thread with
//! an asynchronous dispatch thread so `LowLevelHooksTimeout` can never silently unhook us.

use crate::win_input::WINDOWS_EVENT_TAG;
use dive_protocol::Platform;
use dive_safety::{EVENT_TAG, InputArbiter, InterruptAction, UserInputEvent, escape_keycode_for};
use parking_lot::Mutex;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, OnceLock, mpsc};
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

pub type WindowsHookCallback = Arc<dyn Fn(InterruptAction) + Send + Sync>;

struct HookShared {
    arbiter: Arc<InputArbiter>,
    agent_busy: Arc<AtomicBool>,
    dispatch_tx: mpsc::Sender<InterruptAction>,
}

static HOOK_STATE: OnceLock<Mutex<Option<Arc<HookShared>>>> = OnceLock::new();

fn hook_slot() -> &'static Mutex<Option<Arc<HookShared>>> {
    HOOK_STATE.get_or_init(|| Mutex::new(None))
}

unsafe extern "system" fn mouse_ll_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if code >= 0 && lparam != 0 {
            let info = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
            // Clone & drop the MutexGuard IMMEDIATELY before doing any work.
            let state = hook_slot().lock().clone();
            if let Some(state) = state {
                let busy = state.agent_busy.load(Ordering::Acquire);
                if !busy {
                    // Lock-free fast-path when already idle (high-polling gaming mice).
                    state.arbiter.reset_moves();
                    return;
                }
                let tag = if info.dwExtraInfo == WINDOWS_EVENT_TAG { EVENT_TAG } else { 0 };
                let at = Instant::now();
                let msg = wparam as u32;
                let ev = match msg {
                    WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN => {
                        Some(UserInputEvent::MouseDown { tag, at })
                    }
                    WM_MOUSEWHEEL | WM_MOUSEHWHEEL => Some(UserInputEvent::Scroll { tag, at }),
                    WM_MOUSEMOVE => Some(UserInputEvent::MouseMove {
                        x: f64::from(info.pt.x),
                        y: f64::from(info.pt.y),
                        tag,
                        at,
                    }),
                    _ => None,
                };
                if let Some(ev) = ev {
                    let pt = Some((f64::from(info.pt.x), f64::from(info.pt.y)));
                    let action = state.arbiter.handle_at(ev, busy, pt);
                    if action != InterruptAction::Ignore {
                        let _ = state.dispatch_tx.send(action);
                    }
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
            let msg = wparam as u32;
            if msg != WM_KEYDOWN && msg != WM_SYSKEYDOWN {
                return;
            }
            let state = hook_slot().lock().clone();
            if let Some(state) = state {
                let busy = state.agent_busy.load(Ordering::Acquire);
                let is_esc = info.vkCode == u32::from(VK_ESCAPE);
                if !busy && !is_esc {
                    state.arbiter.reset_moves();
                    return;
                }
                // Only filter MateDive's own injected events (`WINDOWS_EVENT_TAG`). Remote/assistive
                // input (RDP, On-Screen Keyboard, Voice Access) remains able to trigger Esc ×2 stop.
                let tag = if info.dwExtraInfo == WINDOWS_EVENT_TAG { EVENT_TAG } else { 0 };
                let keycode = if is_esc { escape_keycode_for(Platform::Windows) } else { 0 };
                let action = state
                    .arbiter
                    .handle(UserInputEvent::KeyDown { keycode, tag, at: Instant::now() }, busy);
                if action != InterruptAction::Ignore {
                    let _ = state.dispatch_tx.send(action);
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

/// Handle managing the lifetime of the Windows low-level takeover & double-Esc kill-switch hooks
/// and their off-hook asynchronous dispatch thread.
pub struct WindowsInputHookHandle {
    thread_id: Arc<AtomicU32>,
    active: Arc<AtomicBool>,
    aborted: Arc<AtomicBool>,
    hook_join: Option<JoinHandle<()>>,
    dispatch_join: Option<JoinHandle<()>>,
}

impl WindowsInputHookHandle {
    pub fn start(
        arbiter: Arc<InputArbiter>,
        agent_busy: Arc<AtomicBool>,
        active_flag: Arc<AtomicBool>,
        callback: WindowsHookCallback,
    ) -> Result<Self, String> {
        let (dispatch_tx, dispatch_rx) = mpsc::channel::<InterruptAction>();
        let shared = Arc::new(HookShared { arbiter, agent_busy: agent_busy.clone(), dispatch_tx });
        let failsafe_tx = shared.dispatch_tx.clone();
        {
            let mut slot = hook_slot().lock();
            if slot.is_some() {
                return Err("windows input hooks are already active".to_string());
            }
            *slot = Some(shared);
        }

        let dispatch_join = thread::Builder::new()
            .name("matedive-win-hook-dispatch".to_string())
            .spawn(move || {
                while let Ok(action) = dispatch_rx.recv() {
                    let _ = catch_unwind(AssertUnwindSafe(|| {
                        callback(action);
                    }));
                }
            })
            .map_err(|e| {
                *hook_slot().lock() = None;
                format!("failed to spawn windows hook dispatch thread: {e}")
            })?;

        let (ready_tx, ready_rx) = mpsc::channel::<Result<u32, String>>();
        let thread_id = Arc::new(AtomicU32::new(0));
        let aborted = Arc::new(AtomicBool::new(false));
        let tid_out = thread_id.clone();
        let active_clone = active_flag.clone();
        let aborted_clone = aborted.clone();

        let hook_join =
            match thread::Builder::new().name("matedive-win-hooks".to_string()).spawn(move || {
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
                    if rc < 0 {
                        // Fail-safe: never spin on GetMessageW error; stop active run if hooks died.
                        active_clone.store(false, Ordering::SeqCst);
                        if agent_busy.load(Ordering::Acquire) {
                            let _ = failsafe_tx.send(InterruptAction::KillAll);
                        }
                        break;
                    }
                    if rc == 0 || aborted_clone.load(Ordering::SeqCst) {
                        break;
                    }
                    unsafe {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                active_clone.store(false, Ordering::SeqCst);
                *hook_slot().lock() = None;
            }) {
                Ok(j) => j,
                Err(e) => {
                    *hook_slot().lock() = None;
                    let _ = dispatch_join.join();
                    return Err(format!("failed to spawn windows hook thread: {e}"));
                }
            };

        match ready_rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok(_tid)) => Ok(Self {
                thread_id,
                active: active_flag,
                aborted,
                hook_join: Some(hook_join),
                dispatch_join: Some(dispatch_join),
            }),
            Ok(Err(err)) => {
                *hook_slot().lock() = None;
                let _ = hook_join.join();
                let _ = dispatch_join.join();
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
                let _ = hook_join.join();
                let _ = dispatch_join.join();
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
        if let Some(j) = self.hook_join.take() {
            let _ = j.join();
        }
        self.active.store(false, Ordering::SeqCst);
        // Dropping `HookShared` closes `dispatch_tx`, allowing the dispatch thread to exit cleanly.
        *hook_slot().lock() = None;
        if let Some(d) = self.dispatch_join.take() {
            let _ = d.join();
        }
    }
}
