export type VoiceCallPhase =
  | 'off'
  | 'listening'
  | 'hearing'
  | 'transcribing'
  | 'thinking'
  | 'speaking'
  | 'paused';

export type VoiceOrbAction =
  | 'mute-mic'
  | 'interrupt-and-listen'
  | 'resume-listening'
  | 'none';

/**
 * Maps the current interactive voice phase to the primary action triggered by
 * clicking the voice orb (or pressing Space where enabled).
 */
export function voiceOrbAction(
  phase: VoiceCallPhase,
  blockedByAlert: boolean,
): VoiceOrbAction {
  if (blockedByAlert) return 'none';
  if (phase === 'listening' || phase === 'hearing') return 'mute-mic';
  if (phase === 'speaking') return 'interrupt-and-listen';
  if (phase === 'paused') return 'resume-listening';
  return 'none';
}

export const VOICE_CALL_ECHO_TAIL_MS = 350;
export const VOICE_CALL_REARM_SILENCE_MS = 250;
export const VOICE_CALL_TTS_POLL_MS = 180;
export const VOICE_CALL_TTS_MAX_WAIT_MS = 30_000;
export const VOICE_CALL_MAX_CONSECUTIVE_ERRORS = 2;

const MAX_SPOKEN_CHARS = 240;

/**
 * Converts a model reply (or fallback text) into a concise, speech-friendly summary.
 * Strips fenced code blocks, inline backticks, markdown links, headings, list markers,
 * and emphasis tokens, then trims gracefully at a sentence boundary up to ~240 chars.
 */
export function extractSpokenSummary(
  replyText: string | null | undefined,
  fallbackText?: string | null,
): string | null {
  const candidate = [replyText, fallbackText].find(
    (s): s is string => typeof s === 'string' && s.trim().length > 0,
  );
  if (!candidate) return null;

  let text = candidate
    // Strip closed and unclosed fenced code blocks so TTS never reads raw syntax aloud.
    .replace(/```[\s\S]*?(?:```|$)/g, ' ')
    // Unwrap markdown links [label](url) -> label.
    .replace(/\[([^\]]+)\]\([^)]+\)/g, '$1')
    // Strip inline code backticks while preserving identifier/text inside.
    .replace(/`([^`]*)`/g, '$1')
    // Strip heading hashes, blockquotes, and list bullets at line starts.
    .replace(/^\s*(?:#{1,6}\s+|>\s*|[-*+]\s+|\d+[.)]\s+)/gm, '')
    // Strip bold/italic/strikethrough emphasis markers without breaking snake_case identifiers.
    .replace(/(\*\*|__|~~|\*)/g, '')
    .replace(/(^|\s)_([^_\n]+)_(?=$|\s|[.,!?;:。，！？；：])/g, '$1$2')
    // Strip raw URLs so TTS doesn't spell out query strings.
    .replace(/https?:\/\/\S+/gi, '')
    // Strip invisible/control characters.
    // eslint-disable-next-line no-control-regex
    .replace(/[\u0000-\u001F\u007F-\u009F\u200B-\u200F\u202A-\u202E\u2060-\u2069\uFEFF]/g, ' ')
    .replace(/\s+/g, ' ')
    .trim();

  if (!text) return null;
  // Skip bare technical/diagnostic noise (e.g. JSON blobs or stack prefixes).
  if (
    (text.startsWith('{') && text.endsWith('}')) ||
    (text.startsWith('[') && text.endsWith(']'))
  ) {
    return null;
  }

  if (text.length <= MAX_SPOKEN_CHARS) return text;

  let slice = text.slice(0, MAX_SPOKEN_CHARS);
  // Avoid splitting a trailing UTF-16 surrogate pair.
  if (slice.length > 0) {
    const last = slice.charCodeAt(slice.length - 1);
    if (last >= 0xd800 && last <= 0xdbff) {
      slice = slice.slice(0, -1);
    }
  }
  let bestCut = -1;
  for (let i = slice.length - 1; i >= Math.floor(MAX_SPOKEN_CHARS * 0.45); i -= 1) {
    const ch = slice[i];
    if (ch === '。' || ch === '！' || ch === '？' || ch === '!' || ch === '?') {
      bestCut = i + 1;
      break;
    }
    if (ch === '.' && (i + 1 === slice.length || slice[i + 1] === ' ')) {
      bestCut = i + 1;
      break;
    }
    if (ch === '；' || ch === ';') {
      bestCut = i + 1;
      break;
    }
  }
  if (bestCut > 0) {
    return slice.slice(0, bestCut).trim();
  }
  const spaceCut = slice.lastIndexOf(' ');
  if (spaceCut >= Math.floor(MAX_SPOKEN_CHARS * 0.6)) {
    return `${slice.slice(0, spaceCut).trim()}…`;
  }
  return `${slice.trim()}…`;
}

/**
 * Decides whether a hands-free Voice Call should resume listening, pause for the user,
 * or exit completely after an agent turn finishes.
 */
export function shouldAutoResumeVoiceCall(
  status: string,
  interrupted: boolean,
  killed: boolean,
): 'resume' | 'pause' | 'exit' {
  if (killed) return 'exit';
  if (
    interrupted ||
    status === 'NeedsConfirm' ||
    status === 'Error' ||
    status === 'Denied' ||
    status === 'Stuck'
  ) {
    return 'pause';
  }
  return 'resume';
}

export function isLoopbackWsUrl(raw: string): boolean {
  try {
    const parsed = new URL(raw.trim());
    if (parsed.protocol !== 'ws:' && parsed.protocol !== 'wss:') return false;
    const host = parsed.hostname.toLowerCase().replace(/\.$/, '');
    if (host === 'localhost' || host === '::1' || host === '[::1]') return true;
    const v4 = /^127\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(host);
    if (v4) {
      return Number(v4[1]) <= 255 && Number(v4[2]) <= 255 && Number(v4[3]) <= 255;
    }
    return false;
  } catch {
    return false;
  }
}

/**
 * Decides whether clicking the unified HUD Voice Orb should launch full-duplex
 * Channel 2 Live (OpenAI Realtime / Gemini Live) or fall back to local VAD+STT+TTS.
 */
export function shouldUseLiveForVoiceCall(
  liveStatus: { model?: string; url?: string; has_api_key?: boolean } | null | undefined,
  keepLocal: boolean,
): boolean {
  if (!liveStatus) return false;
  const model = (liveStatus.model ?? '').trim();
  const url = (liveStatus.url ?? '').trim();
  if (!model || !url) return false;
  const loopback = isLoopbackWsUrl(url);
  if (keepLocal && !loopback) return false;
  if (!liveStatus.has_api_key && !loopback) return false;
  try {
    const parsed = new URL(url);
    if (parsed.protocol !== 'ws:' && parsed.protocol !== 'wss:') return false;
  } catch {
    return false;
  }
  return true;
}
