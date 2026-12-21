import { useEffect, useRef } from 'react';
import { Radio } from 'lucide-react';
import type { LiveKind, LiveTranscriptEvent, LiveUiStatus, TranslateFn } from '../../lib/types';

interface LivePanelProps {
  open: boolean;
  onToggleOpen: () => void;
  status: LiveUiStatus | null;
  kind: LiveKind;
  setKind: (k: LiveKind) => void;
  model: string;
  setModel: (m: string) => void;
  url: string;
  setUrl: (u: string) => void;
  apiKey: string;
  setApiKey: (k: string) => void;
  sendScreen: boolean;
  setSendScreen: (v: boolean) => void;
  speakAudio: boolean;
  setSpeakAudio: (v: boolean) => void;
  transcripts: LiveTranscriptEvent[];
  onToggleLive: () => void;
  onInterrupt: () => void;
  onSave: () => void;
  managedByModelHub?: boolean;
  onOpenModelHub?: () => void;
  t: TranslateFn;
}

export function LivePanel({
  open,
  onToggleOpen,
  status,
  kind,
  setKind,
  model,
  setModel,
  url,
  setUrl,
  apiKey,
  setApiKey,
  sendScreen,
  setSendScreen,
  speakAudio,
  setSpeakAudio,
  transcripts,
  onToggleLive,
  onInterrupt,
  onSave,
  managedByModelHub = false,
  onOpenModelHub,
  t,
}: LivePanelProps) {
  const prevManagedRef = useRef(managedByModelHub);
  useEffect(() => {
    if (!prevManagedRef.current && managedByModelHub) {
      setApiKey('');
    }
    prevManagedRef.current = managedByModelHub;
  }, [managedByModelHub, setApiKey]);

  return (
    <section className="rounded-xl border border-slate-800/80 bg-slate-900/70 p-3 text-[11px]">
      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-1.5 font-medium text-slate-200">
          <Radio
            className={`h-3.5 w-3.5 ${
              status?.connected ? 'animate-pulse text-emerald-400' : 'text-slate-400'
            }`}
          />
          <span>{t('live.title')}</span>
          <span
            className={`rounded px-1.5 py-0.5 text-[9px] font-medium ${
              status?.connected
                ? 'bg-emerald-500/20 text-emerald-300'
                : 'bg-slate-800 text-slate-400'
            }`}
          >
            {status?.connected ? t('live.connected') : t('live.disconnected')}
          </span>
        </div>
        <div className="flex items-center gap-1">
          <button
            type="button"
            aria-expanded={open}
            onClick={onToggleOpen}
            className="rounded border border-slate-700 px-1.5 py-0.5 text-[10px] text-slate-300 hover:bg-slate-800"
          >
            {t('live.configure')}
          </button>
          <button
            type="button"
            onClick={onToggleLive}
            className={`rounded border px-2 py-0.5 text-[10px] font-medium ${
              status?.connected
                ? 'border-rose-500/40 bg-rose-500/15 text-rose-200 hover:bg-rose-500/25'
                : 'border-emerald-500/40 bg-emerald-500/15 text-emerald-200 hover:bg-emerald-500/25'
            }`}
          >
            {status?.connected ? t('live.disconnect') : t('live.connect')}
          </button>
        </div>
      </div>

      <div className="mt-2 flex flex-wrap items-center gap-3 text-[10px] text-slate-400">
        <label className="flex items-center gap-1">
          <input
            type="checkbox"
            checked={sendScreen}
            onChange={(e) => setSendScreen(e.target.checked)}
            className="accent-sky-500"
          />
          <span>{t('live.sendScreen')}</span>
        </label>
        <label className="flex items-center gap-1">
          <input
            type="checkbox"
            checked={speakAudio}
            onChange={(e) => setSpeakAudio(e.target.checked)}
            className="accent-sky-500"
          />
          <span>{t('live.speakAudio')}</span>
        </label>
        {status?.connected && (
          <button
            type="button"
            onClick={onInterrupt}
            className="ml-auto rounded border border-amber-500/40 bg-amber-500/15 px-2 py-0.5 text-[10px] text-amber-200 hover:bg-amber-500/25"
          >
            {t('live.interrupt')}
          </button>
        )}
      </div>

      {open &&
        (managedByModelHub ? (
          <div className="mt-2 flex items-center justify-between gap-2 rounded-md border border-slate-800 bg-slate-950/60 px-2.5 py-2 text-[10px] text-slate-300">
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
          <div className="mt-2 grid gap-1.5 rounded-lg border border-slate-800 bg-slate-950/60 p-2">
          <div className="flex gap-1.5">
            <select
              value={kind}
              onChange={(e) => setKind(e.target.value as LiveKind)}
              className="rounded-md border border-slate-700 bg-slate-950 px-2 py-1 text-[10px] text-slate-200"
            >
              <option value="gemini-live">Gemini Live</option>
              <option value="openai-realtime">OpenAI Realtime</option>
            </select>
            <input
              type="text"
              value={model}
              onChange={(e) => setModel(e.target.value)}
              placeholder={t('provider.model')}
              className="min-w-0 flex-1 rounded-md border border-slate-700 bg-slate-950 px-2 py-1 text-[10px] text-slate-100 placeholder:text-slate-500"
            />
          </div>
          <input
            type="text"
            value={url}
            onChange={(e) => setUrl(e.target.value)}
            placeholder={t('live.wsUrl')}
            className="rounded-md border border-slate-700 bg-slate-950 px-2 py-1 text-[10px] text-slate-100 placeholder:text-slate-500"
          />
          <div className="flex gap-1.5">
            <input
              type="password"
              autoComplete="off"
              value={apiKey}
              onChange={(e) => setApiKey(e.target.value)}
              placeholder={status?.has_api_key ? t('provider.keySet') : t('live.apiKey')}
              className="min-w-0 flex-1 rounded-md border border-slate-700 bg-slate-950 px-2 py-1 text-[10px] text-slate-100 placeholder:text-slate-500"
            />
            <button
              type="button"
              onClick={onSave}
              className="rounded-md border border-sky-500/40 bg-sky-500/20 px-2.5 py-1 text-[10px] font-medium text-sky-200 hover:bg-sky-500/30"
            >
              {t('provider.save')}
            </button>
          </div>
        </div>
        ))}

      {(transcripts.length > 0 || status?.connected) && (
        <div className="mt-2 rounded-md border border-slate-800/80 bg-slate-950/60 p-2 font-mono text-[10px]">
          {transcripts.length === 0 ? (
            <p className="text-slate-500">{t('live.emptyTranscript')}</p>
          ) : (
            <ul className="max-h-24 space-y-0.5 overflow-y-auto text-slate-300">
              {transcripts.map((item, idx) => (
                <li key={idx} className="truncate">
                  <span className={item.role === 'user' ? 'text-sky-400' : 'text-emerald-400'}>
                    {item.role}:
                  </span>{' '}
                  {item.text}
                </li>
              ))}
            </ul>
          )}
          {status &&
            (status.usage.in_audio > 0 ||
              status.usage.out_audio > 0 ||
              status.usage.in_text > 0 ||
              (status.stats &&
                (status.stats.frames_sent > 0 || status.stats.frames_skipped > 0))) && (
              <p className="mt-1 border-t border-slate-800 pt-1 text-[9px] text-slate-500">
                tok in={status.usage.in_text}/{status.usage.in_audio}a · out=
                {status.usage.out_text}/{status.usage.out_audio}a
                {status.stats
                  ? ` · frames=${status.stats.frames_sent} skip=${status.stats.frames_skipped} crop=${status.stats.crops_sent}`
                  : ''}
              </p>
            )}
        </div>
      )}
      {status?.last_error && (
        <p role="alert" className="mt-1.5 font-mono text-[10px] text-rose-300">
          {status.last_error}
        </p>
      )}
    </section>
  );
}
