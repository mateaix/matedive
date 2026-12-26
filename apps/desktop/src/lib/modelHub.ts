import type {
  ModelDescriptor,
  ModelRoutes,
  PresetRegion,
  ProbeStage,
  ProviderPreset,
  ProviderProfileView,
  SecretSource,
} from './types';

export type ModelRole = 'brain' | 'live' | 'stt' | 'decider';

export interface PolicyBlockStatus {
  blocked: boolean;
  reasonKey: 'models.blockedKeepLocal' | 'models.blockedPolicy' | null;
}

export function filterPresetsByRegion(
  presets: readonly ProviderPreset[],
  region: PresetRegion | 'all',
): ProviderPreset[] {
  if (region === 'all') return [...presets];
  return presets.filter((p) => p.region === region);
}

function originMatches(candidate: string, trusted: string): boolean {
  if (candidate.includes('?') || candidate.includes('#')) return false;
  if (trusted.includes('?') || trusted.includes('#')) return false;
  try {
    const a = new URL(candidate);
    const b = new URL(trusted);
    if (a.username || a.password || a.search || a.hash) return false;
    const ah = a.hostname.replace(/\.$/, '').toLowerCase();
    const bh = b.hostname.replace(/\.$/, '').toLowerCase();
    if (!ah || !bh || ah.includes('..') || bh.includes('..')) return false;
    return a.protocol === b.protocol && ah === bh && a.port === b.port;
  } catch {
    return false;
  }
}

export function deriveLiveKindForProfile(
  profile: ProviderProfileView,
): 'gemini-live' | 'openai-realtime' | null {
  if (profile.preset_id === 'gemini' || profile.kind === 'gemini') return 'gemini-live';
  if (profile.preset_id === 'openai' || profile.kind === 'openai') return 'openai-realtime';
  if (profile.kind === 'openai-compat') {
    const base = profile.effective_base_url.toLowerCase();
    const combined = `${profile.name} ${profile.default_model}`.toLowerCase();
    if (base.startsWith('ws://') || base.startsWith('wss://')) {
      if (combined.includes('gemini')) return 'gemini-live';
      if (combined.includes('realtime')) return 'openai-realtime';
    }
  }
  return null;
}

export function isProfileBlockedByPolicy(
  profile: ProviderProfileView,
  keepLocal: boolean,
  allowedProviders: readonly string[] | null,
  presets: readonly ProviderPreset[] = [],
  modelOverride?: string | null,
  role?: ModelRole,
): PolicyBlockStatus {
  if (keepLocal && !profile.is_local) {
    return { blocked: true, reasonKey: 'models.blockedKeepLocal' };
  }
  if (allowedProviders !== null) {
    const model = modelOverride?.trim() || profile.default_model;
    const qualified = `${profile.kind}:${model}`.toLowerCase();
    // Match Rust `check_policy_allowed`: `live_kind` applies ONLY for the `live` role.
    const liveId = role === 'live' ? deriveLiveKindForProfile(profile) : null;
    const trustedPreset = profile.preset_id
      ? presets.find(
          (p) =>
            p.id.toLowerCase() === profile.preset_id?.toLowerCase() &&
            originMatches(profile.effective_base_url, p.default_base_url),
        )?.id
      : undefined;
    const matched = allowedProviders.some((raw) => {
      const entry = raw.trim().toLowerCase();
      return (
        entry === profile.kind.toLowerCase() ||
        entry === qualified ||
        (liveId !== null && entry === liveId) ||
        (trustedPreset !== undefined && entry === trustedPreset.toLowerCase())
      );
    });
    if (!matched) {
      return { blocked: true, reasonKey: 'models.blockedPolicy' };
    }
  }
  return { blocked: false, reasonKey: null };
}

export function secretSourceLabelKey(source: SecretSource): string {
  switch (source) {
    case 'env-var':
      return 'models.sourceEnv';
    case 'keychain':
      return 'models.sourceKeychain';
    case 'private-file':
      return 'models.sourceSaved';
    case 'keyless':
      return 'models.sourceLocal';
    case 'missing':
      return 'models.sourceMissing';
  }
}

export function rolesForProfile(profileId: string, routes: ModelRoutes): ModelRole[] {
  const roles: ModelRole[] = [];
  if (routes.brain.type === 'profile' && routes.brain.provider_id === profileId) roles.push('brain');
  if (routes.live.type === 'profile' && routes.live.provider_id === profileId) roles.push('live');
  if (routes.stt.type === 'profile' && routes.stt.provider_id === profileId) roles.push('stt');
  if (routes.decider.type === 'profile' && routes.decider.provider_id === profileId) {
    roles.push('decider');
  }
  return roles;
}

export function profileSupportsLive(profile: ProviderProfileView): boolean {
  if (profile.preset_id === 'gemini' || profile.preset_id === 'openai') {
    const base = profile.effective_base_url.toLowerCase();
    if (base.startsWith('ws://') || base.startsWith('wss://')) return true;
    if (profile.preset_id === 'gemini') {
      return originMatches(profile.effective_base_url, 'https://generativelanguage.googleapis.com');
    }
    return originMatches(profile.effective_base_url, 'https://api.openai.com/v1');
  }
  if (profile.kind === 'gemini' || profile.kind === 'openai') {
    const base = profile.effective_base_url.toLowerCase();
    if (base.startsWith('ws://') || base.startsWith('wss://')) return true;
    return profile.kind === 'gemini'
      ? originMatches(profile.effective_base_url, 'https://generativelanguage.googleapis.com')
      : originMatches(profile.effective_base_url, 'https://api.openai.com/v1');
  }
  if (profile.kind === 'openai-compat') {
    const base = profile.effective_base_url.toLowerCase();
    const combined = `${profile.name} ${profile.default_model}`.toLowerCase();
    return (
      (base.startsWith('ws://') || base.startsWith('wss://')) &&
      (combined.includes('gemini') || combined.includes('realtime'))
    );
  }
  return false;
}

function isNonSttLocalLlmUrl(baseUrl: string): boolean {
  try {
    const u = new URL(baseUrl.trim());
    const host = u.hostname.replace(/\.+$/, '').toLowerCase();
    const isLoopback =
      host === 'localhost' || host.startsWith('127.') || host === '::1' || host === '[::1]';
    return isLoopback && (u.port === '11434' || u.port === '1234');
  } catch {
    return false;
  }
}

export function profileSupportsStt(profile: ProviderProfileView): boolean {
  if (profile.kind !== 'openai' && profile.kind !== 'openai-compat') return false;
  const preset = profile.preset_id?.toLowerCase();
  if (preset === 'ollama' || preset === 'lmstudio') return false;
  return !isNonSttLocalLlmUrl(profile.effective_base_url);
}

function looksSecretShaped(id: string): boolean {
  const lower = id.toLowerCase();
  return (
    lower.startsWith('sk-') ||
    lower.startsWith('aiza') ||
    lower.startsWith('ghp_') ||
    lower.startsWith('xoxb-') ||
    lower.startsWith('ant-') ||
    lower.startsWith('bearer_')
  );
}

export function slugifyProfileId(name: string, existingIds: readonly string[]): string {
  const cleaned = name
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9_-]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 40);
  let base = cleaned || 'provider';
  if (looksSecretShaped(base)) {
    base = `p-${base}`.slice(0, 40);
  }
  const taken = new Set(existingIds.map((x) => x.toLowerCase()));
  if (!taken.has(base)) return base;
  for (let i = 2; i < 1000; i += 1) {
    const candidate = `${base.slice(0, 44)}-${i}`;
    if (!taken.has(candidate)) return candidate;
  }
  return `${base.slice(0, 36)}-${Date.now().toString(36)}`;
}

export interface QuickSwitchOption {
  id: string;
  label: string;
  model: string;
  blocked: boolean;
  reasonKey: 'models.blockedKeepLocal' | 'models.blockedPolicy' | null;
}

export function buildQuickSwitchBrainOptions(
  providers: readonly ProviderProfileView[],
  keepLocal: boolean,
  allowedProviders: readonly string[] | null,
  presets: readonly ProviderPreset[] = [],
): QuickSwitchOption[] {
  return providers.map((p) => {
    const status = isProfileBlockedByPolicy(
      p,
      keepLocal,
      allowedProviders,
      presets,
      p.default_model,
      'brain',
    );
    return {
      id: p.id,
      label: p.name,
      model: p.default_model,
      blocked: status.blocked,
      reasonKey: status.reasonKey,
    };
  });
}

const EXCLUDED_NON_CHAT_TOKENS = [
  'embedding',
  'text-embedding',
  'embed-',
  'bge-',
  'rerank',
  'moderation',
  'tts-',
  '-tts',
  'dall-e',
  'imagen',
  'whisper',
  'transcribe',
  'sora',
  'veo',
  'paraformer',
  'sensevoice',
  'omni-moderation',
];

export interface ClientModelDescriptor extends ModelDescriptor {
  excluded: boolean;
}

export function classifyModelForRole(modelId: string): ClientModelDescriptor {
  const id = modelId.trim();
  const lower = id.toLowerCase();
  if (lower === 'default' || lower === 'auto') {
    return {
      id,
      vision: true,
      live: false,
      stt: false,
      text_only_warning: false,
      excluded: false,
    };
  }
  const excluded = EXCLUDED_NON_CHAT_TOKENS.some((tok) => lower.includes(tok));
  const stt =
    lower.includes('whisper') ||
    lower.includes('transcribe') ||
    lower.includes('asr') ||
    lower.includes('paraformer') ||
    lower.includes('sensevoice');
  const live =
    lower.includes('realtime') ||
    lower.includes('native-audio') ||
    lower.includes('-live') ||
    lower.startsWith('live-') ||
    lower.includes('gemini-2.0-flash-live') ||
    lower.includes('gemini-2.5-flash-native-audio');
  const hasVisionToken =
    lower.includes('gpt-4o') ||
    lower.includes('gpt-4.1') ||
    lower.includes('gpt-5') ||
    lower.startsWith('o3') ||
    lower.startsWith('o4') ||
    lower.includes('/o3') ||
    lower.includes('/o4') ||
    lower.includes('claude-3') ||
    lower.includes('claude-4') ||
    lower.includes('claude-sonnet') ||
    lower.includes('claude-opus') ||
    lower.includes('claude-haiku') ||
    lower.includes('gemini-') ||
    lower.includes('-vl') ||
    lower.includes('vl-') ||
    lower.includes('qwen2.5-vl') ||
    lower.includes('qwen3-vl') ||
    lower.includes('qvq') ||
    lower.includes('glm-4v') ||
    lower.includes('glm-4.5v') ||
    lower.includes('glm-4.6v') ||
    lower.includes('vision') ||
    lower.includes('doubao-seed') ||
    lower.includes('kimi-k2.5') ||
    lower.includes('pixtral') ||
    lower.includes('llava') ||
    lower.includes('minicpm-v') ||
    lower.includes('internvl') ||
    lower.includes('gemma3') ||
    lower.includes('gemma-3') ||
    lower.includes('gemma4') ||
    lower.includes('gemma-4') ||
    lower.includes('llama-4') ||
    lower.includes('-omni');
  const excludedNonVision = excluded || lower.includes('o1-mini') || lower.includes('o3-mini');
  const vision = hasVisionToken && !excludedNonVision && !stt;
  const text_only_warning =
    !vision &&
    !stt &&
    (lower.includes('deepseek-chat') ||
      lower.includes('deepseek-reasoner') ||
      lower.includes('deepseek-r1') ||
      lower.includes('deepseek-v3') ||
      lower.includes('qwen-turbo') ||
      lower.includes('qwen-plus') ||
      lower.includes('qwen-max') ||
      lower.includes('glm-4-flash') ||
      lower.includes('glm-4-plus') ||
      lower.includes('glm-4-air') ||
      lower.includes('o1-mini') ||
      lower.includes('o3-mini') ||
      (lower.includes('llama3') && !lower.includes('vision')) ||
      (lower.includes('llama-3') && !lower.includes('vision')) ||
      (lower.includes('mistral') && !lower.includes('vision') && !lower.includes('pixtral')));
  return { id, vision, live, stt, text_only_warning, excluded };
}

export function filterModelsForBrain(
  models: readonly string[],
  descriptors?: readonly ModelDescriptor[],
): ClientModelDescriptor[] {
  const byId = new Map<string, ModelDescriptor>();
  if (descriptors) {
    for (const d of descriptors) byId.set(d.id, d);
  }
  return models
    .map((m) => {
      const classified = classifyModelForRole(m);
      const server = byId.get(m);
      return server ? { ...server, excluded: classified.excluded } : classified;
    })
    .filter((d) => !d.excluded);
}

export function pickPreferredBrainModel(
  models: readonly string[],
  fallback: string,
): string {
  const candidates = filterModelsForBrain(models);
  const vision = candidates.find((d) => d.vision);
  if (vision) return vision.id;
  const nonTextOnly = candidates.find((d) => !d.text_only_warning);
  if (nonTextOnly) return nonTextOnly.id;
  return candidates[0]?.id ?? fallback;
}

export function inferPresetIdFromApiKey(rawKey: string): string | null {
  const key = rawKey.trim();
  if (!key) return null;
  if (key.startsWith('sk-ant-')) return 'anthropic';
  if (key.startsWith('AIza')) return 'gemini';
  if (key.startsWith('sk-or-')) return 'openrouter';
  if (key.startsWith('sk-proj-') || key.startsWith('sk-svcacct-')) return 'openai';
  return null;
}

export function probeStageLabel(stage: ProbeStage): string {
  switch (stage) {
    case 'endpoint':
      return 'URL';
    case 'dns':
      return 'DNS';
    case 'tcp':
      return 'TCP';
    case 'tls':
      return 'TLS';
    case 'http':
      return 'HTTP';
    case 'websocket':
      return 'WS';
    case 'timeout':
      return 'TIMEOUT';
  }
}

export const MODEL_SCAN_INTERVALS = [0, 30, 60, 360, 1440] as const;
export type ModelScanInterval = (typeof MODEL_SCAN_INTERVALS)[number];

const MAX_SET_TIMEOUT_MS = 2_147_000_000;

export function shouldAutoScanModels(
  scannedAtMs: number | null | undefined,
  intervalMins: number,
  nowMs = Date.now(),
): boolean {
  if (!Number.isFinite(intervalMins) || intervalMins <= 0) return false;
  if (scannedAtMs == null || !Number.isFinite(scannedAtMs) || scannedAtMs <= 0) return true;
  return nowMs - scannedAtMs >= intervalMins * 60_000;
}

export function nextAutoScanDelayMs(
  scannedAtMs: number | null | undefined,
  intervalMins: number,
  nowMs = Date.now(),
): number | null {
  if (!Number.isFinite(intervalMins) || intervalMins <= 0) return null;
  if (scannedAtMs == null || !Number.isFinite(scannedAtMs) || scannedAtMs <= 0) return 0;
  const elapsed = Math.max(0, nowMs - scannedAtMs);
  const remaining = intervalMins * 60_000 - elapsed;
  if (remaining <= 0) return 0;
  return Math.min(MAX_SET_TIMEOUT_MS, Math.ceil(remaining));
}
