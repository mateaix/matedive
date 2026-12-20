import { describe, expect, it } from 'vitest';
import {
  computeReadinessSummary,
  formatDiagnosticError,
  isDiagnosticReport,
  summarizeDiagnostics,
} from './readiness';
import type { DiagnosticReport } from './types';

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
});
