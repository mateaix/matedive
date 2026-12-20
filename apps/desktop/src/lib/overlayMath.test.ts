import { describe, expect, it } from 'vitest';
import { cubicEaseOut, stateColor, upwardArcControl } from './overlayMath';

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
});
