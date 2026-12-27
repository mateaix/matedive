import { describe, expect, it } from 'vitest';
import {
  formatLiveProgress,
  hudPillAction,
  interactionState,
  restoreVisualStateAfterVoice,
  shouldRouteToSteer,
} from './interactionState';
import type { RuntimeStatus, TranslateFn } from './types';

const runtime: RuntimeStatus = {
  version: '0.1.0', platform: 'macos', mode: 'dry-run', locale: 'en', drive_consent: false,
  killed: false, keep_local: true, agent_busy: true, user_interrupted: false,
  has_paused_task: false, paused_prompt_preview: null, pending_approval: null,
  device_id: 'test-device', audit_count: 0,
};

const fakeT: TranslateFn = (key, vars) => {
  if (key === 'hud.steer') return 'Steer';
  if (key === 'hud.stepTurn') return `Step ${vars?.turn ?? ''}`;
  if (key === 'hud.stageObserving') return 'Looking at screen…';
  if (key === 'hud.stagePlanning') return 'Thinking…';
  return key;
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
  it('routes voice and text submissions to steer whenever agent or local run flag is busy', () => {
    expect(shouldRouteToSteer(false, true)).toBe(true);
    expect(shouldRouteToSteer(true, false)).toBe(true);
    expect(shouldRouteToSteer(true, true)).toBe(true);
    expect(shouldRouteToSteer(false, false)).toBe(false);
  });
  it('preserves working state when voice ends silently or cancels during an active run', () => {
    expect(restoreVisualStateAfterVoice('listening', true)).toBe('working');
    expect(restoreVisualStateAfterVoice('listening', false)).toBe('idle');
    expect(restoreVisualStateAfterVoice('error', true)).toBe('error');
    expect(restoreVisualStateAfterVoice('working', false)).toBe('working');
  });
  it('formats live redacted progress captions cleanly across phases', () => {
    expect(formatLiveProgress(null, fakeT)).toBeNull();
    expect(formatLiveProgress({ turn: 2, summary: 'click (10,20)', phase: 'done' }, fakeT)).toBeNull();
    expect(formatLiveProgress({ turn: 2, summary: '', phase: 'steered' }, fakeT)).toBe('Steer');
    expect(formatLiveProgress({ turn: 2, summary: 'press #3', phase: 'working' }, fakeT)).toBe('press #3');
    expect(formatLiveProgress({ turn: 3, summary: '   ', phase: 'observing' }, fakeT)).toBe('Looking at screen…');
    expect(formatLiveProgress({ turn: 2, summary: '', phase: 'thinking' }, fakeT)).toBe('Thinking…');
    expect(formatLiveProgress({ turn: 4, summary: '\u202E\u200B\n\uFEFF', phase: 'working' }, fakeT)).toBe('Step 4');
    expect(formatLiveProgress({ turn: 4, summary: 'click\u202E\t(10,\u200B20)', phase: 'working' }, fakeT)).toBe('click (10,20)');
    expect(formatLiveProgress({ turn: 0, summary: '', phase: 'observing' }, fakeT)).toBe('Looking at screen…');
    expect(formatLiveProgress({ turn: 0, summary: '', phase: 'working' }, fakeT)).toBeNull();
  });
});
