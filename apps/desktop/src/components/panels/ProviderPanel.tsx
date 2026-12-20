import type { ProviderKind, ProviderStatus, TranslateFn } from '../../lib/types';

interface ProviderPanelProps {
  open: boolean;
  onToggleOpen: () => void;
  status: ProviderStatus | null;
  kind: ProviderKind;
  setKind: (k: ProviderKind) => void;
  model: string;
  setModel: (m: string) => void;
  baseUrl: string;
  setBaseUrl: (u: string) => void;
  apiKey: string;
  setApiKey: (k: string) => void;
  onSave: () => void;
  t: TranslateFn;
}

export function ProviderPanel({
  open,
  onToggleOpen,
  status,
  kind,
  setKind,
  model,
  setModel,
  baseUrl,
  setBaseUrl,
  apiKey,
  setApiKey,
  onSave,
  t,
}: ProviderPanelProps) {
  return (
    <section className="rounded-xl border border-slate-800/80 bg-slate-900/70 p-3 text-[11px]">
      <button
        type="button"
        onClick={onToggleOpen}
        className="flex w-full items-center justify-between text-left"
      >
        <h2 className="font-medium text-slate-200">{t('provider.title')}</h2>
        <span className="truncate pl-2 font-mono text-[10px] text-sky-300">
          {status
            ? t('provider.active', { kind: status.kind, model: status.model })
            : t('provider.notConfigured')}
        </span>
      </button>
      {open && (
        <div className="mt-2.5 flex flex-col gap-1.5">
          <div className="flex gap-1.5">
            <select
              aria-label={t('provider.kind')}
              value={kind}
              onChange={(e) => setKind(e.target.value as ProviderKind)}
              className="rounded-md border border-slate-700 bg-slate-950 px-2 py-1 text-[10px] text-slate-200"
            >
              <option value="openai-compat">{t('provider.kindCompat')}</option>
              <option value="openai">{t('provider.kindOpenai')}</option>
              <option value="anthropic">{t('provider.kindAnthropic')}</option>
              <option value="gemini">{t('provider.kindGemini')}</option>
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
            value={baseUrl}
            onChange={(e) => setBaseUrl(e.target.value)}
            placeholder={t('provider.baseUrl')}
            className="rounded-md border border-slate-700 bg-slate-950 px-2 py-1 text-[10px] text-slate-100 placeholder:text-slate-500"
          />
          <div className="flex gap-1.5">
            <input
              type="password"
              value={apiKey}
              onChange={(e) => setApiKey(e.target.value)}
              placeholder={status?.has_api_key ? t('provider.keySet') : t('provider.apiKey')}
              autoComplete="off"
              className="min-w-0 flex-1 rounded-md border border-slate-700 bg-slate-950 px-2 py-1 text-[10px] text-slate-100 placeholder:text-slate-500"
            />
            <button
              type="button"
              onClick={onSave}
              className="shrink-0 rounded-md border border-sky-500/40 bg-sky-500/15 px-2.5 py-1 text-[10px] font-medium text-sky-200 hover:bg-sky-500/25"
            >
              {t('provider.save')}
            </button>
          </div>
        </div>
      )}
    </section>
  );
}
