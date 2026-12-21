import { useEffect, useRef } from 'react';
import type { TranslateFn, VoiceStatus } from '../../lib/types';

interface VoicePanelProps {
  open: boolean;
  onToggleOpen: () => void;
  status: VoiceStatus | null;
  sttModel: string;
  setSttModel: (m: string) => void;
  sttBaseUrl: string;
  setSttBaseUrl: (u: string) => void;
  sttApiKey: string;
  setSttApiKey: (k: string) => void;
  onSave: () => void;
  onStopSpeaking: () => void;
  managedByModelHub?: boolean;
  onOpenModelHub?: () => void;
  t: TranslateFn;
}

export function VoicePanel({
  open,
  onToggleOpen,
  status,
  sttModel,
  setSttModel,
  sttBaseUrl,
  setSttBaseUrl,
  sttApiKey,
  setSttApiKey,
  onSave,
  onStopSpeaking,
  managedByModelHub = false,
  onOpenModelHub,
  t,
}: VoicePanelProps) {
  const prevManagedRef = useRef(managedByModelHub);
  useEffect(() => {
    if (!prevManagedRef.current && managedByModelHub) {
      setSttApiKey('');
    }
    prevManagedRef.current = managedByModelHub;
  }, [managedByModelHub, setSttApiKey]);

  return (
    <section className="rounded-xl border border-slate-800/80 bg-slate-900/70 p-3 text-[11px]">
      <div className="flex items-center justify-between gap-2">
        <button
          type="button"
          aria-expanded={open}
          onClick={onToggleOpen}
          className="flex min-w-0 flex-1 items-center justify-between text-left"
        >
          <h2 className="font-medium text-slate-200">{t('voice.title')}</h2>
          <span className="truncate pl-2 font-mono text-[10px] text-emerald-300">
            {status?.mic_available ? t('voice.micReady') : t('voice.micMissing')}
            {' · '}
            {status?.stt_configured ? status.stt_model : t('voice.sttNone')}
          </span>
        </button>
        {status?.speaking && (
          <button
            type="button"
            onClick={onStopSpeaking}
            className="shrink-0 rounded border border-rose-500/40 bg-rose-500/15 px-1.5 py-0.5 text-[10px] text-rose-200 hover:bg-rose-500/25"
          >
            {t('voice.stopSpeaking')}
          </button>
        )}
      </div>
      {open &&
        (managedByModelHub ? (
          <div className="mt-2.5 flex items-center justify-between gap-2 rounded-md border border-slate-800 bg-slate-950/60 px-2.5 py-2 text-[10px] text-slate-300">
            <span>{t('models.managedInHub')}</span>
            {onOpenModelHub && (
              <button
                type="button"
                onClick={onOpenModelHub}
                className="shrink-0 rounded border border-sky-500/40 bg-sky-500/15 px-2 py-0.5 text-[10px] text-sky-200 hover:bg-sky-500/25"
              >
                {t('models.openHub')}
              </button>
            )}
          </div>
        ) : (
          <div className="mt-2.5 flex flex-col gap-1.5">
          <input
            type="text"
            value={sttModel}
            onChange={(e) => setSttModel(e.target.value)}
            placeholder={t('voice.sttModel')}
            className="rounded-md border border-slate-700 bg-slate-950 px-2 py-1 text-[10px] text-slate-100 placeholder:text-slate-500"
          />
          <input
            type="text"
            value={sttBaseUrl}
            onChange={(e) => setSttBaseUrl(e.target.value)}
            placeholder={t('voice.sttBaseUrl')}
            className="rounded-md border border-slate-700 bg-slate-950 px-2 py-1 text-[10px] text-slate-100 placeholder:text-slate-500"
          />
          <div className="flex gap-1.5">
            <input
              type="password"
              value={sttApiKey}
              onChange={(e) => setSttApiKey(e.target.value)}
              placeholder={status?.has_api_key ? t('provider.keySet') : t('voice.sttApiKey')}
              autoComplete="off"
              className="min-w-0 flex-1 rounded-md border border-slate-700 bg-slate-950 px-2 py-1 text-[10px] text-slate-100 placeholder:text-slate-500"
            />
            <button
              type="button"
              onClick={onSave}
              className="shrink-0 rounded-md border border-emerald-500/40 bg-emerald-500/15 px-2.5 py-1 text-[10px] font-medium text-emerald-200 hover:bg-emerald-500/25"
            >
              {t('voice.sttSave')}
            </button>
          </div>
        </div>
        ))}
    </section>
  );
}
