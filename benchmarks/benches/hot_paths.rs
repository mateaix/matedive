use criterion::{Criterion, criterion_group, criterion_main};
use dive_capture::{ChangeGate, mask_rects_bgra};
use dive_governance::{compute_hmac_signature, verify_hmac_signature};
use dive_grounding::{ElementTable, Resolver};
use dive_mcp::constant_time_eq;
use dive_overlay::{BuddyAnimator, DrawBoard};
use dive_protocol::{
    AxElement, CoordinateSpace, DrawCommand, DrawShape, Mode, Platform, Point, Rect,
    command::{ParseContext, parse_line},
};
use dive_runtime::{SteeringQueue, TaskManager};
use dive_safety::{GateConfig, GateContext, SafetyGate, check_text_deny};
use dive_vision::diff_box_crop_jpeg;
use dive_voice::trim_silence_with_vad;
use std::hint::black_box;

fn bench_protocol_parse_line(c: &mut Criterion) {
    let ctx = ParseContext {
        frame_width: 1280,
        frame_height: 800,
        space: CoordinateSpace::Pixel,
        platform: Platform::Macos,
        elements: &[],
    };
    let lines = ["click 500 300", "type \"hello world\"", "press cmd+shift+p"];
    c.bench_function("protocol_parse_line", |b| {
        b.iter(|| {
            for line in lines {
                black_box(parse_line(black_box(line), &ctx).unwrap());
            }
        });
    });
}

fn bench_safety_gate_evaluate_and_deny(c: &mut Criterion) {
    let gate = SafetyGate::new();
    let cfg = GateConfig::default();
    let ctx = GateContext {
        mode: Mode::DryRun,
        drive_consent: false,
        private_capture: false,
        elements: &[],
        held_keys: &[],
    };
    let cmd_ok = dive_protocol::Command::Type { text: "search quarterly report".into() };
    let obf = "r\\m -rf /tmp/sensitive";
    // Warm lazy regexes before measurement.
    let _ = gate.evaluate(&cmd_ok, &ctx, &cfg);
    let _ = check_text_deny(obf, &[]);

    c.bench_function("safety_gate_evaluate_and_deny", |b| {
        b.iter(|| {
            black_box(gate.evaluate(black_box(&cmd_ok), &ctx, &cfg));
            gate.reset_typed_line();
            black_box(check_text_deny(black_box(obf), &[]));
        });
    });
}

fn bench_capture_change_gate_and_mask_1280x800(c: &mut Criterion) {
    const W: u32 = 1280;
    const H: u32 = 800;
    let mut gate = ChangeGate::default();
    let mut buf = vec![120u8; (W as usize) * (H as usize) * 4];
    let rects = [Rect::new(100.0, 200.0, 240.0, 44.0)];
    let _ = gate.check_bgra(&buf, W, H);

    let mut flip = false;
    c.bench_function("capture_change_gate_and_mask_1280x800", |b| {
        b.iter(|| {
            flip = !flip;
            let px = if flip { 220u8 } else { 40u8 };
            buf[0] = px;
            buf[1] = px;
            buf[2] = px;
            mask_rects_bgra(black_box(&mut buf), W, H, &rects);
            black_box(gate.check_bgra(black_box(&buf), W, H));
        });
    });
}

fn bench_overlay_buddy_tick_and_hit_test(c: &mut Criterion) {
    let mut buddy = BuddyAnimator::new(Point::new(100.0, 100.0));
    buddy.fly_to(Point::new(900.0, 600.0), false);
    let mut board = DrawBoard::new();
    board
        .add(
            DrawCommand {
                shape: DrawShape::Box,
                target_rect: Some(Rect::new(200.0, 200.0, 300.0, 160.0)),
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
    let hit_pt = Point::new(200.0, 280.0);

    let mut to_right = true;
    c.bench_function("overlay_buddy_tick_and_hit_test", |b| {
        b.iter(|| {
            let snap = buddy.step(0.016, None);
            if snap.trail.is_empty() && snap.ripple.is_none() {
                to_right = !to_right;
                let dest =
                    if to_right { Point::new(900.0, 600.0) } else { Point::new(100.0, 100.0) };
                buddy.fly_to(dest, false);
            }
            black_box(snap);
            black_box(board.hit_test(black_box(hit_pt)));
        });
    });
}

fn bench_crypto_mcp_token_and_gov_hmac(c: &mut Criterion) {
    let token = "matedive-bench-token-0123456789abcdef";
    let secret = "matedive-bench-secret-0123456789abcdef";
    let body = br#"{"policy_id":"bench","version":1}"#;
    let ts = 1_766_200_000i64;
    let sig = compute_hmac_signature(secret, ts, body);

    c.bench_function("crypto_mcp_token_and_gov_hmac", |b| {
        b.iter(|| {
            black_box(constant_time_eq(black_box(token), black_box(token)));
            black_box(verify_hmac_signature(
                black_box(secret),
                ts,
                black_box(body),
                black_box(&sig),
                ts,
            ));
        });
    });
}

fn bench_steering_queue_push_drain(c: &mut Criterion) {
    let steering = SteeringQueue::new();
    c.bench_function("steering_queue_push_drain", |b| {
        b.iter(|| {
            let _ = black_box(steering.push(black_box("focus Save Changes")).unwrap());
            black_box(steering.drain_all());
        });
    });
}

fn bench_semantic_grounding_resolve(c: &mut Criterion) {
    let elements: Vec<AxElement> = (1u32..=20)
        .map(|n| AxElement {
            n,
            role: "AXButton".into(),
            title: Some(if n == 14 { "Save Changes".into() } else { format!("Action {n}") }),
            label: None,
            placeholder: None,
            id: Some(format!("btn-{n}")),
            value: None,
            help: None,
            ancestor: None,
            dialog: None,
            frame: Rect::new((n as f64) * 50.0, 100.0, 80.0, 32.0),
            enabled: true,
            layer: None,
        })
        .collect();
    let table = ElementTable {
        id: "bench".into(),
        frame_seq: 1,
        width: 1280,
        height: 800,
        display: None,
        elements,
    };
    c.bench_function("semantic_grounding_resolve_20ax", |b| {
        b.iter(|| {
            black_box(Resolver::resolve_semantic(&table, black_box("Save Changes"), None).unwrap());
        });
    });
}

fn bench_task_manager_add_list(c: &mut Criterion) {
    let tasks = TaskManager::new();
    let _ = tasks.add("warmup report", false);
    c.bench_function("task_manager_add_list_64cap", |b| {
        b.iter(|| {
            let _ = black_box(tasks.add(black_box("draft report"), false).unwrap());
            black_box(tasks.list());
        });
    });
}

fn bench_vision_diff_box_crop_jpeg(c: &mut Criterion) {
    const W: u16 = 1280;
    const H: u16 = 800;
    let mut rgb = vec![0u8; (W as usize) * (H as usize) * 3];
    for y in 0..H as usize {
        for x in 0..W as usize {
            let i = (y * W as usize + x) * 3;
            rgb[i] = ((x * 3 + y * 5) & 255) as u8;
            rgb[i + 1] = ((x * 7 + y * 2) & 255) as u8;
            rgb[i + 2] = ((x * 11 + y) & 255) as u8;
        }
    }
    let mut jpeg = Vec::new();
    jpeg_encoder::Encoder::new(&mut jpeg, 72)
        .encode(&rgb, W, H, jpeg_encoder::ColorType::Rgb)
        .unwrap();
    let dirty = Rect::new(220.0, 180.0, 160.0, 90.0);
    c.bench_function("vision_diff_box_crop_1280x800", |b| {
        b.iter(|| {
            black_box(
                diff_box_crop_jpeg(black_box(&jpeg), black_box(dirty), W as u32, H as u32, 768)
                    .unwrap()
                    .expect("expected localized delta crop"),
            );
        });
    });
}

fn bench_voice_vad_trim_3s_pcm(c: &mut Criterion) {
    let rate = 16_000usize;
    let tone = |ms: usize| -> Vec<u8> {
        let count = (rate * ms) / 1000;
        let mut out = Vec::with_capacity(count * 2);
        for i in 0..count {
            let v = ((i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 0.5 * 32767.0)
                as i16;
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    };
    let mut pcm = vec![0u8; rate * 2]; // 1.0s leading silence
    pcm.extend_from_slice(&tone(300));
    pcm.extend_from_slice(&vec![0u8; (rate * 7 / 10) * 2]); // 700ms pause
    pcm.extend_from_slice(&tone(300));
    pcm.extend_from_slice(&vec![0u8; (rate * 7 / 10) * 2]); // 700ms trailing silence
    c.bench_function("voice_vad_trim_3s_pcm", |b| {
        b.iter(|| {
            black_box(trim_silence_with_vad(black_box(&pcm), rate as u32));
        });
    });
}

fn make_24_step_board() -> DrawBoard {
    let mut board = DrawBoard::new();
    for i in 0..24 {
        if i % 12 == 0 {
            board.new_turn();
        }
        board
            .add(
                DrawCommand {
                    shape: DrawShape::Step,
                    target_rect: Some(Rect::new(20.0 + (i as f64) * 30.0, 100.0, 32.0, 32.0)),
                    from: None,
                    to: None,
                    element: None,
                    step_number: Some((i % 99) as u32 + 1),
                    text: Some("Step".into()),
                    color: None,
                    keep: false,
                },
                &[],
            )
            .unwrap();
    }
    for _ in 0..15 {
        let _ = board.step_with_dirty(0.05);
    }
    board
}

fn bench_overlay_board_ttl_step_24items(c: &mut Criterion) {
    let mut board = make_24_step_board();
    c.bench_function("overlay_board_ttl_step_24items", |b| {
        b.iter(|| {
            if board.items().len() < 24 {
                board = make_24_step_board();
            }
            black_box(board.step_with_dirty(black_box(0.016)));
        });
    });
}

criterion_group!(
    benches,
    bench_protocol_parse_line,
    bench_safety_gate_evaluate_and_deny,
    bench_capture_change_gate_and_mask_1280x800,
    bench_overlay_buddy_tick_and_hit_test,
    bench_crypto_mcp_token_and_gov_hmac,
    bench_steering_queue_push_drain,
    bench_semantic_grounding_resolve,
    bench_task_manager_add_list,
    bench_vision_diff_box_crop_jpeg,
    bench_voice_vad_trim_3s_pcm,
    bench_overlay_board_ttl_step_24items,
);
criterion_main!(benches);
