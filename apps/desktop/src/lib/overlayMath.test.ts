import { describe, expect, it } from 'vitest';
import {
  BOTTOM_DOCK_SAFE_CLEARANCE_PX,
  PILL_ALERT_DEFAULT_HEIGHT,
  PILL_ALERT_MAX_HEIGHT,
  PILL_ALERT_MIN_HEIGHT,
  PILL_RESULT_DEFAULT_HEIGHT,
  PILL_RESULT_MAX_HEIGHT,
  PILL_RESULT_MIN_HEIGHT,
  clampOverlayPill,
  clampPillAlertHeight,
  clampPillResultHeight,
  computeAnnotationChipPosition,
  computeChordToastPosition,
  computeHudLayoutMode,
  computeSafeOverlayStack,
  computeScrollCueVisual,
  computeStopPillPosition,
  computeSubtitleBottomOffset,
  cubicEaseOut,
  estimateAnnotationChipWidth,
  measureBottomDockInset,
  shouldDrawBuddyCursor,
  smoothCatmullRom,
  stateColor,
  stepPopTransform,
  upwardArcControl,
} from './overlayMath';

describe('overlay math helpers', () => {
  it('computes cubic ease-out bounds accurately', () => {
    expect(cubicEaseOut(-1)).toBe(0);
    expect(cubicEaseOut(0)).toBe(0);
    expect(cubicEaseOut(0.5)).toBeCloseTo(0.875, 5);
    expect(cubicEaseOut(1)).toBe(1);
    expect(cubicEaseOut(2)).toBe(1);
  });

  it('computes directional scroll cue geometry safely for all axes', () => {
    const down = computeScrollCueVisual({
      pos: { x: 400, y: 300 },
      dx: 0,
      dy: 1,
      progress: 0.25,
      opacity: 0.8,
    });
    expect(down).not.toBeNull();
    expect(down!.angle).toBeCloseTo(Math.PI / 2, 5);
    expect(down!.end.y).toBeGreaterThan(down!.start.y);
    expect(down!.chevrons).toHaveLength(2);
    expect(down!.chevrons[0].pos.y).toBeGreaterThan(down!.chevrons[1].pos.y);

    const up = computeScrollCueVisual({
      pos: { x: 400, y: 300 },
      dx: 0,
      dy: -5,
      progress: 0.5,
      opacity: 0.5,
    });
    expect(up!.angle).toBeCloseTo(-Math.PI / 2, 5);
    expect(up!.end.y).toBeLessThan(up!.start.y);

    const left = computeScrollCueVisual({
      pos: { x: 400, y: 300 },
      dx: -2,
      dy: 0,
      progress: 0.0,
      opacity: 1,
    });
    expect(left!.angle).toBeCloseTo(Math.PI, 5);
    expect(left!.end.x).toBeLessThan(left!.start.x);

    const right = computeScrollCueVisual({
      pos: { x: 400, y: 300 },
      dx: 2,
      dy: 0,
      progress: 1.5,
      opacity: 0.9,
    });
    expect(right!.angle).toBeCloseTo(0, 5);
    expect(right!.end.x).toBeGreaterThan(right!.start.x);
    expect(right!.ringRadius).toBeCloseTo(28, 5);

    expect(
      computeScrollCueVisual({ pos: { x: 0, y: 0 }, dx: 0, dy: 0, progress: 0.2, opacity: 1 }),
    ).toBeNull();
    expect(
      computeScrollCueVisual({
        pos: { x: Number.NaN, y: 0 },
        dx: 0,
        dy: 1,
        progress: 0.2,
        opacity: 1,
      }),
    ).toBeNull();
  });

  it('always arcs quadratic arrow control point upward', () => {
    const c = upwardArcControl({ x: 100, y: 300 }, { x: 500, y: 300 });
    expect(c.y).toBeLessThan(300);
    expect(c.x).toBeCloseTo(300, 3);
  });

  it('assigns distinct colors for key visual states', () => {
    expect(stateColor('listening')).not.toBe(stateColor('error'));
    expect(stateColor('waiting-for-user')).not.toBe(stateColor('working'));
  });

  it('maps expanded, pending-approval, permission-dock, and floating-result states to HUD layout modes', () => {
    expect(computeHudLayoutMode(false, false)).toBe('pill');
    expect(computeHudLayoutMode(false, false, false, true)).toBe('pill-result');
    expect(computeHudLayoutMode(false, true)).toBe('pill-alert');
    expect(computeHudLayoutMode(false, true, false, true)).toBe('pill-alert');
    expect(computeHudLayoutMode(true, false)).toBe('drawer');
    expect(computeHudLayoutMode(true, false, false, true)).toBe('drawer');
    expect(computeHudLayoutMode(true, true)).toBe('drawer');
    expect(computeHudLayoutMode(true, false, true)).toBe('permission-dock');
    expect(computeHudLayoutMode(false, false, true)).toBe('permission-dock');
    expect(computeHudLayoutMode(false, false, true, true)).toBe('permission-dock');
    // Safety approval / takeover always overrides the permission dock and floating result.
    expect(computeHudLayoutMode(false, true, true)).toBe('pill-alert');
    expect(computeHudLayoutMode(false, true, true, true)).toBe('pill-alert');
    expect(computeHudLayoutMode(true, true, true)).toBe('drawer');
  });

  it('clamps and quantizes floating pill-result height safely', () => {
    expect(clampPillResultHeight(40)).toBe(PILL_RESULT_MIN_HEIGHT);
    expect(clampPillResultHeight(136)).toBe(136);
    expect(clampPillResultHeight(137)).toBe(140);
    expect(clampPillResultHeight(219.1)).toBe(220);
    expect(clampPillResultHeight(600)).toBe(PILL_RESULT_MAX_HEIGHT);
    expect(clampPillResultHeight(Number.NaN)).toBe(PILL_RESULT_DEFAULT_HEIGHT);
    expect(clampPillResultHeight(Number.POSITIVE_INFINITY)).toBe(PILL_RESULT_DEFAULT_HEIGHT);
    expect(clampPillResultHeight(Number.NEGATIVE_INFINITY)).toBe(PILL_RESULT_DEFAULT_HEIGHT);
  });

  it('clamps and quantizes floating pill-alert height safely', () => {
    expect(clampPillAlertHeight(40)).toBe(PILL_ALERT_MIN_HEIGHT);
    expect(clampPillAlertHeight(0)).toBe(PILL_ALERT_MIN_HEIGHT);
    expect(clampPillAlertHeight(-100)).toBe(PILL_ALERT_MIN_HEIGHT);
    expect(clampPillAlertHeight(136)).toBe(136);
    expect(clampPillAlertHeight(137)).toBe(140);
    expect(clampPillAlertHeight(231.1)).toBe(232);
    expect(clampPillAlertHeight(500)).toBe(PILL_ALERT_MAX_HEIGHT);
    expect(clampPillAlertHeight(Number.NaN)).toBe(PILL_ALERT_DEFAULT_HEIGHT);
    expect(clampPillAlertHeight(Number.POSITIVE_INFINITY)).toBe(PILL_ALERT_DEFAULT_HEIGHT);
    expect(clampPillAlertHeight(Number.NEGATIVE_INFINITY)).toBe(PILL_ALERT_DEFAULT_HEIGHT);
  });

  it('clamps overlay pills inside viewport margins and handles non-finite inputs', () => {
    expect(clampOverlayPill(200, 150, 88, 30, 1280, 800, 26, 26)).toEqual({ x: 226, y: 176 });
    expect(clampOverlayPill(1260, 790, 88, 30, 1280, 800, 26, 26)).toEqual({
      x: 1180,
      y: 758,
    });
    expect(clampOverlayPill(-100, -50, 88, 30, 1280, 800, 0, 0)).toEqual({ x: 12, y: 12 });
    expect(clampOverlayPill(Number.NaN, Number.POSITIVE_INFINITY, 88, 30, 1280, 800)).toEqual({
      x: 38,
      y: 38,
    });
  });

  it('clamps tutoring step badges and answer cards cleanly on compact displays', () => {
    // Step badge near top-left edge stays inside 12pt margin.
    expect(clampOverlayPill(4, 4, 24, 24, 1024, 640, 0, 0)).toEqual({ x: 12, y: 12 });
    // Answer card near bottom-right corner never clips past viewport bounds.
    expect(clampOverlayPill(980, 600, 340, 120, 1024, 640, 0, 0)).toEqual({ x: 672, y: 508 });
    // Oversized card larger than display width clamps cleanly to left margin.
    expect(clampOverlayPill(200, 200, 1200, 800, 800, 600, 0, 0)).toEqual({ x: 12, y: 12 });
  });

  it('switches HUD between pill, pill-alert (takeover or approval), and drawer', () => {
    const takeoverAlert = true;
    const approvalAlert = false;
    expect(computeHudLayoutMode(false, takeoverAlert || approvalAlert)).toBe('pill-alert');
    expect(computeHudLayoutMode(true, takeoverAlert || approvalAlert)).toBe('drawer');
    expect(computeHudLayoutMode(false, false)).toBe('pill');
  });

  it('animates tutoring Step badges cleanly and respects prefers-reduced-motion', () => {
    const start = stepPopTransform(0, false);
    expect(start.scale).toBeCloseTo(0.72, 5);
    expect(start.translateY).toBeCloseTo(6, 5);
    expect(start.opacity).toBeCloseTo(0, 5);

    const mid = stepPopTransform(0.5, false);
    expect(mid.scale).toBeGreaterThan(start.scale);
    expect(mid.scale).toBeLessThan(1);
    expect(mid.opacity).toBeCloseTo(0.875, 5);

    const done = stepPopTransform(1, false);
    expect(done).toEqual({ scale: 1, translateY: 0, opacity: 1 });

    // Reduced motion snaps straight to resting state.
    expect(stepPopTransform(0, true)).toEqual({ scale: 1, translateY: 0, opacity: 1 });
    expect(stepPopTransform(Number.NaN, false)).toEqual({ scale: 0.72, translateY: 6, opacity: 0 });
  });

  it('measures macOS bottom Dock inset safely from screen metrics', () => {
    expect(measureBottomDockInset({ height: 1080, availTop: 30, availHeight: 963 })).toBe(87);
    expect(measureBottomDockInset({ height: 1080, availTop: 30, availHeight: 930 })).toBe(120);
    // Clamps extreme bogus inset to 25% of screen height.
    expect(measureBottomDockInset({ height: 1000, availTop: 0, availHeight: 400 })).toBe(250);
    // Missing or invalid metrics safely yield 0.
    expect(measureBottomDockInset(undefined)).toBe(0);
    expect(measureBottomDockInset({ height: 1080, availHeight: 963 })).toBe(0);
    expect(measureBottomDockInset({ height: 1080, availTop: -10, availHeight: 963 })).toBe(0);
    expect(
      measureBottomDockInset({ height: Number.NaN, availTop: 30, availHeight: 963 }),
    ).toBe(0);
    expect(measureBottomDockInset({ height: 1080, availTop: 30, availHeight: 1060 })).toBe(0);
  });

  it('positions Stop pill cleanly above standard and oversized macOS Docks', () => {
    // Standard 1920x1080 display with 87px Dock: clearance=104, pillH=34 -> y=942, bottom edge=976.
    const std = computeStopPillPosition(1920, 1080, 87);
    expect(std).toEqual({ x: 902, y: 1080 - BOTTOM_DOCK_SAFE_CLEARANCE_PX - 34 });
    expect(1080 - (std.y + 34)).toBeGreaterThanOrEqual(87 + 16);

    // Oversized 120px Dock lifts Stop pill automatically to 136px clearance.
    const tallDock = computeStopPillPosition(1920, 1080, 120);
    expect(1080 - (tallDock.y + 34)).toBe(136);

    // Compact <480px viewport degrades to compact 28px clearance.
    const compact = computeStopPillPosition(640, 220, 0);
    expect(compact.y).toBe(220 - 28 - 34);
  });

  it('positions subtitle platter above Dock and above Stop pill without overlap', () => {
    expect(computeSubtitleBottomOffset(1080, false, 87)).toBe(104);
    expect(computeSubtitleBottomOffset(1080, true, 87)).toBe(150);

    // Verify zero overlap with the 34px Stop pill when visible.
    const stop = computeStopPillPosition(1920, 1080, 87);
    const subBottom = computeSubtitleBottomOffset(1080, true, 87);
    expect(1080 - subBottom).toBeLessThan(stop.y);

    // Oversized Dock lifts subtitle cleanly in both states.
    expect(computeSubtitleBottomOffset(1080, false, 120)).toBe(136);
    expect(computeSubtitleBottomOffset(1080, true, 120)).toBe(182);

    // Tiny viewport clamps bottom offset so subtitle stays on-screen.
    expect(computeSubtitleBottomOffset(120, true, 0)).toBe(48);
  });

  it('positions live key-chord toast pill cleanly across all stack combinations', () => {
    // 1280x800, subtitle=false, showStopPill=true -> stopY=662, chordY=618.
    expect(computeChordToastPosition(1280, 800)).toEqual({ x: 640, y: 618 });
    expect(computeChordToastPosition(Number.NaN, -1)).toEqual({ x: 640, y: 618 });
    const tiny = computeChordToastPosition(100, 90);
    expect(tiny.x).toBe(50);
    expect(tiny.y).toBe(12);

    // Compact display preserves gap above Stop pill.
    const compactStop = computeStopPillPosition(640, 220);
    const compact = computeChordToastPosition(640, 220, false, true);
    expect(compact.y + 34).toBeLessThan(compactStop.y);

    // Check all 4 combinations of subtitleVisible x showStopPill on 1920x1080 with 87px Dock.
    const stopPos = computeStopPillPosition(1920, 1080, 87);
    const chordOnly = computeChordToastPosition(1920, 1080, false, false, 87);
    expect(1080 - (chordOnly.y + 34)).toBe(104);

    const chordAboveStop = computeChordToastPosition(1920, 1080, false, true, 87);
    expect(chordAboveStop.y + 34).toBeLessThan(stopPos.y);

    const chordAboveSub = computeChordToastPosition(1920, 1080, true, false, 87);
    const subNoStopTop = 1080 - computeSubtitleBottomOffset(1080, false, 87) - 58;
    expect(chordAboveSub.y + 34).toBeLessThan(subNoStopTop);

    const chordAboveBoth = computeChordToastPosition(1920, 1080, true, true, 87);
    const subWithStopTop = 1080 - computeSubtitleBottomOffset(1080, true, 87) - 58;
    expect(chordAboveBoth.y + 34).toBeLessThan(subWithStopTop);
    expect(chordAboveBoth.y).toBeLessThan(chordAboveSub.y);
    expect(chordAboveSub.y).toBeLessThan(chordAboveStop.y);
    expect(chordAboveStop.y).toBeLessThan(chordOnly.y);
  });

  it('smooths curves with centripetal Catmull-Rom interpolation and guards NaN', () => {
    expect(smoothCatmullRom([])).toEqual([]);
    const dirty = [
      { x: 0, y: 0 },
      { x: Number.NaN, y: 10 },
      { x: 100, y: 100 },
    ];
    expect(smoothCatmullRom(dirty, 4)).toEqual([
      { x: 0, y: 0 },
      { x: 100, y: 100 },
    ]);
    const pts = [
      { x: 0, y: 0 },
      { x: 40, y: 80 },
      { x: 90, y: 10 },
      { x: 140, y: 70 },
    ];
    const smooth = smoothCatmullRom(pts, 6);
    expect(smooth.length).toBeGreaterThan(pts.length);
    expect(smooth[0]).toEqual(pts[0]);
    expect(smooth[smooth.length - 1]).toEqual(pts[pts.length - 1]);
    expect(smooth.every((p) => Number.isFinite(p.x) && Number.isFinite(p.y))).toBe(true);
  });

  it('hides the AI cursor unless spatially active or confirming an action', () => {
    const base = {
      visible: true,
      spatial_active: false,
      buddy: {
        pos: { x: 640, y: 96 },
        tilt_deg: 0,
        scale: 1,
        state: 'idle' as const,
        trail: [],
        ripple: null,
        mic_level: 0,
        shake_x: 0,
        breath_phase: 0,
        bubble: null,
        active_anim: false,
      },
      annotations: [],
      confirm: null,
      chord_toast: null,
    };
    expect(shouldDrawBuddyCursor(base)).toBe(false);
    // Pure text/voice states without spatial_active keep the desktop clean.
    for (const state of ['working', 'thinking', 'listening', 'done', 'error'] as const) {
      expect(shouldDrawBuddyCursor({ ...base, buddy: { ...base.buddy, state } })).toBe(false);
    }
    expect(
      shouldDrawBuddyCursor({
        ...base,
        buddy: { ...base.buddy, bubble: { text: 'turn 1', remaining_s: 1, total_s: 2 } },
      }),
    ).toBe(false);
    // Spatially active states show the cursor and feedback.
    const spatial = { ...base, spatial_active: true };
    expect(shouldDrawBuddyCursor(spatial)).toBe(false);
    expect(shouldDrawBuddyCursor({ ...spatial, visible: false, buddy: { ...spatial.buddy, state: 'working' } })).toBe(false);
    for (const state of ['working', 'thinking', 'listening', 'done', 'error'] as const) {
      expect(shouldDrawBuddyCursor({ ...spatial, buddy: { ...spatial.buddy, state } })).toBe(true);
    }
    expect(
      shouldDrawBuddyCursor({
        ...spatial,
        buddy: { ...spatial.buddy, bubble: { text: 'hi', remaining_s: 1, total_s: 2 } },
      }),
    ).toBe(true);
    expect(
      shouldDrawBuddyCursor({
        ...spatial,
        buddy: {
          ...spatial.buddy,
          ripple: { pos: { x: 10, y: 10 }, progress: 0.2, radius: 14, opacity: 0.5 },
        },
      }),
    ).toBe(true);
    // Confirmation pill always shows even if spatial_active is unset; undefined fails closed.
    expect(
      shouldDrawBuddyCursor({
        ...base,
        confirm: undefined as unknown as null,
      }),
    ).toBe(false);
    expect(
      shouldDrawBuddyCursor({
        ...base,
        confirm: {
          confirm_id: 'c1',
          summary: 'ok?',
          countdown_s: 10,
          remaining_s: 9,
          hovered: false,
          settled: true,
        },
      }),
    ).toBe(true);
  });

  it('anchors arrow label chips behind the arrow tail and boxes above top-left', () => {
    // Arrow pointing left from (600, 300) toward (400, 300): tail extends right.
    const arrowRight = computeAnnotationChipPosition(
      {
        shape: 'arrow',
        rect: { x: 400, y: 299, w: 200, h: 2 },
        from: { x: 600, y: 300 },
        to: { x: 400, y: 300 },
      },
      1280,
      800,
    );
    expect(arrowRight.x).toBeGreaterThan(600);
    expect(arrowRight.y).toBeCloseTo(289, 3);

    // Arrow pointing right from (300, 300) toward (500, 300): chip stays to the left of tail.
    const arrowLeft = computeAnnotationChipPosition(
      {
        shape: 'arrow',
        rect: { x: 300, y: 299, w: 200, h: 2 },
        from: { x: 300, y: 300 },
        to: { x: 500, y: 300 },
      },
      1280,
      800,
    );
    expect(arrowLeft.x + 260).toBeLessThan(300);

    // Box places chip above top-left corner and clamps inside viewport.
    const boxPos = computeAnnotationChipPosition(
      { shape: 'box', rect: { x: 100, y: 200, w: 300, h: 200 }, from: null, to: null },
      1280,
      800,
    );
    expect(boxPos).toEqual({ x: 100, y: 174 });

    // Degenerate zero-length arrow, NaN coords, tall chip, and narrow viewport stay finite and bounded.
    const zeroArrow = computeAnnotationChipPosition(
      {
        shape: 'arrow',
        rect: null,
        from: { x: 200, y: 790 },
        to: { x: 200, y: 790 },
      },
      1280,
      800,
      120,
      40,
    );
    expect(zeroArrow.y).toBe(800 - 40 - 8);
    expect(Number.isFinite(zeroArrow.x)).toBe(true);

    const nanArrow = computeAnnotationChipPosition(
      {
        shape: 'arrow',
        rect: null,
        from: { x: Number.NaN, y: 100 },
        to: { x: 100, y: 100 },
      },
      200,
      150,
    );
    expect(Number.isFinite(nanArrow.x) && Number.isFinite(nanArrow.y)).toBe(true);
    expect(nanArrow.x).toBeGreaterThanOrEqual(8);
    expect(nanArrow.y).toBeGreaterThanOrEqual(8);

    const verticalArrow = computeAnnotationChipPosition(
      {
        shape: 'arrow',
        rect: null,
        from: { x: 100, y: 400 },
        to: { x: 100, y: 200 },
      },
      1280,
      800,
      100,
      22,
    );
    expect(verticalArrow.y).toBeGreaterThan(395);

    // CJK-aware chip width estimator handles empty, ASCII, CJK, and long text.
    expect(estimateAnnotationChipWidth('')).toBe(64);
    expect(estimateAnnotationChipWidth('Fig 1')).toBeGreaterThanOrEqual(64);
    expect(estimateAnnotationChipWidth('编码器说明')).toBeGreaterThan(
      estimateAnnotationChipWidth('abcde'),
    );
    expect(estimateAnnotationChipWidth('长'.repeat(40))).toBe(260);
  });

  it('uses exact native safe-area bottom insets with ceil rounding and compact fallback', () => {
    // Native bottom Dock 87.4pt -> ceil(87.4 + 16) = 104px clearance.
    expect(computeSubtitleBottomOffset(1080, false, 87.4, true)).toBe(104);
    // Native oversized Dock 140pt -> 156px clearance.
    expect(computeSubtitleBottomOffset(1080, false, 140, true)).toBe(156);
    // Native bottom=0 (auto-hidden / side Dock / secondary monitor) -> compact 28px.
    expect(computeSubtitleBottomOffset(1080, false, 0, true)).toBe(28);
    expect(computeStopPillPosition(1920, 1080, 0, true).y).toBe(1080 - 28 - 34);
    // Non-native fallback keeps conservative 104px bottom clearance on >= 480px viewport.
    expect(computeSubtitleBottomOffset(800, false, 0, false)).toBe(BOTTOM_DOCK_SAFE_CLEARANCE_PX);
  });

  it('prevents clipping and collisions on narrow/short viewports and centers with side Docks', () => {
    // Asymmetric left Dock centers Stop, Subtitle, and Chord toast on usable region.
    const sideDock = computeSafeOverlayStack(
      1280,
      800,
      { top: 25, right: 0, bottom: 0, left: 64 },
      0,
      true,
      true,
      true,
    );
    expect(sideDock.centerX).toBeCloseTo(76 + (1280 - 76 - 12) / 2, 1);
    expect(sideDock.stopPos.x + 58).toBeCloseTo(sideDock.centerX, 1);
    expect(sideDock.showChordToast).toBe(true);

    // Narrow viewport with left Dock never overflows right edge.
    const narrow = computeSafeOverlayStack(
      150,
      600,
      { top: 20, right: 0, bottom: 0, left: 64 },
      0,
      true,
      true,
      false,
    );
    expect(narrow.subtitleMaxWidth).toBeLessThanOrEqual(narrow.usableW);
    expect(narrow.stopPos.x).toBeGreaterThanOrEqual(0);

    // Ultra-short viewport suppresses low-priority chord toast to avoid overlap.
    const short = computeSafeOverlayStack(
      800,
      140,
      { top: 36, right: 0, bottom: 40, left: 0 },
      0,
      true,
      true,
      true,
    );
    expect(short.showChordToast).toBe(false);
  });
});
