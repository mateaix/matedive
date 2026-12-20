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
