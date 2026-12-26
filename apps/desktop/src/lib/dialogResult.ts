import {
  classifyErrorGuide,
  formatRunOutcome,
  matchKnownErrorGuide,
  type OutputActionSpec,
} from './errorGuide';
import type { AgentRunResult, LiveTranscriptEvent, TranslateFn } from './types';

export type DialogResultKind =
  | 'reply'
  | 'instant'
  | 'dry-run'
  | 'transcript'
  | 'working'
  | 'stopped'
  | 'confirm'
  | 'error';

export interface DialogResultMeta {
  turns?: number;
  instant?: boolean;
  mode?: string;
  stepCount?: number;
  deniedCount?: number;
}

export interface DialogResult {
  id: string;
  kind: DialogResultKind;
  tone: 'info' | 'error';
  text: string;
  prompt: string | null;
  details: string[];
  meta?: DialogResultMeta;
  action: OutputActionSpec | null;
  autoDismissMs: number | null;
  createdAt: number;
}

export type InlineSegment =
  | { kind: 'text'; value: string }
  | { kind: 'strong'; value: string }
  | { kind: 'code'; value: string };

export type ResultBlock =
  | { kind: 'heading'; text: string }
  | { kind: 'list'; ordered: boolean; items: string[] }
  | { kind: 'paragraph'; text: string };

const MAX_PARSED_CHARS = 12_000;
const MAX_PARSED_BLOCKS = 80;
const ALLOW_SUFFIX_MARKER = ' [Allow] executed=';
const DENY_MARKER = '[Deny';

let resultSeq = 0;

function nextResultId(explicit?: string): string {
  if (explicit) return explicit;
  resultSeq += 1;
  return `res-${resultSeq}`;
}

/**
 * Strips Unicode bidi/invisible spoofing code points and non-whitespace control characters
 * while normalizing CRLF/CR line endings to LF.
 */
export function sanitizeResultText(raw: string): string {
  if (!raw) return '';
  return raw
    .replace(/\r\n?/g, '\n')
    // Strip ANSI CSI escape sequences cleanly so color codes do not leave "[31m" fragments.
    // eslint-disable-next-line no-control-regex
    .replace(/\u001B\[[0-?]*[ -/]*[@-~]/g, '')
    .replace(
      /[\u00AD\u034F\u061C\u180E\u200B-\u200F\u2028-\u202E\u2060-\u2069\u3164\uFE00-\uFE0F\uFEFF\uFFF9-\uFFFB]/g,
      '',
    )
    // eslint-disable-next-line no-control-regex
    .replace(/[\u0000-\u0008\u000B\u000C\u000E-\u001F\u007F-\u009F]/g, '')
    .trim();
}

function findDenyMarkerIndex(rawLine: string): number {
  const spaced = rawLine.lastIndexOf(` ${DENY_MARKER}`);
  if (spaced >= 0) return spaced + 1;
  return rawLine.lastIndexOf(DENY_MARKER);
}

function extractDenyReason(rawLine: string): string | null {
  const idx = findDenyMarkerIndex(rawLine);
  if (idx < 0) return null;
  const segment = rawLine.slice(idx);
  const reasonKey = 'reason:';
  const rIdx = segment.indexOf(reasonKey);
  if (rIdx >= 0) {
    let rest = segment.slice(rIdx + reasonKey.length).trim();
    if (rest.startsWith('"')) {
      rest = rest.slice(1);
      let out = '';
      let escaped = false;
      for (let i = 0; i < rest.length; i += 1) {
        const ch = rest[i];
        if (escaped) {
          if (ch === 'n') out += '\n';
          else if (ch === 'r') out += '\r';
          else if (ch === 't') out += '\t';
          else out += ch;
          escaped = false;
        } else if (ch === '\\') {
          escaped = true;
        } else if (ch === '"') {
          break;
        } else {
          out += ch;
        }
      }
      const cleaned = sanitizeResultText(out);
      if (cleaned) return cleaned;
    }
  }
  const closeIdx = segment.indexOf(']');
  const fallback = closeIdx > 0 ? segment.slice(1, closeIdx) : segment.slice(1);
  const cleanedFallback = sanitizeResultText(fallback);
  return cleanedFallback || null;
}

function isConversationalStep(step: string): boolean {
  const lower = step.trimStart().toLowerCase();
  return lower.startsWith('say(') || lower.startsWith('done(');
}

/**
 * Converts Rust `summary_lines` into clean user-facing steps and extracted safety deny reasons
 * using strictly linear string scanning (no backtracking regexes).
 */
export function humanizeSummaryLines(
  lines: string[],
  hasReplyText: boolean,
): { steps: string[]; deniedReasons: string[] } {
  const steps: string[] = [];
  const deniedReasons: string[] = [];
  for (const raw of lines) {
    const clean = sanitizeResultText(raw);
    if (!clean) continue;
    const allowIdx = clean.indexOf(ALLOW_SUFFIX_MARKER);
    if (allowIdx >= 0) {
      const rest = clean.slice(allowIdx + ALLOW_SUFFIX_MARKER.length);
      if (rest === 'true' || rest === 'false') {
        const body = clean.slice(0, allowIdx).trim();
        if (body && !(hasReplyText && isConversationalStep(body))) {
          steps.push(body);
        }
        continue;
      }
    }
    const denyReason = extractDenyReason(clean);
    if (denyReason !== null) {
      deniedReasons.push(denyReason);
      const beforeDeny = clean.slice(0, findDenyMarkerIndex(clean)).trim();
      steps.push(beforeDeny ? `${beforeDeny} — ${denyReason}` : denyReason);
      continue;
    }
    if (!(hasReplyText && isConversationalStep(clean))) {
      steps.push(clean);
    }
  }
  return { steps, deniedReasons };
}

function hasMarkdownStructure(text: string): boolean {
  const lines = text.split('\n');
  for (const line of lines) {
    const t = line.trimStart();
    if (matchHeading(t) !== null) return true;
    if (t.startsWith('- ') || t.startsWith('* ') || t.startsWith('• ')) return true;
    if (matchOrderedListItem(t) !== null) return true;
  }
  return false;
}

export function computeResultAutoDismissMs(
  kind: DialogResultKind,
  text: string,
  action: OutputActionSpec | null,
  isFinal = true,
): number | null {
  if (!isFinal) return null;
  switch (kind) {
    case 'working':
    case 'confirm':
    case 'dry-run':
      return null;
    case 'transcript':
      return 5000;
    case 'instant':
    case 'stopped':
      return !action && text.length <= 160 && !text.includes('\n') ? 8000 : null;
    case 'error':
      return action !== null || text.length > 160 || text.includes('\n') ? null : 12000;
    case 'reply': {
      const nonEmptyLines = text
        .split('\n')
        .map((l) => l.trim())
        .filter(Boolean).length;
      if (text.length > 160 || nonEmptyLines >= 3 || hasMarkdownStructure(text)) {
        return null;
      }
      return 12000;
    }
  }
}

export interface BuildRunDialogResultOptions {
  prompt?: string | null;
  currentMode?: string;
  platform?: string;
  t: TranslateFn;
  id?: string;
  now?: number;
}

export function buildRunDialogResult(
  res: AgentRunResult,
  opts: BuildRunDialogResultOptions,
): DialogResult {
  const { t, currentMode, platform } = opts;
  const now = opts.now ?? Date.now();
  const id = nextResultId(opts.id);
  const prompt = opts.prompt ? sanitizeResultText(opts.prompt) || null : null;
  const replyClean = sanitizeResultText(res.reply_text ?? '');
  const hasReply = replyClean.length > 0;
  const { steps, deniedReasons } = humanizeSummaryLines(res.summary_lines ?? [], hasReply);
  const runMode = res.mode ?? currentMode;
  const meta: DialogResultMeta = {
    turns: res.turns,
    instant: res.used_instant_channel,
    mode: runMode,
    stepCount: steps.length > 0 ? steps.length : undefined,
    deniedCount: deniedReasons.length > 0 ? deniedReasons.length : undefined,
  };
  const outcome = formatRunOutcome(res, currentMode, platform, t);

  if (res.status === 'Completed') {
    if (hasReply) {
      const text =
        deniedReasons.length > 0
          ? `${replyClean}\n${t('result.partialDenied', { count: deniedReasons.length })}`
          : replyClean;
      const tone: 'info' | 'error' = deniedReasons.length > 0 ? 'error' : 'info';
      const kind: DialogResultKind = 'reply';
      return {
        id,
        kind,
        tone,
        text,
        prompt,
        details: steps,
        meta,
        action: null,
        autoDismissMs:
          deniedReasons.length > 0 ? null : computeResultAutoDismissMs(kind, text, null, true),
        createdAt: now,
      };
    }

    if (deniedReasons.length > 0) {
      const text = t('result.partialDenied', { count: deniedReasons.length });
      return {
        id,
        kind: 'error',
        tone: 'error',
        text,
        prompt,
        details: steps.length > 0 ? steps : deniedReasons,
        meta,
        action: null,
        autoDismissMs: null,
        createdAt: now,
      };
    }

    if (runMode === 'dry-run' && steps.length > 0) {
      const text = sanitizeResultText(outcome.text);
      return {
        id,
        kind: 'dry-run',
        tone: 'info',
        text,
        prompt,
        details: steps,
        meta,
        action: null,
        autoDismissMs: computeResultAutoDismissMs('dry-run', text, null, true),
        createdAt: now,
      };
    }

    if (res.used_instant_channel && steps.length > 0) {
      const text = sanitizeResultText(outcome.text);
      return {
        id,
        kind: 'instant',
        tone: 'info',
        text,
        prompt,
        details: steps,
        meta,
        action: null,
        autoDismissMs: computeResultAutoDismissMs('instant', text, null, true),
        createdAt: now,
      };
    }

    const count = steps.length > 0 ? steps.length : res.turns;
    const text =
      steps.length === 1
        ? sanitizeResultText(t('result.completedSingle', { summary: steps[0] }))
        : sanitizeResultText(t('result.completedActions', { count }));
    return {
      id,
      kind: 'reply',
      tone: 'info',
      text,
      prompt,
      details: steps,
      meta,
      action: null,
      autoDismissMs: computeResultAutoDismissMs('reply', text, null, true),
      createdAt: now,
    };
  }

  if (res.status === 'NeedsConfirm') {
    const text = sanitizeResultText(t('result.awaitingApproval'));
    return {
      id,
      kind: 'confirm',
      tone: 'info',
      text,
      prompt,
      details: steps,
      meta,
      action: null,
      autoDismissMs: null,
      createdAt: now,
    };
  }

  if (res.status === 'Denied') {
    const joined = (res.summary_lines ?? []).join('; ');
    const guided = joined ? matchKnownErrorGuide(joined, platform, t) : null;
    if (guided) {
      const text = sanitizeResultText(guided.text);
      return {
        id,
        kind: 'error',
        tone: 'error',
        text,
        prompt,
        details: steps,
        meta,
        action: guided.action,
        autoDismissMs: computeResultAutoDismissMs('error', text, guided.action, true),
        createdAt: now,
      };
    }
    const text = sanitizeResultText(
      deniedReasons[0] ? t('result.blockedAction', { reason: deniedReasons[0] }) : outcome.text,
    );
    return {
      id,
      kind: 'error',
      tone: 'error',
      text,
      prompt,
      details: steps,
      meta,
      action: null,
      autoDismissMs: computeResultAutoDismissMs('error', text, null, true),
      createdAt: now,
    };
  }

  if (res.status === 'Stopped') {
    const kind: DialogResultKind = outcome.tone === 'error' ? 'error' : 'stopped';
    const text = sanitizeResultText(outcome.text);
    return {
      id,
      kind,
      tone: outcome.tone,
      text,
      prompt,
      details: steps,
      meta,
      action: outcome.action,
      autoDismissMs: computeResultAutoDismissMs(kind, text, outcome.action, true),
      createdAt: now,
    };
  }

  if (res.status === 'Stuck') {
    const joined = (res.summary_lines ?? []).join('; ');
    const guided = joined ? matchKnownErrorGuide(joined, platform, t) : null;
    if (guided) {
      return {
        id,
        kind: 'error',
        tone: 'error',
        text: sanitizeResultText(guided.text),
        prompt,
        details: steps,
        meta,
        action: guided.action,
        autoDismissMs: null,
        createdAt: now,
      };
    }
    const text = hasReply
      ? replyClean
      : steps.length > 0
        ? sanitizeResultText(t('result.stuckSummary', { turns: res.turns }))
        : sanitizeResultText(outcome.text);
    return {
      id,
      kind: 'error',
      tone: 'error',
      text,
      prompt,
      details: steps,
      meta,
      action: steps.length === 0 && !hasReply ? outcome.action : null,
      autoDismissMs: null,
      createdAt: now,
    };
  }

  // Unexpected status
  const text = sanitizeResultText(outcome.text);
  const kind: DialogResultKind = outcome.tone === 'error' ? 'error' : 'reply';
  return {
    id,
    kind,
    tone: outcome.tone,
    text,
    prompt,
    details: steps,
    meta,
    action: outcome.action,
    autoDismissMs: computeResultAutoDismissMs(kind, text, outcome.action, true),
    createdAt: now,
  };
}

export function buildErrorDialogResult(
  raw: unknown,
  opts: { prompt?: string | null; platform?: string; t: TranslateFn; id?: string; now?: number },
): DialogResult {
  const guided = classifyErrorGuide(raw, opts.platform, opts.t);
  const text = sanitizeResultText(guided.text);
  return {
    id: nextResultId(opts.id),
    kind: 'error',
    tone: 'error',
    text,
    prompt: opts.prompt ? sanitizeResultText(opts.prompt) || null : null,
    details: [],
    action: guided.action,
    autoDismissMs: computeResultAutoDismissMs('error', text, guided.action, true),
    createdAt: opts.now ?? Date.now(),
  };
}

export function buildInfoDialogResult(
  text: string,
  kind: DialogResultKind,
  opts: { prompt?: string | null; id?: string; now?: number; autoDismissMs?: number | null } = {},
): DialogResult {
  const clean = sanitizeResultText(text);
  return {
    id: nextResultId(opts.id),
    kind,
    tone: 'info',
    text: clean,
    prompt: opts.prompt ? sanitizeResultText(opts.prompt) || null : null,
    details: [],
    action: null,
    autoDismissMs:
      opts.autoDismissMs !== undefined
        ? opts.autoDismissMs
        : computeResultAutoDismissMs(kind, clean, null, true),
    createdAt: opts.now ?? Date.now(),
  };
}

export function buildTranscriptDialogResult(
  ev: LiveTranscriptEvent,
  opts: { id?: string; now?: number } = {},
): DialogResult {
  const clean = sanitizeResultText(ev.text);
  const kind: DialogResultKind = ev.role === 'user' ? 'transcript' : 'reply';
  return {
    id: nextResultId(opts.id),
    kind,
    tone: 'info',
    text: clean,
    prompt: null,
    details: [],
    action: null,
    autoDismissMs: computeResultAutoDismissMs(kind, clean, null, ev.is_final),
    createdAt: opts.now ?? Date.now(),
  };
}

function matchOrderedListItem(trimmed: string): string | null {
  let i = 0;
  while (i < trimmed.length && i < 4) {
    const code = trimmed.charCodeAt(i);
    if (code >= 48 && code <= 57) i += 1;
    else break;
  }
  if (i === 0 || i + 1 >= trimmed.length) return null;
  if (trimmed[i] === '.' && trimmed[i + 1] === ' ') {
    return trimmed.slice(i + 2).trim();
  }
  return null;
}

function matchHeading(trimmed: string): string | null {
  if (!trimmed.startsWith('#')) return null;
  let hashes = 0;
  while (hashes < trimmed.length && hashes < 6 && trimmed[hashes] === '#') {
    hashes += 1;
  }
  if (hashes === 0 || hashes >= trimmed.length || trimmed[hashes] !== ' ') return null;
  const text = trimmed.slice(hashes + 1).trim();
  return text || null;
}

function matchUnorderedListItem(trimmed: string): string | null {
  if (trimmed.startsWith('- ') || trimmed.startsWith('* ') || trimmed.startsWith('• ')) {
    return trimmed.slice(2).trim();
  }
  return null;
}

/**
 * Parses sanitized assistant output into simple, safe structural blocks (heading, list, paragraph)
 * in linear time without HTML or regex backtracking.
 */
export function parseResultBlocks(raw: string): ResultBlock[] {
  const clean = sanitizeResultText(raw);
  if (!clean) return [];
  let clipEnd = Math.min(clean.length, MAX_PARSED_CHARS);
  if (clipEnd < clean.length && clipEnd > 0) {
    const code = clean.charCodeAt(clipEnd - 1);
    if (code >= 0xd800 && code <= 0xdbff) {
      clipEnd -= 1;
    }
  }
  const clipped = clean.slice(0, clipEnd);
  const lines = clipped.split('\n');
  const blocks: ResultBlock[] = [];
  let paraLines: string[] = [];
  let listOrdered: boolean | null = null;
  let listItems: string[] = [];

  const flushParagraph = () => {
    if (paraLines.length > 0 && blocks.length < MAX_PARSED_BLOCKS) {
      blocks.push({ kind: 'paragraph', text: paraLines.join('\n') });
    }
    paraLines = [];
  };

  const flushList = () => {
    if (listItems.length > 0 && listOrdered !== null && blocks.length < MAX_PARSED_BLOCKS) {
      blocks.push({ kind: 'list', ordered: listOrdered, items: listItems });
    }
    listOrdered = null;
    listItems = [];
  };

  for (const line of lines) {
    if (blocks.length >= MAX_PARSED_BLOCKS) break;
    const trimmed = line.trim();
    if (!trimmed) {
      flushParagraph();
      flushList();
      continue;
    }
    const heading = matchHeading(trimmed);
    if (heading !== null) {
      flushParagraph();
      flushList();
      blocks.push({ kind: 'heading', text: heading });
      continue;
    }
    const unordered = matchUnorderedListItem(trimmed);
    if (unordered !== null) {
      flushParagraph();
      if (listOrdered !== false) {
        flushList();
        listOrdered = false;
      }
      if (unordered) listItems.push(unordered);
      continue;
    }
    const ordered = matchOrderedListItem(trimmed);
    if (ordered !== null) {
      flushParagraph();
      if (listOrdered !== true) {
        flushList();
        listOrdered = true;
      }
      if (ordered) listItems.push(ordered);
      continue;
    }
    flushList();
    paraLines.push(trimmed);
  }
  flushParagraph();
  flushList();
  return blocks;
}

/**
 * Parses inline `**bold**` and `` `code` `` spans in a single linear pass with zero HTML injection.
 */
export function parseInlineSegments(text: string): InlineSegment[] {
  if (!text) return [];
  const segments: InlineSegment[] = [];
  let buf = '';
  let i = 0;

  const flushText = () => {
    if (buf) {
      segments.push({ kind: 'text', value: buf });
      buf = '';
    }
  };

  while (i < text.length) {
    if (text[i] === '`') {
      const end = text.indexOf('`', i + 1);
      if (end > i + 1) {
        flushText();
        segments.push({ kind: 'code', value: text.slice(i + 1, end) });
        i = end + 1;
        continue;
      }
    }
    if (text[i] === '*' && text[i + 1] === '*') {
      const end = text.indexOf('**', i + 2);
      if (end > i + 2) {
        flushText();
        segments.push({ kind: 'strong', value: text.slice(i + 2, end) });
        i = end + 2;
        continue;
      }
    }
    buf += text[i];
    i += 1;
  }
  flushText();
  return segments;
}
