import { useCallback, useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { Check, OctagonX, PenTool, Square, Trash2, X } from 'lucide-react';
import { useI18n } from '../i18n';
import { DIVE_MARK_PATH } from '../lib/brandGeometry';
import {
  clampOverlayPill,
  computeAnnotationChipPosition,
  computeSafeOverlayStack,
  computeScrollCueVisual,
  cubicEaseOut,
  estimateAnnotationChipWidth,
  isTauriHost,
  measureBottomDockInset,
  shouldDrawBuddyCursor,
  smoothCatmullRom,
  stateColor,
  stepPopTransform,
  upwardArcControl,
  type AnnotationItem,
  type OverlaySnapshot,
  type ScreenMetrics,
} from '../lib/overlayMath';

const DIVE_MARK_PATH_2D = typeof Path2D !== 'undefined' ? new Path2D(DIVE_MARK_PATH) : null;

const INITIAL_SNAPSHOT: OverlaySnapshot = {
  visible: true,
  spatial_active: false,
  buddy: {
    pos: { x: 640, y: 96 },
    tilt_deg: 0,
    scale: 1,
    state: 'idle',
    trail: [],
    ripple: null,
    scroll_cue: null,
    mic_level: 0,
    shake_x: 0,
    breath_phase: 0,
    bubble: null,
    active_anim: false,
  },
  annotations: [],
  confirm: null,
  chord_toast: null,
  subtitle: null,
  user_ink_mode: false,
};

const MAX_USER_STROKES = 16;
const MAX_POINTS_PER_STROKE = 256;
const USER_INK_COLOR = '#ff5c38';

interface LocalInkStroke {
  points: Array<{ x: number; y: number }>;
  color?: string;
}

function drawInkStrokes(
  ctx: CanvasRenderingContext2D,
  strokes: LocalInkStroke[],
  draft: LocalInkStroke | null,
  alpha: number,
) {
  const all = draft ? [...strokes, draft] : strokes;
  if (all.length === 0) return;
  ctx.save();
  ctx.globalAlpha = alpha;
  ctx.lineCap = 'round';
  ctx.lineJoin = 'round';
  for (const s of all) {
    if (s.points.length === 0) continue;
    const pts = s.points.length >= 3 ? smoothCatmullRom(s.points, 3) : s.points;
    if (pts.length === 1) {
      ctx.fillStyle = 'rgba(7, 23, 38, 0.55)';
      ctx.beginPath();
      ctx.arc(pts[0].x, pts[0].y, 6, 0, Math.PI * 2);
      ctx.fill();
      ctx.fillStyle = s.color ?? USER_INK_COLOR;
      ctx.beginPath();
      ctx.arc(pts[0].x, pts[0].y, 4, 0, Math.PI * 2);
      ctx.fill();
      continue;
    }
    const build = () => {
      ctx.beginPath();
      ctx.moveTo(pts[0].x, pts[0].y);
      for (let i = 1; i < pts.length; i += 1) ctx.lineTo(pts[i].x, pts[i].y);
    };
    ctx.strokeStyle = 'rgba(7, 23, 38, 0.55)';
    ctx.lineWidth = 7;
    build();
    ctx.stroke();
    ctx.strokeStyle = s.color ?? USER_INK_COLOR;
    ctx.lineWidth = 3.5;
    build();
    ctx.stroke();
  }
  ctx.restore();
}

function drawDiveCursor(
  ctx: CanvasRenderingContext2D,
  snap: OverlaySnapshot['buddy'],
  timeSec: number,
  reducedMotion: boolean,
) {
  const color = stateColor(snap.state);

  if (!reducedMotion) {
    if (snap.trail.length >= 2) {
      const curve =
        snap.trail.length >= 3
          ? smoothCatmullRom(
              snap.trail.map((d) => d.pos),
              4,
            )
          : snap.trail.map((d) => d.pos);
      if (curve.length >= 2) {
        const head = curve[0];
        const tail = curve[curve.length - 1];
        const buildPath = () => {
          ctx.beginPath();
          ctx.moveTo(head.x, head.y);
          for (let i = 1; i < curve.length; i += 1) {
            ctx.lineTo(curve[i].x, curve[i].y);
          }
        };
        // Two-pass high-contrast ribbon so live pointer trails stay legible on light & dark apps.
        ctx.save();
        ctx.strokeStyle = 'rgba(7, 23, 38, 0.44)';
        ctx.lineWidth = 5.6;
        ctx.lineCap = 'round';
        ctx.lineJoin = 'round';
        buildPath();
        ctx.stroke();

        if (Math.hypot(tail.x - head.x, tail.y - head.y) > 0.5) {
          const grad = ctx.createLinearGradient(head.x, head.y, tail.x, tail.y);
          grad.addColorStop(0, snap.state === 'working' ? '#43f4ed' : color);
          grad.addColorStop(1, color);
          ctx.strokeStyle = grad;
        } else {
          ctx.strokeStyle = snap.state === 'working' ? '#43f4ed' : color;
        }
        ctx.globalAlpha = 0.86;
        ctx.lineWidth = 2.8;
        buildPath();
        ctx.stroke();
        ctx.restore();
      }
    }
    for (const dot of snap.trail) {
      ctx.save();
      ctx.globalAlpha = Math.max(0, Math.min(1, dot.opacity));
      ctx.strokeStyle = 'rgba(7, 23, 38, 0.5)';
      ctx.lineWidth = 1.4;
      ctx.fillStyle = color;
      ctx.beginPath();
      ctx.arc(dot.pos.x, dot.pos.y, dot.diameter / 2, 0, Math.PI * 2);
      ctx.fill();
      ctx.stroke();
      ctx.restore();
    }

    if (snap.ripple) {
      ctx.save();
      ctx.globalAlpha = snap.ripple.opacity;
      ctx.strokeStyle = 'rgba(7, 23, 38, 0.35)';
      ctx.lineWidth = 4.2;
      ctx.beginPath();
      ctx.arc(snap.ripple.pos.x, snap.ripple.pos.y, snap.ripple.radius, 0, Math.PI * 2);
      ctx.stroke();
      ctx.strokeStyle = color;
      ctx.lineWidth = 2.2;
      ctx.beginPath();
      ctx.arc(snap.ripple.pos.x, snap.ripple.pos.y, snap.ripple.radius, 0, Math.PI * 2);
      ctx.stroke();
      ctx.restore();
    }

    if (snap.scroll_cue) {
      const cueVis = computeScrollCueVisual(snap.scroll_cue);
      if (cueVis) {
        const cueAlpha = Math.max(0, Math.min(1, snap.scroll_cue.opacity));
        // Expanding anchor ring at the scroll origin.
        ctx.save();
        ctx.globalAlpha = cueVis.ringOpacity;
        ctx.strokeStyle = 'rgba(7, 23, 38, 0.38)';
        ctx.lineWidth = 4;
        ctx.beginPath();
        ctx.arc(snap.scroll_cue.pos.x, snap.scroll_cue.pos.y, cueVis.ringRadius, 0, Math.PI * 2);
        ctx.stroke();
        ctx.strokeStyle = color;
        ctx.lineWidth = 2;
        ctx.beginPath();
        ctx.arc(snap.scroll_cue.pos.x, snap.scroll_cue.pos.y, cueVis.ringRadius, 0, Math.PI * 2);
        ctx.stroke();
        ctx.restore();

        // Sliding directional motion streak with dark contrast casing.
        ctx.save();
        ctx.globalAlpha = cueAlpha;
        ctx.lineCap = 'round';
        ctx.strokeStyle = 'rgba(7, 23, 38, 0.52)';
        ctx.lineWidth = 6.2;
        ctx.beginPath();
        ctx.moveTo(cueVis.start.x, cueVis.start.y);
        ctx.lineTo(cueVis.end.x, cueVis.end.y);
        ctx.stroke();

        const streakGrad = ctx.createLinearGradient(
          cueVis.start.x,
          cueVis.start.y,
          cueVis.end.x,
          cueVis.end.y,
        );
        streakGrad.addColorStop(0, '#3182ff');
        streakGrad.addColorStop(1, '#43f4ed');
        ctx.strokeStyle = streakGrad;
        ctx.lineWidth = 3.0;
        ctx.beginPath();
        ctx.moveTo(cueVis.start.x, cueVis.start.y);
        ctx.lineTo(cueVis.end.x, cueVis.end.y);
        ctx.stroke();
        ctx.restore();

        // Two staggered chevrons along the scroll axis.
        for (const ch of cueVis.chevrons) {
          ctx.save();
          ctx.translate(ch.pos.x, ch.pos.y);
          ctx.rotate(cueVis.angle);
          ctx.globalAlpha = ch.opacity;
          ctx.lineCap = 'round';
          ctx.lineJoin = 'round';
          ctx.beginPath();
          ctx.moveTo(-6, -6);
          ctx.lineTo(2, 0);
          ctx.lineTo(-6, 6);
          ctx.strokeStyle = 'rgba(7, 23, 38, 0.58)';
          ctx.lineWidth = 5.0;
          ctx.stroke();
          ctx.strokeStyle = '#43f4ed';
          ctx.lineWidth = 2.4;
          ctx.stroke();
          ctx.restore();
        }
      }
    }

    if (snap.state === 'listening') {
      const pulse = 0.5 + 0.5 * Math.sin(timeSec * 6);
      for (let i = 0; i < 2; i++) {
        const r = 18 + i * 10 + pulse * 6 + snap.mic_level * 14;
        ctx.save();
        ctx.globalAlpha = 0.35 - i * 0.12;
        ctx.strokeStyle = color;
        ctx.lineWidth = 2;
        ctx.beginPath();
        ctx.arc(snap.pos.x, snap.pos.y - 10, r, 0, Math.PI * 2);
        ctx.stroke();
        ctx.restore();
      }
    }
  }

  const lockPointerTip = snap.state === 'working' || snap.state === 'holding';
  const breathScale = reducedMotion || lockPointerTip ? 1 : 1 + snap.breath_phase * 0.035;
  const breathLift = reducedMotion || lockPointerTip ? 0 : -1.5 * snap.breath_phase;
  const shakeX = reducedMotion ? 0 : snap.shake_x;
  const totalScale = snap.scale * breathScale;

  ctx.save();
  ctx.translate(snap.pos.x + shakeX, snap.pos.y + breathLift);
  ctx.rotate((snap.tilt_deg * Math.PI) / 180);
  ctx.scale(totalScale, totalScale);

  // Same silhouette as the Dock/HUD artwork, drawn at the display's native DPR.
  // Blur must stay zero even while working, listening, or animating.
  ctx.shadowBlur = 0;
  ctx.save();
  // Align the downward tip directly onto (0, 0) so the AI drop matches the exact
  // OS pointer hotspot without a visual offset.
  ctx.scale(28 / 120, 28 / 120);
  ctx.translate(-96, -140);
  const fill = ctx.createLinearGradient(47, 54, 106, 140);
  const alert = snap.state === 'error' || snap.state === 'holding' || snap.state === 'waiting-for-user';
  fill.addColorStop(0, alert ? color : snap.state === 'idle' ? '#b4d3de' : '#b5fff4');
  fill.addColorStop(0.35, alert ? color : snap.state === 'idle' ? '#5d91a4' : '#43f4ed');
  fill.addColorStop(1, alert ? color : snap.state === 'idle' ? '#22475e' : '#3182ff');
  ctx.fillStyle = fill;
  ctx.strokeStyle = '#071726';
  ctx.lineWidth = 3.5;
  ctx.lineJoin = 'round';
  const mark = DIVE_MARK_PATH_2D ?? new Path2D(DIVE_MARK_PATH);
  ctx.stroke(mark);
  ctx.fill(mark);
  ctx.restore();

  if (snap.state === 'thinking' && !reducedMotion) {
    const phase = (timeSec % 1.1) / 1.1;
    ctx.strokeStyle = '#d5ffff';
    ctx.lineWidth = 1.5;
    ctx.beginPath();
    ctx.arc(0, -10, 5, phase * Math.PI * 2, phase * Math.PI * 2 + 1.4);
    ctx.stroke();
  }

  ctx.restore();
}

function drawAnnotation(
  ctx: CanvasRenderingContext2D,
  item: AnnotationItem,
  reducedMotion: boolean,
) {
  const k = reducedMotion ? 1 : cubicEaseOut(item.progress);
  const fade = item.opacity ?? 1;
  ctx.save();
  ctx.globalAlpha = Math.max(0, Math.min(1, Math.max(0.2, k) * fade));

  if ((item.shape === 'box' || item.shape === 'highlight') && item.rect) {
    const { x, y, w, h } = item.rect;
    ctx.lineJoin = 'round';
    ctx.shadowColor = item.color;
    ctx.shadowBlur = 8;
    ctx.strokeStyle = 'rgba(0,0,0,0.32)';
    ctx.lineWidth = 5;
    ctx.strokeRect(x, y, w, h);

    ctx.shadowBlur = 0;
    ctx.strokeStyle = item.color;
    ctx.lineWidth = 2.4;
    ctx.strokeRect(x, y, w, h);

    if (item.shape === 'highlight') {
      ctx.fillStyle = `${item.color}22`;
      ctx.fillRect(x, y, w, h);
    }
  } else if ((item.shape === 'circle' || item.shape === 'ellipse') && item.rect) {
    const cx = item.rect.x + item.rect.w / 2;
    const cy = item.rect.y + item.rect.h / 2;
    const rx = Math.max(8, item.rect.w / 2);
    const ry = Math.max(8, item.rect.h / 2);
    ctx.shadowColor = item.color;
    ctx.shadowBlur = 8;
    ctx.strokeStyle = item.color;
    ctx.lineWidth = 2.5;
    ctx.beginPath();
    ctx.ellipse(cx, cy, rx, ry, 0, 0, Math.PI * 2 * k);
    ctx.stroke();
  } else if ((item.shape === 'arrow' || item.shape === 'line') && item.from && item.to) {
    const ctrl =
      item.shape === 'arrow'
        ? upwardArcControl(item.from, item.to)
        : { x: (item.from.x + item.to.x) / 2, y: (item.from.y + item.to.y) / 2 };

    ctx.shadowColor = item.color;
    ctx.shadowBlur = 6;
    ctx.strokeStyle = 'rgba(0,0,0,0.32)';
    ctx.lineWidth = 5;
    ctx.lineCap = 'round';
    ctx.beginPath();
    ctx.moveTo(item.from.x, item.from.y);
    ctx.quadraticCurveTo(ctrl.x, ctrl.y, item.to.x, item.to.y);
    ctx.stroke();

    ctx.shadowBlur = 0;
    ctx.strokeStyle = item.color;
    ctx.lineWidth = 2.5;
    ctx.beginPath();
    ctx.moveTo(item.from.x, item.from.y);
    ctx.quadraticCurveTo(ctrl.x, ctrl.y, item.to.x, item.to.y);
    ctx.stroke();

    if (item.shape === 'arrow') {
      const ang = Math.atan2(item.to.y - ctrl.y, item.to.x - ctrl.x);
      ctx.fillStyle = item.color;
      ctx.beginPath();
      ctx.moveTo(item.to.x, item.to.y);
      ctx.lineTo(item.to.x - 12 * Math.cos(ang - 0.45), item.to.y - 12 * Math.sin(ang - 0.45));
      ctx.lineTo(item.to.x - 12 * Math.cos(ang + 0.45), item.to.y - 12 * Math.sin(ang + 0.45));
      ctx.closePath();
      ctx.fill();
    }
  }

  ctx.restore();
}

export function OverlayStage() {
  const { t } = useI18n();
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const rootRef = useRef<HTMLDivElement | null>(null);
  const lastRectsSigRef = useRef<string>('');
  const snapRef = useRef<OverlaySnapshot>(INITIAL_SNAPSHOT);
  const hoveredRef = useRef<Set<string>>(new Set());
  const rafRef = useRef<number>(0);
  const [snap, setSnap] = useState<OverlaySnapshot>(INITIAL_SNAPSHOT);
  const [reducedMotion, setReducedMotion] = useState(false);
  const [inkTool, setInkTool] = useState<'pen' | 'box'>('pen');
  const [inkStrokes, setInkStrokes] = useState<LocalInkStroke[]>([]);
  const [inkCommitted, setInkCommitted] = useState<LocalInkStroke[]>([]);
  const [draftStroke, setDraftStroke] = useState<LocalInkStroke | null>(null);
  const inkStrokesRef = useRef<LocalInkStroke[]>([]);
  const inkCommittedRef = useRef<LocalInkStroke[]>([]);
  const draftStrokeRef = useRef<LocalInkStroke | null>(null);
  const inkStartPtRef = useRef<{ x: number; y: number } | null>(null);
  const [viewport, setViewport] = useState(() => ({
    w: window.innerWidth,
    h: window.innerHeight,
    dockInset: measureBottomDockInset(window.screen as unknown as ScreenMetrics),
  }));

  const syncClickThrough = useCallback(() => {
    if (isTauriHost()) {
      const ignore = hoveredRef.current.size === 0;
      void invoke('overlay_set_click_through', { ignore }).catch(() => undefined);
    }
  }, []);

  const enterInteractive = useCallback(
    (id: string) => {
      hoveredRef.current.add(id);
      syncClickThrough();
    },
    [syncClickThrough],
  );

  const leaveInteractive = useCallback(
    (id: string) => {
      hoveredRef.current.delete(id);
      syncClickThrough();
    },
    [syncClickThrough],
  );

  const scheduleDraw = useCallback(() => {
    if (rafRef.current) return;
    const render = (tsMs: number) => {
      rafRef.current = 0;
      const canvas = canvasRef.current;
      const cur = snapRef.current;
      if (canvas) {
        const hasInk =
          Boolean(cur.user_ink_mode) ||
          inkStrokesRef.current.length > 0 ||
          inkCommittedRef.current.length > 0 ||
          draftStrokeRef.current != null;
        const needsCanvas =
          cur.visible &&
          (cur.annotations.length > 0 || shouldDrawBuddyCursor(cur) || hasInk);
        if (!needsCanvas) {
          if (canvas.width !== 0 || canvas.height !== 0) {
            canvas.width = 0;
            canvas.height = 0;
          }
        } else {
          const dpr = window.devicePixelRatio || 1;
          const w = window.innerWidth;
          const h = window.innerHeight;
          if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) {
            canvas.width = Math.round(w * dpr);
            canvas.height = Math.round(h * dpr);
          }
          const ctx = canvas.getContext('2d');
          if (ctx) {
            ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
            ctx.clearRect(0, 0, w, h);
            for (const item of cur.annotations) {
              drawAnnotation(ctx, item, reducedMotion);
            }
            if (inkCommittedRef.current.length > 0) {
              drawInkStrokes(ctx, inkCommittedRef.current, null, 0.55);
            }
            if (cur.user_ink_mode) {
              drawInkStrokes(ctx, inkStrokesRef.current, draftStrokeRef.current, 0.96);
            }
            if (shouldDrawBuddyCursor(cur)) {
              drawDiveCursor(ctx, cur.buddy, tsMs / 1000, reducedMotion);
            }
          }
        }
      }

      const continuous =
        cur.visible &&
        !reducedMotion &&
        ((shouldDrawBuddyCursor(cur) &&
          (cur.buddy.active_anim ||
            cur.buddy.state === 'listening' ||
            cur.buddy.state === 'thinking')) ||
          cur.annotations.some(
            (a) => a.progress < 1 || (!a.keep && (a.opacity ?? 1) < 1),
          ));
      if (continuous) {
        rafRef.current = window.requestAnimationFrame(render);
      }
    };
    rafRef.current = window.requestAnimationFrame(render);
  }, [reducedMotion]);

  // Prune disappeared interactive IDs so click-through can never get trapped.
  useEffect(() => {
    const valid = new Set<string>();
    if (snap.visible) {
      for (const a of snap.annotations) valid.add(a.id);
      if (snap.confirm) valid.add(snap.confirm.confirm_id);
      if (
        snap.spatial_active &&
        (snap.buddy.state === 'working' || snap.buddy.state === 'thinking') &&
        !snap.confirm
      ) {
        valid.add('__overlay_stop__');
      }
    }
    let changed = false;
    for (const id of Array.from(hoveredRef.current)) {
      if (!valid.has(id)) {
        hoveredRef.current.delete(id);
        changed = true;
      }
    }
    if (changed) syncClickThrough();
    scheduleDraw();
  }, [snap, scheduleDraw, syncClickThrough]);

  useEffect(() => {
    const mq = window.matchMedia?.('(prefers-reduced-motion: reduce)');
    const initialReduced = Boolean(mq?.matches);
    setReducedMotion(initialReduced);
    if (isTauriHost()) {
      void invoke('overlay_set_reduced_motion', { enabled: initialReduced }).catch(() => undefined);
    }
    const onChange = (e: MediaQueryListEvent) => {
      setReducedMotion(e.matches);
      if (isTauriHost()) {
        void invoke('overlay_set_reduced_motion', { enabled: e.matches }).catch(() => undefined);
      }
    };
    mq?.addEventListener('change', onChange);

    let cancelled = false;
    let unlisten: (() => void) | undefined;
    let unlistenInkClear: (() => void) | undefined;
    if (isTauriHost()) {
      void invoke<OverlaySnapshot>('get_overlay_snapshot')
        .then((initial) => {
          if (cancelled) return;
          snapRef.current = initial;
          setSnap(initial);
        })
        .catch(() => undefined);
      void listen<boolean>('overlay://ink-cleared', () => {
        if (cancelled) return;
        inkStrokesRef.current = [];
        inkCommittedRef.current = [];
        draftStrokeRef.current = null;
        inkStartPtRef.current = null;
        setInkStrokes([]);
        setInkCommitted([]);
        setDraftStroke(null);
        scheduleDraw();
      }).then((fn) => {
        if (cancelled) fn();
        else unlistenInkClear = fn;
      });
      void listen<OverlaySnapshot>('overlay://snapshot', (ev) => {
        if (cancelled) return;
        const prevInkMode = Boolean(snapRef.current.user_ink_mode);
        const nextInkMode = Boolean(ev.payload.user_ink_mode);
        snapRef.current = ev.payload;
        if (prevInkMode && !nextInkMode) {
          inkStrokesRef.current = [];
          draftStrokeRef.current = null;
          inkStartPtRef.current = null;
          setInkStrokes([]);
          setDraftStroke(null);
        }
        const canvas = canvasRef.current;
        if (canvas) {
          const hasInk =
            Boolean(ev.payload.user_ink_mode) ||
            inkStrokesRef.current.length > 0 ||
            inkCommittedRef.current.length > 0 ||
            draftStrokeRef.current != null;
          const needsCanvas =
            ev.payload.visible &&
            (ev.payload.annotations.length > 0 || shouldDrawBuddyCursor(ev.payload) || hasInk);
          if (!needsCanvas && (canvas.width !== 0 || canvas.height !== 0)) {
            canvas.width = 0;
            canvas.height = 0;
          }
        }
        setSnap(ev.payload);
      }).then((fn) => {
        if (cancelled) {
          fn();
        } else {
          unlisten = fn;
        }
      });
    }

    const onResize = () => {
      setViewport({
        w: window.innerWidth,
        h: window.innerHeight,
        dockInset: measureBottomDockInset(window.screen as unknown as ScreenMetrics),
      });
      scheduleDraw();
    };
    window.addEventListener('resize', onResize);

    return () => {
      cancelled = true;
      mq?.removeEventListener('change', onChange);
      window.removeEventListener('resize', onResize);
      unlisten?.();
      unlistenInkClear?.();
      if (rafRef.current) {
        window.cancelAnimationFrame(rafRef.current);
        rafRef.current = 0;
      }
    };
  }, [scheduleDraw]);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.isComposing || e.keyCode === 229 || e.repeat) return;
      if (snapRef.current.user_ink_mode) {
        if (e.key === 'Escape') {
          e.preventDefault();
          inkStrokesRef.current = [];
          draftStrokeRef.current = null;
          inkStartPtRef.current = null;
          setInkStrokes([]);
          setDraftStroke(null);
          if (isTauriHost()) {
            void invoke('clear_user_ink').catch(() => undefined);
          }
        } else if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) {
          e.preventDefault();
          if (inkStrokesRef.current.length === 0) {
            if (isTauriHost()) {
              void invoke('set_user_ink_mode', { enabled: false }).catch(() => undefined);
            }
            return;
          }
          const committed = inkStrokesRef.current;
          inkCommittedRef.current = committed;
          inkStrokesRef.current = [];
          draftStrokeRef.current = null;
          inkStartPtRef.current = null;
          setInkCommitted(committed);
          setInkStrokes([]);
          setDraftStroke(null);
          if (isTauriHost()) {
            void invoke('commit_user_ink', { strokes: committed }).catch(() => undefined);
          }
        }
        return;
      }
      const confirm = snapRef.current.confirm;
      if (!confirm || !isTauriHost()) return;
      if (e.key === 'Escape') {
        void invoke('overlay_reply_confirm', {
          confirmId: confirm.confirm_id,
          approved: false,
        }).catch(() => undefined);
      } else if (e.key === 'Enter' && (e.metaKey || e.ctrlKey) && confirm.settled) {
        e.preventDefault();
        void invoke('overlay_reply_confirm', {
          confirmId: confirm.confirm_id,
          approved: true,
        }).catch(() => undefined);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, []);

  const confirm = snap.confirm;
  const showCursor = shouldDrawBuddyCursor(snap);
  const showStopPill =
    snap.visible &&
    Boolean(snap.spatial_active) &&
    (snap.buddy.state === 'working' || snap.buddy.state === 'thinking') &&
    !confirm;
  const confirmKey = confirm
    ? `${confirm.confirm_id}@${Math.round(snap.buddy.pos.x / 4) * 4},${Math.round(snap.buddy.pos.y / 4) * 4}`
    : '';
  const interactiveKey = `${snap.visible ? 1 : 0}|${showStopPill ? 1 : 0}|${confirmKey}|${snap.annotations.map((a) => `${a.id}:${a.shape}:${Math.round(a.rect?.x ?? 0)},${Math.round(a.rect?.y ?? 0)}:${a.text ? 1 : 0}:${a.shape === 'step' ? (stepPopTransform(a.progress, reducedMotion).opacity > 0.05 ? 1 : 0) : 1}:${a.progress >= 1 ? 1 : 0}`).join(';')}`;

  useEffect(() => {
    if (!isTauriHost()) return;
    const sendRects = (rects: Array<{ x: number; y: number; w: number; h: number }>) => {
      const sig = JSON.stringify(rects);
      if (sig === lastRectsSigRef.current) return;
      lastRectsSigRef.current = sig;
      void invoke('overlay_set_interactive_rects', { rects }).catch(() => undefined);
    };
    if (!snap.visible) {
      sendRects([]);
      return;
    }
    let raf = 0;
    const measure = () => {
      raf = 0;
      const root = rootRef.current;
      if (!root) {
        sendRects([]);
        return;
      }
      const rects: Array<{ x: number; y: number; w: number; h: number }> = [];
      for (const el of root.querySelectorAll<HTMLElement>('[data-overlay-interactive="true"]')) {
        const r = el.getBoundingClientRect();
        if (
          Number.isFinite(r.left) &&
          Number.isFinite(r.top) &&
          Number.isFinite(r.width) &&
          Number.isFinite(r.height) &&
          r.width > 0 &&
          r.height > 0
        ) {
          rects.push({
            x: Math.round(r.left),
            y: Math.round(r.top),
            w: Math.round(r.width),
            h: Math.round(r.height),
          });
        }
      }
      sendRects(rects);
    };
    const schedule = () => {
      if (!raf) raf = window.requestAnimationFrame(measure);
    };
    schedule();
    window.addEventListener('resize', schedule);
    return () => {
      window.removeEventListener('resize', schedule);
      if (raf) window.cancelAnimationFrame(raf);
    };
  }, [
    interactiveKey,
    snap.visible,
    viewport.w,
    viewport.h,
    viewport.dockInset,
    snap.safe_insets?.top,
    snap.safe_insets?.right,
    snap.safe_insets?.bottom,
    snap.safe_insets?.left,
  ]);

  useEffect(() => {
    return () => {
      if (isTauriHost()) {
        lastRectsSigRef.current = '[]';
        void invoke('overlay_set_interactive_rects', { rects: [] }).catch(() => undefined);
        if (snapRef.current.user_ink_mode) {
          void invoke('set_user_ink_mode', { enabled: false }).catch(() => undefined);
        }
      }
    };
  }, []);

  if (!snap.visible) return null;
  const ringPct =
    confirm && confirm.countdown_s > 0
      ? Math.max(0, Math.min(1, confirm.remaining_s / confirm.countdown_s))
      : 0;
  const circumference = 2 * Math.PI * 14;
  const nativeInsets = snap.safe_insets ?? null;
  const subtitle = snap.subtitle ?? null;
  const chordToast = snap.chord_toast;
  const stack = computeSafeOverlayStack(
    viewport.w,
    viewport.h,
    nativeInsets,
    viewport.dockInset,
    showStopPill,
    Boolean(subtitle),
    Boolean(chordToast),
  );
  const { safeLeft, safeRight, safeTop, stopPos, subtitleBottom, chordPos } = stack;
  const safeBottomMargin =
    nativeInsets != null ? Math.max(12, Math.ceil(nativeInsets.bottom + 8)) : 12;
  const clampInSafeArea = (raw: { x: number; y: number }, w: number, h: number) => ({
    x: Math.max(safeLeft, Math.min(Math.max(safeLeft, viewport.w - safeRight - w), raw.x)),
    y: Math.max(safeTop, Math.min(Math.max(safeTop, viewport.h - safeBottomMargin - h), raw.y)),
  });
  const bubblePos = clampInSafeArea(
    clampOverlayPill(snap.buddy.pos.x, snap.buddy.pos.y, 248, 64, viewport.w, viewport.h, 30, -6),
    248,
    64,
  );
  const confirmPos = clampInSafeArea(
    clampOverlayPill(
      snap.buddy.pos.x,
      snap.buddy.pos.y,
      356,
      120,
      viewport.w,
      viewport.h,
      28,
      34,
    ),
    356,
    120,
  );

  const inkModeActive = Boolean(snap.user_ink_mode);
  const finishInk = () => {
    if (inkStrokesRef.current.length === 0) {
      if (isTauriHost()) {
        void invoke('set_user_ink_mode', { enabled: false }).catch(() => undefined);
      }
      return;
    }
    const committed = inkStrokesRef.current;
    inkCommittedRef.current = committed;
    inkStrokesRef.current = [];
    draftStrokeRef.current = null;
    inkStartPtRef.current = null;
    setInkCommitted(committed);
    setInkStrokes([]);
    setDraftStroke(null);
    if (isTauriHost()) {
      void invoke('commit_user_ink', { strokes: committed }).catch(() => undefined);
    }
    scheduleDraw();
  };
  const cancelInk = () => {
    inkStrokesRef.current = [];
    inkCommittedRef.current = [];
    draftStrokeRef.current = null;
    inkStartPtRef.current = null;
    setInkStrokes([]);
    setInkCommitted([]);
    setDraftStroke(null);
    if (isTauriHost()) {
      void invoke('clear_user_ink').catch(() => undefined);
    }
    scheduleDraw();
  };
  const clearDraftInk = () => {
    inkStrokesRef.current = [];
    draftStrokeRef.current = null;
    inkStartPtRef.current = null;
    setInkStrokes([]);
    setDraftStroke(null);
    scheduleDraw();
  };

  return (
    <div
      ref={rootRef}
      className={`pointer-events-none fixed inset-0 overflow-hidden select-none${
        inkModeActive ? ' ring-2 ring-inset ring-[#ff5c38]/55' : ''
      }`}
    >
      <canvas ref={canvasRef} className="fixed inset-0 h-full w-full" />

      {inkModeActive && (
        <>
          <div
            className="pointer-events-auto fixed inset-0 cursor-crosshair"
            onPointerDown={(e) => {
              if (e.button !== 0 || inkStrokesRef.current.length >= MAX_USER_STROKES) return;
              try {
                e.currentTarget.setPointerCapture(e.pointerId);
              } catch {
                // Ignore synthetic capture failures.
              }
              const pt = { x: e.clientX, y: e.clientY };
              inkStartPtRef.current = pt;
              const next: LocalInkStroke = { points: [pt], color: USER_INK_COLOR };
              draftStrokeRef.current = next;
              setDraftStroke(next);
              scheduleDraw();
            }}
            onPointerMove={(e) => {
              const start = inkStartPtRef.current;
              const cur = draftStrokeRef.current;
              if (!start || !cur) return;
              const pt = { x: e.clientX, y: e.clientY };
              const next: LocalInkStroke =
                inkTool === 'box'
                  ? {
                      color: USER_INK_COLOR,
                      points: [
                        start,
                        { x: pt.x, y: start.y },
                        pt,
                        { x: start.x, y: pt.y },
                        start,
                      ],
                    }
                  : {
                      color: USER_INK_COLOR,
                      points:
                        cur.points.length >= MAX_POINTS_PER_STROKE
                          ? cur.points
                          : [...cur.points, pt],
                    };
              draftStrokeRef.current = next;
              setDraftStroke(next);
              scheduleDraw();
            }}
            onPointerUp={() => {
              const finished = draftStrokeRef.current;
              inkStartPtRef.current = null;
              draftStrokeRef.current = null;
              setDraftStroke(null);
              if (finished && finished.points.length > 0) {
                const updated = [...inkStrokesRef.current, finished].slice(0, MAX_USER_STROKES);
                inkStrokesRef.current = updated;
                setInkStrokes(updated);
              }
              scheduleDraw();
            }}
            onPointerCancel={() => {
              inkStartPtRef.current = null;
              draftStrokeRef.current = null;
              setDraftStroke(null);
              scheduleDraw();
            }}
          />
          <div
            className="pointer-events-auto fixed flex items-center gap-1.5 rounded-full border border-[#ff5c38]/55 bg-slate-950/92 px-3 py-1.5 text-xs text-slate-100 shadow-2xl backdrop-blur-xl"
            style={{
              left: stack.centerX,
              top: safeTop + 68,
              transform: 'translateX(-50%)',
              maxWidth: Math.max(200, stack.usableW),
            }}
          >
            <button
              type="button"
              onClick={() => setInkTool('pen')}
              className={`flex items-center gap-1 rounded-full px-2.5 py-1 transition ${
                inkTool === 'pen' ? 'bg-[#ff5c38] font-semibold text-white' : 'hover:bg-slate-800'
              }`}
            >
              <PenTool className="h-3.5 w-3.5" />
              <span>{t('ink.pen')}</span>
            </button>
            <button
              type="button"
              onClick={() => setInkTool('box')}
              className={`flex items-center gap-1 rounded-full px-2.5 py-1 transition ${
                inkTool === 'box' ? 'bg-[#ff5c38] font-semibold text-white' : 'hover:bg-slate-800'
              }`}
            >
              <Square className="h-3.5 w-3.5" />
              <span>{t('ink.box')}</span>
            </button>
            <span className="hidden max-w-[200px] truncate px-1.5 text-[11px] text-slate-300 sm:inline">
              {t('ink.hint')}
            </span>
            <button
              type="button"
              onClick={clearDraftInk}
              disabled={inkStrokes.length === 0}
              aria-label={t('ink.clear')}
              title={t('ink.clear')}
              className="rounded-full p-1 text-slate-300 hover:bg-slate-800 hover:text-white disabled:opacity-40"
            >
              <Trash2 className="h-3.5 w-3.5" />
            </button>
            <button
              type="button"
              onClick={cancelInk}
              className="rounded-full border border-slate-700 bg-slate-800 px-2.5 py-1 text-slate-200 hover:bg-slate-700"
            >
              {t('ink.cancel')}
            </button>
            <button
              type="button"
              onClick={finishInk}
              disabled={inkStrokes.length === 0}
              className="flex items-center gap-1 rounded-full bg-emerald-500 px-2.5 py-1 font-semibold text-slate-950 hover:bg-emerald-400 disabled:opacity-40"
            >
              <Check className="h-3.5 w-3.5" />
              <span>{t('ink.done')}</span>
            </button>
          </div>
        </>
      )}

      {showCursor && snap.buddy.bubble && (
        <div
          className="fixed max-w-[240px] rounded-xl border border-slate-700/70 bg-slate-900/90 px-3 py-1.5 text-xs text-slate-100 shadow-lg backdrop-blur"
          style={{ left: bubblePos.x, top: bubblePos.y }}
        >
          {snap.buddy.bubble.text}
        </div>
      )}

      <div role="status" aria-live="polite" className="sr-only">
        {subtitle ? subtitle.text : chordToast ? chordToast.label : ''}
      </div>

      {subtitle && (
        <div
          aria-hidden="true"
          style={{
            left: stack.centerX,
            bottom: subtitleBottom,
            transform: 'translateX(-50%)',
            maxWidth: stack.subtitleMaxWidth,
            opacity: reducedMotion ? 1 : subtitle.opacity,
          }}
          className="pointer-events-none fixed flex max-w-[min(680px,calc(100vw-32px))] items-center gap-2.5 rounded-2xl border border-white/15 bg-slate-950/88 px-4 py-2 text-[13px] font-medium leading-snug text-slate-50 shadow-2xl backdrop-blur-xl"
        >
          <span
            className={`h-2.5 w-2.5 shrink-0 rounded-full ${
              subtitle.done
                ? 'bg-emerald-400 shadow-[0_0_8px_rgba(52,211,153,0.7)]'
                : `${reducedMotion ? '' : 'animate-pulse '}bg-sky-400 shadow-[0_0_8px_rgba(56,189,248,0.8)]`
            }`}
          />
          <span className="line-clamp-2">{subtitle.text}</span>
        </div>
      )}

      {chordToast && stack.showChordToast && (
        <div
          aria-hidden="true"
          style={{
            left: chordPos.x,
            top: chordPos.y,
            transform: 'translateX(-50%)',
            opacity: reducedMotion ? 1 : chordToast.opacity,
          }}
          className="pointer-events-none fixed flex h-[34px] min-w-[72px] max-w-[calc(100vw-24px)] items-center justify-center truncate rounded-xl border border-slate-500/50 bg-slate-950/92 px-3.5 font-mono text-sm font-semibold tracking-wider text-slate-50 shadow-2xl backdrop-blur-md"
        >
          {chordToast.label}
        </div>
      )}

      {showStopPill && (
        <button
          type="button"
          data-overlay-interactive="true"
          onMouseEnter={() => enterInteractive('__overlay_stop__')}
          onMouseLeave={() => leaveInteractive('__overlay_stop__')}
          onClick={() => {
            if (isTauriHost()) {
              void invoke('overlay_emergency_stop').catch(() => undefined);
            }
            leaveInteractive('__overlay_stop__');
          }}
          className="pointer-events-auto fixed flex h-[34px] min-w-[96px] items-center justify-center gap-1.5 rounded-full border border-rose-400/70 bg-slate-950/94 px-4 text-xs font-semibold text-rose-200 shadow-2xl backdrop-blur-md transition hover:bg-rose-600 hover:text-white"
          style={{ left: stopPos.x, top: stopPos.y }}
        >
          <OctagonX className="h-3.5 w-3.5" />
          <span>{t('hud.stopPill')}</span>
        </button>
      )}

      {snap.annotations.map((ann) => {
        if (!ann.rect) return null;
        const opacity = ann.opacity ?? 1;

        if (ann.shape === 'step') {
          const stepPos = clampInSafeArea(
            clampOverlayPill(
              ann.rect.x,
              ann.rect.y,
              ann.text ? 200 : 56,
              32,
              viewport.w,
              viewport.h,
              0,
              0,
            ),
            ann.text ? 200 : 56,
            32,
          );
          const pop = stepPopTransform(ann.progress, reducedMotion);
          return (
            <div
              key={ann.id}
              data-overlay-interactive={pop.opacity > 0.05 ? 'true' : undefined}
              onMouseEnter={() => enterInteractive(ann.id)}
              onMouseLeave={() => leaveInteractive(ann.id)}
              style={{
                left: stepPos.x,
                top: stepPos.y,
                opacity: opacity * pop.opacity,
                transform: `translateY(${pop.translateY}px) scale(${pop.scale})`,
                transformOrigin: 'center center',
                pointerEvents: pop.opacity > 0.05 ? 'auto' : 'none',
              }}
              className="pointer-events-auto fixed flex items-center gap-1.5 rounded-full border border-sky-400/70 bg-slate-950/94 py-0.5 pr-1.5 pl-0.5 text-[11px] font-medium text-slate-100 shadow-xl backdrop-blur"
            >
              <span
                className="flex h-6 w-6 shrink-0 items-center justify-center rounded-full text-xs font-bold text-slate-950"
                style={{ backgroundColor: ann.color || '#38bdf8' }}
              >
                {ann.step_number ?? 1}
              </span>
              {ann.text && <span className="max-w-[160px] truncate">{ann.text}</span>}
              <button
                type="button"
                aria-label={t('confirm.cancel')}
                onClick={() => {
                  if (isTauriHost()) {
                    void invoke('overlay_dismiss_annotation', { id: ann.id }).catch(
                      () => undefined,
                    );
                  }
                  leaveInteractive(ann.id);
                }}
                className="rounded-full p-0.5 text-slate-400 hover:bg-slate-800 hover:text-white"
              >
                <X className="h-3 w-3" />
              </button>
            </div>
          );
        }

        if ((ann.shape === 'answer' || ann.shape === 'card') && ann.text) {
          const cardPos = clampInSafeArea(
            clampOverlayPill(ann.rect.x, ann.rect.y, 340, 120, viewport.w, viewport.h, 0, 0),
            340,
            120,
          );
          return (
            <div
              key={ann.id}
              data-overlay-interactive="true"
              onMouseEnter={() => enterInteractive(ann.id)}
              onMouseLeave={() => leaveInteractive(ann.id)}
              style={{ left: cardPos.x, top: cardPos.y, opacity }}
              className="pointer-events-auto fixed flex max-w-[340px] items-start gap-2 rounded-2xl border border-sky-400/50 bg-slate-950/94 p-3 text-xs leading-relaxed text-slate-100 shadow-2xl backdrop-blur-xl"
            >
              <span className="mt-0.5 flex h-5 w-5 shrink-0 items-center justify-center rounded-md bg-sky-500 text-[10px] font-bold text-slate-950">
                M
              </span>
              <p className="min-w-0 flex-1 whitespace-pre-wrap break-words">{ann.text}</p>
              <button
                type="button"
                aria-label={t('confirm.cancel')}
                onClick={() => {
                  if (isTauriHost()) {
                    void invoke('overlay_dismiss_annotation', { id: ann.id }).catch(
                      () => undefined,
                    );
                  }
                  leaveInteractive(ann.id);
                }}
                className="shrink-0 rounded-md p-0.5 text-slate-400 hover:bg-slate-800 hover:text-white"
              >
                <X className="h-3.5 w-3.5" />
              </button>
            </div>
          );
        }

        if (!ann.text) return null;
        const estChipW = estimateAnnotationChipWidth(ann.text, 260);
        const annPos = clampInSafeArea(
          computeAnnotationChipPosition(ann, viewport.w, viewport.h, estChipW, 22),
          estChipW,
          22,
        );
        return (
          <div
            key={ann.id}
            data-overlay-interactive="true"
            onMouseEnter={() => enterInteractive(ann.id)}
            onMouseLeave={() => leaveInteractive(ann.id)}
            className="pointer-events-auto fixed flex max-w-[260px] items-center gap-1.5 rounded-md border border-slate-700/80 bg-slate-950/90 px-2 py-0.5 text-[11px] font-medium text-slate-100 shadow"
            style={{ left: annPos.x, top: annPos.y, opacity }}
          >
            <span className="flex h-3.5 w-3.5 shrink-0 items-center justify-center rounded-sm bg-sky-500 text-[9px] font-bold text-slate-950">
              M
            </span>
            <span className="truncate">{ann.text}</span>
            <button
              type="button"
              aria-label={t('confirm.cancel')}
              onClick={() => {
                if (isTauriHost()) {
                  void invoke('overlay_dismiss_annotation', { id: ann.id }).catch(() => undefined);
                }
                leaveInteractive(ann.id);
              }}
              className="ml-0.5 shrink-0 rounded p-0.5 text-slate-400 hover:bg-slate-800 hover:text-white"
            >
              <X className="h-3 w-3" />
            </button>
          </div>
        );
      })}

      {confirm && (
        <div
          data-overlay-interactive="true"
          onMouseEnter={() => {
            enterInteractive(confirm.confirm_id);
            if (isTauriHost()) {
              void invoke('overlay_set_confirm_hovered', { hovered: true }).catch(() => undefined);
            }
          }}
          onMouseLeave={() => {
            leaveInteractive(confirm.confirm_id);
            if (isTauriHost()) {
              void invoke('overlay_set_confirm_hovered', { hovered: false }).catch(() => undefined);
            }
          }}
          className="pointer-events-auto fixed flex items-center gap-3 rounded-2xl border border-amber-400/50 bg-slate-950/95 px-4 py-2.5 text-xs text-slate-100 shadow-2xl backdrop-blur"
          style={{ left: confirmPos.x, top: confirmPos.y }}
        >
          <svg className="h-9 w-9 shrink-0 -rotate-90" viewBox="0 0 36 36">
            <circle cx="18" cy="18" r="14" stroke="#334155" strokeWidth="3" fill="none" />
            <circle
              cx="18"
              cy="18"
              r="14"
              stroke={confirm.hovered ? '#fbbf24' : '#f59e0b'}
              strokeWidth="3"
              fill="none"
              strokeDasharray={circumference}
              strokeDashoffset={circumference * (1 - ringPct)}
              strokeLinecap="round"
            />
          </svg>
          <div className="max-w-[180px]">
            <p className="font-medium text-amber-100">{confirm.summary}</p>
            <p className="text-[10px] text-slate-400">
              {confirm.hovered ? t('confirm.paused') : `${Math.ceil(confirm.remaining_s)}s`}
            </p>
          </div>
          <div className="flex gap-1.5">
            <button
              type="button"
              onClick={() => {
                if (isTauriHost()) {
                  void invoke('overlay_reply_confirm', {
                    confirmId: confirm.confirm_id,
                    approved: false,
                  }).catch(() => undefined);
                }
                leaveInteractive(confirm.confirm_id);
              }}
              className="rounded-lg border border-slate-700 bg-slate-800 px-2.5 py-1 text-slate-200 hover:bg-slate-700"
            >
              {t('confirm.cancel')}
            </button>
            <button
              type="button"
              disabled={!confirm.settled}
              onClick={() => {
                if (isTauriHost()) {
                  void invoke('overlay_reply_confirm', {
                    confirmId: confirm.confirm_id,
                    approved: true,
                  }).catch(() => undefined);
                }
                leaveInteractive(confirm.confirm_id);
              }}
              className="rounded-lg bg-amber-500 px-2.5 py-1 font-medium text-slate-950 hover:bg-amber-400 disabled:cursor-not-allowed disabled:opacity-50"
            >
              {confirm.settled ? t('confirm.approve') : t('confirm.settling')}
            </button>
          </div>
        </div>
      )}
    </div>
  );
}
