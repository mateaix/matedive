//! Windows platform adapter: complete cross-tested Win32 virtual-key table,
//! pure UIPI integrity gate, Effective DPI enumeration & coordinate converters,
//! WGC/GDI capture budget planner, Win32 ShellExecute launcher mapping, UIA
//! CacheRequest worker, Credential Manager wrapper, and fail-closed `WindowsBackends`.

pub mod capture;
pub mod display;
pub mod elevation;
pub mod keys;
pub mod uia;
#[cfg(target_os = "windows")]
pub mod win_capture;
#[cfg(target_os = "windows")]
pub mod win_cred;
#[cfg(target_os = "windows")]
pub mod win_hooks;
#[cfg(target_os = "windows")]
pub mod win_input;
#[cfg(target_os = "windows")]
pub mod win_uia;

pub use dive_action::{PointerObservation, PointerObserver};
use dive_protocol::Platform;

#[cfg(target_os = "windows")]
pub use win_capture::{
    LiveWindowsCapture, capture_rect_bgra, configure_overlay_hwnd, current_cursor_pos_px,
    enumerate_monitors, exclude_hwnd_from_capture, list_onscreen_windows,
    primary_monitor_work_area_px, safe_insets_for_display_css, set_overlay_hwnd_visible,
    yield_focus_to_foreign_window,
};
#[cfg(target_os = "windows")]
pub use win_cred::{cred_delete, cred_get, cred_set};
#[cfg(target_os = "windows")]
pub use win_hooks::{WindowsHookCallback, WindowsInputHookHandle};
#[cfg(target_os = "windows")]
pub use win_input::{
    AbortCheck, LiveWindowsInput, LiveWindowsProcessProbe, WINDOWS_EVENT_TAG,
    current_process_integrity_rid, is_pid_alive,
};
#[cfg(target_os = "windows")]
pub use win_uia::LiveWindowsAccessibility;

#[cfg(not(target_os = "windows"))]
pub fn exclude_hwnd_from_capture(_hwnd_raw: isize) -> bool {
    false
}

pub use capture::{
    CaptureRoute, LEGACY_DEADLINE_FLOOR_MS, WinTargetWindow, plan_capture_budget,
    resolve_windows_shell_target,
};
pub use display::{
    EnumerationOutcome, classify_enumeration, compute_work_area_safe_insets_css, display_for_rect,
    effective_dpi_scale, local_css_size, local_css_to_physical_rect, physical_to_local_css_pt,
    physical_to_local_css_rect, sanitized_scale, sort_displays_primary_first,
};
pub use elevation::{
    IntegrityDecision, SECURITY_MANDATORY_HIGH_RID, SECURITY_MANDATORY_LOW_RID,
    SECURITY_MANDATORY_MEDIUM_RID, SECURITY_MANDATORY_SYSTEM_RID, evaluate_integrity_gate,
    integrity_permits_input,
};
pub use keys::{is_modifier_vk, virtual_key};
pub use uia::{
    WindowsAccessibility, WindowsCapture, WindowsInput, WindowsProcessProbe, is_uia_element_secure,
    normalize_uia_role, windows_backends, windows_backends_shared, windows_backends_with_abort,
    windows_backends_with_hook, windows_backends_with_hooks,
};

pub const WINDOWS_DRIVE_TYPE_CHAR_LIMIT: usize = 1000;

pub fn platform() -> Platform {
    Platform::Windows
}

/// Lists planned Windows UIA adapter capabilities (live OS hooks are not enabled in v0.1.0;
/// check `windows_backends().input.capabilities()` for runtime v0.1.0 support).
pub fn capabilities() -> &'static [&'static str] {
    &["ax.elements", "ax.query"]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exposes_platform_constants_and_capabilities() {
        assert_eq!(platform(), Platform::Windows);
        assert_eq!(WINDOWS_DRIVE_TYPE_CHAR_LIMIT, 1000);
        assert_eq!(capabilities(), &["ax.elements", "ax.query"]);
    }
}
