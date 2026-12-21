//! Linux platform adapter: complete cross-tested X11 keysym & `evdev` keycode tables,
//! X11/Wayland session & compositor grab guards, AT-SPI2 multi-toolkit safety/write
//! verifiers, and truthful fail-closed `LinuxBackends`.

pub mod atspi;
pub mod keys;
#[cfg(target_os = "linux")]
pub mod linux_atspi;
pub mod session;
#[cfg(target_os = "linux")]
pub mod wayland_capture;
#[cfg(target_os = "linux")]
pub mod x11_backend;

use dive_protocol::Platform;

pub use atspi::{
    ATSPI_ROLE_ENTRY, ATSPI_ROLE_PASSWORD_TEXT, ATSPI_ROLE_TEXT, LinuxAccessibility, LinuxCapture,
    LinuxInput, LinuxProcessProbe, classify_atspi_write_outcome, is_atspi_secure,
    is_atspi_writable, linux_backends, linux_backends_shared, suppress_atspi_readback_echo,
};
pub use keys::{evdev_keycode, keysym};
#[cfg(target_os = "linux")]
pub use linux_atspi::LiveLinuxAccessibility;
pub use session::{
    DisplayServer, LinuxSessionEnv, detect_display_server, validate_x11_fullscreen_grab,
};
#[cfg(target_os = "linux")]
pub use x11_backend::{
    LinuxTakeoverCallback, LiveLinuxProcessProbe, LiveX11Capture, LiveX11Input,
    XInput2TakeoverMonitor,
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
