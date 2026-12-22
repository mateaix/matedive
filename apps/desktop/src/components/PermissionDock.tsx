import { useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import {
  CheckCircle2,
  ExternalLink,
  FolderOpen,
  GripVertical,
  RotateCw,
  Sparkles,
  X,
} from 'lucide-react';
import { isTauriHost } from '../lib/overlayMath';
import {
  computePermissionGuideSteps,
  formatDiagnosticError,
  type PermissionGuideStepId,
  type PrivacyPane,
} from '../lib/readiness';
import type { MacPermissions, TranslateFn } from '../lib/types';
import { BrandIcon } from './BrandIcon';

interface PermissionDockProps {
  perms: MacPermissions | null;
  activeStepId: PermissionGuideStepId;
  onSelectStep: (pane: PrivacyPane) => void;
  onOpenPrivacy: (pane: PrivacyPane) => void;
  onExit: () => void;
  t: TranslateFn;
}

const SHORT_LABEL_KEY: Record<PermissionGuideStepId, string> = {
  accessibility: 'readiness.guide.shortAx',
  input: 'readiness.guide.shortInput',
  screen: 'readiness.guide.shortScreen',
};

export function PermissionDock({
  perms,
  activeStepId,
  onSelectStep,
  onOpenPrivacy,
  onExit,
  t,
}: PermissionDockProps) {
  const steps = computePermissionGuideSteps(perms);
  const activeStep = steps.find((s) => s.id === activeStepId) ?? steps[0];
  const activeIndex = steps.findIndex((s) => s.id === activeStep.id) + 1;
  const inTauri = isTauriHost();
  const dragRef = useRef<{ x: number; y: number; started: boolean } | null>(null);
  const [note, setNote] = useState<{ tone: 'info' | 'error'; text: string } | null>(null);
  const [busy, setBusy] = useState(false);

  const handleReveal = async () => {
    if (!inTauri || busy) return;
    setBusy(true);
    try {
      await invoke<string>('reveal_app_in_finder');
      setNote({ tone: 'info', text: t('readiness.guide.revealedHint') });
    } catch (err) {
      setNote({ tone: 'error', text: formatDiagnosticError(err) });
    } finally {
      setBusy(false);
    }
  };

  const handleRelaunch = async () => {
    if (!inTauri || busy) return;
    setBusy(true);
    try {
      await invoke('relaunch_app');
    } catch (err) {
      setNote({ tone: 'error', text: formatDiagnosticError(err) });
      setBusy(false);
    }
  };

  const beginNativeDrag = () => {
    if (!inTauri) return;
    void invoke<string>('start_app_bundle_drag')
      .then(() => {
        setNote({ tone: 'info', text: t('readiness.guide.dragReady') });
      })
      .catch((err) => {
        setNote({ tone: 'error', text: formatDiagnosticError(err) });
      });
  };

  return (
    <section
      aria-label={t('readiness.guide.title')}
      className="flex h-full w-full flex-col justify-between overflow-hidden rounded-[20px] border border-sky-400/30 bg-[#0a121e]/94 p-3 text-slate-100 shadow-[0_6px_14px_rgba(0,0,0,0.42),inset_0_1px_0_rgba(255,255,255,0.08)] backdrop-blur-xl"
    >
      <div
        data-tauri-drag-region
        className="flex items-center justify-between gap-2"
      >
        <div
          data-tauri-drag-region
          className="flex min-w-0 items-center gap-1.5 text-[11px] font-medium text-sky-200"
        >
          <Sparkles aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-sky-300" />
          <span className="truncate">{t('readiness.guide.title')}</span>
          <span className="rounded border border-slate-700 bg-slate-900/80 px-1.5 py-0.5 font-mono text-[9px] text-slate-300">
            {t('readiness.guide.stepProgress', { step: activeIndex, total: steps.length })}
          </span>
        </div>
        <div className="flex shrink-0 items-center gap-1.5">
          <span className="inline-flex items-center gap-1 rounded-full border border-sky-400/40 bg-sky-400/15 px-1.5 py-0.5 text-[9px] text-sky-200">
            <span
              aria-hidden="true"
              className="h-1.5 w-1.5 rounded-full bg-sky-300 motion-safe:animate-pulse"
            />
            {t('readiness.guide.waiting')}
          </span>
          <button
            type="button"
            aria-label={t('readiness.guide.exitDock')}
            title={t('readiness.guide.exitDock')}
            onClick={onExit}
            className="grid h-6 w-6 place-items-center rounded-md border border-transparent text-slate-400 transition hover:bg-slate-800 hover:text-slate-100 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-sky-400/70"
          >
            <X aria-hidden="true" size={13} />
          </button>
        </div>
      </div>

      <div className="grid grid-cols-3 gap-1.5">
        {steps.map((step) => {
          const isCurrent = step.id === activeStep.id;
          return (
            <button
              key={step.id}
              type="button"
              onClick={() => onSelectStep(step.pane)}
              className={`flex items-center justify-center gap-1 rounded-md border px-2 py-1 text-[10px] font-medium transition focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-sky-400/70 ${
                step.granted
                  ? 'border-emerald-500/40 bg-emerald-500/15 text-emerald-200'
                  : isCurrent
                    ? 'border-sky-400/60 bg-sky-500/20 text-sky-100'
                    : 'border-slate-800 bg-slate-900/60 text-slate-400 hover:text-slate-200'
              }`}
            >
              {step.granted && (
                <CheckCircle2 aria-hidden="true" className="h-3 w-3 shrink-0 text-emerald-400" />
              )}
              <span className="truncate">{t(SHORT_LABEL_KEY[step.id])}</span>
            </button>
          );
        })}
      </div>

      <div className="flex min-h-0 items-center gap-2.5">
        <div
          role="button"
          tabIndex={0}
          aria-label={`MateDive.app — ${t('readiness.guide.dragHint')}`}
          title={t('readiness.guide.dragReady')}
          onPointerDown={(e) => {
            if (e.button !== 0) return;
            e.stopPropagation();
            try {
              e.currentTarget.setPointerCapture(e.pointerId);
            } catch {
              // WebKit may throw on synthetic pointer events.
            }
            dragRef.current = { x: e.clientX, y: e.clientY, started: false };
          }}
          onPointerMove={(e) => {
            const st = dragRef.current;
            if (!st || st.started) return;
            if ((e.buttons & 1) === 0) {
              dragRef.current = null;
              return;
            }
            if (Math.hypot(e.clientX - st.x, e.clientY - st.y) >= 4) {
              st.started = true;
              dragRef.current = null;
              beginNativeDrag();
            }
          }}
          onPointerUp={(e) => {
            try {
              if (e.currentTarget.hasPointerCapture(e.pointerId)) {
                e.currentTarget.releasePointerCapture(e.pointerId);
              }
            } catch {
              // Ignore capture release errors on synthetic events.
            }
            dragRef.current = null;
          }}
          onPointerCancel={(e) => {
            try {
              if (e.currentTarget.hasPointerCapture(e.pointerId)) {
                e.currentTarget.releasePointerCapture(e.pointerId);
              }
            } catch {
              // Ignore capture release errors on synthetic events.
            }
            dragRef.current = null;
          }}
          onKeyDown={(e) => {
            if (e.key === 'Enter' || e.key === ' ') {
              e.preventDefault();
              void handleReveal();
            }
          }}
          className="flex w-[142px] shrink-0 cursor-grab select-none flex-col items-center justify-center gap-1 rounded-xl border border-dashed border-sky-400/55 bg-sky-500/10 px-2.5 py-2.5 text-center transition hover:border-sky-300/80 hover:bg-sky-500/15 active:cursor-grabbing focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-sky-400/70"
        >
          <div className="relative flex items-center justify-center">
            <BrandIcon active className="h-9 w-9" label="MateDive.app" />
            <GripVertical
              aria-hidden="true"
              className="absolute -right-5 h-3.5 w-3.5 text-sky-300/80"
            />
          </div>
          <span className="text-[11px] font-semibold tracking-tight text-slate-50">
            MateDive.app
          </span>
          <span className="line-clamp-1 text-[9px] text-sky-200/90">
            {t('readiness.guide.dragHint')}
          </span>
        </div>

        <div className="flex min-w-0 flex-1 flex-col justify-between gap-2">
          <div className="space-y-0.5">
            <p className="truncate text-[11px] font-semibold text-slate-100">
              {t(activeStep.titleKey)}
            </p>
            <p className="line-clamp-2 text-[10px] leading-snug text-slate-300">
              {note ? note.text : t(activeStep.hintKey)}
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-1.5">
            <button
              type="button"
              disabled={!inTauri}
              onClick={() => onOpenPrivacy(activeStep.pane)}
              className="inline-flex items-center gap-1 rounded-md border border-sky-400/45 bg-sky-500/15 px-2 py-1 text-[10px] font-medium text-sky-100 hover:bg-sky-500/25 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-sky-400/70 disabled:cursor-not-allowed disabled:opacity-50"
            >
              <ExternalLink aria-hidden="true" className="h-3 w-3 shrink-0" />
              <span>{t('readiness.guide.openAgain')}</span>
            </button>
            <button
              type="button"
              disabled={!inTauri || busy}
              onClick={() => void handleReveal()}
              className="inline-flex items-center gap-1 rounded-md border border-slate-700 bg-slate-900/75 px-2 py-1 text-[10px] font-medium text-slate-200 hover:bg-slate-800 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-sky-400/70 disabled:cursor-not-allowed disabled:opacity-50"
            >
              <FolderOpen aria-hidden="true" className="h-3 w-3 shrink-0" />
              <span>{t('readiness.guide.finderShort')}</span>
            </button>
            {activeStep.requiresRelaunch && (
              <button
                type="button"
                disabled={!inTauri || busy}
                onClick={() => void handleRelaunch()}
                className="inline-flex items-center gap-1 rounded-md border border-amber-400/50 bg-amber-500/20 px-2 py-1 text-[10px] font-medium text-amber-100 hover:bg-amber-500/30 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-amber-400/70 disabled:cursor-not-allowed disabled:opacity-50"
              >
                <RotateCw aria-hidden="true" className="h-3 w-3 shrink-0" />
                <span>{t('readiness.guide.relaunchShort')}</span>
              </button>
            )}
          </div>
        </div>
      </div>
    </section>
  );
}
