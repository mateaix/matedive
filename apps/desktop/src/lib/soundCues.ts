export type SoundCueKind = 'listen-start' | 'listen-end' | 'task-done' | 'takeover';

export interface SoundCueSpec {
  frequencies: number[];
  durationMs: number;
  gain: number;
}

export const SOUND_CUE_SPECS: Record<SoundCueKind, SoundCueSpec> = {
  'listen-start': { frequencies: [523.25, 659.25], durationMs: 90, gain: 0.045 },
  'listen-end': { frequencies: [587.33, 440.0], durationMs: 80, gain: 0.04 },
  'task-done': { frequencies: [523.25, 659.25, 783.99], durationMs: 110, gain: 0.045 },
  takeover: { frequencies: [440.0, 349.23], durationMs: 100, gain: 0.05 },
};

let cachedCtx: AudioContext | null = null;

function getAudioContext(): AudioContext | null {
  if (typeof window === 'undefined') return null;
  const Ctor =
    window.AudioContext ??
    (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
  if (!Ctor) return null;
  if (!cachedCtx || cachedCtx.state === 'closed') {
    cachedCtx = new Ctor();
  }
  return cachedCtx;
}

/**
 * Plays a gentle, low-gain Web Audio chime for key voice/task transitions.
 * Gracefully no-ops when disabled or when Web Audio is unavailable; never throws.
 */
export function playSoundCue(kind: SoundCueKind, enabled: boolean): boolean {
  if (!enabled) return false;
  try {
    const ctx = getAudioContext();
    if (!ctx) return false;
    if (ctx.state === 'suspended') {
      void ctx.resume().catch(() => undefined);
    }
    const spec = SOUND_CUE_SPECS[kind];
    const gainValue = Math.min(spec.gain, 0.06);
    const stepSec = Math.max(spec.durationMs, 40) / 1000;
    const base = ctx.currentTime;
    spec.frequencies.forEach((freq, idx) => {
      const osc = ctx.createOscillator();
      const gain = ctx.createGain();
      osc.type = 'sine';
      osc.frequency.setValueAtTime(freq, base + idx * stepSec * 0.7);
      gain.gain.setValueAtTime(0.0001, base + idx * stepSec * 0.7);
      gain.gain.exponentialRampToValueAtTime(gainValue, base + idx * stepSec * 0.7 + 0.012);
      gain.gain.exponentialRampToValueAtTime(0.0001, base + idx * stepSec * 0.7 + stepSec);
      osc.connect(gain);
      gain.connect(ctx.destination);
      osc.onended = () => {
        osc.disconnect();
        gain.disconnect();
      };
      osc.start(base + idx * stepSec * 0.7);
      osc.stop(base + idx * stepSec * 0.7 + stepSec + 0.01);
    });
    return true;
  } catch {
    return false;
  }
}
