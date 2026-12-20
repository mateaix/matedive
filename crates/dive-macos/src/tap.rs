use crate::permissions::check_permissions;
use dive_safety::{InputArbiter, InterruptAction, UserInputEvent};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Instant;

pub type TapCallback = Arc<dyn Fn(InterruptAction) + Send + Sync>;

#[cfg(target_os = "macos")]
struct RetainedRunLoop(objc2_core_foundation::CFRetained<objc2_core_foundation::CFRunLoop>);

#[cfg(target_os = "macos")]
unsafe impl Send for RetainedRunLoop {}
#[cfg(target_os = "macos")]
unsafe impl Sync for RetainedRunLoop {}

/// Listen-only macOS `CGEventTap` feeding untagged human input into `dive_safety::InputArbiter`
/// for real system-wide double-Esc kill switch and human-interrupt detection.
/// Uses retained `CFRunLoop` + timed `run_in_mode` + `extern "C"` `catch_unwind` +
/// explicit tap disable/invalidate before freeing callback context.
pub struct MacInputTap {
    running: Arc<AtomicBool>,
    #[cfg(target_os = "macos")]
    run_loop: Arc<parking_lot::Mutex<Option<RetainedRunLoop>>>,
    thread: Option<JoinHandle<()>>,
}

impl MacInputTap {
    pub fn start(
        arbiter: Arc<InputArbiter>,
        agent_busy: Arc<AtomicBool>,
        on_action: TapCallback,
    ) -> Result<Self, String> {
        if !check_permissions().listen_events {
            return Err("input monitoring permission required".to_string());
        }
        let running = Arc::new(AtomicBool::new(true));

        #[cfg(target_os = "macos")]
        {
            let run_loop = Arc::new(parking_lot::Mutex::new(None));
            let rl_slot = run_loop.clone();
            let flag = running.clone();

            let handle = std::thread::Builder::new()
                .name("matedive-event-tap".to_string())
                .spawn(move || {
                    tap_thread(arbiter, agent_busy, on_action, flag, rl_slot);
                })
                .map_err(|e| format!("failed to spawn event tap thread: {e}"))?;
            Ok(Self { running, run_loop, thread: Some(handle) })
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (arbiter, agent_busy, on_action, Instant::now());
            Ok(Self { running, thread: None })
        }
    }

    pub fn stop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        #[cfg(target_os = "macos")]
        {
            if let Some(rl) = self.run_loop.lock().take() {
                objc2_core_foundation::CFRunLoop::stop(&rl.0);
            }
        }
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }
}

impl Drop for MacInputTap {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(target_os = "macos")]
struct TapCtx {
    arbiter: Arc<InputArbiter>,
    agent_busy: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    on_action: TapCallback,
    tap_ptr: usize,
}

#[cfg(target_os = "macos")]
fn tap_thread(
    arbiter: Arc<InputArbiter>,
    agent_busy: Arc<AtomicBool>,
    on_action: TapCallback,
    running: Arc<AtomicBool>,
    rl_slot: Arc<parking_lot::Mutex<Option<RetainedRunLoop>>>,
) {
    use objc2_core_foundation::{
        CFMachPort, CFRunLoop, kCFRunLoopCommonModes, kCFRunLoopDefaultMode,
    };
    use objc2_core_graphics::{
        CGEvent, CGEventField, CGEventMask, CGEventTapLocation, CGEventTapOptions,
        CGEventTapPlacement, CGEventTapProxy, CGEventType,
    };
    use std::ffi::c_void;

    unsafe extern "C-unwind" fn callback(
        _proxy: CGEventTapProxy,
        ev_type: CGEventType,
        ev_ptr: std::ptr::NonNull<CGEvent>,
        user_info: *mut c_void,
    ) -> *mut CGEvent {
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if user_info.is_null() {
                return;
            }
            let ev = unsafe { ev_ptr.as_ref() };
            let ctx = unsafe { &*(user_info as *const TapCtx) };

            if ev_type == CGEventType::TapDisabledByTimeout {
                if ctx.running.load(Ordering::Acquire) && ctx.tap_ptr != 0 {
                    let port = ctx.tap_ptr as *mut CFMachPort;
                    CGEvent::tap_enable(unsafe { &*port }, true);
                }
                return;
            }
            if ev_type == CGEventType::TapDisabledByUserInput {
                return;
            }

            let tag = CGEvent::integer_value_field(Some(ev), CGEventField::EventSourceUserData);
            let at = Instant::now();
            let parsed = match ev_type {
                CGEventType::KeyDown => {
                    let kc =
                        CGEvent::integer_value_field(Some(ev), CGEventField::KeyboardEventKeycode)
                            as u16;
                    Some(UserInputEvent::KeyDown { keycode: kc, tag, at })
                }
                CGEventType::LeftMouseDown | CGEventType::RightMouseDown => {
                    Some(UserInputEvent::MouseDown { tag, at })
                }
                CGEventType::ScrollWheel => Some(UserInputEvent::Scroll { tag, at }),
                _ => None,
            };

            if let Some(input_ev) = parsed {
                let busy = ctx.agent_busy.load(Ordering::Relaxed);
                let action = ctx.arbiter.handle(input_ev, busy);
                if action != InterruptAction::Ignore {
                    (ctx.on_action)(action);
                }
            }
        }));
        let _ = res;
        ev_ptr.as_ptr()
    }

    let mask: CGEventMask = (1u64 << CGEventType::KeyDown.0)
        | (1u64 << CGEventType::LeftMouseDown.0)
        | (1u64 << CGEventType::RightMouseDown.0)
        | (1u64 << CGEventType::ScrollWheel.0);

    let ctx_box =
        Box::new(TapCtx { arbiter, agent_busy, running: running.clone(), on_action, tap_ptr: 0 });
    let ctx_ptr = Box::into_raw(ctx_box);

    let Some(tap) = (unsafe {
        CGEvent::tap_create(
            CGEventTapLocation::SessionEventTap,
            CGEventTapPlacement::HeadInsertEventTap,
            CGEventTapOptions::ListenOnly,
            mask,
            Some(callback),
            ctx_ptr.cast(),
        )
    }) else {
        unsafe { drop(Box::from_raw(ctx_ptr)) };
        running.store(false, Ordering::SeqCst);
        return;
    };

    unsafe {
        (*ctx_ptr).tap_ptr = objc2_core_foundation::CFRetained::as_ptr(&tap).as_ptr() as usize;
    }

    if let Some(source) = CFMachPort::new_run_loop_source(None, Some(&tap), 0)
        && let Some(rl) = CFRunLoop::current()
    {
        *rl_slot.lock() = Some(RetainedRunLoop(rl.clone()));
        unsafe {
            rl.add_source(Some(&source), kCFRunLoopCommonModes);
        }
        CGEvent::tap_enable(&tap, true);
        // Short timed run-in-mode loop eliminates startup/shutdown stop() TOCTOU deadlock.
        while running.load(Ordering::Acquire) {
            unsafe {
                let _ = CFRunLoop::run_in_mode(kCFRunLoopDefaultMode, 0.25, false);
            }
        }
        // Teardown tap & source BEFORE freeing ctx_ptr!
        CGEvent::tap_enable(&tap, false);
        unsafe {
            rl.remove_source(Some(&source), kCFRunLoopCommonModes);
        }
        CFMachPort::invalidate(&tap);
        *rl_slot.lock() = None;
    }

    drop(tap);
    unsafe { drop(Box::from_raw(ctx_ptr)) };
}
