import { describe, expect, it } from 'vitest';
import {
  extractSpokenSummary,
  isLoopbackWsUrl,
  shouldAutoResumeVoiceCall,
  shouldUseLiveForVoiceCall,
  voiceOrbAction,
  type VoiceCallPhase,
} from './voiceSession';

describe('extractSpokenSummary', () => {
  it('returns null for empty, whitespace, or JSON-only payloads', () => {
    expect(extractSpokenSummary(null, null)).toBeNull();
    expect(extractSpokenSummary('   \n\t  ', '')).toBeNull();
    expect(extractSpokenSummary('{"error":"not_found"}')).toBeNull();
  });

  it('strips fenced code blocks, links, backticks, bullets, and emphasis', () => {
    const md = [
      '## 结果总结',
      '- 已打开 **[Safari](https://apple.com)** 并定位到 `Search`。',
      '```ts',
      'console.log("ignore me");',
      '```',
      '详情见 https://example.com/a?b=1 。',
    ].join('\n');
    const out = extractSpokenSummary(md);
    expect(out).toBe('结果总结 已打开 Safari 并定位到 Search。 详情见 。');
  });

  it('falls back to fallbackText when replyText is blank', () => {
    expect(extractSpokenSummary('  ', 'Opened Calculator.')).toBe('Opened Calculator.');
  });

  it('truncates long Chinese and English replies cleanly at a sentence boundary', () => {
    const zh = '第一句话已经说明了结果。'.repeat(18) + '最后一句补充。';
    const zhOut = extractSpokenSummary(zh);
    expect(zhOut).not.toBeNull();
    expect(zhOut!.length).toBeLessThanOrEqual(240);
    expect(zhOut!.endsWith('。')).toBe(true);

    const en =
      'I checked the page and highlighted the key architecture diagram. '.repeat(8);
    const enOut = extractSpokenSummary(en);
    expect(enOut).not.toBeNull();
    expect(enOut!.length).toBeLessThanOrEqual(240);
    expect(enOut!.endsWith('.')).toBe(true);
  });

  it('handles Japanese punctuation cleanly', () => {
    const ja = '画面を確認しました。'.repeat(30);
    const out = extractSpokenSummary(ja);
    expect(out).not.toBeNull();
    expect(out!.length).toBeLessThanOrEqual(240);
    expect(out!.endsWith('。')).toBe(true);
  });
});

describe('shouldAutoResumeVoiceCall', () => {
  it('exits immediately when kill switch is active', () => {
    expect(shouldAutoResumeVoiceCall('Completed', false, true)).toBe('exit');
    expect(shouldAutoResumeVoiceCall('NeedsConfirm', true, true)).toBe('exit');
  });

  it('pauses on user takeover or pending approval', () => {
    expect(shouldAutoResumeVoiceCall('Completed', true, false)).toBe('pause');
    expect(shouldAutoResumeVoiceCall('NeedsConfirm', false, false)).toBe('pause');
    expect(shouldAutoResumeVoiceCall('Error', false, false)).toBe('pause');
    expect(shouldAutoResumeVoiceCall('Denied', false, false)).toBe('pause');
    expect(shouldAutoResumeVoiceCall('Stuck', false, false)).toBe('pause');
  });

  it('preserves snake_case identifiers and strips unclosed code fences', () => {
    expect(extractSpokenSummary('Check my_api_name and _italic_.')).toBe(
      'Check my_api_name and italic.',
    );
    expect(extractSpokenSummary('Done.\n```rust\nfn secret() {')).toBe('Done.');
  });

  it('resumes hands-free listening on normal completion', () => {
    expect(shouldAutoResumeVoiceCall('Completed', false, false)).toBe('resume');
    expect(shouldAutoResumeVoiceCall('Stopped', false, false)).toBe('resume');
  });
});

describe('voiceOrbAction', () => {
  const allPhases: VoiceCallPhase[] = [
    'off',
    'listening',
    'hearing',
    'transcribing',
    'thinking',
    'speaking',
    'paused',
  ];

  it('returns none for every phase while blocked by a safety alert', () => {
    for (const phase of allPhases) {
      expect(voiceOrbAction(phase, true)).toBe('none');
    }
  });

  it('maps each unblocked phase to its expected orb action', () => {
    expect(voiceOrbAction('off', false)).toBe('none');
    expect(voiceOrbAction('listening', false)).toBe('mute-mic');
    expect(voiceOrbAction('hearing', false)).toBe('mute-mic');
    expect(voiceOrbAction('transcribing', false)).toBe('none');
    expect(voiceOrbAction('thinking', false)).toBe('none');
    expect(voiceOrbAction('speaking', false)).toBe('interrupt-and-listen');
    expect(voiceOrbAction('paused', false)).toBe('resume-listening');
  });
});

describe('shouldUseLiveForVoiceCall', () => {
  it('routes cloud live when key present and keepLocal is off, blocks when keepLocal is on', () => {
    const cloud = {
      model: 'gemini-2.5-flash',
      url: 'wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent',
      has_api_key: true,
    };
    expect(shouldUseLiveForVoiceCall(cloud, false)).toBe(true);
    expect(shouldUseLiveForVoiceCall(cloud, true)).toBe(false);
    expect(shouldUseLiveForVoiceCall({ ...cloud, has_api_key: false }, false)).toBe(false);
  });

  it('allows loopback ws live without api key even under keepLocal', () => {
    expect(isLoopbackWsUrl('ws://127.0.0.1:9001/live')).toBe(true);
    expect(isLoopbackWsUrl('ws://127.0.0.2:9001/live')).toBe(true);
    expect(isLoopbackWsUrl('ws://localhost.:9001/live')).toBe(true);
    expect(isLoopbackWsUrl('wss://[::1]:9443/live')).toBe(true);
    expect(isLoopbackWsUrl('https://127.0.0.1:9001/live')).toBe(false);
    expect(
      shouldUseLiveForVoiceCall(
        { model: 'local-live', url: 'ws://127.0.0.1:9001/live', has_api_key: false },
        true,
      ),
    ).toBe(true);
    expect(
      shouldUseLiveForVoiceCall(
        { model: 'bad', url: 'not-a-url', has_api_key: true },
        false,
      ),
    ).toBe(false);
  });
});
