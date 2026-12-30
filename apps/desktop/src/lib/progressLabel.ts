import type { TranslateFn } from './types';

const ACTION_PATTERNS: ReadonlyArray<[RegExp, string]> = [
  [/^(?:click|double|el_press|el_focus|move|point)(?:\(|$)/i, 'progress.clicking'],
  [/^(?:type|el_type)(?:\(|$)/i, 'progress.typing'],
  [/^(?:press|hold|release)(?:\(|$)/i, 'progress.pressingKey'],
  [/^scroll(?:\(|$)/i, 'progress.scrolling'],
  [/^drag(?:\(|$)/i, 'progress.dragging'],
  [/^open(?:\(|$)/i, 'progress.opening'],
  [/^wait(?:\(|$)/i, 'progress.waiting'],
  [/^(?:inspect|copy)(?:\(|$)/i, 'progress.inspecting'],
];

/**
 * Maps raw runtime command summaries (e.g. `click(120,340,Left,x1)`) into
 * localized, user-friendly action verbs. Unrecognized human-readable strings
 * are returned untouched.
 */
export function formatProgressAction(summary: string, t: TranslateFn): string {
  const trimmed = summary.trim();
  if (!trimmed) return '';
  for (const [pattern, key] of ACTION_PATTERNS) {
    if (pattern.test(trimmed)) {
      return t(key);
    }
  }
  return trimmed;
}
