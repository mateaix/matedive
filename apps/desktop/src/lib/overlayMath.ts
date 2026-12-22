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

export interface OverlaySnapshot {
  visible: boolean;
  spatial_active?: boolean;
  buddy: BuddySnapshot;
  annotations: AnnotationItem[];
  confirm: ConfirmSnapshot | null;
  chord_toast?: ChordToastSnapshot | null;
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

export type HudLayoutMode = 'pill' | 'pill-alert' | 'permission-dock' | 'drawer';

export function computeHudLayoutMode(
  expanded: boolean,
  hasPendingApproval: boolean,
  permissionDock = false,
): HudLayoutMode {
  if (permissionDock && !hasPendingApproval) return 'permission-dock';
  if (expanded) return 'drawer';
  return hasPendingApproval ? 'pill-alert' : 'pill';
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

export function computeChordToastPosition(viewportW: number, viewportH: number): Point {
  const safeW = Number.isFinite(viewportW) && viewportW > 0 ? viewportW : 1280;
  const safeH = Number.isFinite(viewportH) && viewportH > 0 ? viewportH : 800;
  const stopY = clampOverlayPill(safeW / 2 - 58, safeH - 62, 116, 34, safeW, safeH, 0, 0).y;
  const desiredY = Math.min(safeH - 110, stopY - 44);
  return {
    x: safeW / 2,
    y: Math.max(12, desiredY),
  };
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
