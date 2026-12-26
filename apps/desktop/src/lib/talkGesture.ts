export const HOLD_TO_TALK_THRESHOLD_MS = 300;

export type TalkReleaseAction = 'latch' | 'stop' | 'noop';

/**
 * Decides what releasing the mic button or key should do:
 * - Quick tap (< 300ms) latches the microphone ON so users don't have to hold down a button.
 * - Hold (>= 300ms) or releasing a previously latched session stops and transcribes.
 */
export function decideTalkRelease(
  isActive: boolean,
  wasLatched: boolean,
  pressedAtMs: number | null,
  nowMs: number,
): TalkReleaseAction {
  if (!isActive) return 'noop';
  if (wasLatched) return 'stop';
  if (
    pressedAtMs !== null &&
    Number.isFinite(pressedAtMs) &&
    Number.isFinite(nowMs) &&
    nowMs - pressedAtMs >= HOLD_TO_TALK_THRESHOLD_MS
  ) {
    return 'stop';
  }
  return 'latch';
}

/**
 * Formats an elapsed duration in milliseconds as `M:SS`, clamping negative
 * or non-finite values to `0:00`.
 */
export function formatElapsedSeconds(elapsedMs: number): string {
  if (!Number.isFinite(elapsedMs) || elapsedMs <= 0) return '0:00';
  const totalSeconds = Math.floor(elapsedMs / 1000);
  const minutes = Math.floor(totalSeconds / 60);
  const seconds = totalSeconds % 60;
  return `${minutes}:${String(seconds).padStart(2, '0')}`;
}
