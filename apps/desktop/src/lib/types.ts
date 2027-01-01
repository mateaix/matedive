import type { LocaleCode } from '../i18n';

export interface PendingApprovalView {
  confirm_id: string;
  summary: string;
  reason: string;
  mode: string;
  remaining_ms: number;
}

export interface ConfirmReplyOutcome {
  approved: boolean;
  executed: boolean;
  preview: boolean;
}

export interface RuntimeStatus {
  version: string;
  platform: string;
  mode: string;
  locale: LocaleCode;
  drive_consent: boolean;
  killed: boolean;
  keep_local: boolean;
  agent_busy: boolean;
  user_interrupted: boolean;
  has_paused_task: boolean;
  paused_prompt_preview: string | null;
  pending_approval: PendingApprovalView | null;
  device_id: string;
  audit_count: number;
}

export interface HotkeyStatus {
  toggle_assistant: string;
  hold_to_talk: string;
  emergency_stop: string;
  warnings: string[];
}

export interface AuditEvent {
  event_id: string;
  timestamp: string;
  mode: string;
  verdict: string;
  summary: string;
}

export interface MacPermissions {
  screen_recording: boolean;
  accessibility: boolean;
  listen_events: boolean;
  post_events: boolean;
}

export interface PlatformCapabilities {
  platform: 'macos' | 'windows' | 'linux';
  supports_background_click: boolean;
  supports_window_activation: boolean;
  supports_physical_pointer: boolean;
  supports_clipboard_readback: boolean;
  supports_global_input_tap: boolean;
  supports_window_capture: boolean;
  display_server?: string | null;
}

export interface WindowInfo {
  window_id: number;
  pid: number;
  owner_name: string;
  title: string;
}

export interface ObserveSummary {
  seq: number;
  width: number;
  height: number;
  changed: boolean;
  element_count: number;
  secure_field_count: number;
}

export type LiveProgressPhase = 'observing' | 'thinking' | 'working' | 'steered' | 'confirm' | 'done';

export interface LiveProgress {
  turn: number;
  summary: string;
  phase: LiveProgressPhase;
}

export type ProviderKind = 'openai' | 'openai-compat' | 'anthropic' | 'gemini' | 'cli';

export type CoordinateSpace = 'pixel' | 'norm1000';

export type TuningProfile = 'fast' | 'balanced' | 'detailed';

export interface BudgetStatus {
  limit_micro_usd: number | null;
  spent_micro_usd: number;
}

export interface ProviderStatus {
  kind: ProviderKind;
  model: string;
  base_url: string;
  has_api_key: boolean;
  coordinate_space: CoordinateSpace;
}

export type PresetRegion = 'cli' | 'global' | 'china' | 'local';

export type SecretSource = 'env-var' | 'keychain' | 'private-file' | 'keyless' | 'missing';

export interface ProviderPreset {
  id: string;
  name: string;
  region: PresetRegion;
  kind: ProviderKind;
  default_base_url: string;
  default_model: string;
  default_env_var: string | null;
  is_local: boolean;
  coordinate_space: CoordinateSpace;
  live_kind: LiveKind | null;
  live_model: string | null;
  stt_model: string | null;
  docs_url: string;
}

export interface ProviderProfileView {
  id: string;
  name: string;
  preset_id: string | null;
  kind: ProviderKind;
  base_url: string | null;
  effective_base_url: string;
  default_model: string;
  models: string[];
  credential_name: string | null;
  api_key_env: string | null;
  is_local: boolean;
  coordinate_space: CoordinateSpace;
  tuning: TuningProfile;
  vision_max_edge: number | null;
  prompt_caching: boolean;
  timeout_secs: number | null;
  secret_source: SecretSource;
  has_secret: boolean;
}

export type RoleRoute =
  | { type: 'disabled' }
  | { type: 'local' }
  | { type: 'passthrough' }
  | { type: 'profile'; provider_id: string; model?: string | null };

export interface ModelRoutes {
  brain: RoleRoute;
  live: RoleRoute;
  stt: RoleRoute;
  decider: RoleRoute;
}

export interface EnvPresetHint {
  preset_id: string;
  env_var: string;
}

export interface LocalEngineDiscovery {
  preset_id: string;
  name: string;
  base_url: string;
  reachable: boolean;
  latency_ms: number | null;
  models: string[];
}

export interface CliToolDiscovery {
  preset_id: string;
  tool: string;
  name: string;
  base_url: string;
  available: boolean;
  version: string | null;
  authenticated: boolean;
  auth_detail: string | null;
}

export interface DiscoveryReport {
  local_engines: LocalEngineDiscovery[];
  cli_tools: CliToolDiscovery[];
  env_presets: EnvPresetHint[];
  scanned_at_ms?: number;
}

export type ProbeStatus = 'ok' | 'auth_required' | 'failed';

export type ProbeStage =
  | 'endpoint'
  | 'dns'
  | 'tcp'
  | 'tls'
  | 'http'
  | 'websocket'
  | 'timeout';

export interface ModelDescriptor {
  id: string;
  vision: boolean;
  live: boolean;
  stt: boolean;
  text_only_warning: boolean;
}

export interface ProbeResult {
  ok: boolean;
  status: ProbeStatus;
  stage: ProbeStage;
  http_status: number | null;
  latency_ms: number;
  models: string[];
  model_descriptors?: ModelDescriptor[];
  error: string | null;
  hint: string | null;
}

export interface LiveProbeResult {
  ok: boolean;
  status: ProbeStatus;
  stage: ProbeStage;
  http_status: number | null;
  latency_ms: number;
  error: string | null;
  hint: string | null;
}

export interface ModelHubState {
  presets: ProviderPreset[];
  providers: ProviderProfileView[];
  routes: ModelRoutes;
  detected_env_presets: EnvPresetHint[];
  keep_local: boolean;
  allowed_providers: string[] | null;
  budget: BudgetStatus;
  scan_interval_mins?: number;
  last_discovery?: DiscoveryReport | null;
}

export interface UpsertProviderInput {
  id: string;
  name: string;
  preset_id: string | null;
  kind: ProviderKind;
  base_url: string | null;
  default_model: string;
  models: string[];
  api_key: string | null;
  api_key_env: string | null;
  is_local: boolean;
  coordinate_space: CoordinateSpace | null;
  tuning?: TuningProfile;
  vision_max_edge?: number | null;
  prompt_caching?: boolean | null;
  timeout_secs?: number | null;
  auto_wire_roles?: boolean;
}

export interface ProbeProfileInput {
  provider_id: string | null;
  preset_id: string | null;
  kind: ProviderKind;
  base_url: string | null;
  model: string | null;
  api_key: string | null;
  api_key_env: string | null;
}

export interface ApplyRoutesResult {
  hub: ModelHubState;
  provider: ProviderStatus | null;
  voice: VoiceStatus;
  live: LiveUiStatus;
}

export interface AgentRunResult {
  status: string;
  mode?: string;
  used_instant_channel: boolean;
  turns: number;
  summary_lines: string[];
  reply_text?: string | null;
  spoke_during_run?: boolean;
}

export interface VoiceStatus {
  mic_available: boolean;
  listening: boolean;
  speaking: boolean;
  stt_configured: boolean;
  stt_model: string | null;
  stt_base_url: string | null;
  has_api_key: boolean;
  stt_source?: string | null;
}

export interface TranscriptResult {
  transcript: string;
  stopped: boolean;
  silence: boolean;
  cancelled: boolean;
  raw_ms?: number;
  sent_ms?: number;
  vad_end_reason?: string | null;
  speculative_hit?: boolean;
}

export type LiveKind = 'openai-realtime' | 'gemini-live';

export interface LiveUsage {
  in_text: number;
  in_audio: number;
  in_image: number;
  out_text: number;
  out_audio: number;
}

export interface LiveStreamStats {
  frames_sent: number;
  frames_skipped: number;
  crops_sent: number;
}

export interface LiveUiStatus {
  connected: boolean;
  kind: LiveKind;
  model: string;
  url: string;
  has_api_key: boolean;
  mic_streaming: boolean;
  video_streaming: boolean;
  mic_muted?: boolean;
  speaker_muted?: boolean;
  usage: LiveUsage;
  stats?: LiveStreamStats;
  last_error: string | null;
}

export interface LiveTranscriptEvent {
  role: 'user' | 'agent';
  text: string;
  is_final: boolean;
}

export type CursorSpeedPreset = 'slow' | 'normal' | 'fast';
export type ModelSpeedPreset = 'fast' | 'default' | 'detailed';
export type TypeWhileWorkingMode = 'automatic' | 'pause';
export type PointerTolerancePreset = 'standard' | 'sensitive' | 'assistive';
export type BareModifierSummon = 'off' | 'double-option' | 'double-command' | 'double-control';

export interface AssistantPreferences {
  cursor_speed: CursorSpeedPreset;
  model_speed: ModelSpeedPreset;
  type_while_working: TypeWhileWorkingMode;
  pointer_tolerance: PointerTolerancePreset;
  bare_modifier_summon: BareModifierSummon;
  sound_cues_enabled: boolean;
  custom_instructions: string;
}

export interface ControlPlaneStatus {
  mcp_running: boolean;
  mcp_addr: string | null;
  gov_running: boolean;
  gov_addr: string | null;
  audit_path: string | null;
  remote_tasks_handled: number;
}

export interface McpStartInfo {
  addr: string;
  bearer_token: string;
}

export interface GovStartInfo {
  addr: string;
  bearer_token: string;
  hmac_secret: string;
}

export type TaskStatus = 'pending' | 'running' | 'completed' | 'stopped' | 'failed';

export interface TaskSummary {
  id: string;
  summary: string;
  status: TaskStatus;
  delegated: boolean;
  created_at: string;
}

export interface RunHistoryEntry {
  id: string;
  prompt: string;
  status: string;
  summary: string;
  mode: string;
  turns: number;
  used_instant_channel: boolean;
  created_at: string;
}

export interface AppNote {
  id: string;
  text: string;
  created_at: string;
}

export type DiagnosticStatus = 'pass' | 'warn' | 'fail';

export interface DiagnosticCheck {
  name: string;
  status: DiagnosticStatus;
  detail: string;
}

export interface DiagnosticReport {
  version: string;
  os: string;
  arch: string;
  generated_at: string;
  ok: boolean;
  checks: DiagnosticCheck[];
}

export interface DesktopUpdateInfo {
  current_version: string;
  update_available: boolean;
  latest_version: string | null;
  release_date: string | null;
  release_notes: string | null;
  checked_at_ms: number;
}

export interface DesktopUpdateProgress {
  stage: 'downloading' | 'installing' | 'restarting' | string;
  downloaded_bytes: number;
  total_bytes: number | null;
  percent: number | null;
}

export interface DesktopUpdateInstallResult {
  installed: boolean;
  version: string | null;
  message: string;
}

export type TranslateFn = (key: string, params?: Record<string, string | number>) => string;
