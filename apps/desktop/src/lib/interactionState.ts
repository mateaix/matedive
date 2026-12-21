import type { RuntimeStatus } from './types';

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
