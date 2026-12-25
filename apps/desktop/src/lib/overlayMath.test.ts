import { describe, expect, it } from 'vitest';
import {
  clampOverlayPill,
  computeChordToastPosition,
  computeHudLayoutMode,
  cubicEaseOut,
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

  it('always arcs quadratic arrow control point upward', () => {
    const c = upwardArcControl({ x: 100, y: 300 }, { x: 500, y: 300 });
    expect(c.y).toBeLessThan(300);
    expect(c.x).toBeCloseTo(300, 3);
  });

  it('assigns distinct colors for key visual states', () => {
    expect(stateColor('listening')).not.toBe(stateColor('error'));
    expect(stateColor('waiting-for-user')).not.toBe(stateColor('working'));
  });

  it('maps expanded and pending-approval states to HUD layout modes', () => {
    expect(computeHudLayoutMode(false, false)).toBe('pill');
    expect(computeHudLayoutMode(false, true)).toBe('pill-alert');
    expect(computeHudLayoutMode(true, false)).toBe('drawer');
    expect(computeHudLayoutMode(true, true)).toBe('drawer');
    expect(computeHudLayoutMode(true, false, true)).toBe('permission-dock');
    expect(computeHudLayoutMode(false, false, true)).toBe('permission-dock');
    // Safety approval / takeover always overrides the permission dock.
    expect(computeHudLayoutMode(false, true, true)).toBe('pill-alert');
    expect(computeHudLayoutMode(true, true, true)).toBe('drawer');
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

  it('positions live key-chord toast pill centered above the Stop pill', () => {
    expect(computeChordToastPosition(1280, 800)).toEqual({ x: 640, y: 690 });
    expect(computeChordToastPosition(Number.NaN, -1)).toEqual({ x: 640, y: 690 });
    const tiny = computeChordToastPosition(100, 90);
    expect(tiny.x).toBe(50);
    expect(tiny.y).toBe(12);
    // Standard compact display preserves gap above Stop pill (height - 62).
    const compact = computeChordToastPosition(640, 220);
    expect(compact.y + 34).toBeLessThan(220 - 62);
    // When bottom subtitle platter is visible, chord toast shifts upward to prevent overlap.
    const lifted = computeChordToastPosition(1280, 800, true);
    expect(lifted.y).toBeLessThan(computeChordToastPosition(1280, 800, false).y);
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
});
