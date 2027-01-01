export type BuddyVisualState =
  | 'idle'
  | 'listening'
  | 'thinking'
  | 'working'
  | 'waiting-for-user'
  | 'holding'
  | 'error'
  | 'done';

export interface Point {
  x: number;
  y: number;
}

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface CometDot {
  pos: Point;
  diameter: number;
  opacity: number;
}

export interface ClickRipple {
  pos: Point;
  progress: number;
  radius: number;
  opacity: number;
}

export interface ScrollCue {
  pos: Point;
  dx: number;
  dy: number;
  progress: number;
  opacity: number;
}

export interface SpeechBubble {
  text: string;
  remaining_s: number;
  total_s: number;
}

export interface BuddySnapshot {
  pos: Point;
  tilt_deg: number;
  scale: number;
  state: BuddyVisualState;
  trail: CometDot[];
  ripple: ClickRipple | null;
  scroll_cue?: ScrollCue | null;
  mic_level: number;
  shake_x: number;
  breath_phase: number;
  bubble: SpeechBubble | null;
  active_anim: boolean;
}

export type DrawShape =
  | 'box'
  | 'highlight'
  | 'circle'
  | 'ellipse'
  | 'line'
  | 'arrow'
  | 'step'
  | 'label'
  | 'card'
  | 'answer'
  | 'text'
  | 'clear'
  | 'erase';

export interface AnnotationItem {
  id: string;
  shape: DrawShape;
  rect: Rect | null;
  from: Point | null;
  to: Point | null;
  element: number | null;
  step_number?: number | null;
  text: string | null;
  color: string;
  keep: boolean;
  progress: number;
  opacity?: number;
}

export interface ConfirmSnapshot {
  confirm_id: string;
  summary: string;
  countdown_s: number;
  remaining_s: number;
  hovered: boolean;
  settled: boolean;
}

export interface ChordToastSnapshot {
  label: string;
  remaining_s: number;
  total_s: number;
  opacity: number;
}

export interface SubtitleSnapshot {
  text: string;
  done: boolean;
  remaining_s: number;
  total_s: number;
  opacity: number;
}

export interface SafeAreaInsets {
  top: number;
  right: number;
  bottom: number;
  left: number;
}

export interface OverlaySnapshot {
  visible: boolean;
  spatial_active?: boolean;
  buddy: BuddySnapshot;
  annotations: AnnotationItem[];
  confirm: ConfirmSnapshot | null;
  chord_toast?: ChordToastSnapshot | null;
  subtitle?: SubtitleSnapshot | null;
  safe_insets?: SafeAreaInsets | null;
  user_ink_mode?: boolean;
}

export function cubicEaseOut(t: number): number {
  if (!Number.isFinite(t)) return 0;
  const u = Math.max(0, Math.min(1, t));
  return 1 - (1 - u) ** 3;
}

export function upwardArcControl(from: Point, to: Point, maxLift = 80): Point {
  if (
    !Number.isFinite(from.x) ||
    !Number.isFinite(from.y) ||
    !Number.isFinite(to.x) ||
    !Number.isFinite(to.y)
  ) {
    return { x: 0, y: 0 };
  }
  const dx = to.x - from.x;
  const dy = to.y - from.y;
  const d = Math.hypot(dx, dy);
  const lift = Math.min(d * 0.2, maxLift);
  const midX = (from.x + to.x) / 2;
  const midY = (from.y + to.y) / 2;
  let nx = d > 1e-3 ? -dy / d : 0;
  let ny = d > 1e-3 ? dx / d : -1;
  if (ny > 0) {
    nx = -nx;
    ny = -ny;
  }
  return { x: midX + nx * lift, y: midY + ny * lift };
}

export function stateColor(state: BuddyVisualState): string {
  switch (state) {
    case 'listening':
      return '#22c55e';
    case 'thinking':
      return '#a855f7';
    case 'working':
      return '#38bdf8';
    case 'waiting-for-user':
      return '#f59e0b';
    case 'holding':
      return '#fb923c';
    case 'error':
      return '#ef4444';
    case 'done':
      return '#10b981';
    case 'idle':
    default:
      return '#0ea5e9';
  }
}

export const PILL_RESULT_MIN_HEIGHT = 136;
export const PILL_RESULT_DEFAULT_HEIGHT = 220;
export const PILL_RESULT_MAX_HEIGHT = 380;
export const PILL_ALERT_MIN_HEIGHT = 136;
export const PILL_ALERT_DEFAULT_HEIGHT = 232;
export const PILL_ALERT_MAX_HEIGHT = 320;

export type HudLayoutMode =
  | 'pill'
  | 'pill-result'
  | 'pill-alert'
  | 'permission-dock'
  | 'drawer';

export function computeHudLayoutMode(
  expanded: boolean,
  hasPendingApproval: boolean,
  permissionDock = false,
  hasFloatingResult = false,
): HudLayoutMode {
  if (permissionDock && !hasPendingApproval) return 'permission-dock';
  if (expanded) return 'drawer';
  if (hasPendingApproval) return 'pill-alert';
  if (hasFloatingResult) return 'pill-result';
  return 'pill';
}

export function clampPillResultHeight(rawHeight: number): number {
  if (!Number.isFinite(rawHeight)) return PILL_RESULT_DEFAULT_HEIGHT;
  const quantized = Math.ceil(rawHeight / 4) * 4;
  return Math.max(PILL_RESULT_MIN_HEIGHT, Math.min(PILL_RESULT_MAX_HEIGHT, quantized));
}

export function clampPillAlertHeight(rawHeight: number): number {
  if (!Number.isFinite(rawHeight)) return PILL_ALERT_DEFAULT_HEIGHT;
  const quantized = Math.ceil(rawHeight / 4) * 4;
  return Math.max(PILL_ALERT_MIN_HEIGHT, Math.min(PILL_ALERT_MAX_HEIGHT, quantized));
}

export function clampOverlayPill(
  anchorX: number,
  anchorY: number,
  pillW: number,
  pillH: number,
  viewportW: number,
  viewportH: number,
  offsetX = 26,
  offsetY = 26,
): Point {
  const margin = 12;
  const safeW = Number.isFinite(viewportW) && viewportW > 0 ? viewportW : 1280;
  const safeH = Number.isFinite(viewportH) && viewportH > 0 ? viewportH : 800;
  const safePW = Number.isFinite(pillW) && pillW >= 0 ? pillW : 0;
  const safePH = Number.isFinite(pillH) && pillH >= 0 ? pillH : 0;
  const safeAX = Number.isFinite(anchorX) ? anchorX : margin;
  const safeAY = Number.isFinite(anchorY) ? anchorY : margin;
  const safeOX = Number.isFinite(offsetX) ? offsetX : 0;
  const safeOY = Number.isFinite(offsetY) ? offsetY : 0;
  const maxX = Math.max(margin, safeW - safePW - margin);
  const maxY = Math.max(margin, safeH - safePH - margin);
  return {
    x: Math.max(margin, Math.min(maxX, safeAX + safeOX)),
    y: Math.max(margin, Math.min(maxY, safeAY + safeOY)),
  };
}

export function stepPopTransform(
  progress: number,
  reducedMotion: boolean,
): { scale: number; translateY: number; opacity: number } {
  if (reducedMotion) {
    return { scale: 1, translateY: 0, opacity: 1 };
  }
  const k = cubicEaseOut(progress);
  return {
    scale: 0.72 + 0.28 * k,
    translateY: 6 * (1 - k),
    opacity: k,
  };
}

export const BOTTOM_DOCK_SAFE_CLEARANCE_PX = 104;
export const COMPACT_BOTTOM_CLEARANCE_PX = 28;
const STOP_PILL_W = 116;
const STOP_PILL_H = 34;
const CHORD_TOAST_H = 34;
const SUBTITLE_MAX_H = 58;
const STACK_GAP_PX = 10;
const STOP_TO_SUBTITLE_GAP_PX = 12;

export interface ScreenMetrics {
  height?: number;
  availHeight?: number;
  availTop?: number;
}

export function measureBottomDockInset(screenMetrics?: ScreenMetrics): number {
  if (!screenMetrics) return 0;
  const { height, availHeight, availTop } = screenMetrics;
  if (
    typeof height !== 'number' ||
    typeof availHeight !== 'number' ||
    typeof availTop !== 'number' ||
    !Number.isFinite(height) ||
    !Number.isFinite(availHeight) ||
    !Number.isFinite(availTop) ||
    height <= 0 ||
    availHeight <= 0 ||
    availTop < 0
  ) {
    return 0;
  }
  const bottomInset = height - (availTop + availHeight);
  if (!Number.isFinite(bottomInset) || bottomInset <= 0) {
    return 0;
  }
  return Math.min(bottomInset, height * 0.25);
}

function effectiveBottomClearance(
  viewportH: number,
  bottomDockInset = 0,
  nativeInset = false,
): number {
  const safeH = Number.isFinite(viewportH) && viewportH > 0 ? viewportH : 800;
  const inset =
    Number.isFinite(bottomDockInset) && bottomDockInset > 0
      ? Math.min(bottomDockInset, safeH * 0.25)
      : 0;
  if (nativeInset) {
    return inset > 0 ? Math.ceil(inset + 16) : COMPACT_BOTTOM_CLEARANCE_PX;
  }
  const base = safeH >= 480 ? BOTTOM_DOCK_SAFE_CLEARANCE_PX : COMPACT_BOTTOM_CLEARANCE_PX;
  return Math.max(base, inset > 0 ? Math.ceil(inset + 16) : 0);
}

export function computeStopPillPosition(
  viewportW: number,
  viewportH: number,
  bottomDockInset = 0,
  nativeInset = false,
): Point {
  const safeW = Number.isFinite(viewportW) && viewportW > 0 ? viewportW : 1280;
  const safeH = Number.isFinite(viewportH) && viewportH > 0 ? viewportH : 800;
  const clearance = effectiveBottomClearance(safeH, bottomDockInset, nativeInset);
  const desiredY = safeH - clearance - STOP_PILL_H;
  return clampOverlayPill(
    safeW / 2 - STOP_PILL_W / 2,
    desiredY,
    STOP_PILL_W,
    STOP_PILL_H,
    safeW,
    safeH,
    0,
    0,
  );
}

export function computeSubtitleBottomOffset(
  viewportH: number,
  showStopPill: boolean,
  bottomDockInset = 0,
  nativeInset = false,
): number {
  const safeH = Number.isFinite(viewportH) && viewportH > 0 ? viewportH : 800;
  const clearance = effectiveBottomClearance(safeH, bottomDockInset, nativeInset);
  const rawBottom = showStopPill
    ? clearance + STOP_PILL_H + STOP_TO_SUBTITLE_GAP_PX
    : clearance;
  return Math.max(12, Math.min(rawBottom, Math.max(12, safeH - 72)));
}

export function computeChordToastPosition(
  viewportW: number,
  viewportH: number,
  subtitleVisible = false,
  showStopPill = true,
  bottomDockInset = 0,
  nativeInset = false,
): Point {
  const safeW = Number.isFinite(viewportW) && viewportW > 0 ? viewportW : 1280;
  const safeH = Number.isFinite(viewportH) && viewportH > 0 ? viewportH : 800;
  let desiredY: number;
  if (subtitleVisible) {
    const subBottom = computeSubtitleBottomOffset(
      safeH,
      showStopPill,
      bottomDockInset,
      nativeInset,
    );
    desiredY = safeH - subBottom - SUBTITLE_MAX_H - STACK_GAP_PX - CHORD_TOAST_H;
  } else if (showStopPill) {
    const stopY = computeStopPillPosition(safeW, safeH, bottomDockInset, nativeInset).y;
    desiredY = stopY - (CHORD_TOAST_H + STACK_GAP_PX);
  } else {
    desiredY =
      safeH - effectiveBottomClearance(safeH, bottomDockInset, nativeInset) - CHORD_TOAST_H;
  }
  return {
    x: safeW / 2,
    y: Math.max(12, desiredY),
  };
}

export interface SafeOverlayStackLayout {
  safeLeft: number;
  safeRight: number;
  safeTop: number;
  usableW: number;
  centerX: number;
  stopPos: Point;
  subtitleBottom: number;
  subtitleMaxWidth: number;
  showChordToast: boolean;
  chordPos: Point;
}

/**
 * Single bottom-up layout pass for Stop pill, Subtitle platter, and Chord toast so
 * asymmetric side Docks center cleanly and narrow/short viewports never clip or collide.
 */
export function computeSafeOverlayStack(
  viewportW: number,
  viewportH: number,
  nativeInsets: SafeAreaInsets | null,
  fallbackBottomInset: number,
  showStopPill: boolean,
  subtitleVisible: boolean,
  chordVisible: boolean,
): SafeOverlayStackLayout {
  const safeW = Number.isFinite(viewportW) && viewportW > 0 ? viewportW : 1280;
  const safeH = Number.isFinite(viewportH) && viewportH > 0 ? viewportH : 800;
  const hasNative = nativeInsets != null;
  const bottomInset = hasNative ? nativeInsets.bottom : fallbackBottomInset;
  const safeLeft = hasNative ? Math.max(12, Math.ceil(nativeInsets.left + 12)) : 12;
  const safeRight = hasNative ? Math.max(12, Math.ceil(nativeInsets.right + 12)) : 12;
  const safeTop = hasNative ? Math.max(12, Math.ceil(nativeInsets.top + 8)) : 12;
  const usableW = Math.max(0, safeW - safeLeft - safeRight);
  const centerX = safeLeft + usableW / 2;
  const bottomClearance = effectiveBottomClearance(safeH, bottomInset, hasNative);

  let cursorBottom = bottomClearance;
  const stopW = Math.min(STOP_PILL_W, Math.max(0, usableW));
  let stopY = safeH - bottomClearance - STOP_PILL_H;
  if (showStopPill) {
    stopY = Math.max(safeTop, safeH - cursorBottom - STOP_PILL_H);
    cursorBottom = safeH - stopY + STOP_TO_SUBTITLE_GAP_PX;
  }
  const stopX =
    stopW >= STOP_PILL_W
      ? Math.max(safeLeft, Math.min(safeW - safeRight - STOP_PILL_W, centerX - STOP_PILL_W / 2))
      : Math.max(0, (safeW - stopW) / 2);

  let subtitleBottom = cursorBottom;
  if (subtitleVisible) {
    const maxSubBottom = Math.max(bottomClearance, safeH - safeTop - SUBTITLE_MAX_H);
    subtitleBottom = Math.min(cursorBottom, maxSubBottom);
    cursorBottom = subtitleBottom + SUBTITLE_MAX_H + STACK_GAP_PX;
  }

  const availableAbove = safeH - cursorBottom - safeTop;
  const showChordToast = chordVisible && availableAbove >= CHORD_TOAST_H;
  const chordY = Math.max(safeTop, safeH - cursorBottom - CHORD_TOAST_H);

  return {
    safeLeft,
    safeRight,
    safeTop,
    usableW,
    centerX,
    stopPos: { x: stopX, y: stopY },
    subtitleBottom,
    subtitleMaxWidth: Math.min(680, Math.max(0, usableW - 8)),
    showChordToast,
    chordPos: { x: centerX, y: chordY },
  };
}

export function smoothCatmullRom(points: Point[], subdivisions = 6): Point[] {
  const clean = points.filter((p) => Number.isFinite(p.x) && Number.isFinite(p.y));
  if (clean.length <= 2 || !Number.isFinite(subdivisions) || subdivisions <= 0) {
    return clean.slice(0, 512);
  }
  const subs = Math.max(1, Math.min(24, Math.floor(subdivisions)));
  const maxPoints = 512;
  const n = clean.length;
  const maxPerSeg = Math.max(1, Math.floor((maxPoints - 1) / Math.max(1, n - 1)));
  const stepCount = Math.min(subs, maxPerSeg);
  const distAlpha = (a: Point, b: Point) => Math.max(1e-4, Math.sqrt(Math.hypot(b.x - a.x, b.y - a.y)));
  const lerpPt = (a: Point, b: Point, t: number): Point => ({
    x: a.x + (b.x - a.x) * t,
    y: a.y + (b.y - a.y) * t,
  });
  const out: Point[] = [];
  for (let i = 0; i < n - 1; i += 1) {
    const p0 =
      i === 0 ? { x: clean[0].x * 2 - clean[1].x, y: clean[0].y * 2 - clean[1].y } : clean[i - 1];
    const p1 = clean[i];
    const p2 = clean[i + 1];
    const p3 =
      i + 2 >= n
        ? { x: clean[n - 1].x * 2 - clean[n - 2].x, y: clean[n - 1].y * 2 - clean[n - 2].y }
        : clean[i + 2];
    const t0 = 0;
    const t1 = t0 + distAlpha(p0, p1);
    const t2 = t1 + distAlpha(p1, p2);
    const t3 = t2 + distAlpha(p2, p3);
    for (let s = 0; s < stepCount && out.length < maxPoints - 1; s += 1) {
      const t = t1 + (t2 - t1) * (s / stepCount);
      const a1 = lerpPt(p0, p1, (t - t0) / (t1 - t0));
      const a2 = lerpPt(p1, p2, (t - t1) / (t2 - t1));
      const a3 = lerpPt(p2, p3, (t - t2) / (t3 - t2));
      const b1 = lerpPt(a1, a2, (t - t0) / (t2 - t0));
      const b2 = lerpPt(a2, a3, (t - t1) / (t3 - t1));
      out.push(lerpPt(b1, b2, (t - t1) / (t2 - t1)));
    }
    if (out.length >= maxPoints - 1) break;
  }
  out.push(clean[clean.length - 1]);
  return out;
}

export function shouldDrawBuddyCursor(snap: OverlaySnapshot): boolean {
  if (!snap.visible) return false;
  const hasConfirm = snap.confirm != null;
  if (snap.spatial_active !== true && !hasConfirm) return false;
  const b = snap.buddy;
  return (
    b.state !== 'idle' ||
    b.active_anim ||
    b.bubble != null ||
    b.trail.length > 0 ||
    b.ripple != null ||
    hasConfirm
  );
}

export function isTauriHost(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

/**
 * Estimates rendered width (px) for a compact `11px` overlay label chip with CJK weighting
 * (non-ASCII weighted `12px`, ASCII `7.5px`, plus `44px` badge/close padding), clamped to `[64, maxW]`.
 */
export function estimateAnnotationChipWidth(text: string, maxW = 260): number {
  const safeMax = Number.isFinite(maxW) && maxW >= 64 ? maxW : 260;
  let w = 44;
  for (const ch of text) {
    w += ch.codePointAt(0)! > 0x7f ? 12 : 7.5;
  }
  return Math.max(64, Math.min(safeMax, Math.ceil(w)));
}

/**
 * Anchors an annotation's label chip outside the target geometry:
 * - For `arrow`/`line` with `from` and `to`, places the chip behind the arrow tail (`from`)
 *   so it never overlaps the arrowhead target or adjacent boxes.
 * - For other shapes (`box`/`highlight`/`circle`/`ellipse`), places it above top-left.
 */
export function computeAnnotationChipPosition(
  ann: Pick<AnnotationItem, 'shape' | 'rect' | 'from' | 'to'>,
  viewportW: number,
  viewportH: number,
  chipW = 260,
  chipH = 22,
): Point {
  const safeW = Number.isFinite(viewportW) && viewportW > 0 ? viewportW : 1280;
  const safeH = Number.isFinite(viewportH) && viewportH > 0 ? viewportH : 800;
  if (
    (ann.shape === 'arrow' || ann.shape === 'line') &&
    ann.from &&
    ann.to &&
    Number.isFinite(ann.from.x) &&
    Number.isFinite(ann.from.y) &&
    Number.isFinite(ann.to.x) &&
    Number.isFinite(ann.to.y)
  ) {
    const dx = ann.from.x - ann.to.x;
    const dy = ann.from.y - ann.to.y;
    const len = Math.hypot(dx, dy);
    const ux = len > 1e-3 ? dx / len : 1;
    const uy = len > 1e-3 ? dy / len : 0;
    const tailX = ann.from.x + ux * 12;
    const tailY = ann.from.y + uy * 12;
    const desiredX = ux < -0.15 ? tailX - chipW : tailX;
    const desiredY = tailY - chipH / 2;
    return {
      x: Math.max(8, Math.min(Math.max(8, safeW - chipW - 8), desiredX)),
      y: Math.max(8, Math.min(Math.max(8, safeH - chipH - 8), desiredY)),
    };
  }
  const rx = ann.rect?.x ?? 0;
  const ry = ann.rect?.y ?? 0;
  return clampOverlayPill(rx, ry - 26, chipW, chipH, safeW, safeH, 0, 0);
}

export interface ScrollCueVisual {
  angle: number;
  start: Point;
  end: Point;
  chevrons: Array<{ pos: Point; opacity: number }>;
  ringRadius: number;
  ringOpacity: number;
}

/**
 * Computes pure geometry for a directional scroll cue centered at `cue.pos`
 * so the streak, staggered chevrons, and anchor ring stay finite and crisp.
 */
export function computeScrollCueVisual(cue: ScrollCue): ScrollCueVisual | null {
  if (
    !Number.isFinite(cue.pos.x) ||
    !Number.isFinite(cue.pos.y) ||
    !Number.isFinite(cue.dx) ||
    !Number.isFinite(cue.dy)
  ) {
    return null;
  }
  const mag = Math.hypot(cue.dx, cue.dy);
  if (mag <= 1e-6) return null;
  const ux = cue.dx / mag;
  const uy = cue.dy / mag;
  const p = Number.isFinite(cue.progress) ? Math.max(0, Math.min(1, cue.progress)) : 0;
  const alpha = Number.isFinite(cue.opacity) ? Math.max(0, Math.min(1, cue.opacity)) : 1;
  const eased = cubicEaseOut(p);
  const travel = -14 + 34 * eased;
  const halfLen = 28;
  const start = {
    x: cue.pos.x + ux * (travel - halfLen),
    y: cue.pos.y + uy * (travel - halfLen),
  };
  const end = {
    x: cue.pos.x + ux * (travel + halfLen),
    y: cue.pos.y + uy * (travel + halfLen),
  };
  const chevrons = [0, -14].map((offset, idx) => {
    const shift = travel + halfLen + offset;
    return {
      pos: {
        x: cue.pos.x + ux * shift,
        y: cue.pos.y + uy * shift,
      },
      opacity: alpha * (idx === 0 ? 1 : 0.72),
    };
  });
  return {
    angle: Math.atan2(uy, ux),
    start,
    end,
    chevrons,
    ringRadius: 10 + 18 * eased,
    ringOpacity: alpha * 0.6,
  };
}
