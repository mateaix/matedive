import { describe, expect, it } from 'vitest';
import { hudPillAction, interactionState } from './interactionState';
import type { RuntimeStatus } from './types';

const runtime: RuntimeStatus = {
  version: '0.1.0', platform: 'macos', mode: 'dry-run', locale: 'en', drive_consent: false,
  killed: false, keep_local: true, agent_busy: true, user_interrupted: false,
  has_paused_task: false, paused_prompt_preview: null, pending_approval: null,
  device_id: 'test-device', audit_count: 0,
};

describe('control deck status precedence', () => {
  it('does not present stale activity or microphone data as a live connection', () => {
    expect(interactionState(false, runtime, true)).toBe('offline');
    expect(interactionState(true, null, true)).toBe('offline');
  });
  it('keeps stop and approval visible over simultaneous activity and listening', () => {
    const pending = { confirm_id: 'confirm', summary: 'test', reason: 'test', mode: 'drive', remaining_ms: 1000 };
    expect(interactionState(true, { ...runtime, killed: true, pending_approval: pending }, true)).toBe('stopped');
    expect(interactionState(true, { ...runtime, pending_approval: pending, user_interrupted: true }, true)).toBe('approval');
    expect(interactionState(true, { ...runtime, user_interrupted: true }, true)).toBe('paused');
  });
  it('shows actual listening and execution without claiming completion', () => {
    expect(interactionState(true, runtime, true)).toBe('listening');
    expect(interactionState(true, runtime, false)).toBe('working');
    expect(interactionState(true, { ...runtime, agent_busy: false }, false)).toBe('ready');
  });
  it('shows trailing stop/cancel/reset pill action only when relevant', () => {
    expect(hudPillAction('ready')).toBe('none');
    expect(hudPillAction('offline')).toBe('none');
    expect(hudPillAction('approval')).toBe('none');
    expect(hudPillAction('paused')).toBe('none');
    expect(hudPillAction('listening')).toBe('cancel-voice');
    expect(hudPillAction('working')).toBe('stop-task');
    expect(hudPillAction('stopped')).toBe('reset-kill');
  });
});
