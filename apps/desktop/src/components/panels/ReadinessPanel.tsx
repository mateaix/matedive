import { useEffect, useId, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import {
  AlertTriangle,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  ExternalLink,
  FolderOpen,
  RotateCw,
  ShieldCheck,
  Sparkles,
  Stethoscope,
  XCircle,
} from 'lucide-react';
import { isTauriHost } from '../../lib/overlayMath';
import {
  computePermissionGuideSteps,
  computeReadinessSummary,
  formatDiagnosticError,
  guideStepForPane,
  isDiagnosticReport,
  nextMissingGuideStep,
  summarizeDiagnostics,
  summarizePlatformCapabilities,
  type PermissionGuideStepId,
  type PrivacyPane,
} from '../../lib/readiness';
import type {
  DiagnosticReport,
  MacPermissions,
  PlatformCapabilities,
  TranslateFn,
} from '../../lib/types';

interface ReadinessPanelProps {
  perms: MacPermissions | null;
  isMacos: boolean;
  keepLocal: boolean;
  capabilities?: PlatformCapabilities | null;
  onRefresh: () => void;
  onPollPermissions?: () => void;
  onOpenPrivacy: (pane: PrivacyPane) => void;
  onStartDockGuide?: (pane: PrivacyPane) => void;
  t: TranslateFn;
}

export function ReadinessPanel({
  perms,
  isMacos,
  keepLocal,
  capabilities = null,
  onRefresh,
  onPollPermissions,
  onOpenPrivacy,
  onStartDockGuide,
  t,
}: ReadinessPanelProps) {
  const bodyId = useId();
  const permsLoaded = perms !== null;
  const summary = computeReadinessSummary(perms);
  const guideSteps = computePermissionGuideSteps(perms);
  const [open, setOpen] = useState(false);
  const userToggledRef = useRef(false);
  const prevAllGrantedRef = useRef<boolean | null>(null);
  const busyRef = useRef(false);
  const mountedRef = useRef(true);
  const [running, setRunning] = useState(false);
  const [diagError, setDiagError] = useState<string | null>(null);
  const [report, setReport] = useState<DiagnosticReport | null>(null);
  const [guiding, setGuiding] = useState(false);
  const [activeStepId, setActiveStepId] = useState<PermissionGuideStepId | null>(null);
  const [guideNote, setGuideNote] = useState<{ tone: 'info' | 'error'; text: string } | null>(null);
  const [justCompleted, setJustCompleted] = useState(false);
  const [actionBusy, setActionBusy] = useState(false);
  const prevStepGrantedRef = useRef<{ id: PermissionGuideStepId; granted: boolean } | null>(null);
  const pollRef = useRef(onPollPermissions ?? onRefresh);
  const refreshRef = useRef(onRefresh);
  const openPrivacyRef = useRef(onOpenPrivacy);
  const inTauri = isTauriHost();

  pollRef.current = onPollPermissions ?? onRefresh;
  refreshRef.current = onRefresh;
  openPrivacyRef.current = onOpenPrivacy;

  const activeStep =
    (activeStepId ? guideSteps.find((s) => s.id === activeStepId) : undefined) ??
    nextMissingGuideStep(perms);
  const activeStepIndex = activeStep
    ? guideSteps.findIndex((s) => s.id === activeStep.id) + 1
    : guideSteps.length;

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  useEffect(() => {
    if (!permsLoaded) return;
    const prev = prevAllGrantedRef.current;
    prevAllGrantedRef.current = summary.allGranted;
    // Re-expand automatically on first load when missing perms OR when a permission is revoked.
    if (prev === true && !summary.allGranted) {
      userToggledRef.current = false;
      setJustCompleted(false);
      setOpen(true);
      return;
    }
    if (!userToggledRef.current) {
      setOpen(!summary.allGranted);
    }
  }, [permsLoaded, summary.allGranted]);

  // Lightweight permission polling + focus refresh ONLY while actively guiding setup.
  useEffect(() => {
    if (!isMacos || !inTauri || !open || !guiding || summary.allGranted) return;
    const poll = () => pollRef.current();
    const id = window.setInterval(poll, 1200);
    window.addEventListener('focus', poll);
    return () => {
      window.clearInterval(id);
      window.removeEventListener('focus', poll);
    };
  }, [isMacos, inTauri, open, guiding, summary.allGranted]);

  // Auto-advance exactly once when the currently guided permission flips false -> true.
  useEffect(() => {
    if (!open || !guiding || !permsLoaded) {
      prevStepGrantedRef.current = null;
      return;
    }
    if (summary.allGranted) {
      setGuiding(false);
      setActiveStepId(null);
      setGuideNote(null);
      setJustCompleted(true);
      prevStepGrantedRef.current = null;
      refreshRef.current();
      return;
    }
    if (!activeStep) return;
    const prev = prevStepGrantedRef.current;
    prevStepGrantedRef.current = { id: activeStep.id, granted: activeStep.granted };
    if (prev && prev.id === activeStep.id && !prev.granted && activeStep.granted) {
      refreshRef.current();
      const next = nextMissingGuideStep(perms);
      if (next) {
        setGuideNote(null);
        setActiveStepId(next.id);
        prevStepGrantedRef.current = { id: next.id, granted: next.granted };
        openPrivacyRef.current(next.pane);
      } else {
        setGuiding(false);
        setActiveStepId(null);
        setJustCompleted(true);
      }
    }
  }, [guiding, permsLoaded, perms, activeStep, summary.allGranted]);

  const startGuideFor = (pane: PrivacyPane) => {
    if (onStartDockGuide) {
      onStartDockGuide(pane);
      return;
    }
    const stepId = guideStepForPane(pane);
    setJustCompleted(false);
    setGuideNote(null);
    setGuiding(true);
    setActiveStepId(stepId);
    const step = guideSteps.find((s) => s.id === stepId);
    prevStepGrantedRef.current = step ? { id: step.id, granted: step.granted } : null;
    onOpenPrivacy(pane);
  };

  const handleRevealApp = async () => {
    if (!inTauri || actionBusy) return;
    setActionBusy(true);
    try {
      await invoke<string>('reveal_app_in_finder');
      if (mountedRef.current) {
        setGuideNote({ tone: 'info', text: t('readiness.guide.revealedHint') });
      }
    } catch (err) {
      if (mountedRef.current) {
        setGuideNote({ tone: 'error', text: formatDiagnosticError(err) });
      }
    } finally {
      if (mountedRef.current) setActionBusy(false);
    }
  };

  const handleRelaunch = async () => {
    if (!inTauri || actionBusy) return;
    setActionBusy(true);
    try {
      await invoke('relaunch_app');
    } catch (err) {
      if (mountedRef.current) {
        setGuideNote({ tone: 'error', text: formatDiagnosticError(err) });
        setActionBusy(false);
      }
    }
  };

  const handleRunDiagnostics = async () => {
    if (busyRef.current || !inTauri) return;
    busyRef.current = true;
    setRunning(true);
    setDiagError(null);
    try {
      const next = await invoke<unknown>('run_diagnostics');
      if (!mountedRef.current) return;
      if (!isDiagnosticReport(next)) {
        setDiagError('Invalid diagnostics report payload');
        return;
      }
      setReport(next);
      onRefresh();
    } catch (err) {
      if (mountedRef.current) {
        setDiagError(formatDiagnosticError(err));
      }
    } finally {
      busyRef.current = false;
      if (mountedRef.current) {
        setRunning(false);
      }
    }
  };

  const counts = report ? summarizeDiagnostics(report) : null;

  return (
    <section className="rounded-xl border border-slate-800/80 bg-slate-900/70 p-3 text-[11px]">
      <button
        type="button"
        aria-expanded={open}
        aria-controls={bodyId}
        onClick={() => {
          if (permsLoaded) {
            userToggledRef.current = true;
          }
          setOpen((v) => !v);
        }}
        className="flex w-full items-center justify-between gap-2 rounded text-left focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-sky-400/70"
      >
        <div className="flex min-w-0 items-center gap-1.5">
          {open ? (
            <ChevronDown aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-slate-400" />
          ) : (
            <ChevronRight aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-slate-400" />
          )}
          <span className="truncate font-medium text-slate-200">{t('readiness.title')}</span>
        </div>
        {isMacos && permsLoaded && (
          <span
            className={`shrink-0 whitespace-nowrap rounded-full border px-2 py-0.5 text-[10px] font-medium ${
              summary.allGranted
                ? 'border-emerald-500/40 bg-emerald-500/15 text-emerald-300'
                : 'border-amber-500/40 bg-amber-500/10 text-amber-300'
            }`}
          >
            {summary.allGranted ? t('readiness.ready') : t('readiness.setupNeeded')} ·{' '}
            {t('readiness.count', { granted: summary.grantedCount, total: summary.totalCount })}
          </span>
        )}
      </button>

      {open && (
        <div id={bodyId} className="mt-2.5 space-y-2.5">
          {isMacos && (
            <div className="grid grid-cols-2 gap-1.5">
              {summary.items.map((item) => {
                const label = t(item.labelKey);
                const stateText = item.granted ? t('readiness.ready') : t('readiness.setupNeeded');
                return (
                  <button
                    key={item.id}
                    type="button"
                    disabled={!inTauri}
                    aria-label={`${label}: ${stateText}`}
                    onClick={() => {
                      if (item.granted) {
                        onOpenPrivacy(item.pane);
                      } else {
                        startGuideFor(item.pane);
                      }
                    }}
                    className={`flex items-center justify-between gap-1 rounded-md border px-2 py-1.5 text-[10px] font-medium transition focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-sky-400/70 disabled:cursor-not-allowed disabled:opacity-50 ${
                      item.granted
                        ? 'border-emerald-500/40 bg-emerald-500/12 text-emerald-200'
                        : 'border-amber-500/40 bg-amber-500/10 text-amber-200 hover:bg-amber-500/20'
                    }`}
                  >
                    <span className="truncate">{label}</span>
                    {item.granted ? (
                      <CheckCircle2
                        aria-hidden="true"
                        className="h-3 w-3 shrink-0 text-emerald-400"
                      />
                    ) : (
                      <AlertTriangle
                        aria-hidden="true"
                        className="h-3 w-3 shrink-0 text-amber-400"
                      />
                    )}
                  </button>
                );
              })}
            </div>
          )}

          {isMacos && permsLoaded && !summary.allGranted && activeStep && (
            onStartDockGuide ? (
              <button
                type="button"
                disabled={!inTauri}
                onClick={() => startGuideFor(activeStep.pane)}
                className="flex w-full items-center justify-between gap-2 rounded-lg border border-sky-400/45 bg-sky-500/15 px-3 py-2 text-[11px] font-medium text-sky-100 transition hover:bg-sky-500/25 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-sky-400/70 disabled:cursor-not-allowed disabled:opacity-50"
              >
                <span className="inline-flex min-w-0 items-center gap-1.5">
                  <Sparkles aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-sky-300" />
                  <span className="truncate">{t('readiness.guide.start')}</span>
                </span>
                <ExternalLink aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-sky-300/80" />
              </button>
            ) : (
              <div className="space-y-2 rounded-lg border border-sky-500/35 bg-sky-500/8 p-2.5">
                <div className="flex items-center justify-between gap-2">
                  <div className="flex min-w-0 items-center gap-1.5 text-[10px] font-medium text-sky-200">
                    <Sparkles aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-sky-300" />
                    <span className="truncate">{t('readiness.guide.title')}</span>
                  </div>
                  <div className="flex shrink-0 items-center gap-1.5">
                    {guiding && (
                      <span className="inline-flex items-center gap-1 rounded-full border border-sky-400/40 bg-sky-400/15 px-1.5 py-0.5 text-[9px] text-sky-200">
                        <span
                          aria-hidden="true"
                          className="h-1.5 w-1.5 rounded-full bg-sky-300 motion-safe:animate-pulse"
                        />
                        {t('readiness.guide.waiting')}
                      </span>
                    )}
                    <span className="rounded border border-slate-700 bg-slate-900/80 px-1.5 py-0.5 font-mono text-[9px] text-slate-300">
                      {t('readiness.guide.stepProgress', {
                        step: activeStepIndex,
                        total: guideSteps.length,
                      })}
                    </span>
                  </div>
                </div>

                <div className="space-y-0.5">
                  <p className="text-[10px] font-semibold text-slate-100">{t(activeStep.titleKey)}</p>
                  <p className="text-[10px] leading-relaxed text-slate-300">{t(activeStep.hintKey)}</p>
                </div>

                <div className="flex flex-wrap items-center gap-1.5">
                  <button
                    type="button"
                    disabled={!inTauri}
                    onClick={() => startGuideFor(activeStep.pane)}
                    className="inline-flex items-center gap-1 rounded-md border border-sky-400/50 bg-sky-500/20 px-2 py-1 text-[10px] font-medium text-sky-100 hover:bg-sky-500/30 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-sky-400/70 disabled:cursor-not-allowed disabled:opacity-50"
                  >
                    <ExternalLink aria-hidden="true" className="h-3 w-3 shrink-0" />
                    <span>{guiding ? t('readiness.guide.openAgain') : t('readiness.guide.start')}</span>
                  </button>
                  <button
                    type="button"
                    disabled={!inTauri || actionBusy}
                    onClick={() => void handleRevealApp()}
                    className="inline-flex items-center gap-1 rounded-md border border-slate-700 bg-slate-900/70 px-2 py-1 text-[10px] font-medium text-slate-200 hover:bg-slate-800 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-sky-400/70 disabled:cursor-not-allowed disabled:opacity-50"
                  >
                    <FolderOpen aria-hidden="true" className="h-3 w-3 shrink-0" />
                    <span>{t('readiness.guide.revealApp')}</span>
                  </button>
                  {activeStep.requiresRelaunch && (
                    <button
                      type="button"
                      disabled={!inTauri || actionBusy}
                      onClick={() => void handleRelaunch()}
                      className="inline-flex items-center gap-1 rounded-md border border-amber-400/40 bg-amber-500/15 px-2 py-1 text-[10px] font-medium text-amber-200 hover:bg-amber-500/25 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-amber-400/70 disabled:cursor-not-allowed disabled:opacity-50"
                    >
                      <RotateCw aria-hidden="true" className="h-3 w-3 shrink-0" />
                      <span>{t('readiness.guide.relaunch')}</span>
                    </button>
                  )}
                  {guiding && (
                    <button
                      type="button"
                      onClick={() => {
                        setGuiding(false);
                        setActiveStepId(null);
                        setGuideNote(null);
                      }}
                      className="ml-auto px-1.5 py-0.5 text-[10px] text-slate-400 hover:text-slate-200 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-sky-400/70"
                    >
                      {t('readiness.guide.stop')}
                    </button>
                  )}
                </div>

                {guideNote && (
                  <p
                    role={guideNote.tone === 'error' ? 'alert' : 'status'}
                    className={`rounded border px-2 py-1 text-[10px] leading-relaxed ${
                      guideNote.tone === 'error'
                        ? 'border-rose-500/40 bg-rose-500/10 text-rose-200'
                        : 'border-emerald-500/30 bg-emerald-500/10 text-emerald-200'
                    }`}
                  >
                    {guideNote.text}
                  </p>
                )}
              </div>
            )
          )}

          {isMacos && permsLoaded && summary.allGranted && justCompleted && (
            <div
              role="status"
              className="flex items-center gap-1.5 rounded-lg border border-emerald-500/40 bg-emerald-500/12 px-2.5 py-2 text-[10px] font-medium text-emerald-200"
            >
              <CheckCircle2 aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-emerald-400" />
              <span>{t('readiness.guide.allDone')}</span>
            </div>
          )}

          <details className="group rounded-lg border border-slate-800/70 bg-slate-950/40 px-2 py-1.5">
            <summary className="cursor-pointer select-none text-[10px] font-medium text-slate-400 transition hover:text-slate-200 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-sky-400/70">
              {t('readiness.runDiagnostics')}
            </summary>
            <div className="mt-2 space-y-2">
              {capabilities && (
                <div className="flex flex-wrap gap-1" aria-label={t('readiness.cap.label')}>
                  <span className="rounded border border-sky-500/30 bg-sky-500/10 px-1.5 py-0.5 font-mono text-[9px] text-sky-200">
                    {capabilities.display_server
                      ? `${capabilities.platform}:${capabilities.display_server}`
                      : capabilities.platform}
                  </span>
                  {summarizePlatformCapabilities(capabilities).map((badge) => {
                    const label = t(badge.labelKey);
                    return (
                      <span
                        key={badge.id}
                        aria-label={`${label}: ${badge.supported ? t('readiness.ready') : t('readiness.setupNeeded')}`}
                        className={`rounded border px-1.5 py-0.5 font-mono text-[9px] ${
                          badge.supported
                            ? 'border-emerald-500/30 bg-emerald-500/10 text-emerald-300'
                            : 'border-slate-800 bg-slate-950/60 text-slate-500'
                        }`}
                      >
                        <span aria-hidden="true">{badge.supported ? '✓ ' : '– '}</span>
                        {label}
                      </span>
                    );
                  })}
                </div>
              )}

              <div className="rounded-lg border border-slate-800 bg-slate-950/70 p-2">
                <div className="mb-1 flex items-center justify-between gap-2">
                  <div className="flex min-w-0 items-center gap-1 text-[10px] font-medium text-slate-200">
                    <ShieldCheck aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-sky-400" />
                    <span className="truncate">{t('readiness.privacyTitle')}</span>
                  </div>
                  <span
                    className={`shrink-0 whitespace-nowrap rounded px-1.5 py-0.5 text-[9px] font-semibold ${
                      keepLocal
                        ? 'bg-emerald-500/20 text-emerald-300'
                        : 'bg-slate-800 text-slate-300'
                    }`}
                  >
                    {keepLocal ? t('readiness.keepLocalOn') : t('readiness.keepLocalOff')}
                  </span>
                </div>
                <p className="text-[10px] leading-relaxed text-slate-400">
                  {t('readiness.privacyNote')}
                </p>
              </div>

              <div className="flex flex-wrap items-center justify-between gap-2">
                <button
                  type="button"
                  disabled={running || !inTauri}
                  aria-busy={running}
                  onClick={() => void handleRunDiagnostics()}
                  className="flex shrink-0 items-center gap-1.5 rounded-md border border-sky-500/40 bg-sky-500/15 px-2.5 py-1 text-[10px] font-medium text-sky-200 hover:bg-sky-500/25 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-sky-400/70 disabled:cursor-not-allowed disabled:opacity-50"
                >
                  <Stethoscope aria-hidden="true" className="h-3.5 w-3.5 shrink-0" />
                  <span>{running ? t('readiness.running') : t('readiness.runDiagnostics')}</span>
                </button>
                {counts && (
                  <span aria-live="polite" className="font-mono text-[10px] text-slate-400">
                    {t('readiness.diagSummary', {
                      pass: counts.passCount,
                      warn: counts.warnCount,
                      fail: counts.failCount,
                    })}
                  </span>
                )}
              </div>

              {diagError && (
                <p
                  role="alert"
                  className="rounded-md border border-rose-500/40 bg-rose-500/10 px-2 py-1 text-[10px] text-rose-200"
                >
                  {diagError}
                </p>
              )}

              {report && (
                <ul
                  aria-live="polite"
                  className="max-h-40 space-y-1 overflow-y-auto rounded-lg border border-slate-800/80 bg-slate-950/60 p-2"
                >
                  {report.checks.map((chk, idx) => (
                    <li key={`${chk.name}-${idx}`} className="flex items-start gap-1.5 text-[10px]">
                      {chk.status === 'pass' ? (
                        <CheckCircle2
                          aria-hidden="true"
                          className="mt-0.5 h-3 w-3 shrink-0 text-emerald-400"
                        />
                      ) : chk.status === 'warn' ? (
                        <AlertTriangle
                          aria-hidden="true"
                          className="mt-0.5 h-3 w-3 shrink-0 text-amber-400"
                        />
                      ) : (
                        <XCircle
                          aria-hidden="true"
                          className="mt-0.5 h-3 w-3 shrink-0 text-rose-400"
                        />
                      )}
                      <div className="min-w-0 flex-1">
                        <span className="font-mono font-medium text-slate-200">{chk.name}</span>
                        <span className="ml-1.5 text-slate-400 [overflow-wrap:anywhere]">
                          {chk.detail}
                        </span>
                      </div>
                    </li>
                  ))}
                </ul>
              )}
            </div>
          </details>
        </div>
      )}
    </section>
  );
}
