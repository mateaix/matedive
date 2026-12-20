import { useCallback, useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import {
  Activity,
  ArrowUpRight,
  Eraser,
  Eye,
  Globe,
  Mic,
  Minimize2,
  MousePointerClick,
  OctagonX,
  Radio,
  RotateCcw,
  ShieldAlert,
  ShieldCheck,
  Square,
  Terminal,
} from 'lucide-react';
import { useI18n, type LocaleCode } from '../i18n';
import { isTauriHost, stateColor, type BuddyVisualState } from '../lib/overlayMath';

interface PendingApprovalView {
  confirm_id: string;
  summary: string;
  reason: string;
  mode: string;
  remaining_ms: number;
}

interface RuntimeStatus {
  version: string;
  platform: string;
  mode: string;
  locale: LocaleCode;
  drive_consent: boolean;
  killed: boolean;
  keep_local: boolean;
  agent_busy: boolean;
  pending_approval: PendingApprovalView | null;
  device_id: string;
  audit_count: number;
}

interface HotkeyStatus {
  toggle_assistant: string;
  hold_to_talk: string;
  emergency_stop: string;
  warnings: string[];
}

interface AuditEvent {
  event_id: string;
  timestamp: string;
  mode: string;
  verdict: string;
  summary: string;
}

interface MacPermissions {
  screen_recording: boolean;
  accessibility: boolean;
  listen_events: boolean;
  post_events: boolean;
}

interface WindowInfo {
  window_id: number;
  pid: number;
  owner_name: string;
  title: string;
}

interface ObserveSummary {
  seq: number;
  width: number;
  height: number;
  changed: boolean;
  element_count: number;
  secure_field_count: number;
}

type ProviderKind = 'openai' | 'openai-compat' | 'anthropic' | 'gemini';

interface ProviderStatus {
  kind: ProviderKind;
  model: string;
  base_url: string;
  has_api_key: boolean;
  coordinate_space: string;
}

interface AgentRunResult {
  status: string;
  used_instant_channel: boolean;
  turns: number;
  summary_lines: string[];
}

interface VoiceStatus {
  mic_available: boolean;
  listening: boolean;
  speaking: boolean;
  stt_configured: boolean;
  stt_model: string | null;
  stt_base_url: string | null;
  has_api_key: boolean;
}

interface TranscriptResult {
  transcript: string;
  stopped: boolean;
  silence: boolean;
  cancelled: boolean;
}

type LiveKind = 'openai-realtime' | 'gemini-live';

interface LiveUsage {
  in_text: number;
  in_audio: number;
  in_image: number;
  out_text: number;
  out_audio: number;
}

interface LiveUiStatus {
  connected: boolean;
  kind: LiveKind;
  model: string;
  url: string;
  has_api_key: boolean;
  mic_streaming: boolean;
  video_streaming: boolean;
  usage: LiveUsage;
  last_error: string | null;
}

interface LiveTranscriptEvent {
  role: 'user' | 'agent';
  text: string;
  is_final: boolean;
}

interface ControlPlaneStatus {
  mcp_running: boolean;
  mcp_addr: string | null;
  gov_running: boolean;
  gov_addr: string | null;
  audit_path: string | null;
  remote_tasks_handled: number;
}

interface McpStartInfo {
  addr: string;
  bearer_token: string;
}

interface GovStartInfo {
  addr: string;
  bearer_token: string;
  hmac_secret: string;
}

const MODES: Array<{ id: string; labelKey: string }> = [
  { id: 'dry-run', labelKey: 'mode.dryRun' },
  { id: 'guide', labelKey: 'mode.guide' },
  { id: 'background', labelKey: 'mode.background' },
  { id: 'drive', labelKey: 'mode.drive' },
];

export function FloatingAssistant() {
  const { locale, setLocale, t, locales } = useI18n();
  const [status, setStatus] = useState<RuntimeStatus | null>(null);
  const [hotkeys, setHotkeys] = useState<HotkeyStatus | null>(null);
  const [audits, setAudits] = useState<AuditEvent[]>([]);
  const [attached, setAttached] = useState(false);
  const [prompt, setPrompt] = useState('');
  const [output, setOutput] = useState('');
  const [listening, setListening] = useState(false);
  const [visualState, setVisualState] = useState<BuddyVisualState>('idle');
  const [perms, setPerms] = useState<MacPermissions | null>(null);
  const [windows, setWindows] = useState<WindowInfo[]>([]);
  const [targetPid, setTargetPid] = useState<string>('');
  const [observeInfo, setObserveInfo] = useState<ObserveSummary | null>(null);
  const [providerOpen, setProviderOpen] = useState(false);
  const [providerStatus, setProviderStatus] = useState<ProviderStatus | null>(null);
  const [providerKind, setProviderKind] = useState<ProviderKind>('openai-compat');
  const [providerModel, setProviderModel] = useState('qwen2.5-vl');
  const [providerBaseUrl, setProviderBaseUrl] = useState('');
  const [providerApiKey, setProviderApiKey] = useState('');
  const [voiceOpen, setVoiceOpen] = useState(false);
  const [voiceStatus, setVoiceStatus] = useState<VoiceStatus | null>(null);
  const [sttModel, setSttModel] = useState('whisper-1');
  const [sttBaseUrl, setSttBaseUrl] = useState('');
  const [sttApiKey, setSttApiKey] = useState('');
  const [liveOpen, setLiveOpen] = useState(false);
  const [liveStatus, setLiveStatus] = useState<LiveUiStatus | null>(null);
  const [liveKind, setLiveKind] = useState<LiveKind>('gemini-live');
  const [liveModel, setLiveModel] = useState('gemini-2.5-flash');
  const [liveUrl, setLiveUrl] = useState('');
  const [liveApiKey, setLiveApiKey] = useState('');
  const [liveSendScreen, setLiveSendScreen] = useState(true);
  const [liveSpeakAudio, setLiveSpeakAudio] = useState(true);
  const [liveTranscripts, setLiveTranscripts] = useState<LiveTranscriptEvent[]>([]);
  const [controlStatus, setControlStatus] = useState<ControlPlaneStatus | null>(null);
  const [mcpOnceToken, setMcpOnceToken] = useState<McpStartInfo | null>(null);
  const [govOnceToken, setGovOnceToken] = useState<GovStartInfo | null>(null);
  const talkHeldRef = useRef(false);
  const talkStoppingRef = useRef(false);
  const prevVisualStateRef = useRef<BuddyVisualState>('idle');
  const replyingApprovalRef = useRef(false);
  const liveBusyRef = useRef(false);
  const mcpBusyRef = useRef(false);
  const govBusyRef = useRef(false);
  const liveOpenRef = useRef(false);
  const handleRunRef = useRef<(text: string) => Promise<void>>(async () => {});
  const tRef = useRef(t);
  useEffect(() => {
    tRef.current = t;
  }, [t]);
  const [replyingApproval, setReplyingApproval] = useState(false);

  const refresh = useCallback(async () => {
    if (!isTauriHost()) return;
    try {
      const [s, hk, a, p, w, pv, vs, lv, cp] = await Promise.all([
        invoke<RuntimeStatus>('get_runtime_status'),
        invoke<HotkeyStatus>('get_hotkey_status'),
        invoke<AuditEvent[]>('get_recent_audits', { limit: 6 }),
        invoke<MacPermissions>('get_macos_permissions'),
        invoke<WindowInfo[]>('list_target_windows'),
        invoke<ProviderStatus | null>('get_provider_config'),
        invoke<VoiceStatus>('get_voice_status'),
        invoke<LiveUiStatus>('get_live_status'),
        invoke<ControlPlaneStatus>('get_control_plane_status'),
      ]);
      setStatus(s);
      setHotkeys(hk);
      setAudits(a.slice().reverse());
      setPerms(p);
      setWindows(w);
      setProviderStatus(pv);
      setVoiceStatus(vs);
      setLiveStatus(lv);
      setControlStatus(cp);
      if (!liveOpenRef.current) {
        setLiveKind(lv.kind);
        setLiveModel(lv.model);
      }
      if (vs.stt_model) setSttModel(vs.stt_model);
      if (vs.stt_base_url) setSttBaseUrl(vs.stt_base_url);
      if (pv) {
        setProviderKind(pv.kind);
        setProviderModel(pv.model);
        setProviderBaseUrl(pv.base_url);
      }
      setAttached(true);
    } catch {
      setAttached(false);
    }
  }, []);

  useEffect(() => {
    liveOpenRef.current = liveOpen;
  }, [liveOpen]);

  useEffect(() => {
    prevVisualStateRef.current = visualState;
  }, [visualState]);

  useEffect(() => {
    if (!isTauriHost()) return;
    let cancelled = false;
    let unlistenTr: (() => void) | undefined;
    let unlistenErr: (() => void) | undefined;
    void listen<TranscriptResult>('voice://transcript', (ev) => {
      if (cancelled) return;
      const tr = ev.payload;
      if (!tr.cancelled && !tr.silence && !tr.stopped && tr.transcript.trim()) {
        setPrompt(tr.transcript);
        void handleRunRef.current(tr.transcript);
      }
    }).then((fn) => {
      if (cancelled) fn();
      else unlistenTr = fn;
    });
    void listen<string>('voice://error', (ev) => {
      if (cancelled) return;
      setOutput(tRef.current('command.error', { error: String(ev.payload) }));
    }).then((fn) => {
      if (cancelled) fn();
      else unlistenErr = fn;
    });
    return () => {
      cancelled = true;
      unlistenTr?.();
      unlistenErr?.();
    };
  }, []);

  useEffect(() => {
    if (!isTauriHost()) return;
    let cancelled = false;
    let unlistenState: (() => void) | undefined;
    let unlistenTx: (() => void) | undefined;
    void listen<LiveUiStatus>('live://state', (ev) => {
      if (!cancelled) setLiveStatus(ev.payload);
    }).then((fn) => {
      if (cancelled) fn();
      else unlistenState = fn;
    });
    void listen<LiveTranscriptEvent>('live://transcript', (ev) => {
      if (!cancelled) {
        setLiveTranscripts((prev) => [...prev.slice(-11), ev.payload]);
      }
    }).then((fn) => {
      if (cancelled) fn();
      else unlistenTx = fn;
    });
    return () => {
      cancelled = true;
      unlistenState?.();
      unlistenTx?.();
    };
  }, []);

  const handleSaveLiveConfig = async () => {
    if (!isTauriHost()) return;
    try {
      const saved = await invoke<LiveUiStatus>('set_live_config', {
        input: {
          kind: liveKind,
          model: liveModel,
          url: liveUrl.trim() || null,
          api_key: liveApiKey.trim() || null,
          voice: null,
        },
      });
      setLiveStatus(saved);
      setLiveApiKey('');
      setLiveOpen(false);
    } catch (err) {
      setLiveApiKey('');
      setOutput(t('command.error', { error: String(err) }));
    }
  };

  const handleToggleLive = async () => {
    if (!isTauriHost() || liveBusyRef.current) return;
    liveBusyRef.current = true;
    try {
      if (liveStatus?.connected) {
        const next = await invoke<LiveUiStatus>('live_stop');
        setLiveStatus(next);
      } else {
        setLiveTranscripts([]);
        const next = await invoke<LiveUiStatus>('live_start', {
          speakAudio: liveSpeakAudio,
          sendScreen: liveSendScreen,
        });
        setLiveStatus(next);
      }
    } catch (err) {
      setOutput(t('command.error', { error: String(err) }));
    } finally {
      liveBusyRef.current = false;
    }
  };

  const handleLiveInterrupt = async () => {
    if (!isTauriHost()) return;
    try {
      await invoke('live_interrupt');
    } catch (err) {
      setOutput(t('command.error', { error: String(err) }));
    }
  };

  const handleToggleMcp = async () => {
    if (!isTauriHost() || mcpBusyRef.current) return;
    mcpBusyRef.current = true;
    try {
      if (controlStatus?.mcp_running) {
        const next = await invoke<ControlPlaneStatus>('stop_mcp_server');
        setControlStatus(next);
        setMcpOnceToken(null);
      } else {
        const info = await invoke<McpStartInfo>('start_mcp_server', { port: null });
        setMcpOnceToken(info);
        await refresh();
      }
    } catch (err) {
      setOutput(t('command.error', { error: String(err) }));
    } finally {
      mcpBusyRef.current = false;
    }
  };

  const handleToggleGov = async () => {
    if (!isTauriHost() || govBusyRef.current) return;
    govBusyRef.current = true;
    try {
      if (controlStatus?.gov_running) {
        const next = await invoke<ControlPlaneStatus>('stop_governance_server');
        setControlStatus(next);
        setGovOnceToken(null);
      } else {
        const info = await invoke<GovStartInfo>('start_governance_server', { port: null });
        setGovOnceToken(info);
        await refresh();
      }
    } catch (err) {
      setOutput(t('command.error', { error: String(err) }));
    } finally {
      govBusyRef.current = false;
    }
  };

  useEffect(() => {
    void refresh();
    if (!isTauriHost()) return;
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    void listen<{ buddy: { state: BuddyVisualState } }>('overlay://snapshot', (ev) => {
      if (cancelled) return;
      const next = ev.payload.buddy.state;
      const prev = prevVisualStateRef.current;
      prevVisualStateRef.current = next;
      setVisualState(next);
      if (
        ((prev === 'working' || prev === 'listening') &&
          (next === 'done' || next === 'error' || next === 'idle')) ||
        (next === 'waiting-for-user' && prev !== 'waiting-for-user') ||
        (next === 'error' && prev !== 'error')
      ) {
        void refresh();
      }
    }).then((fn) => {
      if (cancelled) fn();
      else unlisten = fn;
    });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [refresh]);

  const handleMode = async (mode: string) => {
    if (!isTauriHost()) return;
    try {
      await invoke('set_mode', { mode });
      await refresh();
    } catch (err) {
      setOutput(t('command.error', { error: String(err) }));
    }
  };

  const handleConsent = async (consent: boolean) => {
    if (!isTauriHost()) return;
    try {
      await invoke('set_drive_consent', { consent });
      await refresh();
    } catch (err) {
      setOutput(t('command.error', { error: String(err) }));
    }
  };

  const handleKeepLocal = async (enabled: boolean) => {
    if (!isTauriHost()) return;
    try {
      await invoke('set_keep_local', { enabled });
      await refresh();
    } catch (err) {
      setOutput(t('command.error', { error: String(err) }));
    }
  };

  const handleReplyApproval = async (confirmId: string, approved: boolean) => {
    if (!isTauriHost() || replyingApprovalRef.current) return;
    replyingApprovalRef.current = true;
    setReplyingApproval(true);
    try {
      const res = await invoke<string>('reply_pending_approval', { confirmId, approved });
      setOutput(res);
      await refresh();
    } catch (err) {
      setOutput(t('command.error', { error: String(err) }));
    } finally {
      replyingApprovalRef.current = false;
      setReplyingApproval(false);
    }
  };

  const handleRun = async (textToRun: string) => {
    if (!textToRun.trim()) return;
    setVisualState('working');
    try {
      if (!isTauriHost()) {
        setOutput(`preview: ${textToRun}`);
        return;
      }
      const res = await invoke<AgentRunResult>('run_agent_prompt', { text: textToRun });
      const head = `${res.status} (${res.used_instant_channel ? 'instant' : `turns=${res.turns}`})`;
      const tail = res.summary_lines.length > 0 ? ` · ${res.summary_lines.join('; ')}` : '';
      setOutput(`${head}${tail}`);
      if (res.status === 'Denied' || res.status === 'Stopped' || res.status === 'Stuck') {
        setVisualState('error');
      } else if (res.status === 'NeedsConfirm') {
        setVisualState('waiting-for-user');
      } else {
        setVisualState('done');
      }
      await refresh();
    } catch (err) {
      setOutput(t('command.error', { error: String(err) }));
      setVisualState('error');
    }
  };

  useEffect(() => {
    handleRunRef.current = handleRun;
  });

  const handleSaveProvider = async () => {
    if (!isTauriHost()) return;
    try {
      const saved = await invoke<ProviderStatus>('set_provider_config', {
        input: {
          kind: providerKind,
          model: providerModel,
          base_url: providerBaseUrl.trim() || null,
          api_key: providerApiKey.trim() || null,
        },
      });
      setProviderStatus(saved);
      setProviderApiKey('');
      setProviderOpen(false);
    } catch (err) {
      setProviderApiKey('');
      setOutput(t('command.error', { error: String(err) }));
    }
  };

  const handleTalk = async (active: boolean) => {
    if (!isTauriHost()) {
      setListening(active);
      setVisualState(active ? 'listening' : 'idle');
      return;
    }
    if (active) {
      if (talkHeldRef.current) return;
      talkHeldRef.current = true;
      talkStoppingRef.current = false;
      try {
        await invoke('voice_start_listening');
        if (!talkHeldRef.current) {
          // Released while mic hardware was opening: stop cleanly right away.
          talkStoppingRef.current = true;
          await invoke<TranscriptResult>('voice_stop_and_transcribe').catch(() => undefined);
          talkStoppingRef.current = false;
          setListening(false);
          setVisualState('idle');
          return;
        }
        setListening(true);
        setVisualState('listening');
      } catch (err) {
        talkHeldRef.current = false;
        setListening(false);
        setVisualState('error');
        setOutput(t('command.error', { error: String(err) }));
      }
    } else {
      if (!talkHeldRef.current || talkStoppingRef.current) return;
      talkHeldRef.current = false;
      talkStoppingRef.current = true;
      setListening(false);
      try {
        const res = await invoke<TranscriptResult>('voice_stop_and_transcribe');
        if (res.cancelled) return;
        if (res.stopped) {
          setOutput(t('voice.stopped'));
          setVisualState('error');
          await refresh();
        } else if (res.silence || !res.transcript.trim()) {
          setOutput(t('voice.silence'));
          setVisualState('idle');
        } else {
          setPrompt(res.transcript);
          await handleRun(res.transcript);
        }
      } catch (err) {
        setOutput(t('command.error', { error: String(err) }));
        setVisualState('error');
      } finally {
        talkStoppingRef.current = false;
      }
    }
  };

  const handleSaveStt = async () => {
    if (!isTauriHost()) return;
    try {
      const saved = await invoke<VoiceStatus>('set_stt_config', {
        input: {
          model: sttModel,
          base_url: sttBaseUrl.trim() || null,
          api_key: sttApiKey.trim() || null,
        },
      });
      setVoiceStatus(saved);
      setSttApiKey('');
      setVoiceOpen(false);
    } catch (err) {
      setSttApiKey('');
      setOutput(t('command.error', { error: String(err) }));
    }
  };

  const handleStopSpeaking = async () => {
    if (!isTauriHost()) return;
    try {
      await invoke('voice_stop_speaking');
      await refresh();
    } catch (err) {
      setOutput(t('command.error', { error: String(err) }));
    }
  };

  const flySample = () => {
    setVisualState('working');
    if (isTauriHost()) {
      const x = 180 + Math.round(Math.random() * 520);
      const y = 140 + Math.round(Math.random() * 340);
      void invoke('overlay_fly_to', { x, y, preview: false }).catch(() => undefined);
    }
  };

  const addSampleHighlight = () => {
    if (isTauriHost()) {
      void invoke('overlay_add_annotation', {
        input: {
          shape: 'highlight',
          x: 240,
          y: 180,
          w: 220,
          h: 72,
          text: t('overlay.sampleTarget'),
          color: '#38bdf8',
          keep: false,
        },
      }).catch(() => undefined);
    }
  };

  const addSampleArrow = () => {
    if (isTauriHost()) {
      void invoke('overlay_add_annotation', {
        input: {
          shape: 'arrow',
          x: 160,
          y: 340,
          w: 220,
          h: -120,
          text: null,
          color: '#22c55e',
          keep: false,
        },
      }).catch(() => undefined);
    }
  };

  const requestSampleConfirm = () => {
    setVisualState('waiting-for-user');
    if (isTauriHost()) {
      void invoke('overlay_request_confirm', {
        summary: t('overlay.sampleConfirm'),
        countdownS: 20,
      }).catch(() => undefined);
    }
  };

  const clearInk = () => {
    if (isTauriHost()) {
      void invoke('overlay_clear_annotations').catch(() => undefined);
    }
  };

  const openPrivacy = (pane: 'screen' | 'accessibility' | 'input') => {
    if (isTauriHost()) {
      void invoke('open_macos_privacy_pane', { pane }).catch((err) =>
        setOutput(t('command.error', { error: String(err) })),
      );
    }
  };

  const handleTargetChange = async (value: string) => {
    setTargetPid(value);
    if (!isTauriHost()) return;
    try {
      const pid = value ? Number(value) : null;
      await invoke('set_target_window', { pid });
    } catch (err) {
      setOutput(t('command.error', { error: String(err) }));
    }
  };

  const handleObserve = async () => {
    if (!isTauriHost()) return;
    try {
      const info = await invoke<ObserveSummary>('probe_observe_once');
      setObserveInfo(info);
    } catch (err) {
      setOutput(t('command.error', { error: String(err) }));
    }
  };

  const toggleKill = async () => {
    if (!isTauriHost()) return;
    if (status?.killed) {
      await invoke('reset_kill_switch');
      setVisualState('idle');
    } else {
      await invoke('trigger_kill_switch');
      setVisualState('error');
    }
    await refresh();
  };

  return (
    <main className="flex h-screen flex-col gap-3 rounded-2xl border border-slate-700/70 bg-slate-950/92 p-4 text-slate-100 shadow-2xl backdrop-blur-xl">
      {/* Draggable Title Bar */}
      <header
        data-tauri-drag-region
        className="flex items-center justify-between gap-2 border-b border-slate-800/80 pb-3"
      >
        <div className="flex items-center gap-2.5" data-tauri-drag-region>
          <span
            className="flex h-8 w-8 items-center justify-center rounded-xl shadow-md"
            style={{ backgroundColor: `${stateColor(visualState)}26`, border: `1px solid ${stateColor(visualState)}88` }}
          >
            <span
              className="h-3.5 w-3.5 rounded-full"
              style={{ backgroundColor: stateColor(visualState) }}
            />
          </span>
          <div>
            <h1 className="text-sm font-semibold tracking-tight text-white">{t('brand.name')}</h1>
            <p className="text-[11px] text-slate-400">{t('brand.tagline')}</p>
          </div>
        </div>

        <div className="flex items-center gap-1.5">
          <label className="flex items-center gap-1 rounded-md border border-slate-800 bg-slate-900 px-1.5 py-1 text-[11px]">
            <Globe className="h-3.5 w-3.5 text-sky-400" />
            <span className="sr-only">{t('locale.label')}</span>
            <select
              value={locale}
              onChange={(e) => setLocale(e.target.value as LocaleCode)}
              className="bg-transparent text-slate-100 focus:outline-none"
            >
              {locales.map((l) => (
                <option key={l.code} value={l.code} className="bg-slate-900">
                  {l.displayName}
                </option>
              ))}
            </select>
          </label>
          {attached && (
            <button
              type="button"
              title={t('window.hide')}
              onClick={() => void invoke('toggle_assistant_window')}
              className="rounded-md p-1.5 text-slate-400 hover:bg-slate-800 hover:text-white"
            >
              <Minimize2 className="h-3.5 w-3.5" />
            </button>
          )}
        </div>
      </header>

      <div className="flex flex-1 flex-col gap-3 overflow-y-auto pr-0.5">
        {/* Status & Emergency Stop */}
        <section className="rounded-xl border border-slate-800/80 bg-slate-900/70 p-3">
          <div className="mb-2 flex items-center justify-between gap-2">
            <span className="flex items-center gap-1.5 text-xs font-medium text-slate-200">
              <Activity className="h-3.5 w-3.5 text-emerald-400" />
              {attached ? t('status.connected') : t('status.browserPreview')}
            </span>
            <button
              type="button"
              onClick={() => void toggleKill()}
              className={`flex items-center gap-1 rounded-md px-2 py-1 text-[11px] font-medium ${
                status?.killed
                  ? 'bg-emerald-500/20 text-emerald-300 hover:bg-emerald-500/30'
                  : 'bg-rose-500/20 text-rose-300 hover:bg-rose-500/30'
              }`}
            >
              {status?.killed ? (
                <>
                  <RotateCcw className="h-3 w-3" /> {t('status.reset')}
                </>
              ) : (
                <>
                  <OctagonX className="h-3 w-3" /> {t('status.stop')}
                </>
              )}
            </button>
          </div>

          <div className="grid grid-cols-4 gap-1.5">
            {MODES.map((m) => {
              const active = (status?.mode ?? 'dry-run') === m.id;
              const locked = m.id === 'drive' && !status?.drive_consent;
              return (
                <button
                  type="button"
                  key={m.id}
                  disabled={locked}
                  title={locked ? t('mode.driveLocked') : undefined}
                  onClick={() => void handleMode(m.id)}
                  className={`rounded-md border px-1.5 py-1 text-[11px] transition ${
                    active
                      ? 'border-sky-400 bg-sky-500/20 text-sky-200'
                      : 'border-slate-800 bg-slate-950/60 text-slate-400 hover:border-slate-700 hover:text-slate-200 disabled:opacity-45'
                  }`}
                >
                  {t(m.labelKey)}
                </button>
              );
            })}
          </div>

          <label className="mt-2 flex cursor-pointer items-center justify-between text-[11px] text-slate-400">
            <span className="flex items-center gap-1.5">
              <ShieldCheck className="h-3.5 w-3.5 text-sky-400" />
              {t('mode.driveConsent')}
            </span>
            <input
              type="checkbox"
              checked={Boolean(status?.drive_consent)}
              onChange={(e) => void handleConsent(e.target.checked)}
              className="accent-sky-500"
            />
          </label>
          <label className="mt-1.5 flex items-center justify-between gap-2 text-[11px] text-slate-300">
            <span>{t('security.keepLocal')}</span>
            <input
              type="checkbox"
              checked={Boolean(status?.keep_local)}
              onChange={(e) => void handleKeepLocal(e.target.checked)}
              className="accent-emerald-500"
            />
          </label>
          {status?.agent_busy && (
            <p className="mt-1.5 font-mono text-[10px] text-sky-300">{t('security.agentBusy')}</p>
          )}
          {status?.pending_approval && (
            <div className="mt-2 rounded-lg border border-amber-500/40 bg-amber-500/10 p-2 text-[10px]">
              <p className="font-semibold text-amber-200">{t('security.pendingTitle')}</p>
              <p className="mt-0.5 font-mono text-amber-100">{status.pending_approval.summary}</p>
              <p className="mt-0.5 text-amber-200/80">{status.pending_approval.reason}</p>
              <div className="mt-2 flex gap-1.5">
                <button
                  type="button"
                  disabled={replyingApproval}
                  onClick={() =>
                    void handleReplyApproval(status.pending_approval!.confirm_id, true)
                  }
                  className="rounded border border-emerald-500/50 bg-emerald-500/20 px-2 py-0.5 font-medium text-emerald-200 hover:bg-emerald-500/30 disabled:opacity-50"
                >
                  {t('confirm.approve')}
                </button>
                <button
                  type="button"
                  disabled={replyingApproval}
                  onClick={() =>
                    void handleReplyApproval(status.pending_approval!.confirm_id, false)
                  }
                  className="rounded border border-rose-500/50 bg-rose-500/20 px-2 py-0.5 font-medium text-rose-200 hover:bg-rose-500/30 disabled:opacity-50"
                >
                  {t('confirm.cancel')}
                </button>
              </div>
            </div>
          )}
        </section>

        {/* Instant Command & Push-to-Talk */}
        <section className="rounded-xl border border-slate-800/80 bg-slate-900/70 p-3">
          <form
            onSubmit={(e) => {
              e.preventDefault();
              void handleRun(prompt);
            }}
            className="flex gap-1.5"
          >
            <input
              value={prompt}
              onChange={(e) => setPrompt(e.target.value)}
              placeholder={t('command.placeholder')}
              className="min-w-0 flex-1 rounded-md border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-xs text-slate-100 placeholder:text-slate-500 focus:border-sky-500 focus:outline-none"
            />
            <button
              type="button"
              title={t('command.talk')}
              onPointerDown={(e) => {
                e.currentTarget.setPointerCapture(e.pointerId);
                void handleTalk(true);
              }}
              onPointerUp={() => void handleTalk(false)}
              onPointerCancel={() => void handleTalk(false)}
              onBlur={() => void handleTalk(false)}
              onKeyDown={(e) => {
                if ((e.key === ' ' || e.key === 'Enter') && !e.repeat) {
                  e.preventDefault();
                  void handleTalk(true);
                }
              }}
              onKeyUp={(e) => {
                if (e.key === ' ' || e.key === 'Enter') {
                  e.preventDefault();
                  void handleTalk(false);
                }
              }}
              className={`rounded-md border px-2 py-1.5 ${
                listening
                  ? 'border-emerald-400 bg-emerald-500/20 text-emerald-300'
                  : 'border-slate-700 bg-slate-950 text-slate-300 hover:text-white'
              }`}
            >
              <Mic className="h-3.5 w-3.5" />
            </button>
            <button
              type="submit"
              className="rounded-md bg-sky-500 px-3 py-1.5 text-xs font-medium text-slate-950 hover:bg-sky-400"
            >
              {t('command.run')}
            </button>
          </form>

          <div className="mt-2 flex flex-wrap gap-1">
            {['scroll down', 'zoom in', 'undo'].map((chip) => (
              <button
                key={chip}
                type="button"
                onClick={() => {
                  setPrompt(chip);
                  void handleRun(chip);
                }}
                className="rounded border border-slate-800 bg-slate-950/70 px-2 py-0.5 font-mono text-[10px] text-slate-300 hover:border-slate-600"
              >
                {chip}
              </button>
            ))}
          </div>

          <p className="mt-2 flex items-center gap-1.5 truncate font-mono text-[11px] text-slate-400">
            <Terminal className="h-3 w-3 shrink-0" />
            <span className="truncate">{output || t('command.resultIdle')}</span>
          </p>
        </section>

        {/* Interactive Overlay Controls */}
        <section className="rounded-xl border border-slate-800/80 bg-slate-900/70 p-3">
          <h2 className="mb-2 text-xs font-medium text-slate-200">{t('overlay.title')}</h2>
          <div className="grid grid-cols-2 gap-1.5 text-[11px]">
            <button
              type="button"
              onClick={flySample}
              className="flex items-center justify-center gap-1.5 rounded-md border border-slate-700 bg-slate-950 px-2 py-1.5 hover:border-sky-500"
            >
              <MousePointerClick className="h-3.5 w-3.5 text-sky-400" />
              {t('overlay.fly')}
            </button>
            <button
              type="button"
              onClick={addSampleHighlight}
              className="flex items-center justify-center gap-1.5 rounded-md border border-slate-700 bg-slate-950 px-2 py-1.5 hover:border-sky-500"
            >
              <Square className="h-3.5 w-3.5 text-cyan-400" />
              {t('overlay.highlight')}
            </button>
            <button
              type="button"
              onClick={addSampleArrow}
              className="flex items-center justify-center gap-1.5 rounded-md border border-slate-700 bg-slate-950 px-2 py-1.5 hover:border-emerald-500"
            >
              <ArrowUpRight className="h-3.5 w-3.5 text-emerald-400" />
              {t('overlay.arrow')}
            </button>
            <button
              type="button"
              onClick={requestSampleConfirm}
              className="flex items-center justify-center gap-1.5 rounded-md border border-slate-700 bg-slate-950 px-2 py-1.5 hover:border-amber-500"
            >
              <ShieldAlert className="h-3.5 w-3.5 text-amber-400" />
              {t('overlay.confirmPreview')}
            </button>
            <button
              type="button"
              onClick={clearInk}
              className="col-span-2 flex items-center justify-center gap-1.5 rounded-md border border-slate-800 bg-slate-950/60 px-2 py-1 text-slate-300 hover:border-slate-600"
            >
              <Eraser className="h-3.5 w-3.5" />
              {t('overlay.clear')}
            </button>
          </div>
        </section>

        {/* Model Provider Configuration */}
        <section className="rounded-xl border border-slate-800/80 bg-slate-900/70 p-3 text-[11px]">
          <button
            type="button"
            onClick={() =>
              setProviderOpen((v) => {
                if (v) setProviderApiKey('');
                return !v;
              })
            }
            className="flex w-full items-center justify-between text-left"
          >
            <h2 className="font-medium text-slate-200">{t('provider.title')}</h2>
            <span className="truncate pl-2 font-mono text-[10px] text-sky-300">
              {providerStatus
                ? t('provider.active', { kind: providerStatus.kind, model: providerStatus.model })
                : t('provider.notConfigured')}
            </span>
          </button>
          {providerOpen && (
            <div className="mt-2.5 flex flex-col gap-1.5">
              <div className="flex gap-1.5">
                <select
                  aria-label={t('provider.kind')}
                  value={providerKind}
                  onChange={(e) => setProviderKind(e.target.value as ProviderKind)}
                  className="rounded-md border border-slate-700 bg-slate-950 px-2 py-1 text-[10px] text-slate-200"
                >
                  <option value="openai-compat">{t('provider.kindCompat')}</option>
                  <option value="openai">{t('provider.kindOpenai')}</option>
                  <option value="anthropic">{t('provider.kindAnthropic')}</option>
                  <option value="gemini">{t('provider.kindGemini')}</option>
                </select>
                <input
                  type="text"
                  value={providerModel}
                  onChange={(e) => setProviderModel(e.target.value)}
                  placeholder={t('provider.model')}
                  className="min-w-0 flex-1 rounded-md border border-slate-700 bg-slate-950 px-2 py-1 text-[10px] text-slate-100 placeholder:text-slate-500"
                />
              </div>
              <input
                type="text"
                value={providerBaseUrl}
                onChange={(e) => setProviderBaseUrl(e.target.value)}
                placeholder={t('provider.baseUrl')}
                className="rounded-md border border-slate-700 bg-slate-950 px-2 py-1 text-[10px] text-slate-100 placeholder:text-slate-500"
              />
              <div className="flex gap-1.5">
                <input
                  type="password"
                  value={providerApiKey}
                  onChange={(e) => setProviderApiKey(e.target.value)}
                  placeholder={
                    providerStatus?.has_api_key ? t('provider.keySet') : t('provider.apiKey')
                  }
                  autoComplete="off"
                  className="min-w-0 flex-1 rounded-md border border-slate-700 bg-slate-950 px-2 py-1 text-[10px] text-slate-100 placeholder:text-slate-500"
                />
                <button
                  type="button"
                  onClick={() => void handleSaveProvider()}
                  className="shrink-0 rounded-md border border-sky-500/40 bg-sky-500/15 px-2.5 py-1 text-[10px] font-medium text-sky-200 hover:bg-sky-500/25"
                >
                  {t('provider.save')}
                </button>
              </div>
            </div>
          )}
        </section>

        {/* Voice & Live STT/TTS */}
        <section className="rounded-xl border border-slate-800/80 bg-slate-900/70 p-3 text-[11px]">
          <div className="flex items-center justify-between gap-2">
            <button
              type="button"
              onClick={() =>
                setVoiceOpen((v) => {
                  if (v) setSttApiKey('');
                  return !v;
                })
              }
              className="flex min-w-0 flex-1 items-center justify-between text-left"
            >
              <h2 className="font-medium text-slate-200">{t('voice.title')}</h2>
              <span className="truncate pl-2 font-mono text-[10px] text-emerald-300">
                {voiceStatus?.mic_available ? t('voice.micReady') : t('voice.micMissing')}
                {' · '}
                {voiceStatus?.stt_configured ? voiceStatus.stt_model : t('voice.sttNone')}
              </span>
            </button>
            {voiceStatus?.speaking && (
              <button
                type="button"
                onClick={() => void handleStopSpeaking()}
                className="shrink-0 rounded border border-rose-500/40 bg-rose-500/15 px-1.5 py-0.5 text-[10px] text-rose-200 hover:bg-rose-500/25"
              >
                {t('voice.stopSpeaking')}
              </button>
            )}
          </div>
          {voiceOpen && (
            <div className="mt-2.5 flex flex-col gap-1.5">
              <input
                type="text"
                value={sttModel}
                onChange={(e) => setSttModel(e.target.value)}
                placeholder={t('voice.sttModel')}
                className="rounded-md border border-slate-700 bg-slate-950 px-2 py-1 text-[10px] text-slate-100 placeholder:text-slate-500"
              />
              <input
                type="text"
                value={sttBaseUrl}
                onChange={(e) => setSttBaseUrl(e.target.value)}
                placeholder={t('voice.sttBaseUrl')}
                className="rounded-md border border-slate-700 bg-slate-950 px-2 py-1 text-[10px] text-slate-100 placeholder:text-slate-500"
              />
              <div className="flex gap-1.5">
                <input
                  type="password"
                  value={sttApiKey}
                  onChange={(e) => setSttApiKey(e.target.value)}
                  placeholder={voiceStatus?.has_api_key ? t('provider.keySet') : t('voice.sttApiKey')}
                  autoComplete="off"
                  className="min-w-0 flex-1 rounded-md border border-slate-700 bg-slate-950 px-2 py-1 text-[10px] text-slate-100 placeholder:text-slate-500"
                />
                <button
                  type="button"
                  onClick={() => void handleSaveStt()}
                  className="shrink-0 rounded-md border border-emerald-500/40 bg-emerald-500/15 px-2.5 py-1 text-[10px] font-medium text-emerald-200 hover:bg-emerald-500/25"
                >
                  {t('voice.sttSave')}
                </button>
              </div>
            </div>
          )}
        </section>

        {/* macOS Permissions & Perception */}
        <section className="rounded-xl border border-slate-800/80 bg-slate-900/70 p-3 text-[11px]">
          <div className="mb-2 flex items-center justify-between">
            <h2 className="font-medium text-slate-200">{t('perms.title')}</h2>
            <button
              type="button"
              onClick={() => void refresh()}
              className="rounded border border-slate-700 px-1.5 py-0.5 text-[10px] text-slate-300 hover:border-slate-500"
            >
              {t('perms.refresh')}
            </button>
          </div>
          <div className="grid grid-cols-3 gap-1.5">
            {(
              [
                { key: 'screen', label: 'perms.screen', ok: Boolean(perms?.screen_recording) },
                { key: 'accessibility', label: 'perms.ax', ok: Boolean(perms?.accessibility) },
                { key: 'input', label: 'perms.input', ok: Boolean(perms?.listen_events) },
              ] as const
            ).map((item) => (
              <button
                key={item.key}
                type="button"
                onClick={() => openPrivacy(item.key)}
                className={`rounded-md border px-2 py-1 text-[10px] font-medium ${
                  item.ok
                    ? 'border-emerald-500/40 bg-emerald-500/15 text-emerald-300'
                    : 'border-amber-500/40 bg-amber-500/10 text-amber-300 hover:bg-amber-500/20'
                }`}
              >
                {t(item.label)}
              </button>
            ))}
          </div>
          <div className="mt-2 flex gap-1.5">
            <select
              value={targetPid}
              aria-label={t('perms.targetWindow')}
              onChange={(e) => void handleTargetChange(e.target.value)}
              className="min-w-0 flex-1 rounded-md border border-slate-700 bg-slate-950 px-2 py-1 text-[10px] text-slate-200"
            >
              <option value="">{t('perms.fullScreen')}</option>
              {windows.map((w) => (
                <option key={w.window_id} value={String(w.pid)}>
                  {w.owner_name}
                  {w.title ? ` — ${w.title}` : ''}
                </option>
              ))}
            </select>
            <button
              type="button"
              onClick={() => void handleObserve()}
              className="flex shrink-0 items-center gap-1 rounded-md border border-sky-500/40 bg-sky-500/15 px-2.5 py-1 text-[10px] font-medium text-sky-200 hover:bg-sky-500/25"
            >
              <Eye className="h-3 w-3" />
              {t('perms.observe')}
            </button>
          </div>
          {observeInfo && (
            <p className="mt-1.5 font-mono text-[10px] text-slate-400">
              {t('perms.summary', {
                w: observeInfo.width,
                h: observeInfo.height,
                elements: observeInfo.element_count,
                secure: observeInfo.secure_field_count,
              })}
            </p>
          )}
        </section>

        {/* Live Multimodal (Channel 2) */}
        <section className="rounded-xl border border-slate-800/80 bg-slate-900/70 p-3 text-[11px]">
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-1.5 font-medium text-slate-200">
              <Radio
                className={`h-3.5 w-3.5 ${
                  liveStatus?.connected ? 'animate-pulse text-emerald-400' : 'text-slate-400'
                }`}
              />
              <span>{t('live.title')}</span>
              <span
                className={`rounded px-1.5 py-0.5 text-[9px] font-medium ${
                  liveStatus?.connected
                    ? 'bg-emerald-500/20 text-emerald-300'
                    : 'bg-slate-800 text-slate-400'
                }`}
              >
                {liveStatus?.connected ? t('live.connected') : t('live.disconnected')}
              </span>
            </div>
            <div className="flex items-center gap-1">
              <button
                type="button"
                onClick={() => {
                  setLiveOpen((o) => {
                    if (o) setLiveApiKey('');
                    return !o;
                  });
                }}
                className="rounded border border-slate-700 px-1.5 py-0.5 text-[10px] text-slate-300 hover:bg-slate-800"
              >
                {t('live.configure')}
              </button>
              <button
                type="button"
                onClick={() => void handleToggleLive()}
                className={`rounded border px-2 py-0.5 text-[10px] font-medium ${
                  liveStatus?.connected
                    ? 'border-rose-500/40 bg-rose-500/15 text-rose-200 hover:bg-rose-500/25'
                    : 'border-emerald-500/40 bg-emerald-500/15 text-emerald-200 hover:bg-emerald-500/25'
                }`}
              >
                {liveStatus?.connected ? t('live.disconnect') : t('live.connect')}
              </button>
            </div>
          </div>

          <div className="mt-2 flex flex-wrap items-center gap-3 text-[10px] text-slate-400">
            <label className="flex items-center gap-1">
              <input
                type="checkbox"
                checked={liveSendScreen}
                onChange={(e) => setLiveSendScreen(e.target.checked)}
                className="accent-sky-500"
              />
              <span>{t('live.sendScreen')}</span>
            </label>
            <label className="flex items-center gap-1">
              <input
                type="checkbox"
                checked={liveSpeakAudio}
                onChange={(e) => setLiveSpeakAudio(e.target.checked)}
                className="accent-sky-500"
              />
              <span>{t('live.speakAudio')}</span>
            </label>
            {liveStatus?.connected && (
              <button
                type="button"
                onClick={() => void handleLiveInterrupt()}
                className="ml-auto rounded border border-amber-500/40 bg-amber-500/15 px-2 py-0.5 text-[10px] text-amber-200 hover:bg-amber-500/25"
              >
                {t('live.interrupt')}
              </button>
            )}
          </div>

          {liveOpen && (
            <div className="mt-2 grid gap-1.5 rounded-lg border border-slate-800 bg-slate-950/60 p-2">
              <div className="flex gap-1.5">
                <select
                  value={liveKind}
                  onChange={(e) => setLiveKind(e.target.value as LiveKind)}
                  className="rounded-md border border-slate-700 bg-slate-950 px-2 py-1 text-[10px] text-slate-200"
                >
                  <option value="gemini-live">Gemini Live</option>
                  <option value="openai-realtime">OpenAI Realtime</option>
                </select>
                <input
                  type="text"
                  value={liveModel}
                  onChange={(e) => setLiveModel(e.target.value)}
                  placeholder={t('provider.model')}
                  className="min-w-0 flex-1 rounded-md border border-slate-700 bg-slate-950 px-2 py-1 text-[10px] text-slate-100 placeholder:text-slate-500"
                />
              </div>
              <input
                type="text"
                value={liveUrl}
                onChange={(e) => setLiveUrl(e.target.value)}
                placeholder={t('live.wsUrl')}
                className="rounded-md border border-slate-700 bg-slate-950 px-2 py-1 text-[10px] text-slate-100 placeholder:text-slate-500"
              />
              <div className="flex gap-1.5">
                <input
                  type="password"
                  autoComplete="off"
                  value={liveApiKey}
                  onChange={(e) => setLiveApiKey(e.target.value)}
                  placeholder={liveStatus?.has_api_key ? t('provider.keySet') : t('live.apiKey')}
                  className="min-w-0 flex-1 rounded-md border border-slate-700 bg-slate-950 px-2 py-1 text-[10px] text-slate-100 placeholder:text-slate-500"
                />
                <button
                  type="button"
                  onClick={() => void handleSaveLiveConfig()}
                  className="rounded-md border border-sky-500/40 bg-sky-500/20 px-2.5 py-1 text-[10px] font-medium text-sky-200 hover:bg-sky-500/30"
                >
                  {t('provider.save')}
                </button>
              </div>
            </div>
          )}

          {(liveTranscripts.length > 0 || liveStatus?.connected) && (
            <div className="mt-2 rounded-md border border-slate-800/80 bg-slate-950/60 p-2 font-mono text-[10px]">
              {liveTranscripts.length === 0 ? (
                <p className="text-slate-500">{t('live.emptyTranscript')}</p>
              ) : (
                <ul className="max-h-24 space-y-0.5 overflow-y-auto text-slate-300">
                  {liveTranscripts.map((item, idx) => (
                    <li key={idx} className="truncate">
                      <span
                        className={item.role === 'user' ? 'text-sky-400' : 'text-emerald-400'}
                      >
                        {item.role}:
                      </span>{' '}
                      {item.text}
                    </li>
                  ))}
                </ul>
              )}
              {liveStatus &&
                (liveStatus.usage.in_audio > 0 ||
                  liveStatus.usage.out_audio > 0 ||
                  liveStatus.usage.in_text > 0) && (
                  <p className="mt-1 border-t border-slate-800 pt-1 text-[9px] text-slate-500">
                    tok in={liveStatus.usage.in_text}/{liveStatus.usage.in_audio}a · out=
                    {liveStatus.usage.out_text}/{liveStatus.usage.out_audio}a
                  </p>
                )}
            </div>
          )}
          {liveStatus?.last_error && (
            <p className="mt-1.5 font-mono text-[10px] text-rose-300">{liveStatus.last_error}</p>
          )}
        </section>

        {/* Local Control Plane (MCP & Governance) */}
        <section className="rounded-xl border border-slate-800/80 bg-slate-900/70 p-3 text-[11px]">
          <div className="mb-2 flex items-center justify-between gap-2">
            <h2 className="font-medium text-slate-200">{t('control.title')}</h2>
            {controlStatus?.audit_path && (
              <span className="truncate text-[9px] text-emerald-400">{t('control.auditFile')}</span>
            )}
          </div>
          <div className="space-y-1.5 text-[10px]">
            <div className="flex items-center justify-between gap-2 rounded-md border border-slate-800 bg-slate-950/60 px-2 py-1.5">
              <div className="min-w-0 truncate">
                <span className="font-medium text-slate-200">{t('control.mcp')}</span>{' '}
                <span className="font-mono text-slate-400">
                  {controlStatus?.mcp_running && controlStatus.mcp_addr
                    ? `${t('control.running')} ${controlStatus.mcp_addr}`
                    : t('control.stopped')}
                </span>
              </div>
              <button
                type="button"
                onClick={() => void handleToggleMcp()}
                className={`shrink-0 rounded border px-2 py-0.5 font-medium ${
                  controlStatus?.mcp_running
                    ? 'border-rose-500/40 bg-rose-500/15 text-rose-200 hover:bg-rose-500/25'
                    : 'border-sky-500/40 bg-sky-500/15 text-sky-200 hover:bg-sky-500/25'
                }`}
              >
                {controlStatus?.mcp_running ? t('control.stop') : t('control.start')}
              </button>
            </div>
            {mcpOnceToken && (
              <div className="rounded-md border border-amber-500/40 bg-amber-500/10 p-2 font-mono text-[9px] text-amber-100">
                <div className="mb-1 flex items-center justify-between">
                  <span>{t('control.tokenOnce')}</span>
                  <button
                    type="button"
                    onClick={() => setMcpOnceToken(null)}
                    className="rounded border border-amber-400/40 px-1.5 py-0.5 text-amber-200"
                  >
                    {t('control.dismissToken')}
                  </button>
                </div>
                <p className="break-all">http://{mcpOnceToken.addr}/mcp</p>
                <p className="mt-0.5 break-all">Bearer {mcpOnceToken.bearer_token}</p>
              </div>
            )}

            <div className="flex items-center justify-between gap-2 rounded-md border border-slate-800 bg-slate-950/60 px-2 py-1.5">
              <div className="min-w-0 truncate">
                <span className="font-medium text-slate-200">{t('control.governance')}</span>{' '}
                <span className="font-mono text-slate-400">
                  {controlStatus?.gov_running && controlStatus.gov_addr
                    ? `${t('control.running')} ${controlStatus.gov_addr}`
                    : t('control.stopped')}
                </span>
              </div>
              <button
                type="button"
                onClick={() => void handleToggleGov()}
                className={`shrink-0 rounded border px-2 py-0.5 font-medium ${
                  controlStatus?.gov_running
                    ? 'border-rose-500/40 bg-rose-500/15 text-rose-200 hover:bg-rose-500/25'
                    : 'border-sky-500/40 bg-sky-500/15 text-sky-200 hover:bg-sky-500/25'
                }`}
              >
                {controlStatus?.gov_running ? t('control.stop') : t('control.start')}
              </button>
            </div>
            {govOnceToken && (
              <div className="rounded-md border border-amber-500/40 bg-amber-500/10 p-2 font-mono text-[9px] text-amber-100">
                <div className="mb-1 flex items-center justify-between">
                  <span>{t('control.tokenOnce')}</span>
                  <button
                    type="button"
                    onClick={() => setGovOnceToken(null)}
                    className="rounded border border-amber-400/40 px-1.5 py-0.5 text-amber-200"
                  >
                    {t('control.dismissToken')}
                  </button>
                </div>
                <p className="break-all">http://{govOnceToken.addr}/v1/governance</p>
                <p className="mt-0.5 break-all">Bearer {govOnceToken.bearer_token}</p>
                <p className="mt-0.5 break-all">HMAC {govOnceToken.hmac_secret}</p>
              </div>
            )}
          </div>
        </section>

        {/* Global Hotkeys & Audit Feed */}
        <section className="rounded-xl border border-slate-800/80 bg-slate-900/70 p-3 text-[11px]">
          <h2 className="mb-1.5 font-medium text-slate-200">{t('hotkey.title')}</h2>
          <div className="grid grid-cols-3 gap-1 text-[10px] text-slate-400">
            <div>
              <span className="block text-slate-500">{t('hotkey.toggle')}</span>
              <code className="text-slate-200">{hotkeys?.toggle_assistant ?? 'Shift+Cmd+Space'}</code>
            </div>
            <div>
              <span className="block text-slate-500">{t('hotkey.talk')}</span>
              <code className="text-slate-200">{hotkeys?.hold_to_talk ?? 'Ctrl+Shift+M'}</code>
            </div>
            <div>
              <span className="block text-slate-500">{t('hotkey.stop')}</span>
              <code className="text-slate-200">{hotkeys?.emergency_stop ?? 'Alt+Shift+Esc'}</code>
            </div>
          </div>

          <div className="mt-3 border-t border-slate-800 pt-2">
            <h3 className="mb-1 font-medium text-slate-300">
              {t('audit.title')} ({status?.audit_count ?? 0})
            </h3>
            {audits.length === 0 ? (
              <p className="text-[10px] text-slate-500">{t('audit.empty')}</p>
            ) : (
              <ul className="space-y-1 font-mono text-[10px] text-slate-400">
                {audits.map((a) => (
                  <li key={a.event_id} className="flex justify-between gap-2 truncate">
                    <span className="truncate">{a.summary}</span>
                    <span className="shrink-0 uppercase text-sky-400">{a.verdict}</span>
                  </li>
                ))}
              </ul>
            )}
          </div>
        </section>
      </div>
    </main>
  );
}
