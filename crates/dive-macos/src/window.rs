use dive_protocol::{DisplayGeometry, Point, Rect};

/// macOS window levels matching Freefall's dual-layer overlay architecture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayLayer {
    /// Companion AI cursor, label pills, speech bubble, confirmation pill.
    Companion = 1000,
    /// Annotation ink strokes, target highlight boxes, arrows, note cards.
    Draw = 999,
}

/// Converts a top-left Quartz Y coordinate to bottom-left AppKit Y coordinate.
pub fn quartz_to_appkit_y(main_height: f64, y: f64, height: f64) -> f64 {
    main_height - (y + height)
}

/// Computes a notch-safe floating panel origin (in top-left logical coordinates).
/// Guards against non-finite anchors and narrow screens.
pub fn notch_safe_panel_origin(
    screen: Rect,
    visible: Rect,
    anchor_x: Option<f64>,
    panel_w: f64,
    panel_h: f64,
) -> Point {
    let centered_x = visible.x + (visible.w - panel_w) / 2.0;
    let min_x = visible.x + 8.0;
    let max_x = visible.x + visible.w - panel_w - 8.0;
    let y = (visible.y + 12.0).min((visible.y + visible.h - panel_h - 8.0).max(visible.y));
    let notch_half = 110.0;
    let screen_mid = screen.x + screen.w / 2.0;

    if max_x < min_x {
        // Screen narrower than panel: center cleanly.
        return Point::new(centered_x, y);
    }

    let x = match anchor_x.filter(|v| v.is_finite()) {
        Some(ax) => {
            let candidate = ax - panel_w / 2.0;
            let clips = candidate < min_x || candidate > max_x;
            let overlaps_notch =
                (ax - screen_mid).abs() < notch_half && visible.y > screen.y + 28.0;
            if clips || overlaps_notch { centered_x.clamp(min_x, max_x) } else { candidate }
        }
        None => centered_x.clamp(min_x, max_x),
    };
    Point::new(x, y)
}

/// Configures a Tauri-owned macOS `NSWindow` pointer as a transparent, click-through,
/// all-spaces overlay window (`level = 1000` or `999`).
///
/// Enforces main-thread execution dynamically via `MainThreadMarker::new()` and verifies
/// the Objective-C class via `isKindOfClass`. Note: full `NSPanel` subclassing with
/// `NonactivatingPanel` style mask lands in R3 alongside native input/AX hooks.
///
/// # Safety
/// Caller must pass a valid live Objective-C `NSWindow*` pointer (or null, which returns `Err`).
#[cfg(target_os = "macos")]
pub unsafe fn configure_overlay_nswindow(
    ns_window_ptr: *mut std::ffi::c_void,
    layer: OverlayLayer,
    share_in_capture: bool,
) -> Result<(), String> {
    use objc2::{ClassType, MainThreadMarker, runtime::AnyObject};
    use objc2_app_kit::{NSColor, NSWindow, NSWindowCollectionBehavior, NSWindowSharingType};

    let _mtm =
        MainThreadMarker::new().ok_or("configure_overlay_nswindow must run on main thread")?;
    if ns_window_ptr.is_null() {
        return Err("null NSWindow pointer".to_string());
    }
    let obj = unsafe { &*(ns_window_ptr as *const AnyObject) };
    if !obj.class().responds_to(objc2::sel!(setLevel:))
        || !unsafe { objc2::msg_send![obj, isKindOfClass: NSWindow::class()] }
    {
        return Err("pointer is not an NSWindow instance".to_string());
    }
    let window = unsafe { &*(ns_window_ptr as *const NSWindow) };
    window.setLevel(layer as isize);
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    window.setHidesOnDeactivate(false);
    window.setOpaque(false);
    window.setHasShadow(false);
    window.setBackgroundColor(Some(&NSColor::clearColor()));
    window.setIgnoresMouseEvents(true);
    window.setSharingType(if share_in_capture {
        NSWindowSharingType::ReadOnly
    } else {
        NSWindowSharingType::None
    });
    Ok(())
}

/// Queries the primary macOS display geometry via `NSScreen::screens().firstObject()`.
/// Returns `None` if called off the main thread or if no screen is attached.
#[cfg(target_os = "macos")]
pub fn primary_screen_frame() -> Option<DisplayGeometry> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;

    let mtm = MainThreadMarker::new()?;
    let screens = NSScreen::screens(mtm);
    let screen = screens.firstObject()?;
    let frame = screen.frame();
    let scale = screen.backingScaleFactor();
    Some(DisplayGeometry {
        id: 0,
        width_pt: frame.size.width,
        height_pt: frame.size.height,
        scale,
        origin: Point::new(frame.origin.x, frame.origin.y),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_quartz_y_and_positions_notch_safe_panel() {
        assert_eq!(quartz_to_appkit_y(982.0, 100.0, 40.0), 842.0);
        let screen = Rect::new(0.0, 0.0, 1512.0, 982.0);
        let visible = Rect::new(0.0, 38.0, 1512.0, 944.0);
        let centered = notch_safe_panel_origin(screen, visible, Some(756.0), 400.0, 560.0);
        assert!((centered.x - 556.0).abs() < 0.1);
        assert!((centered.y - 50.0).abs() < 0.1);
        let nan_safe = notch_safe_panel_origin(screen, visible, Some(f64::NAN), 400.0, 560.0);
        assert!(nan_safe.x.is_finite());
    }
}
