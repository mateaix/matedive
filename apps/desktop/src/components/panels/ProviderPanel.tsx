import { useEffect, useId, useRef, useState } from 'react';
import {
  Check,
  ChevronDown,
  ChevronRight,
  Pencil,
  Plus,
  RefreshCw,
  Terminal,
  Trash2,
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
  slugifyProfileId,
} from '../../lib/modelHub';
import type {
  BudgetStatus,
  CliToolDiscovery,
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

type CliToolId = 'codex' | 'claude' | 'gemini' | 'kimi' | 'qoder' | 'qwen' | 'opencode';

const CLI_TOOLS: ReadonlyArray<{
  id: CliToolId;
  label: string;
  presetId: string;
  baseUrl: string;
  coordinateSpace: CoordinateSpace;
  loginCommand: string;
}> = [
  {
    id: 'codex',
    label: 'Codex CLI',
    presetId: 'codex-cli',
    baseUrl: 'cli://codex',
    coordinateSpace: 'pixel',
    loginCommand: 'codex login',
  },
  {
    id: 'claude',
    label: 'Claude Code CLI',
    presetId: 'claude-cli',
    baseUrl: 'cli://claude',
    coordinateSpace: 'pixel',
    loginCommand: 'claude auth login',
  },
  {
    id: 'gemini',
    label: 'Gemini CLI',
    presetId: 'gemini-cli',
    baseUrl: 'cli://gemini',
    coordinateSpace: 'norm1000',
    loginCommand: 'gemini',
  },
  {
    id: 'kimi',
    label: 'Kimi Code CLI',
    presetId: 'kimi-cli',
    baseUrl: 'cli://kimi',
    coordinateSpace: 'pixel',
    loginCommand: 'kimi login',
  },
  {
    id: 'qoder',
    label: 'Qoder CLI',
    presetId: 'qoder-cli',
    baseUrl: 'cli://qoder',
    coordinateSpace: 'pixel',
    loginCommand: 'qodercli login',
  },
  {
    id: 'qwen',
    label: 'Qwen Code CLI',
    presetId: 'qwen-cli',
    baseUrl: 'cli://qwen',
    coordinateSpace: 'pixel',
    loginCommand: 'qwen',
  },
  {
    id: 'opencode',
    label: 'OpenCode CLI',
    presetId: 'opencode-cli',
    baseUrl: 'cli://opencode',
    coordinateSpace: 'pixel',
    loginCommand: 'opencode auth login',
  },
];

function cliLoginCommandForTool(tool: string): string {
  const lower = tool.trim().toLowerCase();
  const match = CLI_TOOLS.find((item) => item.id === lower);
  return match?.loginCommand ?? 'codex login';
}

function parseCliToolFromUrl(rawUrl: string): CliToolId {
  const lower = rawUrl.trim().toLowerCase();
  if (lower.startsWith('cli://claude')) return 'claude';
  if (lower.startsWith('cli://gemini')) return 'gemini';
  if (lower.startsWith('cli://kimi')) return 'kimi';
  if (lower.startsWith('cli://qoder')) return 'qoder';
  if (lower.startsWith('cli://qwen')) return 'qwen';
  if (lower.startsWith('cli://opencode')) return 'opencode';
  return 'codex';
}

function cliToolSpec(tool: CliToolId) {
  return CLI_TOOLS.find((item) => item.id === tool) ?? CLI_TOOLS[0]!;
}

interface ProviderPanelProps {
  open: boolean;
  onToggleOpen: () => void;
  status: ProviderStatus | null;
  hub: ModelHubState | null;
  discovery: DiscoveryReport | null;
  scanning: boolean;
  onScan: () => void;
  scanIntervalMins?: number;
  onSetScanInterval?: (mins: number) => Promise<void>;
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
  scanIntervalMins = 60,
  onSetScanInterval,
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
  const [kind, setKind] = useState<ProviderKind>('cli');
  const [baseUrl, setBaseUrl] = useState('cli://codex');
  const [model, setModel] = useState('default');
  const [modelChoices, setModelChoices] = useState<string[]>(['default']);
  const [apiKey, setApiKey] = useState('');
  const [apiKeyEnv, setApiKeyEnv] = useState('');
  const [isLocal, setIsLocal] = useState(false);
  const [coordinateSpace, setCoordinateSpace] = useState<CoordinateSpace | null>('pixel');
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
  const [autoWireRoles, setAutoWireRoles] = useState(false);
  const [liveProbing, setLiveProbing] = useState(false);
  const [liveProbeResult, setLiveProbeResult] = useState<LiveProbeResult | null>(null);
  const [cardProbeMsg, setCardProbeMsg] = useState<Record<string, ProbeResult>>({});
  const [cardProbingIds, setCardProbingIds] = useState<Record<string, boolean>>({});
  const [deletingId, setDeletingId] = useState<string | null>(null);
  const [switchingId, setSwitchingId] = useState<string | null>(null);
  const [quickBusy, setQuickBusy] = useState(false);
  const [saving, setSaving] = useState(false);
  const [deciderOpen, setDeciderOpen] = useState(false);
  const [showAllDetected, setShowAllDetected] = useState(false);
  const [scanIntervalBusy, setScanIntervalBusy] = useState(false);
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

  const isCliMode = kind === 'cli';
  const selectedCliTool = parseCliToolFromUrl(baseUrl);

  const resetEditor = (defaultKind: ProviderKind = 'openai-compat') => {
    probeSeqRef.current += 1;
    liveProbeSeqRef.current += 1;
    setEditingId(null);
    if (defaultKind === 'cli') {
      const spec = cliToolSpec('codex');
      setPresetId(spec.presetId);
      setName(spec.label);
      setKind('cli');
      setBaseUrl(spec.baseUrl);
      setModel('default');
      setModelChoices(['default']);
      setIsLocal(false);
      setCoordinateSpace(spec.coordinateSpace);
    } else {
      setPresetId(null);
      setName('');
      setKind(defaultKind);
      setBaseUrl('');
      setModel('');
      setModelChoices([]);
      setIsLocal(false);
      setCoordinateSpace(null);
    }
    setApiKey('');
    setApiKeyEnv('');
    setTuning('balanced');
    setPromptCaching(true);
    setTimeoutSecs(null);
    setTuningOpen(false);
    setHasExistingSecret(false);
    setProbing(false);
    setProbeResult(null);
    setProbeDescriptors(undefined);
    setAutoWireRoles(false);
    setLiveProbing(false);
    setLiveProbeResult(null);
    setError(null);
  };

  useEffect(() => {
    if (!open) {
      resetEditor('openai-compat');
      setEditorOpen(false);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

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

  const selectCliTool = (tool: CliToolId) => {
    const spec = cliToolSpec(tool);
    setPresetId(spec.presetId);
    setKind('cli');
    setBaseUrl(spec.baseUrl);
    setIsLocal(false);
    setCoordinateSpace(spec.coordinateSpace);
    setApiKey('');
    setApiKeyEnv('');
    setPromptCaching(false);
    setProbeResult(null);
    if (!editingId) {
      const isDefaultLabel = CLI_TOOLS.some((item) => item.label === name.trim());
      if (!name.trim() || isDefaultLabel) {
        setName(spec.label);
      }
      if (!model.trim()) {
        setModel('default');
      }
    }
  };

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
    setIsLocal(preset.kind === 'cli' ? false : preset.is_local);
    setCoordinateSpace(preset.coordinate_space);
    setTuning('balanced');
    setPromptCaching(preset.kind !== 'cli');
    setTimeoutSecs(null);
    setTuningOpen(false);
    setHasExistingSecret(false);
    setProbing(false);
    setProbeResult(null);
    setProbeDescriptors(undefined);
    setAutoWireRoles(preset.kind !== 'cli' && Boolean(preset.live_model || preset.stt_model));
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
    setIsLocal(prof.kind === 'cli' ? false : prof.is_local);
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
    const effectiveModel = isCliMode ? model.trim() || 'default' : model.trim() || null;
    try {
      const res = await onProbe({
        provider_id: editingId,
        preset_id: presetId,
        kind,
        base_url: baseUrl.trim() || null,
        model: effectiveModel,
        api_key: isCliMode ? null : apiKey.trim() || null,
        api_key_env: isCliMode ? null : apiKeyEnv.trim() || null,
      });
      if (probeSeqRef.current !== mySeq) return;
      setProbeResult(res);
      setProbeDescriptors(res.model_descriptors);
      if (res.ok && res.models.length > 0) {
        setModelChoices(res.models);
        if (!isCliMode) {
          const brainCandidates = filterModelsForBrain(res.models, res.model_descriptors);
          if (!model.trim()) {
            setModel(brainCandidates[0]?.id ?? res.models[0] ?? '');
          }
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
        api_key_env: prof.kind === 'cli' ? null : prof.api_key_env,
      });
      setCardProbeMsg((prev) => ({ ...prev, [prof.id]: res }));
    } catch (err) {
      setError(String(err));
    } finally {
      setCardProbingIds((prev) => ({ ...prev, [prof.id]: false }));
    }
  };

  const handleSwitchBrain = async (providerId: string) => {
    if (switchingId) return;
    setSwitchingId(providerId);
    setError(null);
    try {
      await onQuickSwitchBrain(providerId);
    } catch (err) {
      setError(String(err));
    } finally {
      setSwitchingId(null);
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
    const trimmedModel = isCliMode ? model.trim() || 'default' : model.trim();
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
    const useAtomicAutoWire = editingId === null && !isCliMode && autoWireRoles;
    const cliSpec = isCliMode ? cliToolSpec(selectedCliTool) : null;
    try {
      const routeWarning = await onUpsert(
        {
          id,
          name: trimmedName,
          preset_id: isCliMode ? cliSpec!.presetId : presetId,
          kind,
          base_url: isCliMode ? cliSpec!.baseUrl : baseUrl.trim() || null,
          default_model: trimmedModel,
          models: isCliMode
            ? [trimmedModel]
            : modelChoices.includes(trimmedModel)
              ? modelChoices
              : [trimmedModel, ...modelChoices],
          api_key: isCliMode ? null : apiKey.trim() || null,
          api_key_env: isCliMode ? null : apiKeyEnv.trim() || null,
          is_local: isCliMode ? false : isLocal,
          coordinate_space: isCliMode ? cliSpec!.coordinateSpace : coordinateSpace,
          tuning,
          prompt_caching: isCliMode ? false : promptCaching,
          timeout_secs: timeoutSecs,
          auto_wire_roles: useAtomicAutoWire,
        },
        useAtomicAutoWire ? false : shouldActivateBrain,
      );
      setApiKey('');
      setEditorOpen(false);
      resetEditor('openai-compat');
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

  const handleQuickEnableCli = async (cli: CliToolDiscovery) => {
    if (quickBusy) return;
    setQuickBusy(true);
    setError(null);
    const preset = presets.find((p) => p.id === cli.preset_id);
    const fallbackCoord: CoordinateSpace = cli.tool === 'gemini' ? 'norm1000' : 'pixel';
    const id = slugifyProfileId(
      cli.preset_id,
      providers.map((p) => p.id),
    );
    try {
      const routeWarning = await onUpsert(
        {
          id,
          name: cli.name,
          preset_id: cli.preset_id,
          kind: 'cli',
          base_url: cli.base_url,
          default_model: 'default',
          models: ['default'],
          api_key: null,
          api_key_env: null,
          is_local: false,
          coordinate_space: preset?.coordinate_space ?? fallbackCoord,
          prompt_caching: false,
          auto_wire_roles: false,
        },
        true,
      );
      if (routeWarning) setError(routeWarning);
    } catch (err) {
      setError(String(err));
    } finally {
      setQuickBusy(false);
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
        ? 'border-emerald-500/30 bg-emerald-500/10 text-emerald-200'
        : res.status === 'auth_required'
          ? 'border-amber-500/30 bg-amber-500/10 text-amber-200'
          : 'border-rose-500/30 bg-rose-500/10 text-rose-200';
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
              {res.http_status
                ? t('models.probeAuthRequired', { status: res.http_status })
                : t('models.cliNeedsLogin')}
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
  const newCliTools = (discovery?.cli_tools ?? [])
    .filter((c) => c.available && !savedPresetIds.has(c.preset_id.toLowerCase()))
    .sort((a, b) => Number(b.authenticated) - Number(a.authenticated));
  const newLocalEngines = (discovery?.local_engines ?? []).filter(
    (e) => e.reachable && !savedPresetIds.has(e.preset_id.toLowerCase()),
  );
  const newEnvHints = (discovery?.env_presets ?? [])
    .filter((h) => !savedPresetIds.has(h.preset_id.toLowerCase()))
    .map((h) => ({ hint: h, preset: presets.find((p) => p.id === h.preset_id) }))
    .filter((x): x is { hint: typeof x.hint; preset: ProviderPreset } => Boolean(x.preset));

  type DetectedEntry =
    | { kind: 'cli'; key: string; cli: CliToolDiscovery }
    | { kind: 'local'; key: string; eng: LocalEngineDiscovery }
    | { kind: 'env'; key: string; hint: typeof newEnvHints[number]['hint']; preset: ProviderPreset };

  const readyCliTools = newCliTools.filter((c) => c.authenticated);
  const unauthCliTools = newCliTools.filter((c) => !c.authenticated);
  const allDetected: DetectedEntry[] = [
    ...readyCliTools.map((cli): DetectedEntry => ({ kind: 'cli', key: `cli:${cli.preset_id}`, cli })),
    ...newLocalEngines.map((eng): DetectedEntry => ({ kind: 'local', key: `local:${eng.preset_id}`, eng })),
    ...newEnvHints.map(
      ({ hint, preset }): DetectedEntry => ({ kind: 'env', key: `env:${hint.preset_id}`, hint, preset }),
    ),
    ...unauthCliTools.map((cli): DetectedEntry => ({ kind: 'cli', key: `cli:${cli.preset_id}`, cli })),
  ];
  const DETECTED_CAP = 3;
  const visibleDetected = showAllDetected ? allDetected : allDetected.slice(0, DETECTED_CAP);
  const hiddenDetectedCount = Math.max(0, allDetected.length - DETECTED_CAP);
  const hasDetected = allDetected.length > 0;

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
          <span className="w-16 shrink-0 text-[10px] text-slate-400">{label}</span>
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
            className="min-w-0 flex-1 rounded-md border border-white/10 bg-white/[0.04] px-1.5 py-1 text-[10px] text-slate-100"
          >
            {includeDisabled && <option value="disabled">{t('models.routeDisabled')}</option>}
            {includeLocal && (
              <option value="local">
                {t(role === 'stt' ? 'models.routeLocalStt' : 'models.routeLocal')}
              </option>
            )}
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
          <div className="flex items-center gap-1.5 pl-[70px]">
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
              className="min-w-0 flex-1 rounded border border-white/10 bg-white/[0.03] px-1.5 py-0.5 font-mono text-[9px] text-slate-200 placeholder:text-slate-600"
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
                className="shrink-0 rounded border border-white/10 bg-white/[0.04] px-1.5 py-0.5 text-[9px] text-slate-200 hover:bg-white/[0.08] disabled:opacity-40"
              >
                {liveProbing ? '…' : t('models.testWs')}
              </button>
            )}
          </div>
        )}
        {current.type === 'profile' && activeProf && brainTextOnlyWarn && (
          <p className="pl-[70px] text-[9px] text-amber-300">{t('models.textOnlyWarning')}</p>
        )}
        {role === 'live' && current.type === 'profile' && liveProbeResult && (
          <div className="pl-[70px]">{renderProbeBanner(liveProbeResult, true)}</div>
        )}
      </div>
    );
  };

  const activeBrainProfile = providers.find((p) => p.id === activeBrainId) ?? null;
  const headerModelSummary = status
    ? status.kind === 'cli' && status.model === 'default'
      ? (activeBrainProfile?.name ?? cliToolSpec(parseCliToolFromUrl(status.base_url)).label)
      : status.model
    : t('provider.notConfigured');

  return (
    <section className="rounded-xl border border-white/10 bg-white/[0.03] p-3 text-[11px]">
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
          <h2 className="shrink-0 font-medium text-slate-100">{t('models.hubTitle')}</h2>
          <span className="truncate font-mono text-[10px] text-slate-400">
            {headerModelSummary}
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
            className="max-w-[128px] shrink-0 rounded-md border border-white/10 bg-white/[0.04] px-1.5 py-0.5 text-[9px] text-slate-200"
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

      {/* Keep error visible even when panel is collapsed. */}
      {error && (
        <p
          role="alert"
          className="mt-2 rounded-md border border-rose-500/35 bg-rose-500/10 px-2 py-1 text-[10px] text-rose-200"
        >
          {error}
        </p>
      )}

      {open && (
        <div id={bodyId} className="mt-2.5 space-y-2.5">
          {/* Auto-detected local CLIs, engines, and env vars (compact, capped to 3 by default) */}
          {hasDetected && (
            <div className="space-y-1.5 rounded-lg border border-white/10 bg-white/[0.02] p-2">
              <div className="flex items-center justify-between gap-2">
                <span className="flex items-center gap-1.5 text-[10px] font-medium text-slate-300">
                  <Terminal aria-hidden="true" className="h-3 w-3 text-slate-400" />
                  {t('models.detectedBanner')}
                </span>
                {hiddenDetectedCount > 0 && (
                  <button
                    type="button"
                    aria-expanded={showAllDetected}
                    onClick={() => setShowAllDetected((v) => !v)}
                    className="text-[9px] text-slate-400 hover:text-slate-200"
                  >
                    {showAllDetected
                      ? t('hud.collapse')
                      : t('models.showMoreDetected', { count: hiddenDetectedCount })}
                  </button>
                )}
              </div>
              <div className="space-y-1">
                {visibleDetected.map((entry) => {
                  if (entry.kind === 'cli') {
                    const cli = entry.cli;
                    const blockedByLocal = keepLocal;
                    return (
                      <div
                        key={entry.key}
                        className="flex items-center justify-between gap-2 rounded-md border border-white/10 bg-white/[0.03] px-2.5 py-1.5"
                      >
                        <div className="min-w-0">
                          <div className="flex items-center gap-1.5">
                            <span className="truncate text-[10px] font-medium text-slate-100">
                              {cli.name}
                            </span>
                            <span className="shrink-0 rounded border border-white/10 px-1 py-0.5 text-[8px] text-slate-400">
                              {t('models.badgeCli')}
                            </span>
                          </div>
                          {cli.version && (
                            <p className="truncate font-mono text-[9px] text-slate-500">
                              {cli.version}
                            </p>
                          )}
                        </div>
                        {cli.authenticated ? (
                          <div className="flex shrink-0 items-center gap-1.5">
                            <span className="text-[9px] text-slate-500">
                              {t('models.cliSignedIn')}
                            </span>
                            <button
                              type="button"
                              disabled={quickBusy || blockedByLocal}
                              title={blockedByLocal ? t('models.blockedKeepLocal') : undefined}
                              onClick={() => void handleQuickEnableCli(cli)}
                              className="shrink-0 rounded-md border border-white/20 bg-white/10 px-2.5 py-1 text-[9px] font-medium text-slate-100 hover:bg-white/15 disabled:opacity-40"
                            >
                              {t('models.enableCli')}
                            </button>
                          </div>
                        ) : (
                          <span
                            title={cliLoginCommandForTool(cli.tool)}
                            className="shrink-0 rounded border border-white/10 bg-white/[0.03] px-1.5 py-0.5 text-[9px] text-slate-400"
                          >
                            {t('models.cliNeedsLogin')}
                          </span>
                        )}
                      </div>
                    );
                  }
                  if (entry.kind === 'local') {
                    const eng = entry.eng;
                    return (
                      <div
                        key={entry.key}
                        className="flex items-center justify-between gap-2 rounded-md border border-white/10 bg-white/[0.03] px-2.5 py-1.5"
                      >
                        <div className="flex min-w-0 items-center gap-1.5">
                          <span className="truncate text-[10px] font-medium text-slate-100">
                            {eng.name}
                          </span>
                          <span className="shrink-0 font-mono text-[9px] text-slate-500">
                            {eng.models.length}
                          </span>
                        </div>
                        <button
                          type="button"
                          disabled={quickBusy}
                          onClick={() => void handleQuickEnableLocal(eng)}
                          className="shrink-0 rounded-md border border-white/20 bg-white/10 px-2.5 py-1 text-[9px] font-medium text-slate-100 hover:bg-white/15 disabled:opacity-40"
                        >
                          {t('models.enableCli')}
                        </button>
                      </div>
                    );
                  }
                  const { hint, preset } = entry;
                  return (
                    <div
                      key={entry.key}
                      className="flex items-center justify-between gap-2 rounded-md border border-white/10 bg-white/[0.03] px-2.5 py-1.5"
                    >
                      <div className="flex min-w-0 items-center gap-1.5">
                        <span className="truncate text-[10px] font-medium text-slate-100">
                          {preset.name}
                        </span>
                        <span className="truncate font-mono text-[9px] text-slate-500">
                          {hint.env_var}
                        </span>
                      </div>
                      <button
                        type="button"
                        disabled={quickBusy || (keepLocal && !preset.is_local)}
                        onClick={() => void handleQuickEnableEnv(preset)}
                        className="shrink-0 rounded-md border border-white/20 bg-white/10 px-2.5 py-1 text-[9px] font-medium text-slate-100 hover:bg-white/15 disabled:opacity-40"
                      >
                        {t('models.enableCli')}
                      </button>
                    </div>
                  );
                })}
              </div>
            </div>
          )}

          {/* Header actions */}
          <div className="flex items-center justify-between gap-2">
            <span className="text-[10px] text-slate-400">
              {t('models.providersCount', { count: providers.length })}
            </span>
            <div className="flex items-center gap-1.5">
              <button
                type="button"
                disabled={scanning}
                aria-label={t('models.scan')}
                onClick={onScan}
                className="flex items-center gap-1 rounded-md border border-white/10 bg-white/[0.03] px-2 py-0.5 text-[9px] text-slate-300 hover:bg-white/[0.07] disabled:opacity-50"
              >
                <RefreshCw
                  aria-hidden="true"
                  className={`h-2.5 w-2.5 ${scanning ? 'animate-spin' : ''}`}
                />
                {t('models.scan')}
              </button>
              <button
                type="button"
                aria-expanded={editorOpen}
                onClick={() => {
                  const wasEditing = editingId !== null;
                  resetEditor('cli');
                  setEditorOpen((v) => (wasEditing ? true : !v));
                }}
                className="flex items-center gap-1 rounded-md border border-white/15 bg-white/[0.07] px-2 py-0.5 text-[9px] font-medium text-slate-100 hover:bg-white/[0.12]"
              >
                <Plus aria-hidden="true" className="h-3 w-3" />
                {t('models.addProvider')}
              </button>
            </div>
          </div>

          {/* Saved models list (single-row minimalist cards) */}
          {providers.length === 0 ? (
            <p className="rounded-lg border border-dashed border-white/10 bg-white/[0.02] px-2.5 py-2 text-[10px] text-slate-500">
              {t('models.emptyProviders')}
            </p>
          ) : (
            <div className="space-y-1.5">
              {providers.map((prof) => {
                const roles = rolesForProfile(prof.id, routes);
                const isActiveBrain = activeBrainId === prof.id;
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
                const subtitle =
                  prof.kind === 'cli'
                    ? prof.default_model === 'default'
                      ? parseCliToolFromUrl(prof.effective_base_url)
                      : `${parseCliToolFromUrl(prof.effective_base_url)} · ${prof.default_model}`
                    : prof.default_model;

                return (
                  <div
                    key={prof.id}
                    className={`rounded-lg border px-2.5 py-2 transition ${
                      isActiveBrain && !pol.blocked
                        ? 'border-white/25 bg-white/[0.06]'
                        : 'border-white/10 bg-white/[0.02]'
                    }`}
                  >
                    <div className="flex items-center justify-between gap-2">
                      <div className="flex min-w-0 items-center gap-2">
                        <span
                          aria-hidden="true"
                          className={`h-1.5 w-1.5 shrink-0 rounded-full ${
                            pol.blocked
                              ? 'bg-rose-400'
                              : isActiveBrain
                                ? 'bg-emerald-400'
                                : 'bg-slate-600'
                          }`}
                        />
                        <div className="min-w-0">
                          <div className="flex items-center gap-1.5">
                            <span className="truncate text-[10px] font-medium text-slate-100">
                              {prof.name}
                            </span>
                            {pol.blocked && pol.reasonKey && (
                              <span className="shrink-0 text-[8px] text-rose-300">
                                {t(pol.reasonKey)}
                              </span>
                            )}
                          </div>
                          <p className="truncate font-mono text-[9px] text-slate-500">{subtitle}</p>
                        </div>
                      </div>

                      <div className="flex shrink-0 items-center gap-1">
                        {isActiveBrain && !pol.blocked ? (
                          <span className="flex items-center gap-0.5 rounded-md border border-white/15 bg-white/[0.06] px-1.5 py-0.5 text-[9px] text-slate-200">
                            <Check aria-hidden="true" className="h-2.5 w-2.5 text-emerald-400" />
                            {t('models.activeBadge')}
                          </span>
                        ) : (
                          !pol.blocked && (
                            <button
                              type="button"
                              disabled={switchingId === prof.id}
                              onClick={() => void handleSwitchBrain(prof.id)}
                              className="rounded-md border border-white/15 bg-white/[0.04] px-2 py-0.5 text-[9px] text-slate-200 hover:bg-white/[0.1] disabled:opacity-40"
                            >
                              {switchingId === prof.id ? '…' : t('models.useModel')}
                            </button>
                          )
                        )}
                        <button
                          type="button"
                          disabled={isCardProbing || pol.blocked}
                          aria-label={`${t('models.probe')} ${prof.name}`}
                          onClick={() => void handleProbeCard(prof)}
                          className="rounded-md border border-white/10 px-1.5 py-0.5 text-[9px] text-slate-400 hover:bg-white/[0.06] hover:text-slate-200 disabled:opacity-40"
                        >
                          {isCardProbing ? '…' : t('models.probe')}
                        </button>
                        <button
                          type="button"
                          aria-label={`${t('models.edit')} ${prof.name}`}
                          onClick={() => startEdit(prof)}
                          className="rounded-md border border-white/10 p-1 text-slate-400 hover:bg-white/[0.06] hover:text-slate-200"
                        >
                          <Pencil aria-hidden="true" className="h-2.5 w-2.5" />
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
                          className="rounded-md border border-white/10 p-1 text-slate-400 hover:border-rose-500/30 hover:bg-rose-500/10 hover:text-rose-300 disabled:opacity-40"
                        >
                          <Trash2 aria-hidden="true" className="h-2.5 w-2.5" />
                        </button>
                      </div>
                    </div>

                    {confirmDeleteId === prof.id && (
                      <div className="mt-1.5 flex items-center justify-between gap-2 rounded border border-rose-500/35 bg-rose-500/10 px-2 py-1 text-[9px] text-rose-200">
                        <span>
                          {t('models.deleteActiveWarn', {
                            roles: roles.map(roleBadgeLabel).join(', '),
                          })}
                        </span>
                        <div className="flex shrink-0 gap-1">
                          <button
                            type="button"
                            onClick={() => setConfirmDeleteId(null)}
                            className="rounded border border-white/15 px-1.5 py-0.5 text-[8px] text-slate-200"
                          >
                            {t('confirm.cancel')}
                          </button>
                          <button
                            type="button"
                            onClick={() => {
                              setConfirmDeleteId(null);
                              void handleDeleteCard(prof.id);
                            }}
                            className="rounded border border-rose-400/40 bg-rose-500/25 px-1.5 py-0.5 text-[8px] text-rose-50"
                          >
                            {t('models.delete')}
                          </button>
                        </div>
                      </div>
                    )}

                    {probed && (
                      <div
                        role="status"
                        aria-live="polite"
                        className={`mt-1 font-mono text-[8px] ${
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
                            ? probed.http_status
                              ? t('models.probeAuthRequired', { status: probed.http_status })
                              : t('models.cliNeedsLogin')
                            : `${probeStageLabel(probed.stage)}: ${t('models.probeFail', {
                                error: probed.error ?? 'error',
                              })}`}
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          )}

          {/* Minimal Add / Edit Drawer */}
          {editorOpen && (
            <div className="space-y-2 rounded-lg border border-white/15 bg-black/25 p-2.5">
              {!editingId && (
                <ModelPresetPicker
                  presets={presets}
                  selectedPresetId={presetId}
                  onSelectPreset={applyPreset}
                  onSelectCustom={() => resetEditor('openai-compat')}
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
                  className="rounded-md border border-white/10 bg-white/[0.04] px-2 py-1 text-[10px] text-slate-100 placeholder:text-slate-500"
                />
                <select
                  aria-label={t('provider.kind')}
                  value={kind}
                  onChange={(e) => {
                    const nextKind = e.target.value as ProviderKind;
                    probeSeqRef.current += 1;
                    setProbing(false);
                    setProbeResult(null);
                    setProbeDescriptors(undefined);
                    if (nextKind === 'cli') {
                      setModelChoices(['default']);
                      setModel('default');
                      selectCliTool(selectedCliTool);
                    } else {
                      const wasCli = kind === 'cli';
                      setKind(nextKind);
                      if (wasCli) {
                        setPresetId(null);
                        setCoordinateSpace(null);
                        setPromptCaching(true);
                        setModelChoices([]);
                        if (baseUrl.startsWith('cli://')) {
                          setBaseUrl('');
                        }
                        if (model === 'default') {
                          setModel('');
                        }
                      }
                    }
                  }}
                  className="rounded-md border border-white/10 bg-white/[0.04] px-2 py-1 text-[10px] text-slate-200"
                >
                  <option value="cli">{t('provider.kindCli')}</option>
                  <option value="openai-compat">{t('provider.kindCompat')}</option>
                  <option value="openai">{t('provider.kindOpenai')}</option>
                  <option value="anthropic">{t('provider.kindAnthropic')}</option>
                  <option value="gemini">{t('provider.kindGemini')}</option>
                </select>
              </div>

              {isCliMode ? (
                <>
                  <select
                    aria-label={t('models.cliToolLabel')}
                    value={selectedCliTool}
                    onChange={(e) => selectCliTool(e.target.value as CliToolId)}
                    className="w-full rounded-md border border-white/10 bg-white/[0.04] px-2 py-1 text-[10px] text-slate-100"
                  >
                    {CLI_TOOLS.map((tool) => (
                      <option key={tool.id} value={tool.id}>
                        {tool.label}
                      </option>
                    ))}
                  </select>

                  <div className="flex gap-1.5">
                    <input
                      type="text"
                      aria-label={t('provider.model')}
                      value={model}
                      list={`${bodyId}-cli-models`}
                      onChange={(e) => setModel(e.target.value)}
                      placeholder="default"
                      className="min-w-0 flex-1 rounded-md border border-white/10 bg-white/[0.04] px-2 py-1 font-mono text-[10px] text-slate-100 placeholder:text-slate-500"
                    />
                    <datalist id={`${bodyId}-cli-models`}>
                      {modelChoices.map((m) => (
                        <option key={m} value={m} />
                      ))}
                    </datalist>
                    <button
                      type="button"
                      disabled={probing}
                      onClick={() => void handleProbeEditor()}
                      className="shrink-0 rounded-md border border-white/15 bg-white/[0.06] px-2.5 py-1 text-[10px] text-slate-200 hover:bg-white/[0.1] disabled:opacity-50"
                    >
                      {probing ? t('models.probing') : t('models.probe')}
                    </button>
                  </div>

                  <p className="text-[9px] text-slate-400">{t('models.cliAuthNote')}</p>

                  {probeResult && renderProbeBanner(probeResult)}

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
                        className={`rounded-md border px-1.5 py-1 text-[9px] transition ${
                          tuning === tier
                            ? 'border-white/25 bg-white/10 text-slate-100'
                            : 'border-white/10 bg-white/[0.02] text-slate-400 hover:text-slate-200'
                        }`}
                      >
                        {t(`models.tuning.${tier}`)}
                      </button>
                    ))}
                  </div>
                </>
              ) : (
                <>
                  <input
                    type="text"
                    aria-label={t('provider.baseUrl')}
                    value={baseUrl}
                    onChange={(e) => setBaseUrl(e.target.value)}
                    placeholder={t('provider.baseUrl')}
                    className="w-full rounded-md border border-white/10 bg-white/[0.04] px-2 py-1 font-mono text-[10px] text-slate-100 placeholder:text-slate-500"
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
                      className="min-w-0 flex-1 rounded-md border border-white/10 bg-white/[0.04] px-2 py-1 font-mono text-[10px] text-slate-100 placeholder:text-slate-500"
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
                      className="shrink-0 rounded-md border border-white/15 bg-white/[0.06] px-2.5 py-1 text-[10px] text-slate-200 hover:bg-white/[0.1] disabled:opacity-50"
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
                                ? 'border-white/30 bg-white/10 text-slate-100'
                                : 'border-white/10 bg-white/[0.02] text-slate-400 hover:text-slate-200'
                            }`}
                          >
                            <span>{desc.id}</span>
                            {desc.vision && (
                              <span className="text-[7px] text-slate-300">
                                {t('models.capVision')}
                              </span>
                            )}
                            {desc.live && (
                              <span className="text-[7px] text-slate-300">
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
                      className="rounded-md border border-white/10 bg-white/[0.04] px-2 py-1 text-[10px] text-slate-100 placeholder:text-slate-500"
                    />
                    <input
                      type="text"
                      autoComplete="off"
                      aria-label={t('models.envVarOptional')}
                      value={apiKeyEnv}
                      onChange={(e) => setApiKeyEnv(e.target.value)}
                      placeholder={t('models.envVarOptional')}
                      className="rounded-md border border-white/10 bg-white/[0.04] px-2 py-1 font-mono text-[10px] text-slate-100 placeholder:text-slate-500"
                    />
                  </div>
                  {editingId === null && (presetId === 'openai' || presetId === 'gemini') && (
                    <label className="flex items-center gap-1.5 text-[9px] text-slate-300">
                      <input
                        type="checkbox"
                        checked={autoWireRoles}
                        onChange={(e) => setAutoWireRoles(e.target.checked)}
                        className="h-3 w-3 rounded border-white/20 bg-white/[0.04]"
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
                    <div className="space-y-1.5 rounded-md border border-white/10 bg-white/[0.02] p-2">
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
                                ? 'border-white/25 bg-white/10 text-slate-100'
                                : 'border-white/10 bg-white/[0.02] text-slate-400 hover:text-slate-200'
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
                            className="h-3 w-3 rounded border-white/20 bg-white/[0.04]"
                          />
                          <span>{t('models.promptCaching')}</span>
                        </label>
                        <select
                          aria-label={t('models.timeoutLabel')}
                          value={
                            timeoutSecs ?? (tuning === 'fast' ? 45 : tuning === 'balanced' ? 90 : 150)
                          }
                          onChange={(e) => setTimeoutSecs(Number(e.target.value))}
                          className="rounded border border-white/10 bg-white/[0.04] px-1.5 py-0.5 text-[9px] text-slate-200"
                        >
                          <option value={45}>45s</option>
                          <option value={90}>90s</option>
                          <option value={150}>150s</option>
                        </select>
                      </div>
                    </div>
                  )}
                </>
              )}

              <div className="flex justify-end gap-1.5 pt-1">
                <button
                  type="button"
                  onClick={() => {
                    resetEditor('openai-compat');
                    setEditorOpen(false);
                  }}
                  className="rounded-md border border-white/10 px-2.5 py-1 text-[10px] text-slate-300 hover:bg-white/[0.06]"
                >
                  {t('confirm.cancel')}
                </button>
                <button
                  type="button"
                  disabled={saving}
                  onClick={() => void handleSaveEditor()}
                  className="rounded-md border border-white/25 bg-white/12 px-2.5 py-1 text-[10px] font-medium text-slate-100 hover:bg-white/20 disabled:opacity-50"
                >
                  {saving ? '…' : t('provider.save')}
                </button>
              </div>
            </div>
          )}

          {/* Progressive disclosure: Role Routing, Spending Limit, Export/Import */}
          <details className="group rounded-lg border border-white/10 bg-white/[0.02]">
            <summary className="flex cursor-pointer list-none items-center gap-1.5 px-2.5 py-2 text-[10px] text-slate-400 hover:text-slate-200 [&::-webkit-details-marker]:hidden">
              <ChevronRight
                aria-hidden="true"
                className="h-3 w-3 transition group-open:rotate-90"
              />
              <span>{t('models.advancedSettings')}</span>
            </summary>
            <div className="space-y-3 border-t border-white/10 p-2.5">
              {/* Auto-scan interval (single quiet row inside Advanced Settings) */}
              {onSetScanInterval && (
                <div className="flex items-center justify-between gap-2">
                  <label htmlFor={`${bodyId}-scan-interval`} className="text-[10px] text-slate-300">
                    {t('models.scanInterval')}
                  </label>
                  <select
                    id={`${bodyId}-scan-interval`}
                    disabled={scanIntervalBusy}
                    value={scanIntervalMins}
                    onChange={(e) => {
                      const next = Number(e.target.value);
                      setScanIntervalBusy(true);
                      setError(null);
                      void onSetScanInterval(next)
                        .catch((err) => setError(String(err)))
                        .finally(() => setScanIntervalBusy(false));
                    }}
                    className="rounded-md border border-white/10 bg-white/[0.04] px-2 py-0.5 text-[10px] text-slate-100 disabled:opacity-50"
                  >
                    <option value={0}>{t('models.scanInterval.manual')}</option>
                    <option value={30}>{t('models.scanInterval.30m')}</option>
                    <option value={60}>{t('models.scanInterval.1h')}</option>
                    <option value={360}>{t('models.scanInterval.6h')}</option>
                    <option value={1440}>{t('models.scanInterval.24h')}</option>
                  </select>
                </div>
              )}

              {/* Role Routing */}
              {providers.length > 0 && (
                <div className="space-y-1.5">
                  <h3 className="text-[10px] font-medium text-slate-300">
                    {t('models.routingTitle')}
                  </h3>
                  {renderRoleRow('brain', t('models.roleBrain'), providers, true, false, false)}
                  {renderRoleRow('live', t('models.roleLive'), liveProviders, true, false, false)}
                  {renderRoleRow(
                    'stt',
                    t('models.roleStt'),
                    sttProviders,
                    true,
                    true,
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
                      {renderRoleRow(
                        'decider',
                        t('models.roleDecider'),
                        providers,
                        false,
                        true,
                        false,
                      )}
                    </div>
                  )}
                </div>
              )}

              {/* Spending Limit */}
              <div className="space-y-1.5">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-[10px] font-medium text-slate-300">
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
                            ? 'border-white/25 bg-white/10 text-slate-100'
                            : 'border-white/10 bg-white/[0.02] text-slate-400 hover:text-slate-200'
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
                      className="ml-auto rounded border border-white/10 px-1.5 py-0.5 text-[8px] text-slate-300 hover:bg-white/[0.06]"
                    >
                      {t('models.budgetReset')}
                    </button>
                  )}
                </div>
              </div>

              {/* Secret-Free Export / Import */}
              <div className="space-y-1.5">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-[9px] text-slate-400">{t('models.exportHint')}</span>
                  <div className="flex shrink-0 gap-1">
                    <button
                      type="button"
                      onClick={() => void handleExport()}
                      className="rounded border border-white/10 bg-white/[0.03] px-1.5 py-0.5 text-[9px] text-slate-300 hover:bg-white/[0.08]"
                    >
                      {t('models.exportBtn')}
                    </button>
                    <button
                      type="button"
                      onClick={() => {
                        setIoNotice(null);
                        setIoOpen((v) => !v);
                      }}
                      className="rounded border border-white/10 bg-white/[0.03] px-1.5 py-0.5 text-[9px] text-slate-300 hover:bg-white/[0.08]"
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
                      className="w-full rounded border border-white/10 bg-black/30 p-1.5 font-mono text-[9px] text-slate-200 placeholder:text-slate-600"
                    />
                    <div className="flex justify-end gap-1">
                      <button
                        type="button"
                        onClick={() => {
                          setIoOpen(false);
                          setIoText('');
                        }}
                        className="rounded border border-white/10 px-2 py-0.5 text-[9px] text-slate-300"
                      >
                        {t('confirm.cancel')}
                      </button>
                      <button
                        type="button"
                        disabled={!ioText.trim()}
                        onClick={() => void handleImport()}
                        className="rounded border border-white/25 bg-white/12 px-2 py-0.5 text-[9px] font-medium text-slate-100 disabled:opacity-40"
                      >
                        {t('models.importApply')}
                      </button>
                    </div>
                  </div>
                )}
              </div>
            </div>
          </details>
        </div>
      )}
    </section>
  );
}
