//! Windows platform adapter: complete cross-tested Win32 virtual-key table,
//! pure UIPI integrity gate, Effective DPI enumeration classifier, WGC/GDI capture
//! budget planner, UIA role/security helpers, and fail-closed `WindowsBackends`.

pub mod capture;
pub mod display;
pub mod elevation;
pub mod keys;
pub mod uia;

use dive_protocol::Platform;

pub use capture::{CaptureRoute, LEGACY_DEADLINE_FLOOR_MS, plan_capture_budget};
pub use display::{
    EnumerationOutcome, classify_enumeration, effective_dpi_scale, sort_displays_primary_first,
};
pub use elevation::{
    IntegrityDecision, SECURITY_MANDATORY_HIGH_RID, SECURITY_MANDATORY_LOW_RID,
    SECURITY_MANDATORY_MEDIUM_RID, SECURITY_MANDATORY_SYSTEM_RID, evaluate_integrity_gate,
    integrity_permits_input,
};
pub use keys::{is_modifier_vk, virtual_key};
pub use uia::{
    WindowsAccessibility, WindowsCapture, WindowsInput, WindowsProcessProbe, is_uia_element_secure,
    normalize_uia_role, windows_backends,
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
