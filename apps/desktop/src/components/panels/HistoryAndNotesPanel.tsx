import { Clock, CornerDownLeft, RotateCcw, StickyNote, Trash2 } from 'lucide-react';
import { useId, useState } from 'react';
import { isTauriHost } from '../../lib/overlayMath';
import type { AppNote, RunHistoryEntry, TranslateFn } from '../../lib/types';

interface HistoryAndNotesPanelProps {
  history: RunHistoryEntry[];
  notes: Record<string, AppNote[]>;
  disabled: boolean;
  onRerun: (prompt: string) => void;
  onFillDraft?: (prompt: string) => void;
  onClearHistory: () => void;
  onClearNotes: (appKey?: string) => void;
  onRefresh: () => void;
  t: TranslateFn;
}

export function HistoryAndNotesPanel({
  history,
  notes,
  disabled,
  onRerun,
  onFillDraft,
  onClearHistory,
  onClearNotes,
  onRefresh,
  t,
}: HistoryAndNotesPanelProps) {
  const bodyId = useId();
  const inTauri = isTauriHost();
  const [open, setOpen] = useState(false);
  const noteApps = Object.entries(notes);

  return (
    <section className="rounded-xl border border-slate-800/80 bg-slate-900/70 p-3 text-[11px]">
      <div className="flex items-center justify-between gap-2">
        <button
          type="button"
          aria-expanded={open}
          aria-controls={bodyId}
          onClick={() => {
            const next = !open;
            setOpen(next);
            if (next && inTauri) onRefresh();
          }}
          className="flex flex-1 items-center gap-1.5 text-left font-medium text-slate-200 hover:text-white"
        >
          <Clock aria-hidden="true" className="h-3.5 w-3.5 text-sky-400" />
          <span>
            {t('history.title')} ({history.length}) · {t('notes.title')} ({noteApps.length})
          </span>
        </button>
        {open && (
          <button
            type="button"
            disabled={!inTauri}
            onClick={onRefresh}
            className="rounded border border-slate-700 bg-slate-950/60 px-1.5 py-0.5 text-[10px] text-slate-300 hover:border-slate-600 hover:text-white disabled:cursor-not-allowed disabled:opacity-40"
          >
            {t('notes.refresh')}
          </button>
        )}
      </div>

      {open && (
        <div id={bodyId} className="mt-2.5 space-y-3 border-t border-slate-800/80 pt-2.5">
          <div>
            <div className="mb-1.5 flex items-center justify-between">
              <span className="font-medium text-slate-300">{t('history.title')}</span>
              {history.length > 0 && (
                <button
                  type="button"
                  disabled={!inTauri}
                  onClick={onClearHistory}
                  className="inline-flex items-center gap-1 text-[10px] text-slate-400 hover:text-rose-300 disabled:cursor-not-allowed disabled:opacity-40"
                >
                  <Trash2 aria-hidden="true" className="h-3 w-3" />
                  {t('history.clear')}
                </button>
              )}
            </div>
            {history.length === 0 ? (
              <p className="text-[10px] text-slate-500">{t('history.empty')}</p>
            ) : (
              <ul className="max-h-36 space-y-1.5 overflow-y-auto pr-0.5">
                {history.map((item) => (
                  <li
                    key={item.id}
                    className="flex items-start justify-between gap-2 rounded-lg border border-slate-800 bg-slate-950/60 p-1.5"
                  >
                    <div className="min-w-0 flex-1">
                      <p className="truncate text-[10px] text-slate-200">{item.prompt}</p>
                      <p className="mt-0.5 font-mono text-[9px] text-slate-500">
                        {item.status} · {item.mode} · {item.turns}t
                      </p>
                    </div>
                    <div className="flex shrink-0 items-center gap-1">
                      {onFillDraft && (
                        <button
                          type="button"
                          disabled={disabled}
                          onClick={() => onFillDraft(item.prompt)}
                          title={t('history.useAsDraft')}
                          aria-label={t('history.useAsDraft')}
                          className="inline-flex items-center rounded border border-slate-700 bg-slate-900 px-1.5 py-0.5 text-[10px] text-slate-300 hover:border-slate-500 hover:text-white disabled:cursor-not-allowed disabled:opacity-40"
                        >
                          <CornerDownLeft aria-hidden="true" className="h-3 w-3" />
                        </button>
                      )}
                      <button
                        type="button"
                        disabled={disabled || !inTauri}
                        onClick={() => onRerun(item.prompt)}
                        title={t('history.rerun')}
                        className="inline-flex items-center gap-1 rounded border border-slate-700 bg-slate-900 px-1.5 py-0.5 text-[10px] text-sky-300 hover:border-sky-500/60 hover:text-sky-200 disabled:cursor-not-allowed disabled:opacity-40"
                      >
                        <RotateCcw aria-hidden="true" className="h-3 w-3" />
                        {t('history.rerun')}
                      </button>
                    </div>
                  </li>
                ))}
              </ul>
            )}
          </div>

          <div className="border-t border-slate-800/80 pt-2">
            <div className="mb-1.5 flex items-center justify-between">
              <span className="inline-flex items-center gap-1 font-medium text-slate-300">
                <StickyNote aria-hidden="true" className="h-3 w-3 text-amber-300" />
                {t('notes.title')} ({t('notes.appsCount', { count: noteApps.length })})
              </span>
              {noteApps.length > 0 && (
                <button
                  type="button"
                  disabled={!inTauri}
                  onClick={() => onClearNotes()}
                  className="inline-flex items-center gap-1 text-[10px] text-slate-400 hover:text-rose-300 disabled:cursor-not-allowed disabled:opacity-40"
                >
                  <Trash2 aria-hidden="true" className="h-3 w-3" />
                  {t('notes.clearAll')}
                </button>
              )}
            </div>
            {noteApps.length === 0 ? (
              <p className="text-[10px] text-slate-500">{t('notes.empty')}</p>
            ) : (
              <ul className="max-h-32 space-y-1.5 overflow-y-auto pr-0.5">
                {noteApps.map(([appKey, items]) => (
                  <li
                    key={appKey}
                    className="rounded-lg border border-slate-800 bg-slate-950/60 p-1.5"
                  >
                    <div className="flex items-center justify-between gap-2">
                      <span className="truncate font-mono text-[10px] text-slate-300">
                        {appKey} ({items.length})
                      </span>
                      <button
                        type="button"
                        disabled={!inTauri}
                        onClick={() => onClearNotes(appKey)}
                        className="text-[10px] text-slate-400 hover:text-rose-300 disabled:cursor-not-allowed disabled:opacity-40"
                      >
                        {t('notes.clearApp')}
                      </button>
                    </div>
                    {items.slice(-2).map((n) => (
                      <p key={n.id} className="mt-0.5 truncate text-[10px] text-slate-500">
                        {n.text}
                      </p>
                    ))}
                  </li>
                ))}
              </ul>
            )}
          </div>
        </div>
      )}
    </section>
  );
}
