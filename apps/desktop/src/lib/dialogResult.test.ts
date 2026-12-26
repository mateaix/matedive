import { describe, expect, it } from 'vitest';
import {
  buildErrorDialogResult,
  buildInfoDialogResult,
  buildRunDialogResult,
  buildTranscriptDialogResult,
  computeResultAutoDismissMs,
  humanizeSummaryLines,
  parseInlineSegments,
  parseResultBlocks,
  sanitizeResultText,
} from './dialogResult';
import type { AgentRunResult, TranslateFn } from './types';

const t: TranslateFn = (key, vars) => {
  if (!vars) return key;
  return `${key}:${Object.entries(vars)
    .map(([k, v]) => `${k}=${v}`)
    .join(',')}`;
};

describe('dialogResult', () => {
  it('strips bidi, invisible, ANSI CSI, and control characters while preserving newlines and tabs', () => {
    const dirty = '\u202Ehello\u200B\u0007\u2028\r\nworld\t\uFEFF\uFFF9ok\u001B[31m!';
    expect(sanitizeResultText(dirty)).toBe('hello\nworld\tok!');
    expect(sanitizeResultText('   \u200B  ')).toBe('');
  });

  it('decodes Rust-escaped deny reasons cleanly', () => {
    const parsed = humanizeSummaryLines(
      ['type(4 chars) [Deny { reason: "line1\\nline2\\t\\"quoted\\" \\\\ path" }] executed=false'],
      false,
    );
    expect(parsed.deniedReasons).toEqual(['line1\nline2\t"quoted" \\ path']);
  });

  it('humanizes summary lines and extracts deny reasons without masking blocks', () => {
    const lines = [
      'open Calculator [Allow] executed=true',
      'say("Working on it") [Allow] executed=true',
      'done("All set") [Allow] executed=true',
      'type(12 chars) [Deny { reason: "secure password field" }] executed=false',
    ];
    const withReply = humanizeSummaryLines(lines, true);
    expect(withReply.steps).toEqual([
      'open Calculator',
      'type(12 chars) — secure password field',
    ]);
    expect(withReply.deniedReasons).toEqual(['secure password field']);

    const withoutReply = humanizeSummaryLines(lines, false);
    expect(withoutReply.steps).toHaveLength(4);
    expect(withoutReply.deniedReasons).toEqual(['secure password field']);
  });

  it('applies exact auto-dismiss policy across all result kinds', () => {
    expect(computeResultAutoDismissMs('working', 'Running', null, true)).toBeNull();
    expect(computeResultAutoDismissMs('confirm', 'Approve', null, true)).toBeNull();
    expect(computeResultAutoDismissMs('dry-run', 'Preview', null, true)).toBeNull();
    expect(computeResultAutoDismissMs('transcript', 'hi', null, false)).toBeNull();
    expect(computeResultAutoDismissMs('transcript', 'hi', null, true)).toBe(5000);
    expect(computeResultAutoDismissMs('instant', 'Done', null, true)).toBe(8000);
    expect(computeResultAutoDismissMs('stopped', 'Cancelled', null, true)).toBe(8000);
    expect(computeResultAutoDismissMs('instant', 'Line 1\nLine 2', null, true)).toBeNull();
    expect(computeResultAutoDismissMs('error', 'Oops', null, true)).toBe(12000);
    expect(
      computeResultAutoDismissMs(
        'error',
        'Need permission',
        { kind: 'open-settings', labelKey: 'command.openModelSettings' },
        true,
      ),
    ).toBeNull();
    expect(computeResultAutoDismissMs('reply', 'Short answer.', null, true)).toBe(12000);
    expect(computeResultAutoDismissMs('reply', 'a'.repeat(161), null, true)).toBeNull();
    expect(computeResultAutoDismissMs('reply', 'L1\nL2\nL3', null, true)).toBeNull();
    expect(computeResultAutoDismissMs('reply', '- item 1\n- item 2', null, true)).toBeNull();
  });

  it('keeps denied steps visible even inside a Completed run', () => {
    const partial: AgentRunResult = {
      status: 'Completed',
      mode: 'drive',
      used_instant_channel: false,
      turns: 2,
      summary_lines: [
        'open Calculator [Allow] executed=true',
        'type(5 chars) [Deny { reason: "blocked by policy" }] executed=false',
      ],
      reply_text: 'Opened Calculator.',
    };
    const res = buildRunDialogResult(partial, { prompt: 'do stuff', platform: 'macos', t, id: 'r1', now: 10 });
    expect(res.tone).toBe('error');
    expect(res.autoDismissMs).toBeNull();
    expect(res.meta?.deniedCount).toBe(1);
    expect(res.text).toContain('Opened Calculator.');
    expect(res.text).toContain('result.partialDenied:count=1');
    expect(res.details).toEqual(['open Calculator', 'type(5 chars) — blocked by policy']);

    const noReplyPartial: AgentRunResult = { ...partial, reply_text: null };
    const res2 = buildRunDialogResult(noReplyPartial, { platform: 'macos', t, id: 'r2', now: 10 });
    expect(res2.kind).toBe('error');
    expect(res2.tone).toBe('error');
    expect(res2.text).toBe('result.partialDenied:count=1');
  });

  it('formats completed multi-turn runs without reply_text cleanly instead of raw debug strings', () => {
    const multi: AgentRunResult = {
      status: 'Completed',
      mode: 'drive',
      used_instant_channel: false,
      turns: 3,
      summary_lines: [
        'open Safari [Allow] executed=true',
        'scroll(0,400) [Allow] executed=true',
      ],
      reply_text: null,
    };
    const res = buildRunDialogResult(multi, { prompt: 'browse', currentMode: 'drive', t, id: 'r3', now: 1 });
    expect(res.kind).toBe('reply');
    expect(res.tone).toBe('info');
    expect(res.text).toBe('result.completedActions:count=2');
    expect(res.details).toEqual(['open Safari', 'scroll(0,400)']);
    expect(res.text).not.toContain('[Allow]');
    expect(res.text).not.toContain('executed=');
  });

  it('handles Denied, NeedsConfirm, Stopped, dry-run, instant, errors, and live transcripts', () => {
    const denied: AgentRunResult = {
      status: 'Denied',
      mode: 'drive',
      used_instant_channel: false,
      turns: 1,
      summary_lines: ['click(10,20) [Deny { reason: "custom safety gate" }] executed=false'],
      reply_text: null,
    };
    const dRes = buildRunDialogResult(denied, { platform: 'macos', t, id: 'd1', now: 1 });
    expect(dRes.kind).toBe('error');
    expect(dRes.text).toBe('result.blockedAction:reason=custom safety gate');

    const deniedKnown: AgentRunResult = {
      status: 'Denied',
      mode: 'background',
      used_instant_channel: true,
      turns: 0,
      summary_lines: ['open Calculator [Deny { reason: "no_target_app" }] executed=false'],
      reply_text: null,
    };
    expect(buildRunDialogResult(deniedKnown, { platform: 'macos', t, id: 'd2' }).text).toBe(
      'command.errNoTargetApp',
    );

    const confirm: AgentRunResult = {
      status: 'NeedsConfirm',
      mode: 'drive',
      used_instant_channel: false,
      turns: 1,
      summary_lines: [],
      reply_text: null,
    };
    const cRes = buildRunDialogResult(confirm, { t, id: 'c1' });
    expect(cRes.kind).toBe('confirm');
    expect(cRes.autoDismissMs).toBeNull();

    const errRes = buildErrorDialogResult('screen recording permission required', {
      platform: 'macos',
      t,
      id: 'e1',
    });
    expect(errRes.kind).toBe('error');
    expect(errRes.action?.kind).toBe('privacy');
    expect(errRes.autoDismissMs).toBeNull();

    const tx = buildTranscriptDialogResult(
      { role: 'user', text: 'scroll down', is_final: true },
      { id: 'tx1', now: 2 },
    );
    expect(tx.kind).toBe('transcript');
    expect(tx.autoDismissMs).toBe(5000);

    const info = buildInfoDialogResult('Steered', 'instant', { id: 'i1', now: 3 });
    expect(info.autoDismissMs).toBe(8000);
  });

  it('parses markdown-lite blocks and inline segments linearly without HTML injection', () => {
    const sample = [
      '### Summary',
      'Plain line with **bold** and `code` and <script>alert(1)</script>',
      '- first item',
      '• second item',
      '1. step one',
      '2. step two',
    ].join('\n');

    const blocks = parseResultBlocks(sample);
    expect(blocks).toEqual([
      { kind: 'heading', text: 'Summary' },
      { kind: 'paragraph', text: 'Plain line with **bold** and `code` and <script>alert(1)</script>' },
      { kind: 'list', ordered: false, items: ['first item', 'second item'] },
      { kind: 'list', ordered: true, items: ['step one', 'step two'] },
    ]);

    expect(parseInlineSegments('Hello **world** use `cmd+k` now')).toEqual([
      { kind: 'text', value: 'Hello ' },
      { kind: 'strong', value: 'world' },
      { kind: 'text', value: ' use ' },
      { kind: 'code', value: 'cmd+k' },
      { kind: 'text', value: ' now' },
    ]);
    expect(parseInlineSegments('unclosed **bold and `code')).toEqual([
      { kind: 'text', value: 'unclosed **bold and `code' },
    ]);
    expect(parseInlineSegments('empty **** and `` markers')).toEqual([
      { kind: 'text', value: 'empty **** and `` markers' },
    ]);
  });

  it('handles [Deny] inside command labels, empty reason, #### headings, clipping, Stuck, and single-step', () => {
    const labelWithDeny = humanizeSummaryLines(
      ['click("[Deny] button") [Deny { reason: "policy gate" }] executed=false'],
      false,
    );
    expect(labelWithDeny.deniedReasons).toEqual(['policy gate']);
    expect(labelWithDeny.steps).toEqual(['click("[Deny] button") — policy gate']);

    const emptyReason = humanizeSummaryLines(
      ['click(1,2) [Deny { reason: "" }] executed=false'],
      false,
    );
    expect(emptyReason.deniedReasons).toEqual(['Deny { reason: "" }']);

    expect(computeResultAutoDismissMs('reply', '#### Deep Heading', null, true)).toBeNull();

    // Surrogate-pair-safe clipping around MAX_PARSED_CHARS (12,000).
    const longEmoji = `${'a'.repeat(11_999)}😀tail`;
    const clippedBlocks = parseResultBlocks(longEmoji);
    expect(clippedBlocks).toHaveLength(1);
    if (clippedBlocks[0]?.kind === 'paragraph') {
      const last = clippedBlocks[0].text.charCodeAt(clippedBlocks[0].text.length - 1);
      expect(last < 0xd800 || last > 0xdbff).toBe(true);
    }

    // MAX_PARSED_BLOCKS (80) cap.
    const manyBlocks = Array.from({ length: 100 }, (_, i) => `### H${i}`).join('\n\n');
    expect(parseResultBlocks(manyBlocks)).toHaveLength(80);

    const stuckEmpty = buildRunDialogResult(
      { status: 'Stuck', mode: 'drive', used_instant_channel: false, turns: 1, summary_lines: [], reply_text: null },
      { t, id: 'st1' },
    );
    expect(stuckEmpty.kind).toBe('error');
    expect(stuckEmpty.text).toBe('command.errModelEmptyReply');

    const stuckLoop = buildRunDialogResult(
      {
        status: 'Stuck',
        mode: 'drive',
        used_instant_channel: false,
        turns: 4,
        summary_lines: [
          'press(down) [Allow] executed=true',
          'press(left) [Allow] executed=true',
        ],
        reply_text: null,
      },
      { t, id: 'st2' },
    );
    expect(stuckLoop.kind).toBe('error');
    expect(stuckLoop.text).toBe('result.stuckSummary:turns=4');
    expect(stuckLoop.details).toEqual(['press(down)', 'press(left)']);
    expect(stuckLoop.autoDismissMs).toBeNull();

    const stuckGuided = buildRunDialogResult(
      {
        status: 'Stuck',
        mode: 'drive',
        used_instant_channel: false,
        turns: 2,
        summary_lines: ['screen recording permission required'],
        reply_text: null,
      },
      { platform: 'macos', t, id: 'st3' },
    );
    expect(stuckGuided.kind).toBe('error');
    expect(stuckGuided.text).toBe('command.errScreenPermission');
    expect(stuckGuided.action?.kind).toBe('privacy');

    const singleStep = buildRunDialogResult(
      {
        status: 'Completed',
        mode: 'drive',
        used_instant_channel: false,
        turns: 1,
        summary_lines: ['click(10,20) [Allow] executed=true'],
        reply_text: null,
      },
      { t, id: 'ss1' },
    );
    expect(singleStep.text).toBe('result.completedSingle:summary=click(10,20)');
  });
});
