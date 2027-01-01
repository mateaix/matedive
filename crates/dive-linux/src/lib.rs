//! Linux platform adapter: complete cross-tested X11 keysym & `evdev` keycode tables,
//! X11/Wayland session & compositor grab guards, DPI/coordinate converters, launcher planner,
//! PPM P6 parser, AT-SPI2 multi-toolkit safety/action/write verifiers, and `LinuxBackends`.

pub mod atspi;
pub mod keys;
#[cfg(target_os = "linux")]
pub mod linux_atspi;
pub mod session;
#[cfg(target_os = "linux")]
pub mod wayland_capture;
#[cfg(target_os = "linux")]
pub mod x11_backend;

pub use dive_action::{PointerObservation, PointerObserver};
use dive_protocol::Platform;

pub use atspi::{
    ATSPI_ROLE_ENTRY, ATSPI_ROLE_PASSWORD_TEXT, ATSPI_ROLE_TEXT, LinuxAccessibility, LinuxCapture,
    LinuxInput, LinuxProcessProbe, classify_atspi_write_outcome, is_atspi_secure,
    is_atspi_writable, linux_backends, linux_backends_shared, linux_backends_with_abort,
    linux_backends_with_hooks, pick_atspi_press_action_index, suppress_atspi_readback_echo,
};
pub use keys::{evdev_keycode, keysym};
#[cfg(target_os = "linux")]
pub use linux_atspi::LiveLinuxAccessibility;
pub use session::{
    DisplayServer, LinuxOpenPlan, LinuxSessionEnv, LinuxTargetWindow,
    compute_work_area_safe_insets_css, compute_x11_strut_insets_css, detect_display_server,
    detect_env_scale, display_for_rect, local_css_size, local_css_to_physical_rect,
    parse_ppm_p6_to_bgra, parse_xft_dpi, physical_to_local_css_pt, physical_to_local_css_rect,
    plan_linux_open_target, sanitized_scale, validate_x11_fullscreen_grab,
};
#[cfg(target_os = "linux")]
pub use x11_backend::{
    AbortCheck, LinuxTakeoverCallback, LiveLinuxProcessProbe, LiveX11Capture, LiveX11Input,
    XInput2TakeoverMonitor, current_x11_cursor_pos_px, enumerate_x11_displays_live,
    list_x11_onscreen_windows, primary_x11_work_area_px, safe_insets_for_x11_display_css,
    yield_focus_to_foreign_x11_window,
};

pub fn platform() -> Platform {
    Platform::Linux
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_linux_platform() {
        assert_eq!(platform(), Platform::Linux);
    }
}
