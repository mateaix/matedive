import type {
  ModelRoutes,
  PresetRegion,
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

export function profileSupportsStt(profile: ProviderProfileView): boolean {
  return profile.kind === 'openai' || profile.kind === 'openai-compat';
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
