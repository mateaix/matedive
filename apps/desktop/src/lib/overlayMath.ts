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
  | 'label'
  | 'card'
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
  text: string | null;
  color: string;
  keep: boolean;
  progress: number;
}

export interface ConfirmSnapshot {
  confirm_id: string;
  summary: string;
  countdown_s: number;
  remaining_s: number;
  hovered: boolean;
  settled: boolean;
}

export interface OverlaySnapshot {
  visible: boolean;
  buddy: BuddySnapshot;
  annotations: AnnotationItem[];
  confirm: ConfirmSnapshot | null;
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

export function isTauriHost(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}
