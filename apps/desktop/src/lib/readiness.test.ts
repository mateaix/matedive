import { describe, expect, it } from 'vitest';
import {
  computePermissionGuideSteps,
  computeReadinessSummary,
  formatDiagnosticError,
  guideStepForPane,
  isDiagnosticReport,
  isPlatformCapabilities,
  nextMissingGuideStep,
  summarizeDiagnostics,
  summarizePlatformCapabilities,
} from './readiness';
import type { DiagnosticReport, PlatformCapabilities } from './types';

describe('readiness helpers', () => {
  it('handles null, partial, and all-granted macOS permissions with exact pane mapping', () => {
    const empty = computeReadinessSummary(null);
    expect(empty.grantedCount).toBe(0);
    expect(empty.totalCount).toBe(4);
    expect(empty.missingCount).toBe(4);
    expect(empty.allGranted).toBe(false);

    const partial = computeReadinessSummary({
      screen_recording: true,
      accessibility: true,
      listen_events: false,
      post_events: false,
    });
    expect(partial.grantedCount).toBe(2);
    expect(partial.missingCount).toBe(2);
    expect(partial.allGranted).toBe(false);
    expect(partial.items.map((i) => [i.id, i.pane])).toEqual([
      ['screen_recording', 'screen'],
      ['accessibility', 'accessibility'],
      ['listen_events', 'input'],
      ['post_events', 'accessibility'],
    ]);

    const ready = computeReadinessSummary({
      screen_recording: true,
      accessibility: true,
      listen_events: true,
      post_events: true,
    });
    expect(ready.grantedCount).toBe(4);
    expect(ready.missingCount).toBe(0);
    expect(ready.allGranted).toBe(true);
  });

  it('validates DiagnosticReport payloads fail-closed', () => {
    const valid: DiagnosticReport = {
      version: '0.1.0',
      os: 'macos',
      arch: 'aarch64',
      generated_at: '2026-12-20T00:00:00Z',
      ok: true,
      checks: [{ name: 'parser', status: 'pass', detail: 'ok' }],
    };
    expect(isDiagnosticReport(valid)).toBe(true);
    expect(isDiagnosticReport(null)).toBe(false);
    expect(isDiagnosticReport({})).toBe(false);
    expect(isDiagnosticReport({ ...valid, checks: 'bad' })).toBe(false);
    expect(
      isDiagnosticReport({ ...valid, checks: [{ name: 'x', status: 'bogus', detail: 'y' }] }),
    ).toBe(false);
  });

  it('aggregates diagnostic check statuses safely and fails closed', () => {
    const report: DiagnosticReport = {
      version: '0.1.0',
      os: 'macos',
      arch: 'aarch64',
      generated_at: '2026-12-20T00:00:00Z',
      ok: true,
      checks: [
        { name: 'parser', status: 'pass', detail: 'ok' },
        { name: 'safety', status: 'pass', detail: 'ok' },
        { name: 'tcc', status: 'warn', detail: 'missing screen' },
      ],
    };
    expect(summarizeDiagnostics(report)).toEqual({
      passCount: 2,
      warnCount: 1,
      failCount: 0,
      ok: true,
    });
    expect(summarizeDiagnostics({ ...report, ok: false }).ok).toBe(false);
    expect(summarizeDiagnostics({ ...report, checks: [] })).toEqual({
      passCount: 0,
      warnCount: 0,
      failCount: 0,
      ok: true,
    });
    expect(
      summarizeDiagnostics({
        ...report,
        checks: [
          ...report.checks,
          { name: 'unknown', status: 'bogus' as 'fail', detail: 'unexpected' },
        ],
      }),
    ).toEqual({
      passCount: 2,
      warnCount: 1,
      failCount: 1,
      ok: false,
    });
  });

  it('strips C0/C1 controls, bidi/invisible chars, collapses whitespace, and caps length', () => {
    expect(formatDiagnosticError('bad\nerror\x1b[31m\x9b[0m\u202e\u2066\u200b\ufeff')).toBe(
      'bad error[31m[0m',
    );
    expect(formatDiagnosticError(new Error('  ipc   failed  '))).toBe('ipc failed');
    expect(formatDiagnosticError({ message: 'wrapped error' })).toBe('wrapped error');
    expect(formatDiagnosticError(null)).toBe('Unknown error');
    expect(formatDiagnosticError(undefined)).toBe('Unknown error');
    expect(formatDiagnosticError('   \u200b\n\u202e  ')).toBe('Unknown error');
    expect(formatDiagnosticError('🚀'.repeat(300)).length).toBe(480); // 240 code points
  });

  it('validates and summarizes cross-platform PlatformCapabilities fail-closed', () => {
    const linuxWayland: PlatformCapabilities = {
      platform: 'linux',
      supports_background_click: false,
      supports_window_activation: false,
      supports_physical_pointer: false,
      supports_clipboard_readback: false,
      supports_global_input_tap: false,
      supports_window_capture: false,
      display_server: 'wayland',
    };
    expect(isPlatformCapabilities(linuxWayland)).toBe(true);
    expect(isPlatformCapabilities({ ...linuxWayland, platform: 'plan9' })).toBe(false);
    expect(isPlatformCapabilities({ ...linuxWayland, supports_physical_pointer: 'yes' })).toBe(
      false,
    );
    expect(isPlatformCapabilities({ ...linuxWayland, display_server: 123 })).toBe(false);
    expect(isPlatformCapabilities({ ...linuxWayland, display_server: 'x'.repeat(65) })).toBe(false);
    expect(isPlatformCapabilities({ ...linuxWayland, display_server: 'wayland\n0' })).toBe(false);
    expect(isPlatformCapabilities({ ...linuxWayland, display_server: 'x11\u202e' })).toBe(false);
    expect(isPlatformCapabilities(null)).toBe(false);

    const badges = summarizePlatformCapabilities({
      ...linuxWayland,
      platform: 'macos',
      supports_physical_pointer: true,
      supports_background_click: true,
      supports_clipboard_readback: true,
      supports_window_capture: true,
      supports_global_input_tap: true,
      display_server: 'quartz',
    });
    expect(badges.map((b) => [b.id, b.labelKey, b.supported])).toEqual([
      ['pointer', 'readiness.cap.pointer', true],
      ['background', 'readiness.cap.background', true],
      ['clipboard', 'readiness.cap.clipboard', true],
      ['capture', 'readiness.cap.capture', true],
      ['inputTap', 'readiness.cap.inputTap', true],
      ['activation', 'readiness.cap.activation', false],
    ]);
  });

  it('orders guided permission steps and advances across partial grants', () => {
    const none = computePermissionGuideSteps(null);
    expect(none.map((s) => s.id)).toEqual(['accessibility', 'input', 'screen']);
    expect(none.every((s) => !s.granted)).toBe(true);
    expect(none[2].requiresRelaunch).toBe(true);
    expect(nextMissingGuideStep(null)?.id).toBe('accessibility');

    // accessibility without post_events is still incomplete.
    const axOnly = {
      screen_recording: false,
      accessibility: true,
      listen_events: false,
      post_events: false,
    };
    expect(nextMissingGuideStep(axOnly)?.id).toBe('accessibility');

    const axAndPost = {
      screen_recording: false,
      accessibility: true,
      listen_events: false,
      post_events: true,
    };
    expect(nextMissingGuideStep(axAndPost)?.id).toBe('input');

    const needScreen = {
      screen_recording: false,
      accessibility: true,
      listen_events: true,
      post_events: true,
    };
    expect(nextMissingGuideStep(needScreen)?.id).toBe('screen');

    const all = {
      screen_recording: true,
      accessibility: true,
      listen_events: true,
      post_events: true,
    };
    expect(nextMissingGuideStep(all)).toBeNull();
    expect(guideStepForPane('accessibility')).toBe('accessibility');
    expect(guideStepForPane('input')).toBe('input');
    expect(guideStepForPane('screen')).toBe('screen');
  });
});
