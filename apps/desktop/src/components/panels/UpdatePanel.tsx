import { ArrowDownToLine, CheckCircle2, RefreshCw, Sparkles } from 'lucide-react';
import { computePercent, formatBytes } from '../../lib/updater';
import type { DesktopUpdateInfo, DesktopUpdateProgress, TranslateFn } from '../../lib/types';

interface UpdatePanelProps {
  info: DesktopUpdateInfo | null;
  checking: boolean;
  installing: boolean;
  progress: DesktopUpdateProgress | null;
  error: string | null;
  agentBusy: boolean;
  disabled: boolean;
  onCheck: () => void;
  onInstall: () => void;
  t: TranslateFn;
}

export function UpdatePanel({
  info,
  checking,
  installing,
  progress,
  error,
  agentBusy,
  disabled,
  onCheck,
  onInstall,
  t,
}: UpdatePanelProps) {
  const currentVersion = info?.current_version ?? null;
  const hasUpdate = Boolean(info?.update_available && info?.latest_version);
  const pct =
    progress?.percent ??
    (progress ? computePercent(progress.downloaded_bytes, progress.total_bytes) : null);
  const indeterminate = installing && progress?.stage === 'downloading' && pct === null;

  let statusLabel = t('updater.status.idle');
  let statusTone = 'text-slate-400';
  if (installing) {
    if (progress?.stage === 'restarting') statusLabel = t('updater.status.restarting');
    else if (progress?.stage === 'installing') statusLabel = t('updater.status.installing');
    else statusLabel = t('updater.status.downloading');
    statusTone = 'text-sky-300';
  } else if (checking) {
    statusLabel = t('updater.status.checking');
    statusTone = 'text-sky-300';
  } else if (hasUpdate) {
    statusLabel = t('updater.status.available', { version: info?.latest_version ?? '' });
    statusTone = 'text-emerald-300';
  } else if (info && !error) {
    statusLabel = t('updater.status.upToDate');
    statusTone = 'text-emerald-400/90';
  }

  return (
    <section className="rounded-xl border border-slate-800/80 bg-slate-900/60 p-3 text-[11px]">
      <div className="flex items-center justify-between gap-2">
        <div className="min-w-0">
          <div className="flex items-center gap-1.5 font-semibold text-slate-100">
            <Sparkles className="h-3.5 w-3.5 text-sky-400" />
            <span>{t('updater.title')}</span>
            {currentVersion && (
              <span className="rounded-full bg-slate-950/70 px-1.5 py-0.5 text-[9px] font-medium text-slate-400 ring-1 ring-slate-700/70">
                v{currentVersion}
              </span>
            )}
          </div>
          <p className={`mt-1 flex items-center gap-1 text-[10px] ${statusTone}`}>
            {info && !hasUpdate && !checking && !installing && !error && (
              <CheckCircle2 className="h-3 w-3 shrink-0" />
            )}
            <span>{statusLabel}</span>
          </p>
        </div>
        <button
          type="button"
          disabled={disabled || checking || installing}
          onClick={onCheck}
          className="inline-flex shrink-0 items-center gap-1 rounded-md border border-slate-700 bg-slate-950/80 px-2.5 py-1 text-[10px] font-medium text-slate-200 transition-colors hover:border-sky-500/70 hover:text-sky-100 disabled:opacity-50"
        >
          <RefreshCw className={`h-3 w-3 ${checking ? 'animate-spin' : ''}`} />
          {t('updater.check')}
        </button>
      </div>

      {hasUpdate && info?.release_notes && (
        <pre className="mt-2 max-h-24 overflow-y-auto whitespace-pre-wrap rounded-lg bg-slate-950/70 p-2 font-sans text-[10px] leading-relaxed text-slate-300 ring-1 ring-slate-800/80">
          {info.release_notes}
        </pre>
      )}

      {installing && (
        <div className="mt-2.5 space-y-1">
          <div className="h-1.5 overflow-hidden rounded-full bg-slate-950/90 ring-1 ring-slate-800">
            <div
              className={`h-full rounded-full bg-sky-400 transition-all duration-200 ${
                indeterminate ? 'w-1/2 animate-pulse' : ''
              }`}
              style={indeterminate ? undefined : { width: `${pct ?? 100}%` }}
            />
          </div>
          {progress?.stage === 'downloading' && (
            <div className="flex items-center justify-between text-[9px] text-slate-400">
              <span>
                {formatBytes(progress.downloaded_bytes)}
                {progress.total_bytes ? ` / ${formatBytes(progress.total_bytes)}` : ''}
              </span>
              {pct !== null && <span>{pct}%</span>}
            </div>
          )}
        </div>
      )}

      {hasUpdate && !installing && (
        <div className="mt-2.5 flex items-center justify-between gap-2">
          {agentBusy ? (
            <span className="text-[10px] text-amber-300/90">{t('updater.busyHint')}</span>
          ) : (
            <span className="text-[10px] text-slate-500">{t('updater.signedHint')}</span>
          )}
          <button
            type="button"
            disabled={disabled || agentBusy || installing}
            onClick={onInstall}
            className="inline-flex shrink-0 items-center gap-1 rounded-md bg-sky-500/25 px-2.5 py-1 text-[10px] font-medium text-sky-100 ring-1 ring-sky-400/50 transition-colors hover:bg-sky-500/35 disabled:opacity-50"
          >
            <ArrowDownToLine className="h-3 w-3" />
            {t('updater.install')}
          </button>
        </div>
      )}

      {error && (
        <p className="mt-2 rounded-md bg-rose-950/40 px-2 py-1 text-[10px] text-rose-200 ring-1 ring-rose-500/30">
          {error}
        </p>
      )}
    </section>
  );
}
