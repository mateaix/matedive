import { describe, expect, it } from 'vitest';
import {
  buildQuickSwitchBrainOptions,
  classifyModelForRole,
  filterModelsForBrain,
  filterPresetsByRegion,
  inferPresetIdFromApiKey,
  isProfileBlockedByPolicy,
  nextAutoScanDelayMs,
  pickPreferredBrainModel,
  probeStageLabel,
  profileSupportsLive,
  profileSupportsStt,
  rolesForProfile,
  secretSourceLabelKey,
  shouldAutoScanModels,
  slugifyProfileId,
} from './modelHub';
import type { ModelRoutes, ProviderPreset, ProviderProfileView } from './types';

const PRESETS: ProviderPreset[] = [
  {
    id: 'openai',
    name: 'OpenAI',
    region: 'global',
    kind: 'openai',
    default_base_url: 'https://api.openai.com/v1',
    default_model: 'gpt-4o',
    default_env_var: 'OPENAI_API_KEY',
    is_local: false,
    coordinate_space: 'pixel',
    live_kind: 'openai-realtime',
    live_model: 'gpt-4o-realtime-preview',
    stt_model: 'gpt-4o-mini-transcribe',
    docs_url: 'https://platform.openai.com/api-keys',
  },
  {
    id: 'deepseek',
    name: 'DeepSeek',
    region: 'china',
    kind: 'openai-compat',
    default_base_url: 'https://api.deepseek.com/v1',
    default_model: 'deepseek-chat',
    default_env_var: 'DEEPSEEK_API_KEY',
    is_local: false,
    coordinate_space: 'pixel',
    live_kind: null,
    live_model: null,
    stt_model: null,
    docs_url: 'https://platform.deepseek.com/api_keys',
  },
  {
    id: 'codex-cli',
    name: 'Codex CLI',
    region: 'cli',
    kind: 'cli',
    default_base_url: 'cli://codex',
    default_model: 'default',
    default_env_var: null,
    is_local: false,
    coordinate_space: 'pixel',
    live_kind: null,
    live_model: null,
    stt_model: null,
    docs_url: 'https://github.com/openai/codex',
  },
  {
    id: 'ollama',
    name: 'Ollama',
    region: 'local',
    kind: 'openai-compat',
    default_base_url: 'http://127.0.0.1:11434/v1',
    default_model: 'qwen2.5vl:7b',
    default_env_var: null,
    is_local: true,
    coordinate_space: 'pixel',
    live_kind: null,
    live_model: null,
    stt_model: null,
    docs_url: 'https://ollama.com/',
  },
];

const OPENAI_PROFILE: ProviderProfileView = {
  id: 'ollama', // intentionally spoofed id to verify canonical policy checks
  name: 'OpenAI',
  preset_id: 'openai',
  kind: 'openai',
  base_url: 'https://api.openai.com/v1',
  effective_base_url: 'https://api.openai.com/v1',
  default_model: 'gpt-4o',
  models: ['gpt-4o', 'gpt-4o-mini-transcribe'],
  credential_name: 'p-oa-1',
  api_key_env: null,
  is_local: false,
  coordinate_space: 'pixel',
  tuning: 'balanced',
  vision_max_edge: null,
  prompt_caching: true,
  timeout_secs: null,
  secret_source: 'keychain',
  has_secret: true,
};

const LOCAL_PROFILE: ProviderProfileView = {
  id: 'local-ollama',
  name: 'Ollama',
  preset_id: 'ollama',
  kind: 'openai-compat',
  base_url: 'http://127.0.0.1:11434/v1',
  effective_base_url: 'http://127.0.0.1:11434/v1',
  default_model: 'qwen2.5vl:7b',
  models: ['qwen2.5vl:7b'],
  credential_name: null,
  api_key_env: null,
  is_local: true,
  coordinate_space: 'pixel',
  tuning: 'balanced',
  vision_max_edge: null,
  prompt_caching: true,
  timeout_secs: null,
  secret_source: 'keyless',
  has_secret: false,
};

const CODEX_CLI_PROFILE: ProviderProfileView = {
  id: 'codex-cli',
  name: 'Codex CLI',
  preset_id: 'codex-cli',
  kind: 'cli',
  base_url: 'cli://codex',
  effective_base_url: 'cli://codex',
  default_model: 'default',
  models: ['default'],
  credential_name: null,
  api_key_env: null,
  is_local: false,
  coordinate_space: 'pixel',
  tuning: 'balanced',
  vision_max_edge: null,
  prompt_caching: false,
  timeout_secs: null,
  secret_source: 'keyless',
  has_secret: false,
};

describe('modelHub helpers', () => {
  it('filters presets by region', () => {
    expect(filterPresetsByRegion(PRESETS, 'all')).toHaveLength(4);
    expect(filterPresetsByRegion(PRESETS, 'cli').map((p) => p.id)).toEqual(['codex-cli']);
    expect(filterPresetsByRegion(PRESETS, 'china').map((p) => p.id)).toEqual(['deepseek']);
    expect(filterPresetsByRegion(PRESETS, 'local').map((p) => p.id)).toEqual(['ollama']);
  });

  it('treats CLI providers as cloud-egress non-live non-stt with default vision', () => {
    expect(isProfileBlockedByPolicy(CODEX_CLI_PROFILE, true, null, PRESETS)).toEqual({
      blocked: true,
      reasonKey: 'models.blockedKeepLocal',
    });
    expect(isProfileBlockedByPolicy(CODEX_CLI_PROFILE, false, ['codex-cli'], PRESETS)).toEqual({
      blocked: false,
      reasonKey: null,
    });
    expect(profileSupportsLive(CODEX_CLI_PROFILE)).toBe(false);
    expect(profileSupportsStt(CODEX_CLI_PROFILE)).toBe(false);
    expect(classifyModelForRole('default')).toMatchObject({
      vision: true,
      text_only_warning: false,
      excluded: false,
    });
    expect(classifyModelForRole('auto')).toMatchObject({
      vision: true,
      text_only_warning: false,
      excluded: false,
    });
  });

  it('enforces keep_local and canonical allowed_providers policy', () => {
    expect(isProfileBlockedByPolicy(OPENAI_PROFILE, true, null, PRESETS)).toEqual({
      blocked: true,
      reasonKey: 'models.blockedKeepLocal',
    });
    expect(isProfileBlockedByPolicy(LOCAL_PROFILE, true, null, PRESETS)).toEqual({
      blocked: false,
      reasonKey: null,
    });
    // Spoofed profile id "ollama" on OpenAI endpoint must still be blocked!
    expect(isProfileBlockedByPolicy(OPENAI_PROFILE, false, ['ollama'], PRESETS)).toEqual({
      blocked: true,
      reasonKey: 'models.blockedPolicy',
    });
    expect(isProfileBlockedByPolicy(OPENAI_PROFILE, false, ['openai'], PRESETS)).toEqual({
      blocked: false,
      reasonKey: null,
    });
    expect(isProfileBlockedByPolicy(LOCAL_PROFILE, false, ['ollama'], PRESETS)).toEqual({
      blocked: false,
      reasonKey: null,
    });
    // `live_kind` policy applies ONLY for role === 'live', matching Rust `check_policy_allowed`.
    expect(
      isProfileBlockedByPolicy(OPENAI_PROFILE, false, ['openai-realtime'], PRESETS, null, 'brain'),
    ).toEqual({ blocked: true, reasonKey: 'models.blockedPolicy' });
    expect(
      isProfileBlockedByPolicy(OPENAI_PROFILE, false, ['openai-realtime'], PRESETS, null, 'live'),
    ).toEqual({ blocked: false, reasonKey: null });
    // Custom wss:// Gemini Live profile must be allowed when policy permits `gemini-live`.
    const wsGemini: ProviderProfileView = {
      ...LOCAL_PROFILE,
      id: 'ws-gem',
      name: 'Gemini Proxy',
      preset_id: null,
      kind: 'openai-compat',
      base_url: 'wss://proxy.example.com/ws',
      effective_base_url: 'wss://proxy.example.com/ws',
      default_model: 'gemini-2.5-flash',
      is_local: false,
    };
    expect(
      isProfileBlockedByPolicy(wsGemini, false, ['gemini-live'], PRESETS, null, 'live'),
    ).toEqual({ blocked: false, reasonKey: null });
  });

  it('maps secret sources, roles, live/stt eligibility, and slugs safely', () => {
    expect(secretSourceLabelKey('env-var')).toBe('models.sourceEnv');
    expect(secretSourceLabelKey('keychain')).toBe('models.sourceKeychain');
    expect(secretSourceLabelKey('private-file')).toBe('models.sourceSaved');
    expect(secretSourceLabelKey('keyless')).toBe('models.sourceLocal');
    expect(secretSourceLabelKey('missing')).toBe('models.sourceMissing');

    const routes: ModelRoutes = {
      brain: { type: 'profile', provider_id: 'local-ollama' },
      live: { type: 'profile', provider_id: 'ollama' },
      stt: { type: 'passthrough' },
      decider: { type: 'local' },
    };
    expect(rolesForProfile('local-ollama', routes)).toEqual(['brain']);
    expect(rolesForProfile('ollama', routes)).toEqual(['live']);

    expect(profileSupportsLive(OPENAI_PROFILE)).toBe(true);
    expect(profileSupportsLive(LOCAL_PROFILE)).toBe(false);
    expect(
      profileSupportsLive({
        ...OPENAI_PROFILE,
        base_url: 'https://proxy.example.com/v1',
        effective_base_url: 'https://proxy.example.com/v1',
      }),
    ).toBe(false);
    expect(profileSupportsStt(OPENAI_PROFILE)).toBe(true);
    expect(profileSupportsStt({ ...OPENAI_PROFILE, kind: 'anthropic' })).toBe(false);
    expect(profileSupportsStt(LOCAL_PROFILE)).toBe(false);
    expect(
      profileSupportsStt({
        ...LOCAL_PROFILE,
        preset_id: 'lmstudio',
        base_url: 'http://localhost:1234/v1',
        effective_base_url: 'http://localhost:1234/v1',
      }),
    ).toBe(false);
    expect(
      profileSupportsStt({
        ...LOCAL_PROFILE,
        preset_id: null,
        base_url: 'http://127.0.0.1:8178/v1',
        effective_base_url: 'http://127.0.0.1:8178/v1',
      }),
    ).toBe(true);

    expect(slugifyProfileId('My OpenAI', ['my-openai'])).toBe('my-openai-2');
    expect(slugifyProfileId('sk-bad-name', [])).toBe('p-sk-bad-name');
    expect(slugifyProfileId('本地模型', [])).toBe('provider');

    const opts = buildQuickSwitchBrainOptions([OPENAI_PROFILE, LOCAL_PROFILE], true, null, PRESETS);
    expect(opts[0]?.blocked).toBe(true);
    expect(opts[1]?.blocked).toBe(false);
  });

  it('classifies model capabilities, filters brain candidates, and infers key prefixes', () => {
    const filtered = filterModelsForBrain([
      'gpt-4o',
      'text-embedding-3-small',
      'whisper-1',
      'deepseek-chat',
      'gpt-4o-realtime-preview',
      'bge-reranker-v2',
    ]);
    expect(filtered.map((m) => m.id)).toEqual([
      'gpt-4o',
      'deepseek-chat',
      'gpt-4o-realtime-preview',
    ]);
    expect(classifyModelForRole('gpt-4o').vision).toBe(true);
    expect(classifyModelForRole('deepseek-chat').text_only_warning).toBe(true);
    expect(classifyModelForRole('gpt-4o-realtime-preview').live).toBe(true);
    expect(classifyModelForRole('whisper-1').stt).toBe(true);
    expect(classifyModelForRole('custom-local-model').text_only_warning).toBe(false);
    expect(classifyModelForRole('gemma4:latest').vision).toBe(true);
    expect(pickPreferredBrainModel(['deepseek-r1:7b', 'gemma4:latest'], 'qwen2.5vl:7b')).toBe(
      'gemma4:latest',
    );
    expect(pickPreferredBrainModel(['text-embedding-3-small'], 'qwen2.5vl:7b')).toBe(
      'qwen2.5vl:7b',
    );

    expect(inferPresetIdFromApiKey('sk-ant-abc')).toBe('anthropic');
    expect(inferPresetIdFromApiKey('AIzaSyTest')).toBe('gemini');
    expect(inferPresetIdFromApiKey('sk-or-v1-abc')).toBe('openrouter');
    expect(inferPresetIdFromApiKey('sk-proj-abc')).toBe('openai');
    expect(inferPresetIdFromApiKey('sk-svcacct-abc')).toBe('openai');
    // Generic `sk-` prefixes (DeepSeek, Moonshot, SiliconFlow, etc.) must NOT auto-route to OpenAI.
    expect(inferPresetIdFromApiKey('sk-deepseek-123')).toBeNull();
    expect(inferPresetIdFromApiKey('random')).toBeNull();

    expect(probeStageLabel('websocket')).toBe('WS');
    expect(probeStageLabel('timeout')).toBe('TIMEOUT');
  });

  it('schedules model auto-scans strictly by interval and cache timestamp', () => {
    const now = 10_000_000;
    // Manual-only (0) or invalid intervals never auto-scan.
    expect(shouldAutoScanModels(null, 0, now)).toBe(false);
    expect(shouldAutoScanModels(0, 0, now)).toBe(false);
    expect(shouldAutoScanModels(null, Number.NaN, now)).toBe(false);
    expect(shouldAutoScanModels(null, -30, now)).toBe(false);
    expect(nextAutoScanDelayMs(null, 0, now)).toBeNull();

    // Missing or zero timestamp triggers immediate scan in timed modes.
    expect(shouldAutoScanModels(null, 60, now)).toBe(true);
    expect(shouldAutoScanModels(0, 60, now)).toBe(true);
    expect(nextAutoScanDelayMs(null, 60, now)).toBe(0);

    // Fresh cache suppresses scan and returns exact remaining delay.
    const freshTs = now - 10 * 60_000;
    expect(shouldAutoScanModels(freshTs, 60, now)).toBe(false);
    expect(nextAutoScanDelayMs(freshTs, 60, now)).toBe(50 * 60_000);

    // Stale cache triggers scan immediately.
    const staleTs = now - 60 * 60_000;
    expect(shouldAutoScanModels(staleTs, 60, now)).toBe(true);
    expect(nextAutoScanDelayMs(staleTs, 60, now)).toBe(0);
  });
});
