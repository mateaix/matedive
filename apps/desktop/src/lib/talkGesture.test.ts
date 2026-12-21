import { describe, expect, it } from 'vitest';
import { HOLD_TO_TALK_THRESHOLD_MS, decideTalkRelease } from './talkGesture';

describe('talkGesture', () => {
  it('returns noop when no talk session is active', () => {
    expect(decideTalkRelease(false, false, 1000, 1100)).toBe('noop');
    expect(decideTalkRelease(false, true, 1000, 2000)).toBe('noop');
  });

  it('latches on quick tap below hold threshold', () => {
    expect(decideTalkRelease(true, false, 1000, 1000)).toBe('latch');
    expect(decideTalkRelease(true, false, 1000, 1000 + HOLD_TO_TALK_THRESHOLD_MS - 1)).toBe('latch');
  });

  it('stops on hold-to-talk release at or above threshold', () => {
    expect(decideTalkRelease(true, false, 1000, 1000 + HOLD_TO_TALK_THRESHOLD_MS)).toBe('stop');
    expect(decideTalkRelease(true, false, 1000, 2500)).toBe('stop');
  });

  it('stops when releasing a latched session', () => {
    expect(decideTalkRelease(true, true, 1000, 1050)).toBe('stop');
    expect(decideTalkRelease(true, true, null, 1050)).toBe('stop');
  });

  it('latches safely on missing or non-finite timestamps', () => {
    expect(decideTalkRelease(true, false, null, 1000)).toBe('latch');
    expect(decideTalkRelease(true, false, Number.NaN, 1500)).toBe('latch');
    expect(decideTalkRelease(true, false, 1000, Number.POSITIVE_INFINITY)).toBe('latch');
  });
});
