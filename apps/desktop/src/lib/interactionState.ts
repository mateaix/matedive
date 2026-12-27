import type { BuddyVisualState } from './overlayMath';
import type { LiveProgress, RuntimeStatus, TranslateFn } from './types';

export type InteractionState = 'offline' | 'stopped' | 'approval' | 'paused' | 'listening' | 'working' | 'ready';

/** Safety and connection status always take precedence over activity decoration. */
export function interactionState(
  attached: boolean,
  status: RuntimeStatus | null,
  microphoneOn: boolean,
): InteractionState {
  if (!attached || !status) return 'offline';
  if (status.killed) return 'stopped';
  if (status.pending_approval) return 'approval';
  if (status.user_interrupted) return 'paused';
  if (microphoneOn) return 'listening';
  if (status.agent_busy) return 'working';
  return 'ready';
}

export type HudPillAction = 'none' | 'cancel-voice' | 'stop-task' | 'reset-kill';

/** Context-sensitive trailing HUD action — stays completely absent when idle. */
export function hudPillAction(state: InteractionState): HudPillAction {
  switch (state) {
    case 'stopped':
      return 'reset-kill';
    case 'listening':
      return 'cancel-voice';
    case 'working':
      return 'stop-task';
    case 'ready':
    case 'offline':
    case 'approval':
    case 'paused':
      return 'none';
  }
}

/** Routes text or voice submissions to mid-flight steering whenever a run is active or launching. */
export function shouldRouteToSteer(agentBusy: boolean, runBusy: boolean): boolean {
  return Boolean(agentBusy || runBusy);
}

/** Restores the HUD buddy visual state after voice ends without clobbering an active run. */
export function restoreVisualStateAfterVoice(
  current: BuddyVisualState,
  activeRun: boolean,
): BuddyVisualState {
  if (current !== 'listening') return current;
  return activeRun ? 'working' : 'idle';
}

/** Formats a privacy-redacted, bidi-safe live progress caption for the compact HUD pill. */
export function formatLiveProgress(
  progress: LiveProgress | null | undefined,
  t: TranslateFn,
): string | null {
  if (!progress || progress.phase === 'done') return null;
  if (progress.phase === 'steered') return t('hud.steer');
  const cleaned = progress.summary
    // Strip Unicode bidi/invisible spoofing characters without splitting tokens.
    .replace(/[\u00AD\u034F\u061C\u180E\u200B-\u200F\u202A-\u202E\u2060-\u2069\u3164\uFE00-\uFE0F\uFEFF]/g, '')
    // Replace ASCII and C1 control characters with spaces so adjacent words don't fuse.
    // eslint-disable-next-line no-control-regex
    .replace(/[\u0000-\u001F\u007F-\u009F]/g, ' ')
    .replace(/\s+/g, ' ')
    .trim();
  if (cleaned) return cleaned;
  if (progress.phase === 'observing') return t('hud.stageObserving');
  if (progress.phase === 'thinking') return t('hud.stagePlanning');
  if (progress.turn > 0) return t('hud.stepTurn', { turn: progress.turn });
  return null;
}
