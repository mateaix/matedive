import { useEffect, useId, useRef, useState } from 'react';
import {
  ChevronDown,
  ChevronRight,
  Pencil,
  Plus,
  Radar,
  RefreshCw,
  Trash2,
  Zap,
} from 'lucide-react';
import {
  buildQuickSwitchBrainOptions,
  classifyModelForRole,
  filterModelsForBrain,
  isProfileBlockedByPolicy,
  pickPreferredBrainModel,
  probeStageLabel,
  profileSupportsLive,
  profileSupportsStt,
  rolesForProfile,
  secretSourceLabelKey,
  slugifyProfileId,
} from '../../lib/modelHub';
import type {
  BudgetStatus,
  CoordinateSpace,
  DiscoveryReport,
  LiveProbeResult,
  LocalEngineDiscovery,
  ModelDescriptor,
  ModelHubState,
  ModelRoutes,
  ProbeProfileInput,
  ProbeResult,
  ProviderKind,
  ProviderPreset,
  ProviderProfileView,
  ProviderStatus,
  RoleRoute,
  TranslateFn,
  TuningProfile,
  UpsertProviderInput,
} from '../../lib/types';
import { ModelPresetPicker } from './ModelPresetPicker';

interface ProviderPanelProps {
  open: boolean;
  onToggleOpen: () => void;
  status: ProviderStatus | null;
  hub: ModelHubState | null;
  discovery: DiscoveryReport | null;
  scanning: boolean;
  onScan: () => void;
  /** Returns an optional route-activation warning if save succeeded but auto-routing failed. */
  onUpsert: (input: UpsertProviderInput, activateAsBrain: boolean) => Promise<string | null>;
  onDelete: (providerId: string) => Promise<void>;
  onSetRoutes: (routes: ModelRoutes) => Promise<void>;
  onProbe: (input: ProbeProfileInput) => Promise<ProbeResult>;
  onProbeLive: (providerId: string, model: string | null) => Promise<LiveProbeResult>;
  onQuickSwitchBrain: (providerId: string) => Promise<void>;
  onSetBudgetLimit: (limitMicroUsd: number | null) => Promise<BudgetStatus>;
  onResetSpend: () => Promise<BudgetStatus>;
  onExportConfig: () => Promise<string>;
  onImportConfig: (json: string) => Promise<void>;
  t: TranslateFn;
}

export function ProviderPanel({
  open,
  onToggleOpen,
  status,
  hub,
  discovery,
  scanning,
  onScan,
  onUpsert,
  onDelete,
  onSetRoutes,
  onProbe,
  onProbeLive,
  onQuickSwitchBrain,
  onSetBudgetLimit,
  onResetSpend,
  onExportConfig,
  onImportConfig,
  t,
}: ProviderPanelProps) {
  const bodyId = useId();
  const deciderId = useId();
  const probeSeqRef = useRef(0);
  const liveProbeSeqRef = useRef(0);

  const [editorOpen, setEditorOpen] = useState(false);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [presetId, setPresetId] = useState<string | null>(null);
  const [name, setName] = useState('');
  const [kind, setKind] = useState<ProviderKind>('openai-compat');
  const [baseUrl, setBaseUrl] = useState('');
  const [model, setModel] = useState('');
  const [modelChoices, setModelChoices] = useState<string[]>([]);
  const [apiKey, setApiKey] = useState('');
  const [apiKeyEnv, setApiKeyEnv] = useState('');
  const [isLocal, setIsLocal] = useState(false);
  const [coordinateSpace, setCoordinateSpace] = useState<CoordinateSpace | null>(null);
  const [tuning, setTuning] = useState<TuningProfile>('balanced');
  const [promptCaching, setPromptCaching] = useState(true);
  const [timeoutSecs, setTimeoutSecs] = useState<number | null>(null);
  const [tuningOpen, setTuningOpen] = useState(false);
  const [ioOpen, setIoOpen] = useState(false);
  const [ioText, setIoText] = useState('');
  const [ioNotice, setIoNotice] = useState<string | null>(null);
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);
  const [budgetBusy, setBudgetBusy] = useState(false);
  const [hasExistingSecret, setHasExistingSecret] = useState(false);
  const [probing, setProbing] = useState(false);
  const [probeResult, setProbeResult] = useState<ProbeResult | null>(null);
  const [probeDescriptors, setProbeDescriptors] = useState<ModelDescriptor[] | undefined>(
    undefined,
  );
  const [autoWireRoles, setAutoWireRoles] = useState(true);
  const [liveProbing, setLiveProbing] = useState(false);
  const [liveProbeResult, setLiveProbeResult] = useState<LiveProbeResult | null>(null);
  const [cardProbeMsg, setCardProbeMsg] = useState<Record<string, ProbeResult>>({});
  const [cardProbingIds, setCardProbingIds] = useState<Record<string, boolean>>({});
  const [deletingId, setDeletingId] = useState<string | null>(null);
  const [quickBusy, setQuickBusy] = useState(false);
  const [saving, setSaving] = useState(false);
  const [deciderOpen, setDeciderOpen] = useState(false);
  const [modelDrafts, setModelDrafts] = useState<Record<string, string>>({});
  const [error, setError] = useState<string | null>(null);

  const providers = hub?.providers ?? [];
  const presets = hub?.presets ?? [];
  const routes: ModelRoutes = hub?.routes ?? {
    brain: { type: 'disabled' },
    live: { type: 'disabled' },
    stt: { type: 'disabled' },
    decider: { type: 'local' },
  };
  const keepLocal = hub?.keep_local ?? false;
  const allowedProviders = hub?.allowed_providers ?? null;

  const resetEditor = () => {
    probeSeqRef.current += 1;
    liveProbeSeqRef.current += 1;
    setEditingId(null);
    setPresetId(null);
    setName('');
    setKind('openai-compat');
    setBaseUrl('');
    setModel('');
    setModelChoices([]);
    setApiKey('');
    setApiKeyEnv('');
    setIsLocal(false);
    setCoordinateSpace(null);
    setTuning('balanced');
    setPromptCaching(true);
    setTimeoutSecs(null);
    setTuningOpen(false);
    setHasExistingSecret(false);
    setProbing(false);
    setProbeResult(null);
    setProbeDescriptors(undefined);
    setAutoWireRoles(true);
    setLiveProbing(false);
    setLiveProbeResult(null);
    setError(null);
  };

  useEffect(() => {
    if (!open) {
      resetEditor();
      setEditorOpen(false);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  // Keep per-role draft inputs synced when committed routes change externally.
  useEffect(() => {
    setModelDrafts({
      brain: routes.brain.type === 'profile' ? (routes.brain.model ?? '') : '',
      live: routes.live.type === 'profile' ? (routes.live.model ?? '') : '',
      stt: routes.stt.type === 'profile' ? (routes.stt.model ?? '') : '',
      decider: routes.decider.type === 'profile' ? (routes.decider.model ?? '') : '',
    });
  }, [routes.brain, routes.live, routes.stt, routes.decider]);

  const liveRouteKey =
    routes.live.type === 'profile'
      ? `profile:${routes.live.provider_id}:${routes.live.model ?? ''}`
      : routes.live.type;
  useEffect(() => {
    liveProbeSeqRef.current += 1;
    setLiveProbing(false);
    setLiveProbeResult(null);
  }, [liveRouteKey]);

  const activeBrainId = routes.brain.type === 'profile' ? routes.brain.provider_id : '';
  const quickOptions = buildQuickSwitchBrainOptions(
    providers,
    keepLocal,
    allowedProviders,
    presets,
  );

  const applyPreset = (preset: ProviderPreset) => {
    probeSeqRef.current += 1;
    setEditingId(null);
    setPresetId(preset.id);
    setName(preset.name);
    setKind(preset.kind);
    setBaseUrl(preset.default_base_url);
    setModel(preset.default_model);
    setModelChoices([
      preset.default_model,
      ...(preset.live_model ? [preset.live_model] : []),
      ...(preset.stt_model ? [preset.stt_model] : []),
    ]);
    setApiKey('');
    setApiKeyEnv('');
    setIsLocal(preset.is_local);
    setCoordinateSpace(preset.coordinate_space);
    setTuning('balanced');
    setPromptCaching(true);
    setTimeoutSecs(null);
    setTuningOpen(false);
    setHasExistingSecret(false);
    setProbing(false);
    setProbeResult(null);
    setProbeDescriptors(undefined);
    setAutoWireRoles(Boolean(preset.live_model || preset.stt_model));
    setError(null);
  };

  const startEdit = (prof: ProviderProfileView) => {
    probeSeqRef.current += 1;
    setEditingId(prof.id);
    setPresetId(prof.preset_id);
    setName(prof.name);
    setKind(prof.kind);
    setBaseUrl(prof.base_url ?? prof.effective_base_url);
    setModel(prof.default_model);
    setModelChoices(prof.models.length > 0 ? prof.models : [prof.default_model]);
    setApiKey('');
    setApiKeyEnv(prof.api_key_env ?? '');
    setIsLocal(prof.is_local);
    setCoordinateSpace(prof.coordinate_space);
    setTuning(prof.tuning);
    setPromptCaching(prof.prompt_caching);
    setTimeoutSecs(prof.timeout_secs);
    setTuningOpen(false);
    setHasExistingSecret(prof.has_secret);
    setProbing(false);
    setProbeResult(null);
    setProbeDescriptors(undefined);
    setAutoWireRoles(false);
    setError(null);
    setEditorOpen(true);
  };

  const handleProbeEditor = async () => {
    const mySeq = ++probeSeqRef.current;
    setProbing(true);
    setProbeResult(null);
    setError(null);
    try {
      const res = await onProbe({
        provider_id: editingId,
        preset_id: presetId,
        kind,
        base_url: baseUrl.trim() || null,
        model: model.trim() || null,
        api_key: apiKey.trim() || null,
        api_key_env: apiKeyEnv.trim() || null,
      });
      if (probeSeqRef.current !== mySeq) return;
      setProbeResult(res);
      setProbeDescriptors(res.model_descriptors);
      if (res.ok && res.models.length > 0) {
        setModelChoices(res.models);
        const brainCandidates = filterModelsForBrain(res.models, res.model_descriptors);
        if (!model.trim()) {
          setModel(brainCandidates[0]?.id ?? res.models[0] ?? '');
        }
      }
    } catch (err) {
      if (probeSeqRef.current !== mySeq) return;
      setError(String(err));
    } finally {
      if (probeSeqRef.current === mySeq) {
        setProbing(false);
      }
    }
  };

  const handleProbeCard = async (prof: ProviderProfileView) => {
    setCardProbingIds((prev) => ({ ...prev, [prof.id]: true }));
    setError(null);
    try {
      const res = await onProbe({
        provider_id: prof.id,
        preset_id: prof.preset_id,
        kind: prof.kind,
        base_url: prof.effective_base_url,
        model: prof.default_model,
        api_key: null,
        api_key_env: prof.api_key_env,
      });
      setCardProbeMsg((prev) => ({ ...prev, [prof.id]: res }));
    } catch (err) {
      setError(String(err));
    } finally {
      setCardProbingIds((prev) => ({ ...prev, [prof.id]: false }));
    }
  };

  const handleDeleteCard = async (providerId: string) => {
    if (deletingId) return;
    setDeletingId(providerId);
    setError(null);
    try {
      await onDelete(providerId);
    } catch (err) {
      setError(String(err));
    } finally {
      setDeletingId(null);
    }
  };

  const handleSaveEditor = async () => {
    const trimmedName = name.trim();
    const trimmedModel = model.trim();
    if (!trimmedName || !trimmedModel) {
      setError(t('models.requiredFields'));
      return;
    }
    setSaving(true);
    setError(null);
    const id =
      editingId ??
      slugifyProfileId(
        trimmedName,
        providers.map((p) => p.id),
      );
    const shouldActivateBrain = editingId === null && routes.brain.type !== 'profile';
    const useAtomicAutoWire = editingId === null && autoWireRoles;
    try {
      const routeWarning = await onUpsert(
        {
          id,
          name: trimmedName,
          preset_id: presetId,
          kind,
          base_url: baseUrl.trim() || null,
          default_model: trimmedModel,
          models: modelChoices.includes(trimmedModel)
            ? modelChoices
            : [trimmedModel, ...modelChoices],
          api_key: apiKey.trim() || null,
          api_key_env: apiKeyEnv.trim() || null,
          is_local: isLocal,
          coordinate_space: coordinateSpace,
          tuning,
          prompt_caching: promptCaching,
          timeout_secs: timeoutSecs,
          auto_wire_roles: useAtomicAutoWire,
        },
        useAtomicAutoWire ? false : shouldActivateBrain,
      );
      setApiKey('');
      setEditorOpen(false);
      resetEditor();
      if (routeWarning) {
        setError(routeWarning);
      }
    } catch (err) {
      setApiKey('');
      setError(String(err));
    } finally {
      setSaving(false);
    }
  };

  const handleQuickEnableLocal = async (engine: LocalEngineDiscovery) => {
    if (quickBusy) return;
    setQuickBusy(true);
    setError(null);
    const preset = presets.find((p) => p.id === engine.preset_id);
    const chosenModel = pickPreferredBrainModel(engine.models, preset?.default_model ?? 'default');
    const id = slugifyProfileId(
      engine.preset_id,
      providers.map((p) => p.id),
    );
    try {
      const routeWarning = await onUpsert(
        {
          id,
          name: engine.name,
          preset_id: engine.preset_id,
          kind: preset?.kind ?? 'openai-compat',
          base_url: engine.base_url,
          default_model: chosenModel,
          models: engine.models.length > 0 ? engine.models : [chosenModel],
          api_key: null,
          api_key_env: null,
          is_local: preset?.is_local ?? true,
          coordinate_space: preset?.coordinate_space ?? 'pixel',
          auto_wire_roles: true,
        },
        false,
      );
      if (routeWarning) setError(routeWarning);
    } catch (err) {
      setError(String(err));
    } finally {
      setQuickBusy(false);
    }
  };

  const handleQuickEnableEnv = async (preset: ProviderPreset) => {
    if (quickBusy) return;
    setQuickBusy(true);
    setError(null);
    const id = slugifyProfileId(
      preset.id,
      providers.map((p) => p.id),
    );
    try {
      const routeWarning = await onUpsert(
        {
          id,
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
          api_key: null,
          api_key_env: null,
          is_local: preset.is_local,
          coordinate_space: preset.coordinate_space,
          auto_wire_roles: true,
        },
        false,
      );
      if (routeWarning) setError(routeWarning);
    } catch (err) {
      setError(String(err));
    } finally {
      setQuickBusy(false);
    }
  };

  const updateRoleRoute = async (role: keyof ModelRoutes, next: RoleRoute) => {
    setError(null);
    try {
      await onSetRoutes({ ...routes, [role]: next });
    } catch (err) {
      setError(String(err));
    }
  };

  const commitRoleModelDraft = (role: keyof ModelRoutes) => {
    const current = routes[role];
    if (current.type !== 'profile') return;
    const rawDraft = (modelDrafts[role] ?? '').trim();
    const nextModel = rawDraft.length > 0 ? rawDraft : null;
    const committed = (current.model ?? '').trim() || null;
    if (nextModel === committed) return;
    void updateRoleRoute(role, {
      type: 'profile',
      provider_id: current.provider_id,
      model: nextModel,
    });
  };

  const handleProbeLive = async (providerId: string, liveModel: string | null) => {
    const mySeq = ++liveProbeSeqRef.current;
    setLiveProbing(true);
    setLiveProbeResult(null);
    setError(null);
    try {
      const res = await onProbeLive(providerId, liveModel);
      if (liveProbeSeqRef.current !== mySeq) return;
      setLiveProbeResult(res);
    } catch (err) {
      if (liveProbeSeqRef.current !== mySeq) return;
      setError(String(err));
    } finally {
      if (liveProbeSeqRef.current === mySeq) {
        setLiveProbing(false);
      }
    }
  };

  const renderProbeBanner = (res: ProbeResult | LiveProbeResult, isWs = false) => {
    const tone =
      res.status === 'ok'
        ? 'border-emerald-500/35 bg-emerald-500/10 text-emerald-200'
        : res.status === 'auth_required'
          ? 'border-amber-500/35 bg-amber-500/10 text-amber-200'
          : 'border-rose-500/35 bg-rose-500/10 text-rose-200';
    const stageChip = res.http_status
      ? `${probeStageLabel(res.stage)} ${res.http_status}`
      : probeStageLabel(res.stage);
    const modelCount = 'models' in res ? res.models.length : 0;
    return (
      <div
        role="status"
        aria-live="polite"
        className={`rounded-md border px-2 py-1 text-[9px] ${tone}`}
      >
        <div className="flex flex-wrap items-center gap-1.5 font-mono">
          {res.status === 'ok' ? (
            <span>
              {isWs
                ? t('models.liveProbeOk', { ms: res.latency_ms })
                : t('models.probeOk', { ms: res.latency_ms, count: modelCount })}
            </span>
          ) : res.status === 'auth_required' ? (
            <span>
              {t('models.probeAuthRequired', { status: res.http_status ?? 401 })}
            </span>
          ) : (
            <>
              <span className="rounded bg-black/30 px-1 py-0.5 text-[8px]">{stageChip}</span>
              <span className="truncate">{t('models.probeFail', { error: res.error ?? 'error' })}</span>
            </>
          )}
        </div>
        {res.hint && <p className="mt-0.5 text-[9px] opacity-90">{res.hint}</p>}
      </div>
    );
  };

  const formatUsd = (microUsd: number) => `$${(microUsd / 1_000_000).toFixed(2)}`;
  const extractHost = (rawUrl: string): string => {
    try {
      return new URL(rawUrl.trim()).host;
    } catch {
      return '';
    }
  };
  const isUrlLoopback = (rawUrl: string): boolean => {
    try {
      const h = new URL(rawUrl.trim()).hostname.replace(/\.$/, '').toLowerCase();
      return h === 'localhost' || h === '127.0.0.1' || h === '::1' || h === '[::1]';
    } catch {
      return false;
    }
  };
  const budget = hub?.budget ?? { limit_micro_usd: null, spent_micro_usd: 0 };

  const handleSetBudget = async (limit: number | null) => {
    if (budgetBusy) return;
    setBudgetBusy(true);
    setError(null);
    try {
      await onSetBudgetLimit(limit);
    } catch (err) {
      setError(String(err));
    } finally {
      setBudgetBusy(false);
    }
  };

  const handleResetBudgetSpend = async () => {
    if (budgetBusy) return;
    setBudgetBusy(true);
    setError(null);
    try {
      await onResetSpend();
    } catch (err) {
      setError(String(err));
    } finally {
      setBudgetBusy(false);
    }
  };

  const handleExport = async () => {
    setError(null);
    setIoNotice(null);
    try {
      const json = await onExportConfig();
      setIoText(json);
      setIoOpen(true);
      if (navigator.clipboard?.writeText) {
        const copied = await navigator.clipboard
          .writeText(json)
          .then(() => true)
          .catch(() => false);
        if (copied) setIoNotice(t('models.exportCopied'));
      }
    } catch (err) {
      setError(String(err));
    }
  };

  const handleImport = async () => {
    if (!ioText.trim()) return;
    setError(null);
    setIoNotice(null);
    try {
      await onImportConfig(ioText);
      setIoText('');
      setIoOpen(false);
      setIoNotice(t('models.importOk'));
    } catch (err) {
      setError(String(err));
    }
  };

  const savedPresetIds = new Set(
    providers.map((p) => p.preset_id?.toLowerCase()).filter(Boolean),
  );
  const newLocalEngines = (discovery?.local_engines ?? []).filter(
    (e) => e.reachable && !savedPresetIds.has(e.preset_id.toLowerCase()),
  );
  const newEnvHints = (discovery?.env_presets ?? [])
    .filter((h) => !savedPresetIds.has(h.preset_id.toLowerCase()))
    .map((h) => ({ hint: h, preset: presets.find((p) => p.id === h.preset_id) }))
    .filter((x): x is { hint: typeof x.hint; preset: ProviderPreset } => Boolean(x.preset));

  const liveProviders = providers.filter(profileSupportsLive);
  const sttProviders = providers.filter(profileSupportsStt);
  const liveActiveRoute = routes.live.type === 'profile';

  const roleBadgeLabel = (r: 'brain' | 'live' | 'stt' | 'decider') => {
    if (r === 'brain') return t('models.roleBrain');
    if (r === 'live') return t('models.roleLive');
    if (r === 'stt') return t('models.roleStt');
    return t('models.roleDecider');
  };

  const renderRoleRow = (
    role: keyof ModelRoutes,
    label: string,
    eligible: readonly ProviderProfileView[],
    includeDisabled: boolean,
    includeLocal: boolean,
    includePassthrough: boolean,
  ) => {
    const current = routes[role];
    const selectVal =
      current.type === 'profile' ? `profile:${current.provider_id}` : current.type;
    const activeProf =
      current.type === 'profile'
        ? (eligible.find((p) => p.id === current.provider_id) ?? null)
        : null;
    const draftVal = modelDrafts[role] ?? '';
    const datalistId = `${bodyId}-models-${role}`;
    const roleModelValue =
      draftVal.trim() ||
      (current.type === 'profile' ? (activeProf?.default_model ?? '') : '');
    const brainTextOnlyWarn =
      role === 'brain' &&
      roleModelValue.length > 0 &&
      classifyModelForRole(roleModelValue).text_only_warning;

    return (
      <div key={role} className="space-y-1">
        <div className="flex items-center gap-1.5">
          <span className="w-12 shrink-0 text-[10px] font-medium text-slate-300">{label}</span>
          <select
            aria-label={label}
            value={selectVal}
            onChange={(e) => {
              const v = e.target.value;
              if (v === 'disabled') void updateRoleRoute(role, { type: 'disabled' });
              else if (v === 'local') void updateRoleRoute(role, { type: 'local' });
              else if (v === 'passthrough') void updateRoleRoute(role, { type: 'passthrough' });
              else if (v.startsWith('profile:')) {
                const pid = v.slice('profile:'.length);
                const prof = eligible.find((p) => p.id === pid);
                const defaultModel =
                  role === 'stt'
                    ? (presets.find((p) => p.id === prof?.preset_id)?.stt_model ??
                      prof?.default_model ??
                      null)
                    : role === 'live'
                      ? (presets.find((p) => p.id === prof?.preset_id)?.live_model ??
                        prof?.default_model ??
                        null)
                      : (prof?.default_model ?? null);
                void updateRoleRoute(role, {
                  type: 'profile',
                  provider_id: pid,
                  model: defaultModel,
                });
              }
            }}
            className="min-w-0 flex-1 rounded-md border border-slate-700 bg-slate-950 px-1.5 py-1 text-[10px] text-slate-100"
          >
            {includeDisabled && <option value="disabled">{t('models.routeDisabled')}</option>}
            {includeLocal && <option value="local">{t('models.routeLocal')}</option>}
            {includePassthrough && (
              <option value="passthrough">{t('models.routePassthrough')}</option>
            )}
            {eligible.map((p) => {
              const modelForCheck =
                current.type === 'profile' && current.provider_id === p.id
                  ? current.model
                  : role === 'stt'
                    ? (presets.find((pr) => pr.id === p.preset_id)?.stt_model ?? p.default_model)
                    : role === 'live'
                      ? (presets.find((pr) => pr.id === p.preset_id)?.live_model ??
                        p.default_model)
                      : p.default_model;
              const pol = isProfileBlockedByPolicy(
                p,
                keepLocal,
                allowedProviders,
                presets,
                modelForCheck,
                role,
              );
              const note = pol.blocked && pol.reasonKey ? ` (${t(pol.reasonKey)})` : '';
              return (
                <option key={p.id} value={`profile:${p.id}`} disabled={pol.blocked}>
                  {p.name}
                  {note}
                </option>
              );
            })}
          </select>
        </div>
        {current.type === 'profile' && activeProf && (
          <div className="flex items-center gap-1.5 pl-[54px]">
            <input
              type="text"
              aria-label={`${label} ${t('provider.model')}`}
              value={draftVal}
              list={datalistId}
              onChange={(e) => {
                const next = e.target.value;
                setModelDrafts((prev) => ({ ...prev, [role]: next }));
              }}
              onBlur={() => commitRoleModelDraft(role)}
              onKeyDown={(e) => {
                if (e.key === 'Enter') {
                  e.preventDefault();
                  commitRoleModelDraft(role);
                }
              }}
              placeholder={activeProf.default_model}
              className="min-w-0 flex-1 rounded border border-slate-800 bg-slate-950 px-1.5 py-0.5 font-mono text-[9px] text-slate-200 placeholder:text-slate-600"
            />
            <datalist id={datalistId}>
              {activeProf.models.map((m) => (
                <option key={m} value={m} />
              ))}
            </datalist>
            {role === 'live' && (
              <button
                type="button"
                disabled={liveProbing}
                onClick={() =>
                  void handleProbeLive(current.provider_id, draftVal.trim() || null)
                }
                className="shrink-0 rounded border border-slate-700 bg-slate-900 px-1.5 py-0.5 text-[9px] text-slate-200 hover:bg-slate-800 disabled:opacity-40"
              >
                {liveProbing ? '…' : t('models.testWs')}
              </button>
            )}
          </div>
        )}
        {current.type === 'profile' && activeProf && brainTextOnlyWarn && (
          <p className="pl-[54px] text-[9px] text-amber-300">{t('models.textOnlyWarning')}</p>
        )}
        {role === 'live' && current.type === 'profile' && liveProbeResult && (
          <div className="pl-[54px]">{renderProbeBanner(liveProbeResult, true)}</div>
        )}
      </div>
    );
  };

  return (
    <section className="rounded-xl border border-slate-800/80 bg-slate-900/70 p-3 text-[11px]">
      <div className="flex items-center justify-between gap-2">
        <button
          type="button"
          aria-expanded={open}
          aria-controls={bodyId}
          onClick={onToggleOpen}
          className="flex min-w-0 flex-1 items-center gap-1.5 text-left"
        >
          {open ? (
            <ChevronDown aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-slate-400" />
          ) : (
            <ChevronRight aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-slate-400" />
          )}
          <h2 className="shrink-0 font-medium text-slate-200">{t('models.hubTitle')}</h2>
          <span className="truncate font-mono text-[10px] text-sky-300">
            {status
              ? t('provider.active', { kind: status.kind, model: status.model })
              : t('provider.notConfigured')}
          </span>
        </button>

        {providers.length >= 2 && (
          <select
            aria-label={t('models.quickSwitch')}
            value={activeBrainId}
            onClick={(e) => e.stopPropagation()}
            onChange={(e) => {
              const pid = e.target.value;
              if (pid) {
                setError(null);
                void onQuickSwitchBrain(pid).catch((err) => setError(String(err)));
              }
            }}
            className="max-w-[128px] shrink-0 rounded-md border border-slate-700 bg-slate-950 px-1.5 py-0.5 text-[9px] text-slate-200"
          >
            {!activeBrainId && <option value="">{t('models.quickSwitch')}</option>}
            {quickOptions.map((opt) => (
              <option key={opt.id} value={opt.id} disabled={opt.blocked}>
                {opt.label}
              </option>
            ))}
          </select>
        )}
      </div>

      {/* Render error outside collapsed body so header quickSwitch failures remain visible. */}
      {error && (
        <p
          role="alert"
          className="mt-2 rounded-md border border-rose-500/40 bg-rose-500/10 px-2 py-1 text-[10px] text-rose-200"
        >
          {error}
        </p>
      )}

      {open && (
        <div id={bodyId} className="mt-2.5 space-y-2.5">
          {/* Auto-detected Local Engines & Env Vars */}
          {(newLocalEngines.length > 0 || newEnvHints.length > 0) && (
            <div className="space-y-1.5 rounded-lg border border-emerald-500/30 bg-emerald-500/5 p-2">
              <div className="flex items-center justify-between gap-2">
                <span className="flex items-center gap-1 text-[10px] font-medium text-emerald-300">
                  <Zap aria-hidden="true" className="h-3 w-3" />
                  {t('models.detectedBanner')}
                </span>
                <button
                  type="button"
                  disabled={scanning}
                  onClick={onScan}
                  className="flex items-center gap-1 text-[9px] text-emerald-200/80 hover:text-emerald-100"
                >
                  <RefreshCw
                    aria-hidden="true"
                    className={`h-2.5 w-2.5 ${scanning ? 'animate-spin' : ''}`}
                  />
                  {t('models.scan')}
                </button>
              </div>
              <div className="flex flex-wrap gap-1.5">
                {newLocalEngines.map((eng) => (
                  <button
                    key={eng.preset_id}
                    type="button"
                    disabled={quickBusy}
                    onClick={() => void handleQuickEnableLocal(eng)}
                    className="rounded-md border border-emerald-500/40 bg-emerald-500/15 px-2 py-1 text-[9px] font-medium text-emerald-100 hover:bg-emerald-500/25 disabled:opacity-40"
                  >
                    {t('models.enableLocal', { name: eng.name, count: eng.models.length })}
                  </button>
                ))}
                {newEnvHints.map(({ hint, preset }) => (
                  <button
                    key={hint.preset_id}
                    type="button"
                    disabled={quickBusy || (keepLocal && !preset.is_local)}
                    onClick={() => void handleQuickEnableEnv(preset)}
                    className="rounded-md border border-sky-500/40 bg-sky-500/15 px-2 py-1 text-[9px] font-medium text-sky-100 hover:bg-sky-500/25 disabled:opacity-40"
                  >
                    {t('models.enableEnv', { name: preset.name, env: hint.env_var })}
                  </button>
                ))}
              </div>
            </div>
          )}

          {/* Header actions */}
          <div className="flex items-center justify-between gap-2">
            <span className="text-[10px] font-medium text-slate-300">
              {t('models.providersCount', { count: providers.length })}
            </span>
            <div className="flex items-center gap-1.5">
              <button
                type="button"
                disabled={scanning}
                aria-label={t('models.scan')}
                onClick={onScan}
                className="flex items-center gap-1 rounded border border-slate-700 bg-slate-950 px-1.5 py-0.5 text-[9px] text-slate-300 hover:bg-slate-800"
              >
                <Radar aria-hidden="true" className={`h-3 w-3 ${scanning ? 'animate-spin' : ''}`} />
                {t('models.scan')}
              </button>
              <button
                type="button"
                aria-expanded={editorOpen}
                onClick={() => {
                  resetEditor();
                  setEditorOpen((v) => !v);
                }}
                className="flex items-center gap-1 rounded border border-sky-500/40 bg-sky-500/15 px-2 py-0.5 text-[9px] font-medium text-sky-200 hover:bg-sky-500/25"
              >
                <Plus aria-hidden="true" className="h-3 w-3" />
                {t('models.addProvider')}
              </button>
            </div>
          </div>

          {/* Saved Provider Cards */}
          {providers.length === 0 ? (
            <p className="rounded-lg border border-dashed border-slate-800 bg-slate-950/50 px-2.5 py-2 text-[10px] text-slate-500">
              {t('models.emptyProviders')}
            </p>
          ) : (
            <div className="space-y-1.5">
              {providers.map((prof) => {
                const roles = rolesForProfile(prof.id, routes);
                const pol = isProfileBlockedByPolicy(
                  prof,
                  keepLocal,
                  allowedProviders,
                  presets,
                  prof.default_model,
                  'brain',
                );
                const probed = cardProbeMsg[prof.id];
                const isCardProbing = Boolean(cardProbingIds[prof.id]);
                return (
                  <div
                    key={prof.id}
                    className="rounded-lg border border-slate-800 bg-slate-950/60 px-2.5 py-2"
                  >
                    <div className="flex items-center justify-between gap-2">
                      <div className="flex min-w-0 items-center gap-1.5">
                        <span
                          aria-hidden="true"
                          className={`h-1.5 w-1.5 shrink-0 rounded-full ${
                            pol.blocked
                              ? 'bg-rose-400'
                              : prof.is_local
                                ? 'bg-emerald-400'
                                : 'bg-sky-400'
                          }`}
                        />
                        <span className="truncate text-[10px] font-medium text-slate-100">
                          {prof.name}
                        </span>
                        <span className="shrink-0 rounded border border-slate-700 bg-slate-900 px-1 py-0.5 text-[8px] text-slate-300">
                          {t(secretSourceLabelKey(prof.secret_source))}
                        </span>
                        {pol.blocked && pol.reasonKey && (
                          <span className="shrink-0 rounded border border-rose-500/40 bg-rose-500/10 px-1 py-0.5 text-[8px] text-rose-200">
                            {t(pol.reasonKey)}
                          </span>
                        )}
                      </div>
                      <div className="flex shrink-0 items-center gap-1">
                        <button
                          type="button"
                          disabled={isCardProbing || pol.blocked}
                          aria-label={`${t('models.probe')} ${prof.name}`}
                          onClick={() => void handleProbeCard(prof)}
                          className="rounded border border-slate-700 px-1.5 py-0.5 text-[9px] text-slate-300 hover:bg-slate-800 disabled:opacity-40"
                        >
                          {isCardProbing ? '…' : t('models.probe')}
                        </button>
                        <button
                          type="button"
                          aria-label={`${t('models.edit')} ${prof.name}`}
                          onClick={() => startEdit(prof)}
                          className="rounded border border-slate-700 p-0.5 text-slate-300 hover:bg-slate-800"
                        >
                          <Pencil aria-hidden="true" className="h-3 w-3" />
                        </button>
                        <button
                          type="button"
                          disabled={deletingId === prof.id}
                          aria-label={`${t('models.delete')} ${prof.name}`}
                          onClick={() => {
                            if (roles.length > 0 && confirmDeleteId !== prof.id) {
                              setConfirmDeleteId(prof.id);
                            } else {
                              setConfirmDeleteId(null);
                              void handleDeleteCard(prof.id);
                            }
                          }}
                          className="rounded border border-rose-500/30 p-0.5 text-rose-300 hover:bg-rose-500/15 disabled:opacity-40"
                        >
                          <Trash2 aria-hidden="true" className="h-3 w-3" />
                        </button>
                      </div>
                    </div>
                    {confirmDeleteId === prof.id && (
                      <div className="mt-1.5 flex items-center justify-between gap-2 rounded border border-rose-500/40 bg-rose-500/10 px-2 py-1 text-[9px] text-rose-200">
                        <span>
                          {t('models.deleteActiveWarn', {
                            roles: roles.map(roleBadgeLabel).join(', '),
                          })}
                        </span>
                        <div className="flex shrink-0 gap-1">
                          <button
                            type="button"
                            onClick={() => setConfirmDeleteId(null)}
                            className="rounded border border-slate-600 px-1.5 py-0.5 text-[8px] text-slate-200"
                          >
                            {t('confirm.cancel')}
                          </button>
                          <button
                            type="button"
                            onClick={() => {
                              setConfirmDeleteId(null);
                              void handleDeleteCard(prof.id);
                            }}
                            className="rounded border border-rose-400/50 bg-rose-500/30 px-1.5 py-0.5 text-[8px] text-rose-50"
                          >
                            {t('models.delete')}
                          </button>
                        </div>
                      </div>
                    )}
                    <div className="mt-1 flex flex-wrap items-center gap-1">
                      <span className="truncate font-mono text-[9px] text-slate-500">
                        {prof.default_model}
                      </span>
                      {roles.map((r) => (
                        <span
                          key={r}
                          className="rounded bg-sky-500/15 px-1 py-0.5 text-[8px] font-medium text-sky-200"
                        >
                          {roleBadgeLabel(r)}
                        </span>
                      ))}
                      {probed && (
                        <span
                          role="status"
                          aria-live="polite"
                          className={`ml-auto font-mono text-[8px] ${
                            probed.status === 'ok'
                              ? 'text-emerald-300'
                              : probed.status === 'auth_required'
                                ? 'text-amber-300'
                                : 'text-rose-300'
                          }`}
                        >
                          {probed.status === 'ok'
                            ? t('models.probeOk', {
                                ms: probed.latency_ms,
                                count: probed.models.length,
                              })
                            : probed.status === 'auth_required'
                              ? t('models.probeAuthRequired', { status: probed.http_status ?? 401 })
                              : `${probeStageLabel(probed.stage)}: ${t('models.probeFail', {
                                  error: probed.error ?? 'error',
                                })}`}
                        </span>
                      )}
                    </div>
                  </div>
                );
              })}
            </div>
          )}

          {/* Add / Edit Drawer */}
          {editorOpen && (
            <div className="space-y-2 rounded-lg border border-sky-500/30 bg-slate-950/90 p-2.5">
              {!editingId && (
                <ModelPresetPicker
                  presets={presets}
                  selectedPresetId={presetId}
                  onSelectPreset={applyPreset}
                  onSelectCustom={resetEditor}
                  t={t}
                />
              )}
              <div className="grid grid-cols-2 gap-1.5">
                <input
                  type="text"
                  aria-label={t('models.profileName')}
                  value={name}
                  onChange={(e) => setName(e.target.value)}
                  placeholder={t('models.profileName')}
                  className="rounded-md border border-slate-700 bg-slate-900 px-2 py-1 text-[10px] text-slate-100 placeholder:text-slate-500"
                />
                <select
                  aria-label={t('provider.kind')}
                  value={kind}
                  onChange={(e) => setKind(e.target.value as ProviderKind)}
                  className="rounded-md border border-slate-700 bg-slate-900 px-2 py-1 text-[10px] text-slate-200"
                >
                  <option value="openai-compat">{t('provider.kindCompat')}</option>
                  <option value="openai">{t('provider.kindOpenai')}</option>
                  <option value="anthropic">{t('provider.kindAnthropic')}</option>
                  <option value="gemini">{t('provider.kindGemini')}</option>
                </select>
              </div>
              <input
                type="text"
                aria-label={t('provider.baseUrl')}
                value={baseUrl}
                onChange={(e) => setBaseUrl(e.target.value)}
                placeholder={t('provider.baseUrl')}
                className="w-full rounded-md border border-slate-700 bg-slate-900 px-2 py-1 font-mono text-[10px] text-slate-100 placeholder:text-slate-500"
              />
              {baseUrl.trim() && (isUrlLoopback(baseUrl) || extractHost(baseUrl)) && (
                <p
                  className={`text-[9px] ${
                    isUrlLoopback(baseUrl) ? 'text-emerald-300' : 'text-slate-400'
                  }`}
                >
                  {isUrlLoopback(baseUrl)
                    ? t('models.disclosureLocal')
                    : t('models.disclosureCloud', { host: extractHost(baseUrl) })}
                </p>
              )}
              <div className="flex gap-1.5">
                <input
                  type="text"
                  aria-label={t('provider.model')}
                  value={model}
                  list={`${bodyId}-editor-models`}
                  onChange={(e) => setModel(e.target.value)}
                  placeholder={t('provider.model')}
                  className="min-w-0 flex-1 rounded-md border border-slate-700 bg-slate-900 px-2 py-1 font-mono text-[10px] text-slate-100 placeholder:text-slate-500"
                />
                <datalist id={`${bodyId}-editor-models`}>
                  {modelChoices.map((m) => (
                    <option key={m} value={m} />
                  ))}
                </datalist>
                <button
                  type="button"
                  disabled={probing}
                  onClick={() => void handleProbeEditor()}
                  className="shrink-0 rounded-md border border-slate-600 bg-slate-800 px-2 py-1 text-[10px] text-slate-200 hover:bg-slate-700 disabled:opacity-50"
                >
                  {probing ? t('models.probing') : t('models.probe')}
                </button>
              </div>
              {probeResult && renderProbeBanner(probeResult)}
              {model.trim() && classifyModelForRole(model).text_only_warning && (
                <p className="rounded border border-amber-500/30 bg-amber-500/10 px-2 py-1 text-[9px] text-amber-200">
                  {t('models.textOnlyWarning')}
                </p>
              )}
              {probeResult?.ok && modelChoices.length > 0 && (
                <div className="flex flex-wrap gap-1">
                  {filterModelsForBrain(modelChoices, probeDescriptors)
                    .slice(0, 8)
                    .map((desc) => (
                      <button
                        key={desc.id}
                        type="button"
                        onClick={() => setModel(desc.id)}
                        className={`flex items-center gap-1 rounded border px-1.5 py-0.5 font-mono text-[8px] ${
                          model === desc.id
                            ? 'border-sky-400 bg-sky-500/20 text-sky-100'
                            : 'border-slate-700 bg-slate-900 text-slate-300 hover:border-slate-500'
                        }`}
                      >
                        <span>{desc.id}</span>
                        {desc.vision && (
                          <span className="rounded bg-emerald-500/20 px-1 text-[7px] text-emerald-200">
                            {t('models.capVision')}
                          </span>
                        )}
                        {desc.live && (
                          <span className="rounded bg-sky-500/20 px-1 text-[7px] text-sky-200">
                            {t('models.capLive')}
                          </span>
                        )}
                      </button>
                    ))}
                </div>
              )}
              <div className="grid grid-cols-2 gap-1.5">
                <input
                  type="password"
                  autoComplete="off"
                  aria-label={t('provider.apiKey')}
                  value={apiKey}
                  onChange={(e) => setApiKey(e.target.value)}
                  placeholder={hasExistingSecret ? t('provider.keySet') : t('provider.apiKey')}
                  className="rounded-md border border-slate-700 bg-slate-900 px-2 py-1 text-[10px] text-slate-100 placeholder:text-slate-500"
                />
                <input
                  type="text"
                  autoComplete="off"
                  aria-label={t('models.envVarOptional')}
                  value={apiKeyEnv}
                  onChange={(e) => setApiKeyEnv(e.target.value)}
                  placeholder={t('models.envVarOptional')}
                  className="rounded-md border border-slate-700 bg-slate-900 px-2 py-1 font-mono text-[10px] text-slate-100 placeholder:text-slate-500"
                />
              </div>
              {editingId === null && (presetId === 'openai' || presetId === 'gemini') && (
                <label className="flex items-center gap-1.5 text-[9px] text-slate-300">
                  <input
                    type="checkbox"
                    checked={autoWireRoles}
                    onChange={(e) => setAutoWireRoles(e.target.checked)}
                    className="h-3 w-3 rounded border-slate-600 bg-slate-900"
                  />
                  <span>{t('models.autoWireSuite')}</span>
                </label>
              )}
              <button
                type="button"
                aria-expanded={tuningOpen}
                onClick={() => setTuningOpen((v) => !v)}
                className="flex items-center gap-1 text-[9px] text-slate-400 hover:text-slate-200"
              >
                {tuningOpen ? (
                  <ChevronDown aria-hidden="true" className="h-3 w-3" />
                ) : (
                  <ChevronRight aria-hidden="true" className="h-3 w-3" />
                )}
                {t('models.tuningTitle')}
              </button>
              {tuningOpen && (
                <div className="space-y-1.5 rounded-md border border-slate-800 bg-slate-900/60 p-2">
                  <div className="grid grid-cols-3 gap-1">
                    {(['fast', 'balanced', 'detailed'] as const).map((tier) => (
                      <button
                        key={tier}
                        type="button"
                        aria-pressed={tuning === tier}
                        onClick={() => {
                          setTuning(tier);
                          setTimeoutSecs(
                            tier === 'fast' ? 45 : tier === 'balanced' ? 90 : 150,
                          );
                        }}
                        className={`rounded border px-1.5 py-1 text-[9px] ${
                          tuning === tier
                            ? 'border-sky-400 bg-sky-500/20 text-sky-100'
                            : 'border-slate-700 bg-slate-950 text-slate-300 hover:border-slate-500'
                        }`}
                      >
                        {t(`models.tuning.${tier}`)}
                      </button>
                    ))}
                  </div>
                  <div className="flex items-center justify-between gap-2 text-[9px] text-slate-300">
                    <label className="flex items-center gap-1.5">
                      <input
                        type="checkbox"
                        checked={promptCaching}
                        onChange={(e) => setPromptCaching(e.target.checked)}
                        className="h-3 w-3 rounded border-slate-600 bg-slate-900"
                      />
                      <span>{t('models.promptCaching')}</span>
                    </label>
                    <select
                      aria-label={t('models.timeoutLabel')}
                      value={timeoutSecs ?? (tuning === 'fast' ? 45 : tuning === 'balanced' ? 90 : 150)}
                      onChange={(e) => setTimeoutSecs(Number(e.target.value))}
                      className="rounded border border-slate-700 bg-slate-950 px-1.5 py-0.5 text-[9px] text-slate-200"
                    >
                      <option value={45}>45s</option>
                      <option value={90}>90s</option>
                      <option value={150}>150s</option>
                    </select>
                  </div>
                </div>
              )}
              <div className="flex justify-end gap-1.5">
                <button
                  type="button"
                  onClick={() => {
                    resetEditor();
                    setEditorOpen(false);
                  }}
                  className="rounded-md border border-slate-700 px-2.5 py-1 text-[10px] text-slate-300 hover:bg-slate-800"
                >
                  {t('confirm.cancel')}
                </button>
                <button
                  type="button"
                  disabled={saving}
                  onClick={() => void handleSaveEditor()}
                  className="rounded-md border border-sky-500/40 bg-sky-500/20 px-2.5 py-1 text-[10px] font-medium text-sky-200 hover:bg-sky-500/30 disabled:opacity-50"
                >
                  {saving ? '…' : t('provider.save')}
                </button>
              </div>
            </div>
          )}

          {/* Role Routing Section */}
          {providers.length > 0 && (
            <div className="space-y-1.5 rounded-lg border border-slate-800 bg-slate-950/50 p-2">
              <h3 className="text-[10px] font-medium text-slate-200">{t('models.routingTitle')}</h3>
              {renderRoleRow('brain', t('models.roleBrain'), providers, true, false, false)}
              {renderRoleRow('live', t('models.roleLive'), liveProviders, true, false, false)}
              {renderRoleRow(
                'stt',
                t('models.roleStt'),
                sttProviders,
                true,
                false,
                liveActiveRoute || routes.stt.type === 'passthrough',
              )}
              <button
                type="button"
                aria-expanded={deciderOpen}
                aria-controls={deciderId}
                onClick={() => setDeciderOpen((v) => !v)}
                className="flex items-center gap-1 pt-0.5 text-[9px] text-slate-400 hover:text-slate-200"
              >
                {deciderOpen ? (
                  <ChevronDown aria-hidden="true" className="h-3 w-3" />
                ) : (
                  <ChevronRight aria-hidden="true" className="h-3 w-3" />
                )}
                {t('models.advancedDecider')}
              </button>
              {deciderOpen && (
                <div id={deciderId}>
                  {renderRoleRow('decider', t('models.roleDecider'), providers, false, true, false)}
                </div>
              )}
            </div>
          )}

          {/* Budget Guardrail */}
          <div className="space-y-1.5 rounded-lg border border-slate-800 bg-slate-950/50 p-2">
            <div className="flex items-center justify-between gap-2">
              <span className="text-[10px] font-medium text-slate-200">
                {t('models.budgetTitle')}
              </span>
              <span className="font-mono text-[9px] text-slate-400">
                {formatUsd(budget.spent_micro_usd)} /{' '}
                {budget.limit_micro_usd !== null
                  ? formatUsd(budget.limit_micro_usd)
                  : t('models.budgetUnlimited')}
              </span>
            </div>
            <div className="flex flex-wrap items-center gap-1">
              {([250_000, 1_000_000, 5_000_000, null] as const).map((val) => {
                const active = budget.limit_micro_usd === val;
                return (
                  <button
                    key={val === null ? 'none' : String(val)}
                    type="button"
                    disabled={budgetBusy}
                    aria-pressed={active}
                    onClick={() => void handleSetBudget(val)}
                    className={`rounded border px-1.5 py-0.5 text-[9px] ${
                      active
                        ? 'border-sky-400 bg-sky-500/20 text-sky-100'
                        : 'border-slate-700 bg-slate-900 text-slate-300 hover:border-slate-500'
                    }`}
                  >
                    {val === null ? t('models.budgetUnlimited') : formatUsd(val)}
                  </button>
                );
              })}
              {budget.spent_micro_usd > 0 && (
                <button
                  type="button"
                  disabled={budgetBusy}
                  onClick={() => void handleResetBudgetSpend()}
                  className="ml-auto rounded border border-slate-700 px-1.5 py-0.5 text-[8px] text-slate-300 hover:bg-slate-800"
                >
                  {t('models.budgetReset')}
                </button>
              )}
            </div>
          </div>

          {/* Secret-Free Export / Import */}
          <div className="space-y-1.5 rounded-lg border border-slate-800 bg-slate-950/50 p-2">
            <div className="flex items-center justify-between gap-2">
              <span className="text-[9px] text-slate-400">{t('models.exportHint')}</span>
              <div className="flex shrink-0 gap-1">
                <button
                  type="button"
                  onClick={() => void handleExport()}
                  className="rounded border border-slate-700 bg-slate-900 px-1.5 py-0.5 text-[9px] text-slate-200 hover:bg-slate-800"
                >
                  {t('models.exportBtn')}
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setIoNotice(null);
                    setIoOpen((v) => !v);
                  }}
                  className="rounded border border-slate-700 bg-slate-900 px-1.5 py-0.5 text-[9px] text-slate-200 hover:bg-slate-800"
                >
                  {t('models.importBtn')}
                </button>
              </div>
            </div>
            {ioNotice && (
              <p role="status" className="text-[9px] text-emerald-300">
                {ioNotice}
              </p>
            )}
            {ioOpen && (
              <div className="space-y-1.5">
                <textarea
                  value={ioText}
                  onChange={(e) => setIoText(e.target.value)}
                  rows={4}
                  aria-label={t('models.importBtn')}
                  placeholder={t('models.importPlaceholder')}
                  className="w-full rounded border border-slate-700 bg-slate-950 p-1.5 font-mono text-[9px] text-slate-200 placeholder:text-slate-600"
                />
                <div className="flex justify-end gap-1">
                  <button
                    type="button"
                    onClick={() => {
                      setIoOpen(false);
                      setIoText('');
                    }}
                    className="rounded border border-slate-700 px-2 py-0.5 text-[9px] text-slate-300"
                  >
                    {t('confirm.cancel')}
                  </button>
                  <button
                    type="button"
                    disabled={!ioText.trim()}
                    onClick={() => void handleImport()}
                    className="rounded border border-sky-500/40 bg-sky-500/20 px-2 py-0.5 text-[9px] font-medium text-sky-100 disabled:opacity-40"
                  >
                    {t('models.importApply')}
                  </button>
                </div>
              </div>
            )}
          </div>
        </div>
      )}
    </section>
  );
}
