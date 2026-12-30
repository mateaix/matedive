//! Pure AT-SPI2 multi-toolkit safety, action selection & write verification helpers plus
//! truthful fail-closed `LinuxBackends` adapter stubs.

use dive_action::{
    AccessibilityBackend, Backends, DeliveryOutcome, DeliveryPhase, HeldState, InputBackend,
    PlannedEvent, PlatformCapabilities, ProcessProbe, judge_text_write_effect,
};
use dive_capture::{CaptureBackend, CaptureScope, Frame};
use dive_protocol::{AxElement, DisplayGeometry, Mode, ObservedVia};

use crate::session::LinuxSessionEnv;

/// Raw AT-SPI2 role constant for `PASSWORD_TEXT` (role 40).
pub const ATSPI_ROLE_PASSWORD_TEXT: u32 = 40;
/// Raw AT-SPI2 role constant for `TEXT` (role 61).
/// On GTK4, password entries can report role 61 without a secure state flag, so readbacks
/// on unverified text/entry widgets must never be echoed into logs or prompts.
pub const ATSPI_ROLE_TEXT: u32 = 61;
/// Raw AT-SPI2 role constant for `ENTRY` (role 79).
pub const ATSPI_ROLE_ENTRY: u32 = 79;

/// Picks the best AT-SPI2 action index for a press/activate command, preferring
/// canonical primary actions and skipping menu actions when a non-menu action exists.
pub fn pick_atspi_press_action_index(action_names: &[&str]) -> Option<i32> {
    if action_names.is_empty() {
        return None;
    }
    for (idx, raw) in action_names.iter().enumerate() {
        let lower = raw.trim().to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "click" | "press" | "activate" | "toggle" | "jump" | "select" | "open"
        ) {
            return i32::try_from(idx).ok();
        }
    }
    for (idx, raw) in action_names.iter().enumerate() {
        let lower = raw.trim().to_ascii_lowercase();
        if !lower.is_empty() && !lower.contains("menu") && !lower.contains("popup") {
            return i32::try_from(idx).ok();
        }
    }
    Some(0)
}

/// Returns `true` if an AT-SPI2 element must be treated as secure/password across GTK3, GTK4,
/// Qt, Gecko, and Chromium. Checks raw role 40, password/protected state flags, and
/// `dive_safety::is_sensitive_field` across element metadata.
pub fn is_atspi_secure(
    role_id: u32,
    is_password_state: bool,
    name: Option<&str>,
    description: Option<&str>,
) -> bool {
    if role_id == ATSPI_ROLE_PASSWORD_TEXT || is_password_state {
        return true;
    }
    [name, description].into_iter().flatten().any(dive_safety::is_sensitive_field)
}

/// Returns `true` iff an AT-SPI2 `TEXT` (61) or `ENTRY` (79) widget should avoid echoing
/// readback text conservatively.
pub fn suppress_atspi_readback_echo(
    role_id: u32,
    is_password_state: bool,
    name: Option<&str>,
    description: Option<&str>,
) -> bool {
    is_atspi_secure(role_id, is_password_state, name, description)
        || matches!(role_id, ATSPI_ROLE_TEXT | ATSPI_ROLE_ENTRY)
}

/// Pre-check editability using both `EDITABLE` and `READ_ONLY` state bits.
/// Prevents silent no-op writes on toolkits (e.g. Qt) that accept writes on read-only inputs.
pub fn is_atspi_writable(editable: bool, read_only: bool) -> bool {
    editable && !read_only
}

/// Classifies an AT-SPI2 text write from phase, D-Bus error name, and live before/after readback.
/// - `NoReply` / timeout errors during `InFlight` ALWAYS yield `DeliveredUnverified`
///   (never blindly retryable because a stopped app may apply the queued call on `SIGCONT`).
/// - Secure fields never inspect or trust readback (`DeliveredUnverified`).
/// - Otherwise delegates to `dive_action::judge_text_write_effect`.
pub fn classify_atspi_write_outcome(
    phase: DeliveryPhase,
    dbus_error: Option<&str>,
    requested: &str,
    before: Option<&str>,
    after: Option<&str>,
    is_secure: bool,
) -> DeliveryOutcome {
    match (phase, dbus_error) {
        (DeliveryPhase::BeforeSend, Some(err)) if !err.trim().is_empty() => {
            DeliveryOutcome::NotDelivered
        }
        // Any in-flight D-Bus error (NoReply, timeout, disconnect) or contradictory
        // BeforeSend-without-error fails closed as DeliveredUnverified (never blindly retried).
        (DeliveryPhase::InFlight, Some(_)) | (DeliveryPhase::BeforeSend, _) => {
            DeliveryOutcome::DeliveredUnverified
        }
        (DeliveryPhase::InFlight, None) => {
            judge_text_write_effect(requested, before, after, is_secure)
        }
    }
}

/// Honest Linux capture adapter (live X11/Wayland Portal capture not yet enabled in v0.1.0).
#[derive(Default)]
pub struct LinuxCapture;

impl CaptureBackend for LinuxCapture {
    fn displays(&self) -> Vec<DisplayGeometry> {
        Vec::new()
    }

    fn grab(&self, _scope: CaptureScope) -> Result<Frame, String> {
        Err("linux live capture (X11/Portal) is not implemented in v0.1.0".to_string())
    }
}

/// Honest Linux AT-SPI2 accessibility adapter (fails closed on all mutating/focus checks).
#[derive(Default)]
pub struct LinuxAccessibility;

impl AccessibilityBackend for LinuxAccessibility {
    fn elements(&self, _scope: CaptureScope) -> Vec<AxElement> {
        Vec::new()
    }

    fn is_focused_secure(&self) -> Result<bool, String> {
        Err("linux AT-SPI2 focused secure check is not implemented in v0.1.0".to_string())
    }
}

/// Honest Linux input adapter reporting truthful fail-closed `PlatformCapabilities`.
pub struct LinuxInput {
    env: LinuxSessionEnv,
}

impl Default for LinuxInput {
    fn default() -> Self {
        Self { env: LinuxSessionEnv::from_env() }
    }
}

impl LinuxInput {
    pub fn with_env(env: LinuxSessionEnv) -> Self {
        Self { env }
    }
}

impl InputBackend for LinuxInput {
    fn capabilities(&self) -> PlatformCapabilities {
        self.env.capabilities(false)
    }

    fn physical_pointer_refusal(&self) -> Option<String> {
        self.env.pointer_refusal(false)
    }

    fn execute(&self, mode: Mode, _events: &[PlannedEvent]) -> Result<ObservedVia, String> {
        match mode {
            Mode::DryRun => Ok(ObservedVia::DryRun),
            Mode::Guide => Ok(ObservedVia::Overlay),
            Mode::Background | Mode::Drive => {
                Err("linux live input (XTest/EIS) is not implemented in v0.1.0".to_string())
            }
        }
    }

    fn release_all(&self, held: &mut HeldState) {
        let _ = held.let_go_events();
    }
}

/// Honest Linux process probe (returns `None` until `/proc/<pid>/stat` binding is wired).
#[derive(Default)]
pub struct LinuxProcessProbe;

impl ProcessProbe for LinuxProcessProbe {
    fn start_time_us(&self, _pid: u32) -> Option<i64> {
        None
    }
}

/// Constructs truthful `Backends` for Linux hosts (routing live X11 vs Wayland capture-only
/// on Linux, and fail-closed stubs on non-Linux hosts so cross-host unit tests remain valid).
pub fn linux_backends() -> Backends {
    linux_backends_shared(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false))).0
}

/// Constructs Linux `Backends` AND the shared `secure_rects` store for capture masking and overlay.
pub fn linux_backends_shared(
    hook_active: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> (Backends, std::sync::Arc<parking_lot::Mutex<Vec<dive_protocol::Rect>>>) {
    linux_backends_with_abort(hook_active, None)
}

/// Same as [`linux_backends_shared`], additionally wiring an abort predicate polled
/// between typed characters so kill-switch / takeover stops typing mid-line.
pub fn linux_backends_with_abort(
    hook_active: std::sync::Arc<std::sync::atomic::AtomicBool>,
    should_abort: Option<std::sync::Arc<dyn Fn() -> bool + Send + Sync>>,
) -> (Backends, std::sync::Arc<parking_lot::Mutex<Vec<dive_protocol::Rect>>>) {
    linux_backends_with_hooks(hook_active, should_abort, None)
}

/// Same as [`linux_backends_with_abort`], additionally wiring a live `PointerObserver`
/// so the overlay AI cursor stays lockstep-aligned with X11 pointer events during Drive.
pub fn linux_backends_with_hooks(
    hook_active: std::sync::Arc<std::sync::atomic::AtomicBool>,
    should_abort: Option<std::sync::Arc<dyn Fn() -> bool + Send + Sync>>,
    pointer_observer: Option<dive_action::PointerObserver>,
) -> (Backends, std::sync::Arc<parking_lot::Mutex<Vec<dive_protocol::Rect>>>) {
    let secure_rects = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
    #[cfg(target_os = "linux")]
    {
        let env = LinuxSessionEnv::from_env();
        let backends = match env.display_server() {
            crate::session::DisplayServer::X11 => {
                let atspi = std::sync::Arc::new(crate::linux_atspi::LiveLinuxAccessibility::new(
                    secure_rects.clone(),
                ));
                crate::x11_backend::x11_backends_with_hooks(
                    hook_active,
                    secure_rects.clone(),
                    Some(atspi),
                    should_abort,
                    pointer_observer,
                )
            }
            crate::session::DisplayServer::Wayland => {
                let _ = (should_abort, pointer_observer);
                let atspi = std::sync::Arc::new(crate::linux_atspi::LiveLinuxAccessibility::new(
                    secure_rects.clone(),
                ));
                crate::wayland_capture::wayland_backends_shared(
                    env,
                    secure_rects.clone(),
                    Some(atspi),
                )
            }
            crate::session::DisplayServer::Unknown => {
                let _ = (should_abort, pointer_observer);
                Backends {
                    capture: Box::new(LinuxCapture),
                    ax: Box::new(LinuxAccessibility),
                    input: Box::new(LinuxInput::with_env(env)),
                    probe: Box::new(crate::x11_backend::LiveLinuxProcessProbe),
                }
            }
        };
        (backends, secure_rects)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (hook_active, should_abort, pointer_observer);
        (
            Backends {
                capture: Box::new(LinuxCapture),
                ax: Box::new(LinuxAccessibility),
                input: Box::new(LinuxInput::default()),
                probe: Box::new(LinuxProcessProbe),
            },
            secure_rects,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dive_protocol::Platform;

    #[test]
    fn atspi_security_writability_outcome_and_linux_backends_fail_closed() {
        assert_eq!(pick_atspi_press_action_index(&[]), None);
        assert_eq!(pick_atspi_press_action_index(&["show-menu", "click"]), Some(1));
        assert_eq!(pick_atspi_press_action_index(&["context-menu", "Expand"]), Some(1));
        assert_eq!(pick_atspi_press_action_index(&["", "Expand"]), Some(1));
        assert_eq!(pick_atspi_press_action_index(&["show-menu"]), Some(0));

        assert!(is_atspi_secure(ATSPI_ROLE_PASSWORD_TEXT, false, Some("text box"), None));
        assert!(is_atspi_secure(ATSPI_ROLE_TEXT, true, None, None));
        assert!(is_atspi_secure(ATSPI_ROLE_ENTRY, false, Some("API Key"), None));
        assert!(!is_atspi_secure(ATSPI_ROLE_ENTRY, false, Some("Search"), None));
        assert!(suppress_atspi_readback_echo(ATSPI_ROLE_TEXT, false, Some("Search"), None));
        assert!(suppress_atspi_readback_echo(ATSPI_ROLE_ENTRY, false, Some("Search"), None));

        assert!(is_atspi_writable(true, false));
        assert!(!is_atspi_writable(true, true));
        assert!(!is_atspi_writable(false, false));

        // BeforeSend error is safely NotDelivered; InFlight NoReply stays DeliveredUnverified.
        assert_eq!(
            classify_atspi_write_outcome(
                DeliveryPhase::BeforeSend,
                Some("org.freedesktop.DBus.Error.ServiceUnknown"),
                "hi",
                Some(""),
                None,
                false
            ),
            DeliveryOutcome::NotDelivered
        );
        // Contradictory BeforeSend with None/empty error fails closed as DeliveredUnverified.
        assert_eq!(
            classify_atspi_write_outcome(
                DeliveryPhase::BeforeSend,
                None,
                "hi",
                Some(""),
                None,
                false
            ),
            DeliveryOutcome::DeliveredUnverified
        );
        assert_eq!(
            classify_atspi_write_outcome(
                DeliveryPhase::BeforeSend,
                Some("  "),
                "hi",
                Some(""),
                None,
                false
            ),
            DeliveryOutcome::DeliveredUnverified
        );
        assert_eq!(
            classify_atspi_write_outcome(
                DeliveryPhase::InFlight,
                Some("org.freedesktop.DBus.Error.NoReply"),
                "hi",
                Some(""),
                None,
                false
            ),
            DeliveryOutcome::DeliveredUnverified
        );
        // Gecko silent no-op write caught via before/after comparison.
        assert_eq!(
            classify_atspi_write_outcome(
                DeliveryPhase::InFlight,
                None,
                "new",
                Some("old"),
                Some("old"),
                false
            ),
            DeliveryOutcome::NotDelivered
        );
        // Secure field never reports Verified from readback.
        assert_eq!(
            classify_atspi_write_outcome(
                DeliveryPhase::InFlight,
                None,
                "secret",
                Some("old"),
                Some("secret"),
                true
            ),
            DeliveryOutcome::DeliveredUnverified
        );
        assert_eq!(
            classify_atspi_write_outcome(
                DeliveryPhase::InFlight,
                None,
                "ok",
                Some(""),
                Some("ok"),
                false
            ),
            DeliveryOutcome::Verified
        );

        let b = linux_backends();
        let caps = b.input.capabilities();
        assert_eq!(caps.platform, Platform::Linux);
        assert!(LinuxCapture.grab(CaptureScope::FullScreen).is_err());
        assert!(LinuxInput::default().execute(Mode::Drive, &[]).is_err());
        assert_eq!(LinuxInput::default().execute(Mode::DryRun, &[]).unwrap(), ObservedVia::DryRun);
        assert!(LinuxAccessibility.is_focused_secure().is_err());
        #[cfg(not(target_os = "linux"))]
        {
            assert!(!caps.supports_physical_pointer);
            assert!(b.input.physical_pointer_refusal().is_some());
            assert!(b.ax.is_focused_secure().is_err());
            assert!(b.capture.grab(CaptureScope::FullScreen).is_err());
            assert_eq!(b.input.execute(Mode::DryRun, &[]).unwrap(), ObservedVia::DryRun);
            assert!(b.input.execute(Mode::Drive, &[]).is_err());
        }
    }
}
