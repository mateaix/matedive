//! Independent AI cursor physics (`BuddyAnimator`, `Flight` quadratic Bezier,
//! `BuddySpring`), screen annotation board & anti-phishing guard (`DrawBoard`,
//! `DrawBudget`, `asks_for_secret`, `strip_links`), and `ConfirmGuard`.

pub mod board;
pub mod confirm;
pub mod cursor;
pub mod spline;
pub mod subtitle;
pub mod toast;

pub use board::{
    ANNOTATION_FADE_OUT_S, ANSWER_ANNOTATION_TTL_S, AnnotationItem, DEFAULT_ANNOTATION_TTL_S,
    DrawBoard, DrawBoardError, DrawBudget, HIT_STROKE_BAND_PT, MAX_ACTIVE_ANNOTATIONS,
    MAX_KEPT_ANNOTATIONS, POST_COMPLETION_ANNOTATION_TTL_S, asks_for_secret, strip_links,
};
pub use confirm::{ConfirmGuard, ConfirmSnapshot};
pub use cursor::{
    BuddyAnimator, BuddySnapshot, BuddySpring, BuddyVisualState, ClickRipple, CometDot, Flight,
    FlightSample, ScrollCue, SpeechBubble, cubic_ease_in_out,
};
pub use spline::{MAX_SMOOTH_POINTS, smooth_catmull_rom};
pub use subtitle::{
    DEFAULT_SUBTITLE_MAX_TTL_S, DEFAULT_SUBTITLE_MIN_TTL_S, MAX_SUBTITLE_CHARS, SUBTITLE_FADE_S,
    SubtitlePlatter, SubtitleSnapshot,
};
pub use toast::{
    CHORD_TOAST_FADE_S, ChordToast, ChordToastSnapshot, DEFAULT_CHORD_TOAST_TTL_S,
    MAX_CHORD_TOAST_CHARS, format_key_chord_badge,
};

use serde::{Deserialize, Serialize};

/// Logical CSS-pixel safe-area insets reported by the native OS for the active display
/// (e.g., macOS menu bar & Dock, Windows taskbar `rcWork`, Linux `_NET_WORKAREA`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct SafeAreaInsets {
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub left: f64,
}

impl SafeAreaInsets {
    /// Clamps each edge to `0.0..=(axis * 0.25)` and normalizes non-finite values to `0.0`.
    pub fn sanitized(self, max_w: f64, max_h: f64) -> Self {
        let cap_x = if max_w.is_finite() && max_w > 0.0 { max_w * 0.25 } else { 0.0 };
        let cap_y = if max_h.is_finite() && max_h > 0.0 { max_h * 0.25 } else { 0.0 };
        let clamp = |v: f64, cap: f64| if v.is_finite() && v > 0.0 { v.min(cap) } else { 0.0 };
        Self {
            top: clamp(self.top, cap_y),
            right: clamp(self.right, cap_x),
            bottom: clamp(self.bottom, cap_y),
            left: clamp(self.left, cap_x),
        }
    }

    /// Returns `true` if every edge agrees within `0.5` CSS pixels.
    pub fn approx_eq(self, other: Self) -> bool {
        (self.top - other.top).abs() <= 0.5
            && (self.right - other.right).abs() <= 0.5
            && (self.bottom - other.bottom).abs() <= 0.5
            && (self.left - other.left).abs() <= 0.5
    }
}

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
    fn buddy_same_spot_click_emits_ripple_and_respects_reduced_motion() {
        let mut buddy = BuddyAnimator::new(Point::new(200.0, 200.0));
        buddy.fly_to(Point::new(200.0, 200.0), false);
        let snap = buddy.step(0.016, None);
        assert!(snap.ripple.is_some(), "same-spot click must emit ripple");

        // Preview at same spot must NOT emit ripple.
        let mut preview_buddy = BuddyAnimator::new(Point::new(200.0, 200.0));
        preview_buddy.fly_to(Point::new(200.0, 200.0), true);
        assert!(preview_buddy.step(0.016, None).ripple.is_none());

        // reduced_motion suppresses ripple completely.
        let mut rm = BuddyAnimator::new(Point::new(200.0, 200.0));
        rm.reduced_motion = true;
        rm.fly_to(Point::new(200.0, 200.0), false);
        assert!(rm.step(0.016, None).ripple.is_none());
    }

    #[test]
    fn buddy_show_bubble_strips_bidi_controls_and_long_invisible_prefix() {
        let mut buddy = BuddyAnimator::new(Point::new(0.0, 0.0));
        let mut text = "\u{200B}\u{202E}\u{2066}\u{FEFF}\u{00AD}".repeat(80); // 400 invisible chars > 280
        text.push_str("Done\t\nnow\u{061C}\u{200F}!");
        buddy.show_bubble(&text);
        let snap = buddy.step(0.016, None);
        let bubble = snap.bubble.expect("bubble should be present");
        assert_eq!(bubble.text, "Done now!");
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
            step_number: None,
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
            step_number: None,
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
            step_number: None,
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

    #[test]
    fn draw_board_step_badges_answer_cards_and_ttl_auto_fade() {
        let mut board = DrawBoard::new();
        let step_id = board
            .add(
                DrawCommand {
                    shape: DrawShape::Step,
                    target_rect: Some(Rect::new(100.0, 100.0, 32.0, 32.0)),
                    from: None,
                    to: None,
                    element: None,
                    step_number: Some(1),
                    text: Some("First".into()),
                    color: None,
                    keep: false,
                },
                &[],
            )
            .unwrap();
        assert_eq!(board.hit_test(Point::new(116.0, 116.0)), Some(step_id.as_str()));

        // Kept annotation never expires.
        let kept_id = board
            .add(
                DrawCommand {
                    shape: DrawShape::Answer,
                    target_rect: Some(Rect::new(40.0, 96.0, 300.0, 100.0)),
                    from: None,
                    to: None,
                    element: None,
                    step_number: None,
                    text: Some("Answer 1".into()),
                    color: None,
                    keep: true,
                },
                &[],
            )
            .unwrap();
        assert!(
            board
                .add(
                    DrawCommand {
                        shape: DrawShape::Answer,
                        target_rect: Some(Rect::new(40.0, 210.0, 300.0, 100.0)),
                        from: None,
                        to: None,
                        element: None,
                        step_number: None,
                        text: Some("Answer 2".into()),
                        color: None,
                        keep: false,
                    },
                    &[],
                )
                .is_ok()
        );
        // Max 2 Answer/Card annotations per turn.
        assert_eq!(
            board.add(
                DrawCommand {
                    shape: DrawShape::Answer,
                    target_rect: Some(Rect::new(40.0, 320.0, 300.0, 100.0)),
                    from: None,
                    to: None,
                    element: None,
                    step_number: None,
                    text: Some("Answer 3".into()),
                    color: None,
                    keep: false,
                },
                &[],
            ),
            Err(DrawBoardError::BudgetExceeded)
        );

        // Advance 7.7s (154 * 0.05s): step badge should be fading (opacity < 1.0).
        for _ in 0..154 {
            assert!(board.step(0.05));
        }
        let fading_step = board.items().iter().find(|i| i.id == step_id).unwrap();
        assert!(fading_step.opacity < 1.0 && fading_step.opacity > 0.0);

        // Advance another 1.0s: step badge expires; kept answer remains at opacity 1.0.
        for _ in 0..20 {
            let _ = board.step(0.05);
        }
        assert!(board.items().iter().all(|i| i.id != step_id));
        let kept = board.items().iter().find(|i| i.id == kept_id).unwrap();
        assert_eq!(kept.opacity, 1.0);
    }

    #[test]
    fn draw_board_erase_frees_kept_budget_caps_text_and_skips_static_ttl_dirty() {
        let mut board = DrawBoard::new();
        for _ in 0..board::MAX_KEPT_ANNOTATIONS {
            board.new_turn();
            board
                .add(
                    DrawCommand {
                        shape: DrawShape::Box,
                        target_rect: Some(Rect::new(10.0, 10.0, 40.0, 40.0)),
                        from: None,
                        to: None,
                        element: Some(7),
                        step_number: None,
                        text: Some("x".repeat(400)),
                        color: None,
                        keep: true,
                    },
                    &[],
                )
                .unwrap();
        }
        assert_eq!(board.items()[0].text.as_ref().unwrap().chars().count(), 280);
        // Erase by element must release all 8 kept slots.
        board
            .add(
                DrawCommand {
                    shape: DrawShape::Erase,
                    target_rect: None,
                    from: None,
                    to: None,
                    element: Some(7),
                    step_number: None,
                    text: None,
                    color: None,
                    keep: false,
                },
                &[],
            )
            .unwrap();
        board.new_turn();
        board
            .add(
                DrawCommand {
                    shape: DrawShape::Answer,
                    target_rect: Some(Rect::new(10.0, 10.0, 200.0, 80.0)),
                    from: None,
                    to: None,
                    element: None,
                    step_number: None,
                    text: Some("a".repeat(700)),
                    color: None,
                    keep: true,
                },
                &[],
            )
            .unwrap();
        assert_eq!(board.items()[0].text.as_ref().unwrap().chars().count(), 512);

        // Non-kept item: after stroke-in finishes (~0.5s), step_with_dirty reports (true, false)
        // during static TTL hold, then (true, true) during fade-out.
        board
            .add(
                DrawCommand {
                    shape: DrawShape::Box,
                    target_rect: Some(Rect::new(60.0, 60.0, 40.0, 40.0)),
                    from: None,
                    to: None,
                    element: None,
                    step_number: None,
                    text: None,
                    color: None,
                    keep: false,
                },
                &[],
            )
            .unwrap();
        for _ in 0..12 {
            let _ = board.step_with_dirty(0.05);
        }
        let (keep_ticking, dirty) = board.step_with_dirty(0.05);
        assert!(keep_ticking);
        assert!(!dirty);
        assert!(!board.is_visually_animating());
    }

    #[test]
    fn buddy_returns_to_idle_when_terminal_bubble_expires() {
        for terminal in [BuddyVisualState::Done, BuddyVisualState::Error] {
            let mut b = BuddyAnimator::new(Point::new(100.0, 100.0));
            b.reduced_motion = true;
            b.set_state(terminal);
            b.show_bubble("ok");
            assert!(b.has_bubble());
            let mut snap = b.step(0.05, None);
            for _ in 0..80 {
                snap = b.step(0.05, None);
            }
            assert!(!b.has_bubble());
            assert_eq!(snap.state, BuddyVisualState::Idle);
        }

        // Active / waiting states must NOT auto-reset to Idle when their bubble expires.
        for active in [BuddyVisualState::WaitingForUser, BuddyVisualState::Working] {
            let mut b = BuddyAnimator::new(Point::new(100.0, 100.0));
            b.reduced_motion = true;
            b.set_state(active);
            b.show_bubble("working");
            let mut snap = b.step(0.05, None);
            for _ in 0..80 {
                snap = b.step(0.05, None);
            }
            assert!(!b.has_bubble());
            assert_eq!(snap.state, active);
        }

        // Overlapping shake while Error bubble expires must still settle to Idle afterward.
        let mut b = BuddyAnimator::new(Point::new(100.0, 100.0));
        b.set_state(BuddyVisualState::Error);
        b.show_bubble("err");
        for i in 0..90 {
            if i == 49 {
                // Re-trigger shake right before bubble expiry.
                b.set_state(BuddyVisualState::Error);
            }
            let _ = b.step(0.05, None);
        }
        let final_snap = b.step(0.05, None);
        assert!(!b.has_bubble());
        assert_eq!(final_snap.state, BuddyVisualState::Idle);
    }

    #[test]
    fn buddy_animator_flight_speed_scales_duration_and_clamps() {
        let slow_f = Flight::new(Point::new(0.0, 400.0), Point::new(800.0, 400.0), 0.55);
        let normal_f = Flight::new(Point::new(0.0, 400.0), Point::new(800.0, 400.0), 1.0);
        let fast_f = Flight::new(Point::new(0.0, 400.0), Point::new(800.0, 400.0), 1.6);
        assert!(slow_f.duration_s > normal_f.duration_s);
        assert!(normal_f.duration_s > fast_f.duration_s);

        let mut b = BuddyAnimator::new(Point::new(0.0, 0.0));
        b.set_flight_speed(f64::NAN);
        assert_eq!(b.flight_speed(), 1.0);
        b.set_flight_speed(99.0);
        assert_eq!(b.flight_speed(), 2.5);
        b.set_flight_speed(0.01);
        assert_eq!(b.flight_speed(), 0.4);
    }

    #[test]
    fn draw_board_pauses_ttl_and_refreshes_on_completion() {
        let mut board = DrawBoard::new();
        let id = board
            .add(
                DrawCommand {
                    shape: DrawShape::Ellipse,
                    target_rect: Some(Rect::new(100.0, 100.0, 180.0, 80.0)),
                    from: None,
                    to: None,
                    element: None,
                    step_number: None,
                    text: Some("Key paragraph".into()),
                    color: None,
                    keep: false,
                },
                &[],
            )
            .unwrap();
        board.set_ttl_paused(true);
        assert!(board.is_ttl_paused());
        // Simulate 20s while paused: stroke-in finishes and item stays at opacity 1.0.
        for _ in 0..400 {
            let _ = board.step_with_dirty(0.05);
        }
        let item = board.items().iter().find(|i| i.id == id).unwrap();
        assert_eq!(item.progress, 1.0);
        assert_eq!(item.opacity, 1.0);
        assert_eq!(item.ttl_remaining_s, Some(DEFAULT_ANNOTATION_TTL_S));

        // Unpause and grant 15s reading window on completion.
        board.set_ttl_paused(false);
        assert!(board.refresh_ephemeral_ttls(POST_COMPLETION_ANNOTATION_TTL_S));
        // After 10s, still visible at opacity 1.0.
        for _ in 0..200 {
            let _ = board.step_with_dirty(0.05);
        }
        assert_eq!(board.items().iter().find(|i| i.id == id).unwrap().opacity, 1.0);
        // After 6 more seconds (16s total > 15s), item expires cleanly.
        for _ in 0..120 {
            let _ = board.step_with_dirty(0.05);
        }
        assert!(board.items().is_empty());
    }

    #[test]
    fn draw_board_clear_viewport_geometry_keeps_answer_cards_and_frees_kept_slots() {
        let mut board = DrawBoard::new();
        board
            .add(
                DrawCommand {
                    shape: DrawShape::Box,
                    target_rect: Some(Rect::new(10.0, 10.0, 100.0, 100.0)),
                    from: None,
                    to: None,
                    element: None,
                    step_number: None,
                    text: Some("diagram".into()),
                    color: None,
                    keep: true,
                },
                &[],
            )
            .unwrap();
        board
            .add(
                DrawCommand {
                    shape: DrawShape::Arrow,
                    target_rect: None,
                    from: Some(Point::new(200.0, 200.0)),
                    to: Some(Point::new(110.0, 110.0)),
                    element: None,
                    step_number: None,
                    text: Some("fig 1".into()),
                    color: None,
                    keep: true,
                },
                &[],
            )
            .unwrap();
        let ans_id = board
            .add(
                DrawCommand {
                    shape: DrawShape::Answer,
                    target_rect: Some(Rect::new(40.0, 40.0, 240.0, 80.0)),
                    from: None,
                    to: None,
                    element: None,
                    step_number: None,
                    text: Some("summary".into()),
                    color: None,
                    keep: true,
                },
                &[],
            )
            .unwrap();
        assert!(board.clear_viewport_geometry());
        assert_eq!(board.items().len(), 1);
        assert_eq!(board.items()[0].id, ans_id);
        assert!(!board.clear_viewport_geometry());
        // Freed kept slots must allow filling back up to MAX_KEPT_ANNOTATIONS - 1.
        for i in 0..(MAX_KEPT_ANNOTATIONS - 1) {
            board.new_turn();
            board
                .add(
                    DrawCommand {
                        shape: DrawShape::Ellipse,
                        target_rect: Some(Rect::new(i as f64 * 10.0, 20.0, 30.0, 20.0)),
                        from: None,
                        to: None,
                        element: None,
                        step_number: None,
                        text: None,
                        color: None,
                        keep: true,
                    },
                    &[],
                )
                .unwrap();
        }
    }

    #[test]
    fn buddy_snap_to_cancels_flight_and_respects_reduced_motion() {
        let mut b = BuddyAnimator::new(Point::new(0.0, 0.0));
        b.fly_to(Point::new(800.0, 600.0), false);
        let mid = b.step(0.1, None);
        assert!(mid.active_anim);
        b.snap_to(Point::new(250.0, 180.0), true);
        let snapped = b.step(0.016, None);
        assert_eq!(snapped.pos, Point::new(250.0, 180.0));
        assert_eq!(snapped.tilt_deg, 0.0);
        assert_eq!(snapped.scale, 1.0);
        assert!(snapped.ripple.is_some());
        assert!(snapped.trail.len() >= 2, "snap_to should record live trail from prev to target");
        assert!(
            snapped.trail[0].opacity > snapped.trail[snapped.trail.len() - 1].opacity
                || snapped.trail[0].pos == Point::new(250.0, 180.0)
        );

        // Aging past TTL clears the live trail cleanly.
        let mut last = snapped;
        for _ in 0..12 {
            last = b.step(0.05, None);
        }
        assert!(last.trail.is_empty());

        let mut rm = BuddyAnimator::new(Point::new(0.0, 0.0));
        rm.reduced_motion = true;
        rm.snap_to(Point::new(120.0, 90.0), true);
        let rm_snap = rm.step(0.016, None);
        assert!(rm_snap.ripple.is_none());
        assert!(rm_snap.trail.is_empty());
    }

    #[test]
    fn trigger_scroll_emits_normalized_directional_cue_and_fades_out() {
        let mut b = BuddyAnimator::new(Point::new(300.0, 300.0));
        b.trigger_scroll(Point::new(300.0, 300.0), 0.0, 6.0);
        let first = b.step(0.016, None);
        assert!(first.active_anim);
        let cue = first.scroll_cue.expect("scroll_cue should be active");
        assert_eq!(cue.pos, Point::new(300.0, 300.0));
        assert!((cue.dx - 0.0).abs() < 1e-6);
        assert!((cue.dy - 1.0).abs() < 1e-6);
        assert!(cue.opacity > 0.9);

        // Diagonal scroll normalizes unit vector.
        b.trigger_scroll(Point::new(320.0, 320.0), 3.0, -4.0);
        let diag = b.step(0.016, None).scroll_cue.unwrap();
        assert!((diag.dx - 0.6).abs() < 1e-6);
        assert!((diag.dy + 0.8).abs() < 1e-6);

        // Fades out cleanly past SCROLL_CUE_DURATION_S.
        let mut settled = b.step(0.05, None);
        for _ in 0..15 {
            settled = b.step(0.05, None);
        }
        assert!(settled.scroll_cue.is_none());

        // Entering Error/Holding clears any active scroll cue and snap trail immediately.
        b.trigger_scroll(Point::new(340.0, 340.0), 0.0, 4.0);
        b.set_state(BuddyVisualState::Error);
        let err_snap = b.step(0.016, None);
        assert!(err_snap.scroll_cue.is_none());
        assert!(err_snap.trail.is_empty());

        // reduced_motion suppresses scroll cue.
        let mut rm = BuddyAnimator::new(Point::new(300.0, 300.0));
        rm.reduced_motion = true;
        rm.trigger_scroll(Point::new(300.0, 300.0), 0.0, -5.0);
        assert!(rm.step(0.016, None).scroll_cue.is_none());
    }

    #[test]
    fn safe_area_insets_sanitized_and_approx_eq() {
        let raw = SafeAreaInsets { top: f64::NAN, right: 500.0, bottom: 87.5, left: -12.0 };
        let clean = raw.sanitized(1280.0, 800.0);
        assert_eq!(clean, SafeAreaInsets { top: 0.0, right: 320.0, bottom: 87.5, left: 0.0 });
        assert!(clean.approx_eq(SafeAreaInsets {
            top: 0.2,
            right: 320.0,
            bottom: 87.8,
            left: 0.0
        }));
        assert!(!clean.approx_eq(SafeAreaInsets {
            top: 0.0,
            right: 320.0,
            bottom: 89.0,
            left: 0.0
        }));
        assert_eq!(
            SafeAreaInsets { top: f64::INFINITY, right: 10.0, bottom: 10.0, left: 10.0 }
                .sanitized(0.0, -10.0),
            SafeAreaInsets::default()
        );
    }
}
