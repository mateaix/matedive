import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Globe, ShieldCheck, Terminal, Activity } from 'lucide-react';
import { useI18n, type LocaleCode } from './i18n';

interface RuntimeStatus {
  version: string;
  platform: string;
  mode: string;
  locale: LocaleCode;
  drive_consent: boolean;
  killed: boolean;
  device_id: string;
  audit_count: number;
}

const MODES: Array<{ id: string; labelKey: string }> = [
  { id: 'dry-run', labelKey: 'mode.dryRun' },
  { id: 'guide', labelKey: 'mode.guide' },
  { id: 'background', labelKey: 'mode.background' },
  { id: 'drive', labelKey: 'mode.drive' },
];

export function App() {
  const { locale, setLocale, t, locales } = useI18n();
  const [status, setStatus] = useState<RuntimeStatus | null>(null);
  const [attached, setAttached] = useState(false);
  const [prompt, setPrompt] = useState('');
  const [output, setOutput] = useState('');

  useEffect(() => {
    invoke<RuntimeStatus>('get_runtime_status')
      .then((res) => {
        setStatus(res);
        setAttached(true);
      })
      .catch(() => {
        setAttached(false);
      });
  }, []);

  const handleRun = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!prompt.trim()) return;
    try {
      const res = await invoke<string>('run_instant_command', { text: prompt });
      setOutput(res);
      const next = await invoke<RuntimeStatus>('get_runtime_status');
      setStatus(next);
    } catch (err) {
      setOutput(t('command.error', { error: String(err) }));
    }
  };

  return (
    <main className="mx-auto flex min-h-screen max-w-2xl flex-col gap-5 p-6">
      <header className="flex items-center justify-between gap-4 border-b border-slate-800 pb-4">
        <div>
          <h1 className="text-xl font-semibold tracking-tight text-white">{t('brand.name')}</h1>
          <p className="text-xs text-slate-400">{t('brand.tagline')}</p>
        </div>
        <label className="flex items-center gap-2 text-xs text-slate-300">
          <Globe className="h-4 w-4 text-sky-400" />
          <span className="sr-only">{t('locale.label')}</span>
          <select
            value={locale}
            onChange={(e) => setLocale(e.target.value as LocaleCode)}
            className="rounded-md border border-slate-700 bg-slate-900 px-2 py-1 text-xs text-slate-100"
          >
            {locales.map((l) => (
              <option key={l.code} value={l.code}>
                {l.displayName}
              </option>
            ))}
          </select>
        </label>
      </header>

      <section className="rounded-xl border border-slate-800 bg-slate-900/70 p-4">
        <div className="mb-3 flex items-center justify-between">
          <h2 className="flex items-center gap-2 text-sm font-medium text-slate-200">
            <Activity className="h-4 w-4 text-emerald-400" />
            {t('status.title')}
          </h2>
          <span
            className={`rounded-full px-2.5 py-0.5 text-[11px] font-medium ${
              attached
                ? 'bg-emerald-500/15 text-emerald-300'
                : 'bg-amber-500/15 text-amber-300'
            }`}
          >
            {attached ? t('status.connected') : t('status.browserPreview')}
          </span>
        </div>

        <dl className="grid grid-cols-2 gap-3 text-xs">
          <div>
            <dt className="text-slate-500">{t('status.version')}</dt>
            <dd className="font-mono text-slate-200">{status?.version ?? '0.1.0'}</dd>
          </div>
          <div>
            <dt className="text-slate-500">{t('status.platform')}</dt>
            <dd className="font-mono text-slate-200">{status?.platform ?? 'macos'}</dd>
          </div>
          <div>
            <dt className="text-slate-500">{t('status.governance')}</dt>
            <dd className="flex items-center gap-1 text-slate-200">
              <ShieldCheck className="h-3.5 w-3.5 text-sky-400" />
              {t('status.governanceLocal')}
            </dd>
          </div>
          <div>
            <dt className="text-slate-500">{t('status.killSwitch')}</dt>
            <dd className="text-slate-200">
              {status?.killed ? t('status.killed') : t('status.ok')}
            </dd>
          </div>
          <div>
            <dt className="text-slate-500">{t('status.mode')}</dt>
            <dd className="font-mono text-slate-200">{status?.mode ?? 'dry-run'}</dd>
          </div>
          <div>
            <dt className="text-slate-500">{t('status.auditEvents')}</dt>
            <dd className="font-mono text-slate-200">{status?.audit_count ?? 0}</dd>
          </div>
        </dl>

        <div className="mt-4 grid grid-cols-4 gap-2">
          {MODES.map((m) => {
            const active = (status?.mode ?? 'dry-run') === m.id;
            const locked = m.id === 'drive' && !status?.drive_consent;
            return (
              <div
                key={m.id}
                title={locked ? t('mode.driveLocked') : undefined}
                className={`rounded-md border px-2 py-1.5 text-center text-xs ${
                  active
                    ? 'border-sky-500 bg-sky-500/15 text-sky-200'
                    : 'border-slate-800 bg-slate-950/60 text-slate-400'
                }`}
              >
                {t(m.labelKey)}
              </div>
            );
          })}
        </div>
      </section>

      <section className="rounded-xl border border-slate-800 bg-slate-900/70 p-4">
        <form onSubmit={handleRun} className="flex gap-2">
          <input
            value={prompt}
            onChange={(e) => setPrompt(e.target.value)}
            placeholder={t('command.placeholder')}
            className="flex-1 rounded-md border border-slate-700 bg-slate-950 px-3 py-2 text-sm text-slate-100 placeholder:text-slate-500 focus:border-sky-500 focus:outline-none"
          />
          <button
            type="submit"
            className="rounded-md bg-sky-500 px-4 py-2 text-sm font-medium text-slate-950 hover:bg-sky-400"
          >
            {t('command.run')}
          </button>
        </form>
        <p className="mt-3 flex items-center gap-2 font-mono text-xs text-slate-400">
          <Terminal className="h-3.5 w-3.5" />
          {output || t('command.resultIdle')}
        </p>
      </section>
    </main>
  );
}
