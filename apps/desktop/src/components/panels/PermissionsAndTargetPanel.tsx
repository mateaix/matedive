import { useMemo, useState } from 'react';
import { Eye } from 'lucide-react';
import type { MacPermissions, ObserveSummary, TranslateFn, WindowInfo } from '../../lib/types';

interface PermissionsAndTargetPanelProps {
  perms: MacPermissions | null;
  windows: WindowInfo[];
  targetPid: string;
  observeInfo: ObserveSummary | null;
  onRefresh: () => void;
  onOpenPrivacy: (pane: 'screen' | 'accessibility' | 'input') => void;
  onTargetChange: (pid: string) => void;
  onObserve: () => void;
  t: TranslateFn;
}

export function PermissionsAndTargetPanel({
  perms,
  windows,
  targetPid,
  observeInfo,
  onRefresh,
  onOpenPrivacy,
  onTargetChange,
  onObserve,
  t,
}: PermissionsAndTargetPanelProps) {
  const [filter, setFilter] = useState('');
  const showFilter = windows.length > 5;
  const effectiveFilter = showFilter ? filter : '';
  const filteredWindows = useMemo(() => {
    const q = effectiveFilter.trim().toLowerCase();
    if (!q) return windows;
    return windows.filter(
      (w) =>
        `${w.pid}:${w.window_id}` === targetPid ||
        w.owner_name.toLowerCase().includes(q) ||
        (w.title?.toLowerCase().includes(q) ?? false),
    );
  }, [windows, effectiveFilter, targetPid]);
  const targetMissing =
    Boolean(targetPid) && !windows.some((w) => `${w.pid}:${w.window_id}` === targetPid);

  return (
    <section className="rounded-xl border border-slate-800/80 bg-slate-900/70 p-3 text-[11px]">
      <div className="mb-2 flex items-center justify-between">
        <h2 className="font-medium text-slate-200">{t('perms.title')}</h2>
        <button
          type="button"
          onClick={onRefresh}
          className="rounded border border-slate-700 px-1.5 py-0.5 text-[10px] text-slate-300 hover:border-slate-500"
        >
          {t('perms.refresh')}
        </button>
      </div>
      <div className="grid grid-cols-3 gap-1.5">
        {(
          [
            { key: 'screen', label: 'perms.screen', ok: Boolean(perms?.screen_recording) },
            { key: 'accessibility', label: 'perms.ax', ok: Boolean(perms?.accessibility) },
            { key: 'input', label: 'perms.input', ok: Boolean(perms?.listen_events) },
          ] as const
        ).map((item) => (
          <button
            key={item.key}
            type="button"
            onClick={() => onOpenPrivacy(item.key)}
            className={`rounded-md border px-2 py-1 text-[10px] font-medium ${
              item.ok
                ? 'border-emerald-500/40 bg-emerald-500/15 text-emerald-300'
                : 'border-amber-500/40 bg-amber-500/10 text-amber-300 hover:bg-amber-500/20'
            }`}
          >
            {t(item.label)}
          </button>
        ))}
      </div>
      {windows.length > 5 && (
        <input
          type="search"
          value={filter}
          onChange={(e) => setFilter(e.target.value)}
          placeholder={t('perms.searchWindow')}
          aria-label={t('perms.searchWindow')}
          className="mt-2 w-full rounded-md border border-slate-700 bg-slate-950 px-2 py-1 text-[10px] text-slate-200 placeholder:text-slate-500"
        />
      )}
      <div className="mt-2 flex gap-1.5">
        <select
          value={targetPid}
          aria-label={t('perms.targetWindow')}
          onChange={(e) => onTargetChange(e.target.value)}
          className="min-w-0 flex-1 rounded-md border border-slate-700 bg-slate-950 px-2 py-1 text-[10px] text-slate-200"
        >
          <option value="">{t('perms.fullScreen')}</option>
          {targetMissing && (
            <option value={targetPid}>PID {targetPid.split(':')[0]}</option>
          )}
          {filteredWindows.map((w) => {
            const optionVal = `${w.pid}:${w.window_id}`;
            return (
              <option key={optionVal} value={optionVal}>
                {w.owner_name}
                {w.title ? ` — ${w.title}` : ''}
              </option>
            );
          })}
        </select>
        <button
          type="button"
          onClick={onObserve}
          className="flex shrink-0 items-center gap-1 rounded-md border border-sky-500/40 bg-sky-500/15 px-2.5 py-1 text-[10px] font-medium text-sky-200 hover:bg-sky-500/25"
        >
          <Eye className="h-3 w-3" />
          {t('perms.observe')}
        </button>
      </div>
      {observeInfo && (
        <p className="mt-1.5 font-mono text-[10px] text-slate-400">
          {t('perms.summary', {
            w: observeInfo.width,
            h: observeInfo.height,
            elements: observeInfo.element_count,
            secure: observeInfo.secure_field_count,
          })}
        </p>
      )}
    </section>
  );
}
