import { describe, expect, it } from 'vitest';
import { playSoundCue, SOUND_CUE_SPECS, type SoundCueKind } from './soundCues';

describe('soundCues', () => {
  it('defines gentle bounded gain specs for all four cue kinds', () => {
    const kinds: SoundCueKind[] = ['listen-start', 'listen-end', 'task-done', 'takeover'];
    for (const kind of kinds) {
      const spec = SOUND_CUE_SPECS[kind];
      expect(spec.frequencies.length).toBeGreaterThanOrEqual(2);
      expect(spec.gain).toBeGreaterThan(0);
      expect(spec.gain).toBeLessThanOrEqual(0.06);
      expect(spec.durationMs).toBeGreaterThanOrEqual(40);
    }
  });

  it('no-ops safely when disabled or AudioContext is unavailable', () => {
    expect(playSoundCue('task-done', false)).toBe(false);
    expect(playSoundCue('listen-start', true)).toBe(false);
  });
});
