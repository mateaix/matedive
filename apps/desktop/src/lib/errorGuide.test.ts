import { describe, expect, it } from 'vitest';
import { classifyErrorGuide, formatRunOutcome } from './errorGuide';
import type { AgentRunResult, TranslateFn } from './types';

const t: TranslateFn = (key, vars) => {
  if (!vars) return key;
  return `${key}:${Object.entries(vars)
    .map(([k, v]) => `${k}=${v}`)
    .join(',')}`;
};

describe('errorGuide', () => {
  it('maps invalid model command parse error to friendly guidance and model settings action', () => {
    const res = classifyErrorGuide(
      'invalid model command: invalid arguments for `quote`: unexpected trailing text after closing quote',
      'macos',
      t,
    );
    expect(res).toEqual({
      tone: 'error',
      text: 'command.errInvalidModelCommand',
      action: { kind: 'open-settings', labelKey: 'command.openModelSettings' },
    });
  });

  it('maps macOS permission errors to privacy actions only on macOS', () => {
    const macScreen = classifyErrorGuide('screen recording permission required', 'macos', t);
    expect(macScreen.action).toEqual({
      kind: 'privacy',
      pane: 'screen',
      labelKey: 'command.openScreenSettings',
    });

    const linuxScreen = classifyErrorGuide('screen recording permission required', 'linux', t);
    expect(linuxScreen.text).toBe('command.errScreenPermission');
    expect(linuxScreen.action).toBeNull();

    const macAx = classifyErrorGuide('accessibility / post-event permission required', 'macos', t);
    expect(macAx.action).toEqual({
      kind: 'privacy',
      pane: 'accessibility',
      labelKey: 'command.openAccessibilitySettings',
    });

    const macInput = classifyErrorGuide('input monitoring permission denied', 'macos', t);
    expect(macInput.action).toEqual({
      kind: 'privacy',
      pane: 'input',
      labelKey: 'command.openInputSettings',
    });

    const macSpeech = classifyErrorGuide('speech recognition permission denied', 'macos', t);
    expect(macSpeech).toEqual({
      tone: 'error',
      text: 'command.errSpeechPermission',
      action: { kind: 'privacy', pane: 'speech', labelKey: 'command.openSpeechSettings' },
    });

    const silentMic = classifyErrorGuide(
      'microphone delivered only silence — check input device',
      'macos',
      t,
    );
    expect(silentMic).toEqual({
      tone: 'error',
      text: 'command.errMicSilent',
      action: { kind: 'privacy', pane: 'microphone', labelKey: 'command.openMicrophoneSettings' },
    });
  });

  it('maps execution wiring errors accurately', () => {
    expect(classifyErrorGuide('no_target_app', 'macos', t).text).toBe('command.errNoTargetApp');
    expect(classifyErrorGuide('off_target_window (occluded by Finder)', 'macos', t).text).toBe(
      'command.errOffTargetWindow',
    );
    expect(
      classifyErrorGuide('Drive mode lacks consent or policy permission', 'macos', t).text,
    ).toBe('command.errDriveConsent');
    expect(
      classifyErrorGuide('mode `drive` disallowed by governance policy', 'macos', t).text,
    ).toBe('command.errDriveConsent');
    expect(
      classifyErrorGuide('Drive mode requires explicit local consent and policy approval', 'macos', t)
        .text,
    ).toBe('command.errDriveConsent');
    expect(
      classifyErrorGuide('mutating commands are disabled in Guide mode', 'macos', t).text,
    ).toBe('command.errGuideReadOnly');
    expect(classifyErrorGuide('open exited with status exit status: 1', 'macos', t).text).toBe(
      'command.errOpenAppFailed',
    );
    expect(classifyErrorGuide('ShellExecuteW failed (code=2)', 'windows', t)).toEqual({
      tone: 'error',
      text: 'command.errOpenAppFailed',
      action: null,
    });
    expect(
      classifyErrorGuide(
        'UIPI blocks input across integrity boundary (caller=0x2000, target=0x3000)',
        'windows',
        t,
      ),
    ).toEqual({
      tone: 'error',
      text: 'command.errWindowsUipi',
      action: null,
    });
    expect(
      classifyErrorGuide('wayland RemoteDesktop/EIS input is not enabled yet; failing closed', 'linux', t),
    ).toEqual({
      tone: 'error',
      text: 'command.errWaylandInput',
      action: null,
    });
    expect(classifyErrorGuide('grim failed (exit=1): compositor doesn\'t support wlr-screencopy', 'linux', t)).toEqual({
      tone: 'error',
      text: 'command.errWaylandCapture',
      action: null,
    });
    expect(
      classifyErrorGuide(
        'Wayland capture helper (grim) failed to spawn: No such file or directory',
        'linux',
        t,
      ),
    ).toEqual({
      tone: 'error',
      text: 'command.errWaylandCapture',
      action: null,
    });
    expect(classifyErrorGuide('grim failed to decode PNG output: corrupt', 'linux', t)).toEqual({
      tone: 'error',
      text: 'command.errWaylandCapture',
      action: null,
    });
    expect(
      classifyErrorGuide(
        'linux app launcher: gnome-calculator exited with status exit status: 1',
        'linux',
        t,
      ),
    ).toEqual({
      tone: 'error',
      text: 'command.errOpenAppFailed',
      action: null,
    });
    expect(classifyErrorGuide('linux app launcher could not find or start `MyApp`', 'linux', t)).toEqual({
      tone: 'error',
      text: 'command.errOpenAppFailed',
      action: null,
    });
    expect(classifyErrorGuide('xdg-open exited with status exit status: 3', 'linux', t)).toEqual({
      tone: 'error',
      text: 'command.errOpenAppFailed',
      action: null,
    });
    expect(classifyErrorGuide('connection refused', 'macos', t)).toEqual({
      tone: 'error',
      text: 'command.errProviderUnreachable',
      action: { kind: 'open-settings', labelKey: 'command.openModelSettings' },
    });
  });

  it('distinguishes secure-field grounding blocks from generic accessibility errors', () => {
    expect(
      classifyErrorGuide(
        'grounding failed: refusing click targeting secure password field',
        'macos',
        t,
      ),
    ).toEqual({
      tone: 'error',
      text: 'command.errSecureFieldBlocked',
      action: null,
    });

    expect(
      classifyErrorGuide('grounding failed: no matching AX target found for `click`', 'macos', t),
    ).toEqual({
      tone: 'error',
      text: 'command.errGroundingFailed',
      action: { kind: 'privacy', pane: 'accessibility', labelKey: 'command.openAccessibilitySettings' },
    });
  });

  it('falls back to raw command.error for unknown messages', () => {
    expect(classifyErrorGuide('unexpected cosmic ray', 'macos', t)).toEqual({
      tone: 'error',
      text: 'command.error:error=unexpected cosmic ray',
      action: null,
    });
    expect(classifyErrorGuide('command exited with status 5', 'macos', t)).toEqual({
      tone: 'error',
      text: 'command.error:error=command exited with status 5',
      action: null,
    });
    expect(classifyErrorGuide('HTTP status 502 Bad Gateway', 'macos', t)).toEqual({
      tone: 'error',
      text: 'command.errProviderUnreachable',
      action: { kind: 'open-settings', labelKey: 'command.openModelSettings' },
    });
  });

  it('does not mask denied summary lines inside a Completed run', () => {
    const mixed: AgentRunResult = {
      status: 'Completed',
      mode: 'dry-run',
      used_instant_channel: false,
      turns: 2,
      summary_lines: [
        'open Calculator [Deny { reason: "blocked" }] executed=false',
        'wait 100 [Allow] executed=true',
      ],
      reply_text: null,
    };
    const out = formatRunOutcome(mixed, 'dry-run', 'macos', t);
    expect(out.text).toContain('Deny');
    expect(out.text).not.toContain('command.dryRunSimulated');
  });

  it('formats dry-run simulated and instant completed outcomes cleanly', () => {
    const dryRunRes: AgentRunResult = {
      status: 'Completed',
      mode: 'dry-run',
      used_instant_channel: true,
      turns: 0,
      summary_lines: ['open Calculator [Allow] executed=true'],
      reply_text: null,
    };
    expect(formatRunOutcome(dryRunRes, 'dry-run', 'macos', t)).toEqual({
      tone: 'info',
      text: 'command.dryRunSimulated:summary=open Calculator',
      action: null,
    });

    const driveInstantRes: AgentRunResult = {
      status: 'Completed',
      mode: 'drive',
      used_instant_channel: true,
      turns: 0,
      summary_lines: ['open Calculator [Allow] executed=true'],
      reply_text: null,
    };
    expect(formatRunOutcome(driveInstantRes, 'drive', 'macos', t)).toEqual({
      tone: 'info',
      text: 'command.instantCompleted:summary=open Calculator',
      action: null,
    });
  });

  it('maps denied run summary lines and empty stuck runs to actionable guidance', () => {
    const deniedNoTarget: AgentRunResult = {
      status: 'Denied',
      mode: 'background',
      used_instant_channel: true,
      turns: 0,
      summary_lines: ['open Calculator [Deny { reason: "no_target_app" }] executed=false'],
      reply_text: null,
    };
    expect(formatRunOutcome(deniedNoTarget, 'background', 'macos', t).text).toBe(
      'command.errNoTargetApp',
    );

    const emptyStuck: AgentRunResult = {
      status: 'Stuck',
      mode: 'dry-run',
      used_instant_channel: false,
      turns: 1,
      summary_lines: [],
      reply_text: null,
    };
    expect(formatRunOutcome(emptyStuck, 'dry-run', 'macos', t)).toEqual({
      tone: 'error',
      text: 'command.errModelEmptyReply',
      action: { kind: 'open-settings', labelKey: 'command.openModelSettings' },
    });
  });

  it('localizes Stopped outcomes cleanly while preserving known error guidance and replies', () => {
    const plainStopped: AgentRunResult = {
      status: 'Stopped',
      mode: 'drive',
      used_instant_channel: false,
      turns: 1,
      summary_lines: [],
      reply_text: null,
    };
    expect(formatRunOutcome(plainStopped, 'drive', 'macos', t)).toEqual({
      tone: 'info',
      text: 'hud.stoppedGracefully',
      action: null,
    });

    const repliedStopped: AgentRunResult = {
      status: 'Stopped',
      mode: 'drive',
      used_instant_channel: false,
      turns: 2,
      summary_lines: [],
      reply_text: 'Stopped safely before submitting.',
    };
    expect(formatRunOutcome(repliedStopped, 'drive', 'macos', t)).toEqual({
      tone: 'info',
      text: 'Stopped safely before submitting.',
      action: null,
    });

    const guidedStopped: AgentRunResult = {
      status: 'Stopped',
      mode: 'drive',
      used_instant_channel: false,
      turns: 1,
      summary_lines: ['screen recording permission required'],
      reply_text: null,
    };
    expect(formatRunOutcome(guidedStopped, 'drive', 'macos', t)).toEqual({
      tone: 'error',
      text: 'command.errScreenPermission',
      action: { kind: 'privacy', pane: 'screen', labelKey: 'command.openScreenSettings' },
    });
  });
});
