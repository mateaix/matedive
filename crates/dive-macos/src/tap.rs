use crate::permissions::check_permissions;
use dive_safety::{EVENT_TAG, InputArbiter, InterruptAction, UserInputEvent};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub type TapCallback = Arc<dyn Fn(InterruptAction) + Send + Sync>;
pub type SummonCallback = Arc<dyn Fn() + Send + Sync>;

/// Bare-modifier double-tap shortcut matching Skydive's `bare-modifier-monitor` (e.g. `DoubleOption`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BareModifierTrigger {
    Off,
    #[default]
    DoubleOption,
    DoubleCommand,
    DoubleControl,
}

impl BareModifierTrigger {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::DoubleOption => "double-option",
            Self::DoubleCommand => "double-command",
            Self::DoubleControl => "double-control",
        }
    }

    pub fn from_tag(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" | "disabled" | "none" => Some(Self::Off),
            "double-option" | "double_option" | "option" => Some(Self::DoubleOption),
            "double-command" | "double_command" | "command" | "cmd" => Some(Self::DoubleCommand),
            "double-control" | "double_control" | "control" | "ctrl" => Some(Self::DoubleControl),
            _ => None,
        }
    }

    pub fn to_u8(self) -> u8 {
        match self {
            Self::Off => 0,
            Self::DoubleOption => 1,
            Self::DoubleCommand => 2,
            Self::DoubleControl => 3,
        }
    }

    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::DoubleOption,
            2 => Self::DoubleCommand,
            3 => Self::DoubleControl,
            _ => Self::Off,
        }
    }
}

/// Snapshot of held modifier keys fed into `DoubleModifierDetector`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ModifierFlags {
    pub option: bool,
    pub command: bool,
    pub control: bool,
    pub shift: bool,
    pub fn_key: bool,
    pub capslock: bool,
}

impl ModifierFlags {
    fn is_only(self, trigger: BareModifierTrigger) -> bool {
        if self.fn_key || self.capslock {
            return false;
        }
        match trigger {
            BareModifierTrigger::Off => false,
            BareModifierTrigger::DoubleOption => {
                self.option && !self.command && !self.control && !self.shift
            }
            BareModifierTrigger::DoubleCommand => {
                self.command && !self.option && !self.control && !self.shift
            }
            BareModifierTrigger::DoubleControl => {
                self.control && !self.option && !self.command && !self.shift
            }
        }
    }

    fn none(self) -> bool {
        !self.option
            && !self.command
            && !self.control
            && !self.shift
            && !self.fn_key
            && !self.capslock
    }
}

/// Pure, linear-time state machine detecting two clean bare modifier taps within `380ms`,
/// with a `250ms` post-trigger debounce. Any intervening key/mouse/scroll/other-modifier
/// event immediately cancels the pending tap sequence.
pub struct DoubleModifierDetector {
    window: Duration,
    debounce: Duration,
    active_trigger: BareModifierTrigger,
    down_clean: bool,
    any_held: bool,
    poisoned: bool,
    last_clean_release: Option<Instant>,
    last_fired: Option<Instant>,
}

impl Default for DoubleModifierDetector {
    fn default() -> Self {
        Self::new()
    }
}

impl DoubleModifierDetector {
    pub const DEFAULT_WINDOW: Duration = Duration::from_millis(380);
    pub const DEFAULT_DEBOUNCE: Duration = Duration::from_millis(250);

    pub fn new() -> Self {
        Self {
            window: Self::DEFAULT_WINDOW,
            debounce: Self::DEFAULT_DEBOUNCE,
            active_trigger: BareModifierTrigger::Off,
            down_clean: false,
            any_held: false,
            poisoned: false,
            last_clean_release: None,
            last_fired: None,
        }
    }

    /// Cancels any pending tap sequence (called on `KeyDown`, mouse clicks, or scroll).
    /// Only poisons the modifier release if a modifier is currently held, so typing or
    /// clicking while idle never swallows the next clean double-tap.
    pub fn cancel_pending(&mut self) {
        self.down_clean = false;
        self.last_clean_release = None;
        if self.any_held {
            self.poisoned = true;
        }
    }

    /// Returns `true` when an untagged human `UserInputEvent` should cancel a pending
    /// bare-modifier double-tap sequence. Pointer motion is excluded so trackpad micro-jitter
    /// between two Option/Cmd/Ctrl taps never swallows a summon gesture.
    pub fn should_cancel_for_event(ev: &UserInputEvent) -> bool {
        !matches!(ev, UserInputEvent::MouseMove { .. })
    }

    /// Processes a modifier `FlagsChanged` event; returns `true` when the double-tap fires.
    pub fn on_flags_changed(
        &mut self,
        trigger: BareModifierTrigger,
        flags: ModifierFlags,
        tag: i64,
        now: Instant,
    ) -> bool {
        if tag == EVENT_TAG {
            return false;
        }
        if trigger == BareModifierTrigger::Off {
            self.active_trigger = BareModifierTrigger::Off;
            self.down_clean = false;
            self.any_held = false;
            self.poisoned = false;
            self.last_clean_release = None;
            return false;
        }
        if self.active_trigger != trigger {
            let switching_active = self.active_trigger != BareModifierTrigger::Off;
            self.active_trigger = trigger;
            self.down_clean = false;
            self.last_clean_release = None;
            if switching_active {
                self.any_held = !flags.none();
                self.poisoned = !flags.none();
                return false;
            }
        }
        if self.last_fired.is_some_and(|t| now.saturating_duration_since(t) < self.debounce) {
            self.down_clean = false;
            self.any_held = !flags.none();
            self.poisoned = !flags.none();
            return false;
        }
        if flags.none() {
            let was_poisoned = self.poisoned;
            self.any_held = false;
            self.poisoned = false;
            if self.down_clean && !was_poisoned {
                self.down_clean = false;
                if let Some(prev) = self.last_clean_release
                    && now.saturating_duration_since(prev) <= self.window
                {
                    self.last_clean_release = None;
                    self.last_fired = Some(now);
                    return true;
                }
                self.last_clean_release = Some(now);
            } else {
                // Dirty release (e.g. after Cmd+Opt releasing Cmd first, or Opt+A) never counts.
                self.down_clean = false;
                self.last_clean_release = None;
            }
            return false;
        }
        self.any_held = true;
        if flags.is_only(trigger) {
            if !self.poisoned {
                self.down_clean = true;
            }
            return false;
        }
        // Any other modifier pressed alongside or alone poisons until all modifiers release.
        self.down_clean = false;
        self.last_clean_release = None;
        self.poisoned = true;
        false
    }
}

#[cfg(target_os = "macos")]
struct RetainedRunLoop(objc2_core_foundation::CFRetained<objc2_core_foundation::CFRunLoop>);

#[cfg(target_os = "macos")]
unsafe impl Send for RetainedRunLoop {}
#[cfg(target_os = "macos")]
unsafe impl Sync for RetainedRunLoop {}

#[cfg(target_os = "macos")]
enum TapDispatchEvent {
    Action(InterruptAction),
    Summon,
}

/// Listen-only macOS `CGEventTap` feeding untagged human input into `dive_safety::InputArbiter`
/// for real system-wide double-Esc kill switch and human-interrupt detection.
/// Uses retained `CFRunLoop` + timed `run_in_mode` + off-thread callback dispatch +
/// `extern "C-unwind"` `catch_unwind` + explicit tap disable/invalidate before freeing context.
pub struct MacInputTap {
    running: Arc<AtomicBool>,
    #[cfg(target_os = "macos")]
    run_loop: Arc<parking_lot::Mutex<Option<RetainedRunLoop>>>,
    thread: Option<JoinHandle<()>>,
    #[cfg(target_os = "macos")]
    dispatch_thread: Option<JoinHandle<()>>,
}

impl MacInputTap {
    pub fn start(
        arbiter: Arc<InputArbiter>,
        agent_busy: Arc<AtomicBool>,
        on_action: TapCallback,
    ) -> Result<Self, String> {
        let summon_trigger = Arc::new(AtomicU8::new(BareModifierTrigger::Off.to_u8()));
        let on_summon: SummonCallback = Arc::new(|| {});
        Self::start_with_summon(arbiter, agent_busy, on_action, summon_trigger, on_summon)
    }

    pub fn start_with_summon(
        arbiter: Arc<InputArbiter>,
        agent_busy: Arc<AtomicBool>,
        on_action: TapCallback,
        summon_trigger: Arc<AtomicU8>,
        on_summon: SummonCallback,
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
            let (dispatch_tx, dispatch_rx) = std::sync::mpsc::channel::<TapDispatchEvent>();
            let dispatch_handle = std::thread::Builder::new()
                .name("matedive-event-tap-dispatch".to_string())
                .spawn(move || {
                    while let Ok(ev) = dispatch_rx.recv() {
                        let _ =
                            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match ev {
                                TapDispatchEvent::Action(action) => on_action(action),
                                TapDispatchEvent::Summon => on_summon(),
                            }));
                    }
                })
                .map_err(|e| format!("failed to spawn event tap dispatch thread: {e}"))?;

            let handle = match std::thread::Builder::new()
                .name("matedive-event-tap".to_string())
                .spawn(move || {
                    tap_thread(arbiter, agent_busy, dispatch_tx, summon_trigger, flag, rl_slot);
                }) {
                Ok(h) => h,
                Err(e) => {
                    let _ = dispatch_handle.join();
                    return Err(format!("failed to spawn event tap thread: {e}"));
                }
            };
            Ok(Self {
                running,
                run_loop,
                thread: Some(handle),
                dispatch_thread: Some(dispatch_handle),
            })
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (arbiter, agent_busy, on_action, summon_trigger, on_summon, Instant::now());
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
        #[cfg(target_os = "macos")]
        if let Some(dh) = self.dispatch_thread.take() {
            let _ = dh.join();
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
    dispatch_tx: std::sync::mpsc::Sender<TapDispatchEvent>,
    summon_trigger: Arc<AtomicU8>,
    detector: parking_lot::Mutex<DoubleModifierDetector>,
    tap_ptr: usize,
}

#[cfg(target_os = "macos")]
fn tap_thread(
    arbiter: Arc<InputArbiter>,
    agent_busy: Arc<AtomicBool>,
    dispatch_tx: std::sync::mpsc::Sender<TapDispatchEvent>,
    summon_trigger: Arc<AtomicU8>,
    running: Arc<AtomicBool>,
    rl_slot: Arc<parking_lot::Mutex<Option<RetainedRunLoop>>>,
) {
    use objc2_core_foundation::{
        CFMachPort, CFRunLoop, kCFRunLoopCommonModes, kCFRunLoopDefaultMode,
    };
    use objc2_core_graphics::{
        CGEvent, CGEventField, CGEventFlags, CGEventMask, CGEventTapLocation, CGEventTapOptions,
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
                // Fail safe: if macOS permanently disables the tap while an agent run is active,
                // stop the run so the user is never left without the double-Esc kill switch.
                if ctx.running.load(Ordering::Acquire) && ctx.agent_busy.load(Ordering::Acquire) {
                    let _ =
                        ctx.dispatch_tx.send(TapDispatchEvent::Action(InterruptAction::KillAll));
                }
                return;
            }

            let tag = CGEvent::integer_value_field(Some(ev), CGEventField::EventSourceUserData);
            let at = Instant::now();

            if ev_type == CGEventType::FlagsChanged {
                let raw_flags = CGEvent::flags(Some(ev));
                let flags = ModifierFlags {
                    option: raw_flags.contains(CGEventFlags::MaskAlternate),
                    command: raw_flags.contains(CGEventFlags::MaskCommand),
                    control: raw_flags.contains(CGEventFlags::MaskControl),
                    shift: raw_flags.contains(CGEventFlags::MaskShift),
                    fn_key: raw_flags.contains(CGEventFlags::MaskSecondaryFn),
                    capslock: raw_flags.contains(CGEventFlags::MaskAlphaShift),
                };
                let trigger =
                    BareModifierTrigger::from_u8(ctx.summon_trigger.load(Ordering::Relaxed));
                let fired = ctx.detector.lock().on_flags_changed(trigger, flags, tag, at);
                if fired {
                    let _ = ctx.dispatch_tx.send(TapDispatchEvent::Summon);
                }
                return;
            }

            let parsed = match ev_type {
                CGEventType::KeyDown => {
                    let kc =
                        CGEvent::integer_value_field(Some(ev), CGEventField::KeyboardEventKeycode)
                            as u16;
                    Some(UserInputEvent::KeyDown { keycode: kc, tag, at })
                }
                CGEventType::LeftMouseDown
                | CGEventType::RightMouseDown
                | CGEventType::OtherMouseDown => Some(UserInputEvent::MouseDown { tag, at }),
                CGEventType::ScrollWheel => Some(UserInputEvent::Scroll { tag, at }),
                CGEventType::MouseMoved
                | CGEventType::LeftMouseDragged
                | CGEventType::RightMouseDragged
                | CGEventType::OtherMouseDragged => {
                    let is_drag = ev_type != CGEventType::MouseMoved;
                    if is_drag && tag != EVENT_TAG {
                        ctx.detector.lock().cancel_pending();
                    }
                    let busy = ctx.agent_busy.load(Ordering::Acquire);
                    if busy {
                        let pt = CGEvent::location(Some(ev));
                        Some(UserInputEvent::MouseMove { x: pt.x, y: pt.y, tag, at })
                    } else {
                        ctx.arbiter.reset_moves();
                        None
                    }
                }
                _ => None,
            };

            if let Some(input_ev) = parsed {
                if tag != EVENT_TAG && DoubleModifierDetector::should_cancel_for_event(&input_ev) {
                    ctx.detector.lock().cancel_pending();
                }
                let busy = ctx.agent_busy.load(Ordering::Acquire);
                let pt = if busy
                    && tag != EVENT_TAG
                    && (ctx.arbiter.type_while_working() || ctx.arbiter.is_awaiting_approval())
                    && matches!(
                        input_ev,
                        UserInputEvent::MouseDown { .. } | UserInputEvent::Scroll { .. }
                    ) {
                    let loc = CGEvent::location(Some(ev));
                    Some((loc.x, loc.y))
                } else {
                    None
                };
                let action = ctx.arbiter.handle_at(input_ev, busy, pt);
                if action != InterruptAction::Ignore {
                    let _ = ctx.dispatch_tx.send(TapDispatchEvent::Action(action));
                }
            }
        }));
        let _ = res;
        ev_ptr.as_ptr()
    }

    let mask: CGEventMask = (1u64 << CGEventType::KeyDown.0)
        | (1u64 << CGEventType::FlagsChanged.0)
        | (1u64 << CGEventType::LeftMouseDown.0)
        | (1u64 << CGEventType::RightMouseDown.0)
        | (1u64 << CGEventType::OtherMouseDown.0)
        | (1u64 << CGEventType::LeftMouseDragged.0)
        | (1u64 << CGEventType::RightMouseDragged.0)
        | (1u64 << CGEventType::OtherMouseDragged.0)
        | (1u64 << CGEventType::MouseMoved.0)
        | (1u64 << CGEventType::ScrollWheel.0);

    let ctx_box = Box::new(TapCtx {
        arbiter,
        agent_busy,
        running: running.clone(),
        dispatch_tx,
        summon_trigger,
        detector: parking_lot::Mutex::new(DoubleModifierDetector::new()),
        tap_ptr: 0,
    });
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

#[cfg(test)]
mod tests {
    use super::*;

    fn opt() -> ModifierFlags {
        ModifierFlags { option: true, ..ModifierFlags::default() }
    }

    fn opt_cmd() -> ModifierFlags {
        ModifierFlags { option: true, command: true, ..ModifierFlags::default() }
    }

    fn none() -> ModifierFlags {
        ModifierFlags::default()
    }

    #[test]
    fn double_modifier_detector_triggers_on_clean_double_tap_only() {
        let mut det = DoubleModifierDetector::new();
        let t0 = Instant::now();
        let trig = BareModifierTrigger::DoubleOption;

        // First clean tap: no fire.
        assert!(!det.on_flags_changed(trig, opt(), 0, t0));
        assert!(!det.on_flags_changed(trig, none(), 0, t0 + Duration::from_millis(60)));
        // Second clean tap within 380ms: fires once.
        assert!(!det.on_flags_changed(trig, opt(), 0, t0 + Duration::from_millis(160)));
        assert!(det.on_flags_changed(trig, none(), 0, t0 + Duration::from_millis(220)));

        // Immediate third tap within 250ms debounce must not re-fire.
        assert!(!det.on_flags_changed(trig, opt(), 0, t0 + Duration::from_millis(280)));
        assert!(!det.on_flags_changed(trig, none(), 0, t0 + Duration::from_millis(320)));

        // Slow taps (>380ms apart) do not fire.
        let t1 = t0 + Duration::from_secs(2);
        assert!(!det.on_flags_changed(trig, opt(), 0, t1));
        assert!(!det.on_flags_changed(trig, none(), 0, t1 + Duration::from_millis(50)));
        assert!(!det.on_flags_changed(trig, opt(), 0, t1 + Duration::from_millis(600)));
        assert!(!det.on_flags_changed(trig, none(), 0, t1 + Duration::from_millis(650)));

        // Intervening key (cancel_pending) cancels sequence (e.g. Option+A).
        let t2 = t1 + Duration::from_secs(2);
        assert!(!det.on_flags_changed(trig, opt(), 0, t2));
        det.cancel_pending();
        assert!(!det.on_flags_changed(trig, none(), 0, t2 + Duration::from_millis(50)));
        assert!(!det.on_flags_changed(trig, opt(), 0, t2 + Duration::from_millis(120)));
        assert!(!det.on_flags_changed(trig, none(), 0, t2 + Duration::from_millis(180)));

        // Chording with Command and releasing Command BEFORE Option must NOT arm tap 1.
        let t3 = t2 + Duration::from_secs(2);
        assert!(!det.on_flags_changed(trig, opt(), 0, t3));
        assert!(!det.on_flags_changed(trig, opt_cmd(), 0, t3 + Duration::from_millis(30)));
        assert!(!det.on_flags_changed(trig, opt(), 0, t3 + Duration::from_millis(55)));
        assert!(!det.on_flags_changed(trig, none(), 0, t3 + Duration::from_millis(80)));
        assert!(!det.on_flags_changed(trig, opt(), 0, t3 + Duration::from_millis(140)));
        assert!(!det.on_flags_changed(trig, none(), 0, t3 + Duration::from_millis(190)));

        // Switching trigger mid-sequence cancels prior tap.
        let t3b = t3 + Duration::from_secs(2);
        let cmd = ModifierFlags { command: true, ..ModifierFlags::default() };
        assert!(!det.on_flags_changed(trig, opt(), 0, t3b));
        assert!(!det.on_flags_changed(trig, none(), 0, t3b + Duration::from_millis(40)));
        assert!(!det.on_flags_changed(
            BareModifierTrigger::DoubleCommand,
            cmd,
            0,
            t3b + Duration::from_millis(100)
        ));
        assert!(!det.on_flags_changed(
            BareModifierTrigger::DoubleCommand,
            none(),
            0,
            t3b + Duration::from_millis(140)
        ));

        // Synthetic EVENT_TAG and Off trigger are always ignored.
        let t4 = t3 + Duration::from_secs(2);
        assert!(!det.on_flags_changed(trig, opt(), EVENT_TAG, t4));
        assert!(!det.on_flags_changed(trig, none(), EVENT_TAG, t4 + Duration::from_millis(40)));
        assert!(!det.on_flags_changed(BareModifierTrigger::Off, opt(), 0, t4));
        assert!(!det.on_flags_changed(
            BareModifierTrigger::Off,
            none(),
            0,
            t4 + Duration::from_millis(40)
        ));

        // Typing/clicking while idle (no modifier held) must NOT swallow the next clean double-tap.
        let t5 = t4 + Duration::from_secs(2);
        let cmd = ModifierFlags { command: true, ..ModifierFlags::default() };
        det.cancel_pending();
        assert!(!det.on_flags_changed(BareModifierTrigger::DoubleCommand, cmd, 0, t5));
        assert!(!det.on_flags_changed(
            BareModifierTrigger::DoubleCommand,
            none(),
            0,
            t5 + Duration::from_millis(50)
        ));
        // Switch back to DoubleOption cleanly, ensure idle cancel_pending allows tap 2 firing.
        let t6 = t5 + Duration::from_secs(1);
        assert!(!det.on_flags_changed(trig, none(), 0, t6));
        det.cancel_pending();
        assert!(!det.on_flags_changed(trig, opt(), 0, t6 + Duration::from_millis(20)));
        assert!(!det.on_flags_changed(trig, none(), 0, t6 + Duration::from_millis(60)));
        assert!(!det.on_flags_changed(trig, opt(), 0, t6 + Duration::from_millis(140)));
        assert!(det.on_flags_changed(trig, none(), 0, t6 + Duration::from_millis(190)));

        // Chording Fn or CapsLock with Option must NOT trigger double-tap.
        let t7 = t6 + Duration::from_secs(2);
        let opt_fn = ModifierFlags { option: true, fn_key: true, ..ModifierFlags::default() };
        let opt_caps = ModifierFlags { option: true, capslock: true, ..ModifierFlags::default() };
        assert!(!det.on_flags_changed(trig, opt_fn, 0, t7));
        assert!(!det.on_flags_changed(trig, none(), 0, t7 + Duration::from_millis(40)));
        assert!(!det.on_flags_changed(trig, opt_caps, 0, t7 + Duration::from_millis(100)));
        assert!(!det.on_flags_changed(trig, none(), 0, t7 + Duration::from_millis(140)));
    }

    #[test]
    fn mouse_motion_never_cancels_double_modifier_summon() {
        let t0 = Instant::now();
        let mv = UserInputEvent::MouseMove { x: 12.0, y: 34.0, tag: 0, at: t0 };
        let kd = UserInputEvent::KeyDown { keycode: 0, tag: 0, at: t0 };
        let md = UserInputEvent::MouseDown { tag: 0, at: t0 };
        let sc = UserInputEvent::Scroll { tag: 0, at: t0 };
        assert!(!DoubleModifierDetector::should_cancel_for_event(&mv));
        assert!(DoubleModifierDetector::should_cancel_for_event(&kd));
        assert!(DoubleModifierDetector::should_cancel_for_event(&md));
        assert!(DoubleModifierDetector::should_cancel_for_event(&sc));
    }
}
