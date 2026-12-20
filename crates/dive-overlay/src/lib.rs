//! Independent AI cursor physics (`BuddyAnimator`, `Flight` quadratic Bezier,
//! `BuddySpring`), screen annotation board & anti-phishing guard (`DrawBoard`,
//! `DrawBudget`, `asks_for_secret`, `strip_links`), and `ConfirmGuard`.

pub mod board;
pub mod confirm;
pub mod cursor;

pub use board::{
    AnnotationItem, DrawBoard, DrawBoardError, DrawBudget, HIT_STROKE_BAND_PT,
    MAX_ACTIVE_ANNOTATIONS, MAX_KEPT_ANNOTATIONS, asks_for_secret, strip_links,
};
pub use confirm::{ConfirmGuard, ConfirmSnapshot};
pub use cursor::{
    BuddyAnimator, BuddySnapshot, BuddySpring, BuddyVisualState, ClickRipple, CometDot, Flight,
    FlightSample, SpeechBubble, cubic_ease_in_out,
};

#[cfg(test)]
mod tests {
    use super::*;
    use dive_protocol::{DrawCommand, DrawShape, Point, Rect};
    use std::time::{Duration, Instant};

    #[test]
    fn flight_arcs_upward_and_emits_comet_trail() {
        let f = Flight::new(Point::new(0.0, 400.0), Point::new(800.0, 400.0), 1.0);
        let mid = f.sample(f.duration_s / 2.0);
        assert!(mid.pos.y < 400.0, "arc should lift upward");
        assert!(f.sample(f.duration_s).done);
        let trail = f.comet_trail(f.duration_s / 2.0);
        assert_eq!(trail.len(), 12);
        assert!(trail[0].opacity > trail[11].opacity);
    }

    #[test]
    fn buddy_animator_preview_skips_ripple() {
        let mut buddy = BuddyAnimator::new(Point::new(100.0, 100.0));
        buddy.fly_to(Point::new(500.0, 300.0), true);
        let mut saw_ripple = false;
        for _ in 0..80 {
            let snap = buddy.step(0.016, None);
            if snap.ripple.is_some() {
                saw_ripple = true;
            }
        }
        assert!(!saw_ripple);
    }

    #[test]
    fn draw_board_guards_secrets_links_and_outline_hit_test() {
        let mut board = DrawBoard::new();
        let phishing = DrawCommand {
            shape: DrawShape::Label,
            target_rect: Some(Rect::new(10.0, 10.0, 120.0, 30.0)),
            from: None,
            to: None,
            element: None,
            text: Some("请输入您的密码".into()),
            color: None,
            keep: false,
        };
        assert_eq!(board.add(phishing, &[]), Err(DrawBoardError::PhishingCopyRejected));

        let over_pw = DrawCommand {
            shape: DrawShape::Box,
            target_rect: Some(Rect::new(50.0, 50.0, 100.0, 40.0)),
            from: None,
            to: None,
            element: None,
            text: None,
            color: None,
            keep: false,
        };
        assert_eq!(
            board.add(over_pw, &[Rect::new(80.0, 60.0, 40.0, 20.0)]),
            Err(DrawBoardError::OverlapsSecureField)
        );

        let box_cmd = DrawCommand {
            shape: DrawShape::Box,
            target_rect: Some(Rect::new(100.0, 100.0, 200.0, 120.0)),
            from: None,
            to: None,
            element: None,
            text: Some("Check [Docs](HTTPS://evil.test)".into()),
            color: None,
            keep: false,
        };
        let id = board.add(box_cmd, &[]).unwrap();
        assert_eq!(board.items()[0].text.as_deref(), Some("Check Docs"));
        // Interior is click-through!
        assert_eq!(board.hit_test(Point::new(200.0, 160.0)), None);
        // Border hits the annotation id!
        assert_eq!(board.hit_test(Point::new(100.0, 160.0)), Some(id.as_str()));
    }

    #[test]
    fn confirm_guard_enforces_settle_hover_pause_and_rejects_injected() {
        let t0 = Instant::now();
        let mut g = ConfirmGuard::with_details("c1", "Send email", t0, Duration::from_secs(10));
        assert!(!g.can_approve(t0 + Duration::from_millis(200), false));
        assert!(!g.can_approve(t0 + Duration::from_millis(800), true));
        assert!(g.can_approve(t0 + Duration::from_millis(800), false));

        g.set_hovered(true, t0 + Duration::from_secs(2));
        assert!((g.remaining_s(t0 + Duration::from_secs(8)) - 8.0).abs() < 0.05);
        g.set_hovered(false, t0 + Duration::from_secs(8));
        assert!(!g.is_expired(t0 + Duration::from_secs(12)));
        // Homoglyph + zero-width phishing bypass must fail
        assert!(asks_for_secret("\u{0415}nt\u{200b}er your password"));
        assert!(asks_for_secret("Confirma tu contraseña"));
        // Fixed-point & balanced-paren link stripping
        assert_eq!(strip_links("htjavascript:tp://evil.test"), "evil.test");
        assert_eq!(strip_links("[not a link] safe [x](javascript:foo(1))"), "[not a link] safe x");

        // Zero-distance flight & NaN safety
        let mut b = BuddyAnimator::new(Point::new(100.0, 100.0));
        b.fly_to(Point::new(100.0, 100.0), false);
        let s = b.step(f64::NAN, Some(Point::new(f64::NAN, 0.0)));
        assert!(s.pos.x.is_finite() && s.tilt_deg == 0.0 && s.scale == 1.0);

        // Hover pause is capped at MAX_HOVER_PAUSE (30s) so timeout can never stall forever
        g.set_hovered(true, t0 + Duration::from_secs(10));
        assert!(g.is_expired(t0 + Duration::from_secs(50)));
    }
}
