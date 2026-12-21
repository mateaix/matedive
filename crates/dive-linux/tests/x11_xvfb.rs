//! Live X11 Xvfb integration test (runs in Ubuntu GitHub Actions via `xvfb-run -a`).
//! Gracefully skips when `DISPLAY` is unset on headless environments.

#[cfg(target_os = "linux")]
#[test]
fn x11_xvfb_displays_capture_and_move() {
    use dive_action::PlannedEvent;
    use dive_capture::CaptureScope;
    use dive_linux::linux_backends_shared;
    use dive_protocol::Mode;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    if std::env::var("DISPLAY").ok().is_none_or(|d| d.trim().is_empty()) {
        eprintln!("skipping x11_xvfb test: DISPLAY is unset");
        return;
    }
    if std::env::var("WAYLAND_DISPLAY").ok().is_some_and(|w| !w.trim().is_empty()) {
        eprintln!("skipping x11_xvfb test: running on Wayland");
        return;
    }

    let (backends, _sec) = linux_backends_shared(Arc::new(AtomicBool::new(false)));
    let displays = backends.capture.displays();
    assert!(!displays.is_empty(), "expected at least one Xvfb display");

    let frame = backends.capture.grab(CaptureScope::FullScreen).expect("Xvfb grab should succeed");
    assert!(frame.width > 0 && frame.height > 0);
    assert!(!frame.jpeg.is_empty(), "expected non-empty JPEG from Xvfb");

    let via = backends
        .input
        .execute(Mode::Drive, &[PlannedEvent::Move { x: 100.0, y: 100.0 }])
        .expect("XTest pointer move should succeed on Xvfb");
    assert_eq!(via, dive_protocol::ObservedVia::HidEvents);
}
