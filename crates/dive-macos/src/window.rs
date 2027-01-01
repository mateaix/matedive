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

/// macOS window level for the floating assistant HUD (`NSStatusWindowLevel = 25`),
/// kept above normal/floating/modal app windows and strictly below `NSPopUpMenuWindowLevel`
/// (`101`, used by native `<select>`, CJK IME, and menu-bar popups) as well as `OverlayLayer::Draw` (`999`).
pub const ASSISTANT_HUD_LEVEL: isize = 25;

/// Returns the primary display's menu-bar top inset in logical points (clamped `24.0..=56.0`),
/// falling back to `28.0` off main thread or if `NSScreen` is unavailable.
#[cfg(target_os = "macos")]
pub fn primary_menu_bar_inset() -> f64 {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;

    let Some(mtm) = MainThreadMarker::new() else {
        return 28.0;
    };
    let Some(screen) = NSScreen::screens(mtm).firstObject() else {
        return 28.0;
    };
    let frame = screen.frame();
    let visible = screen.visibleFrame();
    let top_inset = frame.size.height - (visible.origin.y - frame.origin.y + visible.size.height);
    if top_inset.is_finite() { top_inset.clamp(24.0, 56.0) } else { 28.0 }
}

/// Returns the menu-bar top inset in logical points for the macOS display matching the given
/// Quartz top-left geometry (`origin`, `width_pt`, `height_pt`). Falls back to
/// `primary_menu_bar_inset()` if unmatched or off the main thread.
#[cfg(target_os = "macos")]
pub fn menu_bar_inset_for_display(origin: Point, width_pt: f64, height_pt: f64) -> f64 {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;

    if !origin.x.is_finite()
        || !origin.y.is_finite()
        || !width_pt.is_finite()
        || !height_pt.is_finite()
        || width_pt <= 0.0
        || height_pt <= 0.0
    {
        return primary_menu_bar_inset();
    }
    let Some(mtm) = MainThreadMarker::new() else {
        return primary_menu_bar_inset();
    };
    let screens = NSScreen::screens(mtm);
    let Some(first) = screens.firstObject() else {
        return 28.0;
    };
    let main_h = first.frame().size.height;
    let target = Rect::new(origin.x, origin.y, width_pt, height_pt);
    let mut best_overlap = 0.0_f64;
    let mut best_inset: Option<f64> = None;

    for i in 0..screens.count() {
        let screen = screens.objectAtIndex(i);
        let frame = screen.frame();
        let visible = screen.visibleFrame();
        let qx = frame.origin.x;
        let qy = main_h - (frame.origin.y + frame.size.height);
        let qw = frame.size.width;
        let qh = frame.size.height;
        let top_inset =
            frame.size.height - (visible.origin.y - frame.origin.y + visible.size.height);
        if !top_inset.is_finite() || top_inset < 0.0 {
            continue;
        }
        let clamped = top_inset.clamp(0.0, 56.0);
        if (qx - origin.x).abs() <= 2.0
            && (qy - origin.y).abs() <= 2.0
            && (qw - width_pt).abs() <= 2.0
            && (qh - height_pt).abs() <= 2.0
        {
            return clamped;
        }
        let ix0 = target.x.max(qx);
        let iy0 = target.y.max(qy);
        let ix1 = (target.x + target.w).min(qx + qw);
        let iy1 = (target.y + target.h).min(qy + qh);
        let area = (ix1 - ix0).max(0.0) * (iy1 - iy0).max(0.0);
        if area > best_overlap {
            best_overlap = area;
            best_inset = Some(clamped);
        }
    }
    best_inset.unwrap_or_else(primary_menu_bar_inset)
}

/// Computes `(top, right, bottom, left)` logical-point safe-area insets from AppKit
/// `NSScreen` `frame` and `visibleFrame` rectangles (bottom-left origin).
pub fn compute_appkit_safe_insets(frame: Rect, visible: Rect) -> (f64, f64, f64, f64) {
    let finite = [frame.x, frame.y, frame.w, frame.h, visible.x, visible.y, visible.w, visible.h]
        .iter()
        .all(|v| v.is_finite());
    if !finite || frame.w <= 0.0 || frame.h <= 0.0 || visible.w <= 0.0 || visible.h <= 0.0 {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let left = (visible.x - frame.x).max(0.0);
    let bottom = (visible.y - frame.y).max(0.0);
    let right = ((frame.x + frame.w) - (visible.x + visible.w)).max(0.0);
    let top = ((frame.y + frame.h) - (visible.y + visible.h)).max(0.0);
    (top, right, bottom, left)
}

/// Returns `(top, right, bottom, left)` logical-point safe-area insets for the macOS display
/// matching the given Quartz top-left geometry. Returns `None` if off main thread, dimensions
/// are invalid, or no `NSScreen` is available.
#[cfg(target_os = "macos")]
pub fn safe_insets_for_display(
    origin: Point,
    width_pt: f64,
    height_pt: f64,
) -> Option<(f64, f64, f64, f64)> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;

    if !origin.x.is_finite()
        || !origin.y.is_finite()
        || !width_pt.is_finite()
        || !height_pt.is_finite()
        || width_pt <= 0.0
        || height_pt <= 0.0
    {
        return None;
    }
    let mtm = MainThreadMarker::new()?;
    let screens = NSScreen::screens(mtm);
    let first = screens.firstObject()?;
    let main_h = first.frame().size.height;
    let target = Rect::new(origin.x, origin.y, width_pt, height_pt);
    let mut best_overlap = 0.0_f64;
    let mut best_insets: Option<(f64, f64, f64, f64)> = None;

    for i in 0..screens.count() {
        let screen = screens.objectAtIndex(i);
        let f = screen.frame();
        let v = screen.visibleFrame();
        let qx = f.origin.x;
        let qy = main_h - (f.origin.y + f.size.height);
        let qw = f.size.width;
        let qh = f.size.height;
        let insets = compute_appkit_safe_insets(
            Rect::new(f.origin.x, f.origin.y, f.size.width, f.size.height),
            Rect::new(v.origin.x, v.origin.y, v.size.width, v.size.height),
        );
        if (qx - origin.x).abs() <= 2.0
            && (qy - origin.y).abs() <= 2.0
            && (qw - width_pt).abs() <= 2.0
            && (qh - height_pt).abs() <= 2.0
        {
            return Some(insets);
        }
        let ix0 = target.x.max(qx);
        let iy0 = target.y.max(qy);
        let ix1 = (target.x + target.w).min(qx + qw);
        let iy1 = (target.y + target.h).min(qy + qh);
        let area = (ix1 - ix0).max(0.0) * (iy1 - iy0).max(0.0);
        if area > best_overlap {
            best_overlap = area;
            best_insets = Some(insets);
        }
    }
    best_insets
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
    let y = (visible.y + 4.0).min((visible.y + visible.h - panel_h - 8.0).max(visible.y));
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

/// Configures the interactive floating assistant HUD `NSWindow` to follow the user across
/// all desktop Spaces and fullscreen Spaces (`CanJoinAllSpaces | FullScreenAuxiliary`) without
/// hiding on deactivate. Preserves mouse interactivity and capture-sharing settings.
///
/// # Safety
/// Caller must pass a valid live Objective-C `NSWindow*` pointer (or null, which returns `Err`).
#[cfg(target_os = "macos")]
pub unsafe fn configure_assistant_nswindow(
    ns_window_ptr: *mut std::ffi::c_void,
) -> Result<(), String> {
    use objc2::{ClassType, MainThreadMarker, runtime::AnyObject};
    use objc2_app_kit::{NSWindow, NSWindowCollectionBehavior};

    let _mtm =
        MainThreadMarker::new().ok_or("configure_assistant_nswindow must run on main thread")?;
    if ns_window_ptr.is_null() {
        return Err("null NSWindow pointer".to_string());
    }
    let obj = unsafe { &*(ns_window_ptr as *const AnyObject) };
    if !obj.class().responds_to(objc2::sel!(setCollectionBehavior:))
        || !obj.class().responds_to(objc2::sel!(setLevel:))
        || !unsafe { objc2::msg_send![obj, isKindOfClass: NSWindow::class()] }
    {
        return Err("pointer is not an NSWindow instance".to_string());
    }
    let window = unsafe { &*(ns_window_ptr as *const NSWindow) };
    window.setLevel(ASSISTANT_HUD_LEVEL);
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary,
    );
    window.setHidesOnDeactivate(false);
    Ok(())
}

/// Shows the assistant HUD `NSWindow` without activating MateDive or stealing keyboard focus.
/// Pairs with `TaoWindow::set_focusable(false)` so passive buttons never disturb the active app.
///
/// # Safety
/// Caller must pass a valid live Objective-C `NSWindow*` pointer (or null, which returns `Err`).
#[cfg(target_os = "macos")]
pub unsafe fn show_assistant_nswindow_nonactivating(
    ns_window_ptr: *mut std::ffi::c_void,
) -> Result<(), String> {
    use objc2::{ClassType, MainThreadMarker, runtime::AnyObject};
    use objc2_app_kit::NSWindow;

    let _mtm = MainThreadMarker::new()
        .ok_or("show_assistant_nswindow_nonactivating must run on main thread")?;
    if ns_window_ptr.is_null() {
        return Err("null NSWindow pointer".to_string());
    }
    let obj = unsafe { &*(ns_window_ptr as *const AnyObject) };
    if !obj.class().responds_to(objc2::sel!(orderFrontRegardless))
        || !unsafe { objc2::msg_send![obj, isKindOfClass: NSWindow::class()] }
    {
        return Err("pointer is not an NSWindow instance".to_string());
    }
    let window = unsafe { &*(ns_window_ptr as *const NSWindow) };
    window.orderFrontRegardless();
    Ok(())
}

/// Shows or hides the transparent overlay `NSWindow` without activating MateDive or
/// stealing keyboard focus (`orderFrontRegardless` / `orderOut`).
///
/// # Safety
/// Caller must pass a valid live Objective-C `NSWindow*` pointer (or null, which returns `Err`).
#[cfg(target_os = "macos")]
pub unsafe fn set_overlay_nswindow_visible(
    ns_window_ptr: *mut std::ffi::c_void,
    visible: bool,
) -> Result<(), String> {
    use objc2::{ClassType, MainThreadMarker, runtime::AnyObject};
    use objc2_app_kit::NSWindow;

    let _mtm =
        MainThreadMarker::new().ok_or("set_overlay_nswindow_visible must run on main thread")?;
    if ns_window_ptr.is_null() {
        return Err("null NSWindow pointer".to_string());
    }
    let obj = unsafe { &*(ns_window_ptr as *const AnyObject) };
    let sel = if visible { objc2::sel!(orderFrontRegardless) } else { objc2::sel!(orderOut:) };
    if !obj.class().responds_to(sel)
        || !unsafe { objc2::msg_send![obj, isKindOfClass: NSWindow::class()] }
    {
        return Err("pointer is not an NSWindow instance".to_string());
    }
    let window = unsafe { &*(ns_window_ptr as *const NSWindow) };
    if visible {
        window.orderFrontRegardless();
    } else {
        window.orderOut(None);
    }
    Ok(())
}

/// Returns the display whose Quartz point bounds contain `pt`, ignoring non-finite coordinates.
pub fn display_containing_point(
    displays: &[DisplayGeometry],
    pt: Point,
) -> Option<&DisplayGeometry> {
    if !pt.x.is_finite() || !pt.y.is_finite() {
        return None;
    }
    displays.iter().find(|d| {
        pt.x >= d.origin.x
            && pt.x < d.origin.x + d.width_pt
            && pt.y >= d.origin.y
            && pt.y < d.origin.y + d.height_pt
    })
}

/// Returns the display with the largest positive intersection area against `rect`,
/// falling back to the first display if no overlap exists or bounds are non-finite.
pub fn display_for_rect(displays: &[DisplayGeometry], rect: Rect) -> Option<&DisplayGeometry> {
    if displays.is_empty() {
        return None;
    }
    let finite = rect.x.is_finite()
        && rect.y.is_finite()
        && rect.w.is_finite()
        && rect.h.is_finite()
        && rect.w > 0.0
        && rect.h > 0.0;
    if !finite {
        return displays.first();
    }
    let mut best: Option<(f64, &DisplayGeometry)> = None;
    for d in displays {
        let ix0 = rect.x.max(d.origin.x);
        let iy0 = rect.y.max(d.origin.y);
        let ix1 = (rect.x + rect.w).min(d.origin.x + d.width_pt);
        let iy1 = (rect.y + rect.h).min(d.origin.y + d.height_pt);
        let area = (ix1 - ix0).max(0.0) * (iy1 - iy0).max(0.0);
        if area > 0.0 && best.is_none_or(|(a, _)| area > a) {
            best = Some((area, d));
        }
    }
    best.map(|(_, d)| d).or_else(|| displays.first())
}

/// Reads the current global cursor position in top-left Quartz points without requiring
/// Accessibility or Input Monitoring permissions. Returns `None` on non-macOS or errors.
pub fn current_mouse_location_quartz() -> Option<Point> {
    #[cfg(target_os = "macos")]
    {
        use std::ffi::c_void;

        #[link(name = "CoreGraphics", kind = "framework")]
        unsafe extern "C" {
            fn CGEventCreate(source: *const c_void) -> *const c_void;
            fn CGEventGetLocation(event: *const c_void) -> objc2_core_foundation::CGPoint;
        }
        #[link(name = "CoreFoundation", kind = "framework")]
        unsafe extern "C" {
            fn CFRelease(cf: *const c_void);
        }

        let ev = unsafe { CGEventCreate(std::ptr::null()) };
        if ev.is_null() {
            return None;
        }
        let pt = unsafe { CGEventGetLocation(ev) };
        unsafe { CFRelease(ev) };
        if pt.x.is_finite() && pt.y.is_finite() { Some(Point::new(pt.x, pt.y)) } else { None }
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

/// Projects a Quartz global point into logical coordinates local to `display`.
pub fn global_to_display_local_point(display: &DisplayGeometry, pt: Point) -> Point {
    Point::new(pt.x - display.origin.x, pt.y - display.origin.y)
}

/// Projects a Quartz global rect into logical coordinates local to `display`.
pub fn global_to_display_local_rect(display: &DisplayGeometry, rect: Rect) -> Rect {
    Rect::new(rect.x - display.origin.x, rect.y - display.origin.y, rect.w, rect.h)
}

/// Queries all active macOS displays in Quartz top-left global points (main display first).
#[cfg(target_os = "macos")]
pub fn all_screen_frames() -> Vec<DisplayGeometry> {
    use objc2_core_graphics::{CGDisplayBounds, CGDisplayCopyDisplayMode, CGDisplayMode};

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGGetActiveDisplayList(
            max_displays: u32,
            active_displays: *mut u32,
            display_count: *mut u32,
        ) -> i32;
        fn CGMainDisplayID() -> u32;
    }

    let mut ids = [0u32; 16];
    let mut count = 0u32;
    let err = unsafe { CGGetActiveDisplayList(16, ids.as_mut_ptr(), &mut count) };
    if err != 0 {
        return Vec::new();
    }
    let main_id = unsafe { CGMainDisplayID() };
    let mut active = ids[..count.min(16) as usize].to_vec();
    active.sort_by_key(|&id| if id == main_id { 0 } else { 1 });

    let mut out = Vec::with_capacity(active.len());
    for id in active {
        let b = CGDisplayBounds(id);
        let scale = CGDisplayCopyDisplayMode(id)
            .map(|mode| {
                let pw = CGDisplayMode::pixel_width(Some(&mode)) as f64;
                let lw = CGDisplayMode::width(Some(&mode)) as f64;
                if lw > 0.0 { pw / lw } else { 1.0 }
            })
            .unwrap_or(1.0);
        out.push(DisplayGeometry {
            id,
            width_pt: b.size.width,
            height_pt: b.size.height,
            scale,
            origin: Point::new(b.origin.x, b.origin.y),
        });
    }
    out
}

/// Queries the primary macOS display geometry in Quartz top-left global points,
/// falling back to `NSScreen::screens().firstObject()` on main thread if needed.
#[cfg(target_os = "macos")]
pub fn primary_screen_frame() -> Option<DisplayGeometry> {
    if let Some(first) = all_screen_frames().into_iter().next() {
        return Some(first);
    }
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

/// Returns `true` when the macOS GUI session screen is locked (`CGSSessionScreenIsLocked`).
/// On non-macOS platforms returns `false`.
pub fn is_screen_locked() -> bool {
    #[cfg(target_os = "macos")]
    {
        use objc2_core_foundation::CFString;
        use std::ffi::c_void;

        #[link(name = "CoreGraphics", kind = "framework")]
        unsafe extern "C" {
            fn CGSessionCopyCurrentDictionary() -> *const c_void;
        }
        #[link(name = "CoreFoundation", kind = "framework")]
        unsafe extern "C" {
            fn CFRelease(cf: *const c_void);
            fn CFDictionaryGetValue(dict: *const c_void, key: *const c_void) -> *const c_void;
            fn CFGetTypeID(cf: *const c_void) -> usize;
            fn CFBooleanGetTypeID() -> usize;
            fn CFBooleanGetValue(boolean: *const c_void) -> bool;
            fn CFNumberGetTypeID() -> usize;
            fn CFNumberGetValue(
                number: *const c_void,
                the_type: isize,
                value_ptr: *mut c_void,
            ) -> bool;
        }

        struct OwnedDict(*const c_void);
        impl Drop for OwnedDict {
            fn drop(&mut self) {
                if !self.0.is_null() {
                    unsafe { CFRelease(self.0) };
                }
            }
        }

        let dict = OwnedDict(unsafe { CGSessionCopyCurrentDictionary() });
        if dict.0.is_null() {
            return false;
        }
        let key = CFString::from_str("CGSSessionScreenIsLocked");
        let val = unsafe { CFDictionaryGetValue(dict.0, (key.as_ref() as *const CFString).cast()) };
        if val.is_null() {
            return false;
        }
        let ty = unsafe { CFGetTypeID(val) };
        if ty == unsafe { CFBooleanGetTypeID() } {
            unsafe { CFBooleanGetValue(val) }
        } else if ty == unsafe { CFNumberGetTypeID() } {
            let mut n: i32 = 0;
            // kCFNumberSInt32Type = 3
            let ok = unsafe { CFNumberGetValue(val, 3, (&mut n as *mut i32).cast()) };
            ok && n != 0
        } else {
            false
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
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
        assert!((centered.y - 42.0).abs() < 0.1);
        let nan_safe = notch_safe_panel_origin(screen, visible, Some(f64::NAN), 400.0, 560.0);
        assert!(nan_safe.x.is_finite());
    }

    #[test]
    fn resolves_multi_display_negative_and_stacked_origins() {
        let displays = vec![
            DisplayGeometry {
                id: 1,
                width_pt: 1512.0,
                height_pt: 982.0,
                scale: 2.0,
                origin: Point::new(0.0, 0.0),
            },
            DisplayGeometry {
                id: 2,
                width_pt: 1920.0,
                height_pt: 1080.0,
                scale: 1.0,
                origin: Point::new(-1920.0, 0.0),
            },
            DisplayGeometry {
                id: 3,
                width_pt: 1440.0,
                height_pt: 900.0,
                scale: 2.0,
                origin: Point::new(0.0, -900.0),
            },
        ];
        assert_eq!(
            display_containing_point(&displays, Point::new(-500.0, 200.0)).map(|d| d.id),
            Some(2)
        );
        assert_eq!(
            display_containing_point(&displays, Point::new(200.0, -300.0)).map(|d| d.id),
            Some(3)
        );
        assert!(display_containing_point(&displays, Point::new(f64::NAN, 0.0)).is_none());

        let r = Rect::new(-1000.0, 100.0, 1100.0, 400.0);
        let chosen = display_for_rect(&displays, r).unwrap();
        assert_eq!(chosen.id, 2);
        let local_pt = global_to_display_local_point(chosen, Point::new(-900.0, 250.0));
        assert_eq!(local_pt, Point::new(1020.0, 250.0));
        let local_rect =
            global_to_display_local_rect(chosen, Rect::new(-1000.0, 100.0, 200.0, 100.0));
        assert_eq!(local_rect, Rect::new(920.0, 100.0, 200.0, 100.0));
    }
}

/// Sets the running application's Dock image from bundled multi-resolution ICNS data.
/// AppKit chooses a native 1x/2x representation; the artwork is never blurred in code.
/// Must be called on the main thread. This only changes presentation, not permissions.
#[cfg(target_os = "macos")]
pub fn set_dock_icon(icns: &[u8]) -> Result<(), String> {
    use objc2::{AllocAnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;

    let mtm = MainThreadMarker::new().ok_or("Dock icon update must run on the main thread")?;
    let data = NSData::with_bytes(icns);
    let image = NSImage::initWithData(NSImage::alloc(), &data).ok_or("Invalid Dock icon data")?;
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: validated main-thread access and a live, AppKit-decoded image.
    unsafe { app.setApplicationIconImage(Some(&image)) };
    Ok(())
}

#[cfg(all(test, target_os = "macos"))]
mod dock_icon_tests {
    #[test]
    fn dock_icon_refuses_appkit_access_from_worker_thread() {
        let error = std::thread::spawn(|| super::set_dock_icon(b"not-an-image"))
            .join()
            .expect("worker panicked")
            .expect_err("background AppKit access must be refused");
        assert!(error.contains("main thread"));
    }

    #[test]
    fn configure_assistant_nswindow_fails_closed_off_main_thread_or_null() {
        let error = std::thread::spawn(|| unsafe {
            super::configure_assistant_nswindow(std::ptr::null_mut())
        })
        .join()
        .expect("worker panicked")
        .expect_err("background or null call must fail closed");
        assert!(
            error.contains("main thread") || error.contains("null"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn set_overlay_nswindow_visible_fails_closed_off_main_thread_or_null() {
        let error = std::thread::spawn(|| unsafe {
            super::set_overlay_nswindow_visible(std::ptr::null_mut(), true)
        })
        .join()
        .expect("worker panicked")
        .expect_err("background or null call must fail closed");
        assert!(
            error.contains("main thread") || error.contains("null"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn show_assistant_nswindow_nonactivating_fails_closed_off_main_thread_or_null() {
        let error = std::thread::spawn(|| unsafe {
            super::show_assistant_nswindow_nonactivating(std::ptr::null_mut())
        })
        .join()
        .expect("worker panicked")
        .expect_err("background or null call must fail closed");
        assert!(
            error.contains("main thread") || error.contains("null"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn computes_appkit_safe_insets_for_dock_positions() {
        // Bottom Dock (87pt) + menu bar (30pt) on 1920x1080.
        assert_eq!(
            super::compute_appkit_safe_insets(
                super::Rect::new(0.0, 0.0, 1920.0, 1080.0),
                super::Rect::new(0.0, 87.0, 1920.0, 963.0),
            ),
            (30.0, 0.0, 87.0, 0.0)
        );
        // Left Dock (64pt) + menu bar (25pt).
        assert_eq!(
            super::compute_appkit_safe_insets(
                super::Rect::new(0.0, 0.0, 1440.0, 900.0),
                super::Rect::new(64.0, 0.0, 1376.0, 875.0),
            ),
            (25.0, 0.0, 0.0, 64.0)
        );
        // Right Dock (72pt) + menu bar (25pt).
        assert_eq!(
            super::compute_appkit_safe_insets(
                super::Rect::new(0.0, 0.0, 1440.0, 900.0),
                super::Rect::new(0.0, 0.0, 1368.0, 875.0),
            ),
            (25.0, 72.0, 0.0, 0.0)
        );
        // Oversized Dock (140pt).
        assert_eq!(
            super::compute_appkit_safe_insets(
                super::Rect::new(0.0, 0.0, 1920.0, 1080.0),
                super::Rect::new(0.0, 140.0, 1920.0, 916.0),
            ),
            (24.0, 0.0, 140.0, 0.0)
        );
        // Auto-hidden Dock (0pt bottom, 25pt top).
        assert_eq!(
            super::compute_appkit_safe_insets(
                super::Rect::new(0.0, 0.0, 1440.0, 900.0),
                super::Rect::new(0.0, 0.0, 1440.0, 875.0),
            ),
            (25.0, 0.0, 0.0, 0.0)
        );
    }
}
