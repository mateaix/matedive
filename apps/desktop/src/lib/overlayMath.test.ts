import { describe, expect, it } from 'vitest';
import {
  clampOverlayPill,
  computeHudLayoutMode,
  cubicEaseOut,
  stateColor,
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
});
