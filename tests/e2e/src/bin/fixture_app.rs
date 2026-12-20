//! Real macOS Cocoa `FixtureApp` helper binary used by `matedive-e2e` to test
//! live window enumeration, PID-reuse binding, `AXUIElement` traversal,
//! password-field pruning/masking, and `AXPress` execution.

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject};
    use objc2::{DefinedClass, MainThreadMarker, define_class, msg_send, sel};
    use objc2_app_kit::{
        NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSButton,
        NSSecureTextField, NSTextField, NSWindow, NSWindowStyleMask,
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
    use std::io::Write;

    struct HandlerIvars {
        input: Retained<NSTextField>,
        status: Retained<NSTextField>,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "MateDiveFixtureHandler"]
        #[ivars = HandlerIvars]
        struct FixtureHandler;

        impl FixtureHandler {
            #[unsafe(method(onSubmit:))]
            fn on_submit(&self, _sender: Option<&AnyObject>) {
                let text = self.ivars().input.stringValue().to_string();
                let msg = format!("SUBMITTED:{text}");
                let ns_msg = NSString::from_str(&msg);
                self.ivars().status.setStringValue(&ns_msg);
                let _ = writeln!(std::io::stdout(), "{msg}");
                let _ = std::io::stdout().flush();
            }
        }
    );

    impl FixtureHandler {
        fn new(
            mtm: MainThreadMarker,
            input: Retained<NSTextField>,
            status: Retained<NSTextField>,
        ) -> Retained<Self> {
            let this = mtm.alloc::<Self>().set_ivars(HandlerIvars { input, status });
            unsafe { msg_send![super(this), init] }
        }
    }

    let mtm = MainThreadMarker::new().expect("fixture_app must run on main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);

    let frame = NSRect::new(NSPoint::new(200.0, 400.0), NSSize::new(420.0, 220.0));
    let style =
        NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Miniaturizable;
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            mtm.alloc::<NSWindow>(),
            frame,
            style,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    window.setTitle(&NSString::from_str("MateDive FixtureApp"));
    window.setCollectionBehavior(objc2_app_kit::NSWindowCollectionBehavior::CanJoinAllSpaces);
    window.center();
    let content = window.contentView().expect("contentView");

    let input = NSTextField::new(mtm);
    input.setFrame(NSRect::new(NSPoint::new(24.0, 150.0), NSSize::new(372.0, 26.0)));
    input.setPlaceholderString(Some(&NSString::from_str("Fixture Input")));

    let status = NSTextField::labelWithString(&NSString::from_str("READY"), mtm);
    status.setFrame(NSRect::new(NSPoint::new(24.0, 24.0), NSSize::new(372.0, 24.0)));

    // Declare handler before attaching to submit/window so teardown drops button before handler.
    let handler = FixtureHandler::new(mtm, input.clone(), status.clone());

    let secret = NSSecureTextField::new(mtm);
    secret.setFrame(NSRect::new(NSPoint::new(24.0, 110.0), NSSize::new(372.0, 26.0)));
    secret.setPlaceholderString(Some(&NSString::from_str("Fixture Secret")));
    secret.setStringValue(&NSString::from_str("TOPSECRET-12345"));

    let submit = NSButton::new(mtm);
    submit.setFrame(NSRect::new(NSPoint::new(24.0, 62.0), NSSize::new(160.0, 32.0)));
    submit.setTitle(&NSString::from_str("Fixture Submit"));
    unsafe {
        submit.setTarget(Some(&handler));
        submit.setAction(Some(sel!(onSubmit:)));
    }
    content.addSubview(&input);
    content.addSubview(&secret);
    content.addSubview(&status);
    content.addSubview(&submit);

    app.finishLaunching();
    window.orderFrontRegardless();
    window.makeKeyAndOrderFront(None);
    window.display();
    app.activate();

    let _ = writeln!(
        std::io::stdout(),
        "READY pid={} visible={} win_num={}",
        std::process::id(),
        window.isVisible(),
        window.windowNumber()
    );
    let _ = std::io::stdout().flush();

    app.run();
}
