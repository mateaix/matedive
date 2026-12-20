import { PauseCircle, Play, X } from 'lucide-react';
import type { TranslateFn } from '../../lib/types';

interface TakeoverBannerProps {
  preview: string | null;
  hasPausedTask: boolean;
  busy: boolean;
  killed: boolean;
  t: TranslateFn;
  onResume: () => void;
  onDismiss: () => void;
}

export function TakeoverBanner({
  preview,
  hasPausedTask,
  busy,
  killed,
  t,
  onResume,
  onDismiss,
}: TakeoverBannerProps) {
  return (
    <div className="mt-2 rounded-lg border border-sky-400/45 bg-sky-500/10 p-2 text-[10px]">
      <div className="flex items-center gap-1.5 font-semibold text-sky-200">
        <PauseCircle className="h-3.5 w-3.5 shrink-0 text-sky-300" />
        <span>{t('takeover.title')}</span>
      </div>
      <p className="mt-0.5 text-sky-100/80">{t('takeover.subtitle')}</p>
      {preview && (
        <p className="mt-1 truncate rounded bg-slate-950/60 px-1.5 py-0.5 font-mono text-[10px] text-slate-200">
          {preview}
        </p>
      )}
      <div className="mt-2 flex gap-1.5">
        {hasPausedTask && !killed && (
          <button
            type="button"
            disabled={busy}
            onClick={onResume}
            className="inline-flex items-center gap-1 rounded border border-emerald-500/50 bg-emerald-500/20 px-2 py-0.5 font-medium text-emerald-200 hover:bg-emerald-500/30 disabled:opacity-50"
          >
            <Play className="h-2.5 w-2.5" />
            <span>{t('takeover.resume')}</span>
          </button>
        )}
        <button
          type="button"
          disabled={busy}
          onClick={onDismiss}
          className="inline-flex items-center gap-1 rounded border border-slate-600/70 bg-slate-800/80 px-2 py-0.5 font-medium text-slate-200 hover:bg-slate-700 disabled:opacity-50"
        >
          <X className="h-2.5 w-2.5" />
          <span>{t('takeover.dismiss')}</span>
        </button>
      </div>
    </div>
  );
}
