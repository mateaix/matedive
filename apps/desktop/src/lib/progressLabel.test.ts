import { describe, expect, it } from 'vitest';
import { formatProgressAction } from './progressLabel';

const t = (key: string) => `[${key}]`;

describe('formatProgressAction', () => {
  it('maps raw command summaries to localized progress verbs', () => {
    expect(formatProgressAction('click(120,340,Left,x1)', t)).toBe('[progress.clicking]');
    expect(formatProgressAction('double(10,20)', t)).toBe('[progress.clicking]');
    expect(formatProgressAction('el_press(#3)', t)).toBe('[progress.clicking]');
    expect(formatProgressAction('el_focus(#1)', t)).toBe('[progress.clicking]');
    expect(formatProgressAction('move(50,60)', t)).toBe('[progress.clicking]');
    expect(formatProgressAction('point(50,60)', t)).toBe('[progress.clicking]');
    expect(formatProgressAction('type(12 chars)', t)).toBe('[progress.typing]');
    expect(formatProgressAction('el_type(#2, 8 chars)', t)).toBe('[progress.typing]');
    expect(formatProgressAction('press(cmd+l)', t)).toBe('[progress.pressingKey]');
    expect(formatProgressAction('hold', t)).toBe('[progress.pressingKey]');
    expect(formatProgressAction('release', t)).toBe('[progress.pressingKey]');
    expect(formatProgressAction('scroll(100,200,0,-3)', t)).toBe('[progress.scrolling]');
    expect(formatProgressAction('drag(1,2->3,4)', t)).toBe('[progress.dragging]');
    expect(formatProgressAction('open(https://example.com)', t)).toBe('[progress.opening]');
    expect(formatProgressAction('wait(500ms)', t)).toBe('[progress.waiting]');
    expect(formatProgressAction('inspect', t)).toBe('[progress.inspecting]');
    expect(formatProgressAction('copy', t)).toBe('[progress.inspecting]');
  });

  it('preserves unrecognized human-readable summaries and empty strings', () => {
    expect(formatProgressAction('', t)).toBe('');
    expect(formatProgressAction('   ', t)).toBe('');
    expect(formatProgressAction('Waiting for confirmation', t)).toBe('Waiting for confirmation');
    expect(formatProgressAction('open sesame', t)).toBe('open sesame');
  });
});
