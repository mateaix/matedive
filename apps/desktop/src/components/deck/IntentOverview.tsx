import { useRef, useState } from 'react';
import {
  AlertTriangle,
  ArrowUpRight,
  CornerDownLeft,
  AppWindow,
  Loader2,
  Sparkles,
  Zap,
} from 'lucide-react';
import {
  inferPresetIdFromApiKey,
  pickPreferredBrainModel,
  slugifyProfileId,
} from '../../lib/modelHub';
import type {
  DiscoveryReport,
  LocalEngineDiscovery,
  ModelHubState,
  ProviderPreset,
  TranslateFn,
  UpsertProviderInput,
} from '../../lib/types';

interface IntentOverviewProps {
  target: string;
  output: string;
  working?: boolean;
  outputTone?: 'info' | 'error';
  outputAction?: { label: string; onClick: () => void } | null;
  hub: ModelHubState | null;
  discovery: DiscoveryReport | null;
  onQuickConnect: (input: UpsertProviderInput) => Promise<void>;
  onOpenModelHub: () => void;
  onDraft: (text: string) => void;
  t: TranslateFn;
}

const TOP_CLOUD_IDS = ['openai', 'gemini', 'anthropic', 'ollama'];
const TOP_LOCAL_IDS = ['ollama', 'lmstudio', 'vllm'];

export function IntentOverview({
  target,
  output,
  working = false,
  outputTone = 'info',
  outputAction = null,
  hub,
  discovery,
  onQuickConnect,
  onOpenModelHub,
  onDraft,
  t,
}: IntentOverviewProps) {
  const busyRef = useRef(false);
  const [selectedPresetId, setSelectedPresetId] = useState<string>('openai');
  const [apiKey, setApiKey] = useState('');
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);

  const showQuickSetup = Boolean(hub && hub.providers.length === 0);
  const keepLocal = hub?.keep_local ?? false;
  const presets = hub?.presets ?? [];
  const quickPresetIds = keepLocal ? TOP_LOCAL_IDS : TOP_CLOUD_IDS;
  const quickPresets = quickPresetIds
    .map((id) => presets.find((p) => p.id === id))
    .filter((p): p is ProviderPreset => Boolean(p));

  const effectivePresetId =
    quickPresets.some((p) => p.id === selectedPresetId)
      ? selectedPresetId
      : (quickPresets[0]?.id ?? 'ollama');
  const activePreset = presets.find((p) => p.id === effectivePresetId) ?? quickPresets[0] ?? null;
  const inferredPresetId = inferPresetIdFromApiKey(apiKey);
  const inferredPresetUnsupported =
    Boolean(inferredPresetId) && !quickPresets.some((p) => p.id === inferredPresetId);
  const keyMismatchPreset =
    Boolean(inferredPresetId) &&
    !inferredPresetUnsupported &&
    activePreset !== null &&
    inferredPresetId !== activePreset.id;
  const reachableLocal = (discovery?.local_engines ?? []).find((e) => e.reachable) ?? null;
  const detectedEnv = (discovery?.env_presets ?? hub?.detected_env_presets ?? [])
    .map((h) => ({ hint: h, preset: presets.find((p) => p.id === h.preset_id) }))
    .find(
      (x): x is { hint: typeof x.hint; preset: ProviderPreset } =>
        Boolean(x.preset) && (!keepLocal || Boolean(x.preset?.is_local)),
    );

  const connectLocal = async (engine: LocalEngineDiscovery) => {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusy(true);
    setErr(null);
    const preset = presets.find((p) => p.id === engine.preset_id);
    const chosenModel = pickPreferredBrainModel(engine.models, preset?.default_model ?? 'default');
    try {
      await onQuickConnect({
        id: slugifyProfileId(engine.preset_id, []),
        name: engine.name,
        preset_id: engine.preset_id,
        kind: preset?.kind ?? 'openai-compat',
        base_url: engine.base_url,
        default_model: chosenModel,
        models: engine.models.length > 0 ? engine.models : [chosenModel],
        api_key: null,
        api_key_env: null,
        is_local: true,
        coordinate_space: preset?.coordinate_space ?? 'pixel',
        auto_wire_roles: true,
      });
      setApiKey('');
    } catch (e) {
      setApiKey('');
      setErr(String(e));
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  };

  const connectPreset = async (preset: ProviderPreset, keyValue: string | null) => {
    if (busyRef.current) return;
    if (preset.is_local) {
      const matched = (discovery?.local_engines ?? []).find(
        (e) => e.reachable && e.preset_id === preset.id,
      );
      if (matched) {
        await connectLocal(matched);
        return;
      }
    }
    busyRef.current = true;
    setBusy(true);
    setErr(null);
    try {
      await onQuickConnect({
        id: slugifyProfileId(preset.id, []),
        name: preset.name,
        preset_id: preset.id,
        kind: preset.kind,
        base_url: preset.default_base_url,
        default_model: preset.default_model,
        models: [
          preset.default_model,
          ...(preset.live_model ? [preset.live_model] : []),
          ...(preset.stt_model ? [preset.stt_model] : []),
        ],
        api_key: keyValue,
        api_key_env: null,
        is_local: preset.is_local,
        coordinate_space: preset.coordinate_space,
        auto_wire_roles: true,
      });
      setApiKey('');
    } catch (e) {
      setApiKey('');
      setErr(String(e));
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  };

  return (
    <>
      <div className="intent-hero">
        <div className="deck-eyebrow">{t('deck.eyebrow')}</div>
        <h2>{t('deck.title')}</h2>
        <p>{t('deck.subtitle')}</p>
        <div className="intent-target"><AppWindow aria-hidden="true" size={13} /><span>{target}</span></div>
      </div>

      {output && (
        <div
          className={`deck-output${working ? ' deck-output--working' : outputTone === 'error' ? ' deck-output--error' : ''}`}
          role={!working && outputTone === 'error' ? 'alert' : 'status'}
        >
          {working ? (
            <Loader2
              aria-hidden="true"
              size={14}
              className="mt-0.5 shrink-0 animate-spin text-sky-300"
            />
          ) : outputTone === 'error' ? (
            <AlertTriangle
              aria-hidden="true"
              size={14}
              className="mt-0.5 shrink-0 text-rose-300"
            />
          ) : null}
          <div className="min-w-0 flex-1 space-y-2">
            <div className="whitespace-pre-wrap break-words">{output}</div>
            {!working && outputAction && (
              <button
                type="button"
                className="deck-output-action"
                onClick={outputAction.onClick}
              >
                {outputAction.label}
              </button>
            )}
          </div>
        </div>
      )}

      {showQuickSetup && (
        <section className="deck-card space-y-2 border-sky-500/35 bg-sky-500/5">
          <div className="flex items-center justify-between gap-2">
            <h2 className="flex items-center gap-1.5 text-[11px] font-medium text-sky-100">
              <Sparkles aria-hidden="true" size={13} className="text-sky-300" />
              {t('models.quickSetupTitle')}
            </h2>
            <button
              type="button"
              onClick={onOpenModelHub}
              className="text-[10px] text-sky-300 hover:underline"
            >
              {t('models.moreProviders')}
            </button>
          </div>
          <p className="text-[10px] text-slate-300">{t('models.quickSetupDesc')}</p>

          {(reachableLocal || detectedEnv) && (
            <div className="flex flex-wrap gap-1.5">
              {reachableLocal && (
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void connectLocal(reachableLocal)}
                  className="flex items-center gap-1 rounded-md border border-emerald-500/40 bg-emerald-500/15 px-2 py-1 text-[10px] font-medium text-emerald-100 hover:bg-emerald-500/25 disabled:opacity-40"
                >
                  <Zap aria-hidden="true" size={11} />
                  {t('models.enableLocal', {
                    name: reachableLocal.name,
                    count: reachableLocal.models.length,
                  })}
                </button>
              )}
              {detectedEnv && (
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void connectPreset(detectedEnv.preset, null)}
                  className="flex items-center gap-1 rounded-md border border-sky-500/40 bg-sky-500/15 px-2 py-1 text-[10px] font-medium text-sky-100 hover:bg-sky-500/25 disabled:opacity-40"
                >
                  <Zap aria-hidden="true" size={11} />
                  {t('models.enableEnv', {
                    name: detectedEnv.preset.name,
                    env: detectedEnv.hint.env_var,
                  })}
                </button>
              )}
            </div>
          )}

          {quickPresets.length > 0 && activePreset && (
            <div className="space-y-1.5">
              <div className="flex flex-wrap gap-1">
                {quickPresets.map((p) => (
                  <button
                    key={p.id}
                    type="button"
                    aria-pressed={p.id === activePreset.id}
                    onClick={() => setSelectedPresetId(p.id)}
                    className={`rounded-md border px-2 py-0.5 text-[10px] ${
                      p.id === activePreset.id
                        ? 'border-sky-400 bg-sky-500/20 text-sky-100'
                        : 'border-slate-700 bg-slate-900 text-slate-300 hover:border-slate-500'
                    }`}
                  >
                    {p.name}
                  </button>
                ))}
              </div>
              <div className="flex gap-1.5">
                {!activePreset.is_local && (
                  <input
                    type="password"
                    autoComplete="off"
                    aria-label={t('provider.apiKey')}
                    value={apiKey}
                    onChange={(e) => {
                      const val = e.target.value;
                      setApiKey(val);
                      const inferred = inferPresetIdFromApiKey(val);
                      if (inferred && quickPresets.some((p) => p.id === inferred)) {
                        setSelectedPresetId(inferred);
                      }
                    }}
                    placeholder={t('models.pasteKeyPlaceholder', { name: activePreset.name })}
                    className="min-w-0 flex-1 rounded-md border border-slate-700 bg-slate-950 px-2 py-1 text-[10px] text-slate-100 placeholder:text-slate-500"
                  />
                )}
                <button
                  type="button"
                  disabled={
                    busy ||
                    inferredPresetUnsupported ||
                    keyMismatchPreset ||
                    (!activePreset.is_local && !apiKey.trim())
                  }
                  onClick={() =>
                    void connectPreset(
                      activePreset,
                      activePreset.is_local ? null : apiKey.trim(),
                    )
                  }
                  className="shrink-0 rounded-md border border-sky-400/50 bg-sky-500/25 px-2.5 py-1 text-[10px] font-medium text-sky-50 hover:bg-sky-500/35 disabled:opacity-40"
                >
                  {busy ? '…' : t('models.connectStart')}
                </button>
              </div>
              {(inferredPresetUnsupported || keyMismatchPreset) && (
                <p role="alert" className="text-[10px] text-amber-300">
                  {t('models.keyMismatchWarning', {
                    preset: inferredPresetId ?? '',
                  })}
                </p>
              )}
            </div>
          )}

          {err && (
            <p role="alert" className="text-[10px] text-rose-300">
              {err}
            </p>
          )}
        </section>
      )}

      <section className="deck-card intent-starters">
        <div className="deck-section-heading"><h2>{t('deck.startTitle')}</h2><CornerDownLeft aria-hidden="true" size={13} /></div>
        <div className="intent-suggestions">
          {['scroll', 'zoom', 'undo'].map((key) => (
            <button type="button" key={key} onClick={() => onDraft({ scroll: 'scroll down', zoom: 'zoom in', undo: 'undo' }[key]!)}>
              {t(`deck.example.${key}`)}<ArrowUpRight aria-hidden="true" size={13} />
            </button>
          ))}
        </div>
        <p className="deck-help">{t('deck.draftHint')}</p>
      </section>
    </>
  );
}
