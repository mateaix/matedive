import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import {
  ArrowUpRight,
  Eraser,
  MousePointerClick,
  ShieldAlert,
  Square,
} from 'lucide-react';
import { useI18n } from '../i18n';
import {
  buildErrorDialogResult,
  buildInfoDialogResult,
  buildRunDialogResult,
  buildTranscriptDialogResult,
  computeResultAutoDismissMs,
  type DialogResult,
  type DialogResultKind,
} from '../lib/dialogResult';
import type { OutputActionSpec } from '../lib/errorGuide';
import { nextAutoScanDelayMs, shouldAutoScanModels } from '../lib/modelHub';
import {
  clampPillAlertHeight,
  clampPillResultHeight,
  computeHudLayoutMode,
  isTauriHost,
  type BuddyVisualState,
} from '../lib/overlayMath';
import {
  computePermissionGuideSteps,
  guideStepForPane,
  isPlatformCapabilities,
  nextMissingGuideStep,
  type PermissionGuideStepId,
  type PrivacyPane,
} from '../lib/readiness';
import { playSoundCue } from '../lib/soundCues';
import { decideTalkRelease } from '../lib/talkGesture';
import {
  VOICE_CALL_ECHO_TAIL_MS,
  VOICE_CALL_MAX_CONSECUTIVE_ERRORS,
  VOICE_CALL_REARM_SILENCE_MS,
  VOICE_CALL_TTS_MAX_WAIT_MS,
  VOICE_CALL_TTS_POLL_MS,
  extractSpokenSummary,
  shouldAutoResumeVoiceCall,
  shouldUseLiveForVoiceCall,
  voiceOrbAction,
  type VoiceCallPhase,
} from '../lib/voiceSession';
import type {
  AgentRunResult,
  AppNote,
  ApplyRoutesResult,
  AssistantPreferences,
  AuditEvent,
  BudgetStatus,
  ControlPlaneStatus,
  DesktopUpdateInfo,
  DesktopUpdateInstallResult,
  DesktopUpdateProgress,
  DiscoveryReport,
  GovStartInfo,
  HotkeyStatus,
  LiveKind,
  LiveProbeResult,
  LiveProgress,
  LiveTranscriptEvent,
  LiveUiStatus,
  MacPermissions,
  McpStartInfo,
  ModelHubState,
  ModelRoutes,
  ObserveSummary,
  PlatformCapabilities,
  ProbeProfileInput,
  ProbeResult,
  ProviderStatus,
  RunHistoryEntry,
  RuntimeStatus,
  TaskSummary,
  TranscriptResult,
  UpsertProviderInput,
  VoiceStatus,
  WindowInfo,
} from '../lib/types';
import { HudPill } from './HudPill';
import { LocalePicker } from './LocalePicker';
import { PermissionDock } from './PermissionDock';
import { ResultCard } from './ResultCard';
import { ControlDeck, type DeckTab } from './deck/ControlDeck';
import { IntentOverview } from './deck/IntentOverview';
import { ModeControls } from './deck/ModeControls';
import { SessionActivity } from './deck/SessionActivity';
import {
  formatLiveProgress,
  interactionState,
  restoreVisualStateAfterVoice,
  shouldRouteToSteer,
} from '../lib/interactionState';
import { ApprovalBanner } from './panels/ApprovalBanner';
import { AssistantPreferencesPanel } from './panels/AssistantPreferencesPanel';
import { ControlPlanePanel } from './panels/ControlPlanePanel';
import { HistoryAndNotesPanel } from './panels/HistoryAndNotesPanel';
import { HotkeysPanel } from './panels/HotkeysPanel';
import { LivePanel } from './panels/LivePanel';
import { PermissionsAndTargetPanel } from './panels/PermissionsAndTargetPanel';
import { ProviderPanel } from './panels/ProviderPanel';
import { ReadinessPanel } from './panels/ReadinessPanel';
import { TakeoverBanner } from './panels/TakeoverBanner';
import { UpdatePanel } from './panels/UpdatePanel';
import { VoicePanel } from './panels/VoicePanel';

const MODES: Array<{ id: string; labelKey: string }> = [
  { id: 'dry-run', labelKey: 'mode.dryRun' },
  { id: 'guide', labelKey: 'mode.guide' },
  { id: 'background', labelKey: 'mode.background' },
  { id: 'drive', labelKey: 'mode.drive' },
];

function measureCardOuterHeight(node: HTMLElement, bodySelector: string): number {
  const card = node.firstElementChild as HTMLElement | null;
  if (!card) return 0;
  const style = window.getComputedStyle(card);
  const borderY =
    (Number.parseFloat(style.borderTopWidth) || 0) +
    (Number.parseFloat(style.borderBottomWidth) || 0);
  const cardHeight = Math.max(card.scrollHeight + borderY, card.getBoundingClientRect().height);
  const body = node.querySelector(bodySelector) as HTMLElement | null;
  const extraScroll = body ? Math.max(0, body.scrollHeight - body.clientHeight) : 0;
  return cardHeight + extraScroll;
}

export function FloatingAssistant() {
  const { locale, setLocale, t, locales } = useI18n();
  const [status, setStatus] = useState<RuntimeStatus | null>(null);
  const [hotkeys, setHotkeys] = useState<HotkeyStatus | null>(null);
  const [audits, setAudits] = useState<AuditEvent[]>([]);
  const [attached, setAttached] = useState(false);
  const [prompt, setPrompt] = useState('');
  const [dialogResult, setDialogResult] = useState<DialogResult | null>(null);
  const [resultPaused, setResultPaused] = useState(false);
  const [measuredPillResult, setMeasuredPillResult] = useState<{
    id: string;
    height: number;
  } | null>(null);
  const [measuredPillAlert, setMeasuredPillAlert] = useState<{
    key: string;
    height: number;
  } | null>(null);
  const floatingResultRef = useRef<HTMLDivElement | null>(null);
  const floatingAlertRef = useRef<HTMLDivElement | null>(null);
  const resultPausedRef = useRef(false);
  const [visualState, setVisualState] = useState<BuddyVisualState>('idle');
  const [permissionDockStep, setPermissionDockStep] = useState<PermissionGuideStepId | null>(null);
  const dockTimersRef = useRef<number[]>([]);
  const prevDockStepRef = useRef<{ id: PermissionGuideStepId; granted: boolean } | null>(null);
  const [micLevel, setMicLevel] = useState(0);
  const [perms, setPerms] = useState<MacPermissions | null>(null);
  const [windows, setWindows] = useState<WindowInfo[]>([]);
  const [targetPid, setTargetPid] = useState<string>('');
  const [observeInfo, setObserveInfo] = useState<ObserveSummary | null>(null);
  const [providerOpen, setProviderOpen] = useState(false);
  const [providerStatus, setProviderStatus] = useState<ProviderStatus | null>(null);
  const [hubState, setHubState] = useState<ModelHubState | null>(null);
  const [discovery, setDiscovery] = useState<DiscoveryReport | null>(null);
  const [scanningModels, setScanningModels] = useState(false);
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
  const [replyingApproval, setReplyingApproval] = useState(false);
  const [takeoverBusy, setTakeoverBusy] = useState(false);
  const [expanded, setExpanded] = useState(false);
  const [deckTab, setDeckTab] = useState<DeckTab>('session');
  const [sessionScrollSignal, setSessionScrollSignal] = useState(0);
  const [running, setRunning] = useState(false);
  const [submitPulse, setSubmitPulse] = useState(false);
  const submitPulseTimerRef = useRef<number | null>(null);
  const [liveProgress, setLiveProgress] = useState<LiveProgress | null>(null);
  const [voicePartial, setVoicePartial] = useState('');
  const [uiVoiceActive, setUiVoiceActive] = useState(false);
  const [voiceTranscribing, setVoiceTranscribing] = useState(false);
  const [voiceCallPhase, setVoiceCallPhaseState] = useState<VoiceCallPhase>('off');
  const [voiceCallMuted, setVoiceCallMutedState] = useState(false);
  const [voiceCallMicMuted, setVoiceCallMicMutedState] = useState(false);
  const [micSilentWarning, setMicSilentWarning] = useState(false);
  const firstConnectionRef = useRef(true);
  const autoScanAttemptedAtRef = useRef<number | null>(null);
  const [tasks, setTasks] = useState<TaskSummary[]>([]);
  const [history, setHistory] = useState<RunHistoryEntry[]>([]);
  const [appNotes, setAppNotes] = useState<Record<string, AppNote[]>>({});
  const [capabilities, setCapabilities] = useState<PlatformCapabilities | null>(null);
  const [assistantPrefs, setAssistantPrefs] = useState<AssistantPreferences | null>(null);
  const [updateInfo, setUpdateInfo] = useState<DesktopUpdateInfo | null>(null);
  const [updateChecking, setUpdateChecking] = useState(false);
  const [updateInstalling, setUpdateInstalling] = useState(false);
  const [updateProgress, setUpdateProgress] = useState<DesktopUpdateProgress | null>(null);
  const [updateError, setUpdateError] = useState<string | null>(null);
  const updateBusyRef = useRef(false);
  const updateAutoCheckedRef = useRef(false);
  const soundCuesRef = useRef(true);
  const prevTakeoverActiveRef = useRef(false);
  const prefsSeqRef = useRef(0);
  const statusSeqRef = useRef(0);
  const hudFocusEpochRef = useRef(0);
  const lastInputFocusReqAtRef = useRef(0);

  const talkHeldRef = useRef(false);
  const talkLatchedRef = useRef(false);
  const talkDownAtRef = useRef<number | null>(null);
  const talkStopRequestedRef = useRef(false);
  const talkCancelDiscardRef = useRef(false);
  const talkGestureRef = useRef(0);
  const talkTokenRef = useRef<string | null>(null);
  const talkCancelledThroughRef = useRef(-1n);
  const talkStoppingRef = useRef(false);
  const handleTalkCancelRef = useRef<() => void>(() => {});
  const handleTalkFinishRef = useRef<() => void>(() => {});
  const voiceCallPhaseRef = useRef<VoiceCallPhase>('off');
  const voiceCallMutedRef = useRef(false);
  const voiceCallMicMutedRef = useRef(false);
  const voiceCallSeqRef = useRef(0);
  const voiceCallErrorsRef = useRef(0);
  const voiceCallReArmTimerRef = useRef<number | null>(null);
  const voiceCallInterruptRef = useRef<() => void>(() => {});
  const voiceCallExitRef = useRef<() => void>(() => {});
  const voiceCallSendEarlyRef = useRef<() => void>(() => {});
  const voiceCallViaLiveRef = useRef(false);
  const liveReconnectingRef = useRef(false);
  const liveConnectedRef = useRef(false);
  const liveLastErrorRef = useRef<string | null>(null);
  const [voiceCallViaLive, setVoiceCallViaLive] = useState(false);
  const [liveReconnecting, setLiveReconnecting] = useState(false);
  const [inkModeActive, setInkModeActive] = useState(false);
  const [inkCount, setInkCount] = useState(0);
  const inkModeActiveRef = useRef(false);
  const setVoiceCallPhase = useCallback((next: VoiceCallPhase) => {
    voiceCallPhaseRef.current = next;
    setVoiceCallPhaseState(next);
  }, []);
  const setVoiceCallMuted = useCallback((next: boolean) => {
    voiceCallMutedRef.current = next;
    setVoiceCallMutedState(next);
  }, []);
  const setVoiceCallMicMuted = useCallback((next: boolean) => {
    voiceCallMicMutedRef.current = next;
    setVoiceCallMicMutedState(next);
  }, []);
  const clearVoiceCallTimer = useCallback(() => {
    if (voiceCallReArmTimerRef.current !== null) {
      window.clearTimeout(voiceCallReArmTimerRef.current);
      voiceCallReArmTimerRef.current = null;
    }
  }, []);
  const prevVisualStateRef = useRef<BuddyVisualState>('idle');
  const statusRef = useRef<RuntimeStatus | null>(null);
  const lastLayoutKeyRef = useRef<string>('pill');
  const layoutSeqRef = useRef(0);
  const dockActiveRef = useRef(false);
  const replyingApprovalRef = useRef(false);
  const runBusyRef = useRef(false);
  const takeoverBusyRef = useRef(false);
  const liveBusyRef = useRef(false);
  const saveLiveBusyRef = useRef(false);
  const saveSttBusyRef = useRef(false);
  const scanBusyRef = useRef(false);
  const mcpBusyRef = useRef(false);
  const govBusyRef = useRef(false);
  const providerOpenRef = useRef(false);
  const voiceOpenRef = useRef(false);
  const liveOpenRef = useRef(false);
  const expandedRef = useRef(false);
  const runningRef = useRef(false);
  const promptRef = useRef('');
  const showFloatingResultRef = useRef(false);
  const hasBlockingAlertRef = useRef(false);
  const voiceListeningRef = useRef(false);
  const voiceTranscribingRef = useRef(false);
  const handleRunRef = useRef<(text: string) => Promise<void>>(async () => {});
  const tRef = useRef(t);

  useEffect(() => {
    expandedRef.current = expanded;
  }, [expanded]);
  useEffect(() => {
    promptRef.current = prompt;
  }, [prompt]);
  useEffect(() => {
    return () => {
      if (submitPulseTimerRef.current !== null) {
        window.clearTimeout(submitPulseTimerRef.current);
      }
    };
  }, []);
  useEffect(() => {
    runningRef.current = running;
  }, [running]);
  useEffect(() => {
    tRef.current = t;
  }, [t]);
  useEffect(() => {
    providerOpenRef.current = providerOpen;
  }, [providerOpen]);
  useEffect(() => {
    voiceOpenRef.current = voiceOpen;
  }, [voiceOpen]);
  useEffect(() => {
    liveOpenRef.current = liveOpen;
  }, [liveOpen]);
  useEffect(() => {
    prevVisualStateRef.current = visualState;
  }, [visualState]);
  useEffect(() => {
    statusRef.current = status;
    const takeoverNow = Boolean(status?.user_interrupted || status?.killed);
    if (takeoverNow && !prevTakeoverActiveRef.current) {
      playSoundCue('takeover', soundCuesRef.current);
    }
    prevTakeoverActiveRef.current = takeoverNow;
  }, [status]);
  useEffect(() => {
    soundCuesRef.current = assistantPrefs?.sound_cues_enabled ?? true;
  }, [assistantPrefs?.sound_cues_enabled]);
  const dockActive = Boolean(permissionDockStep && status?.platform === 'macos');
  const hasBlockingAlert = Boolean(status?.pending_approval || status?.user_interrupted);
  const isWorking = running || Boolean(status?.agent_busy);
  const showFloatingResult =
    !expanded && !hasBlockingAlert && !dockActive && !isWorking && dialogResult !== null;
  const showFloatingAlert = !expanded && hasBlockingAlert && !dockActive;
  const floatingAlertKey = showFloatingAlert
    ? status?.pending_approval
      ? `approval:${status.pending_approval.confirm_id}`
      : `takeover:${status?.paused_prompt_preview ?? ''}`
    : null;
  const hudLayoutMode = computeHudLayoutMode(
    expanded,
    hasBlockingAlert,
    dockActive,
    showFloatingResult,
  );
  const hudLayoutHeight =
    hudLayoutMode === 'pill-result'
      ? measuredPillResult && measuredPillResult.id === dialogResult?.id
        ? measuredPillResult.height
        : null
      : hudLayoutMode === 'pill-alert'
        ? measuredPillAlert && measuredPillAlert.key === floatingAlertKey
          ? measuredPillAlert.height
          : null
        : null;
  const hudLayoutReady =
    (hudLayoutMode !== 'pill-result' && hudLayoutMode !== 'pill-alert') ||
    hudLayoutHeight !== null;
  const hudLayoutKey =
    hudLayoutMode === 'pill-result' || hudLayoutMode === 'pill-alert'
      ? `${hudLayoutMode}:${hudLayoutHeight}`
      : hudLayoutMode;
  useEffect(() => {
    dockActiveRef.current = dockActive;
  }, [dockActive]);
  const requestHudFocus = useCallback((focusable: boolean, focus = false) => {
    if (!isTauriHost()) return Promise.resolve();
    const epoch = ++hudFocusEpochRef.current;
    if (focusable && focus) {
      lastInputFocusReqAtRef.current = Date.now();
    }
    return invoke('set_hud_focusable', { focusable, focus, focusEpoch: epoch }).catch(
      () => undefined,
    );
  }, []);
  const requestHudInputFocus = useCallback((selectAll = false) => {
    const focusEl = () => {
      const el = document.getElementById('matedive-intent') as HTMLInputElement | null;
      if (el) {
        el.focus();
        if (selectAll && el.value) el.select();
      }
    };
    if (!isTauriHost()) {
      focusEl();
      return;
    }
    void requestHudFocus(true, true).then(focusEl);
  }, [requestHudFocus]);
  useEffect(() => {
    if (expanded || dockActive || hasBlockingAlert) {
      void requestHudFocus(true, !hasBlockingAlert || expanded);
    }
  }, [expanded, dockActive, hasBlockingAlert, requestHudFocus]);
  useEffect(() => {
    showFloatingResultRef.current = showFloatingResult;
    hasBlockingAlertRef.current = hasBlockingAlert;
    voiceListeningRef.current =
      attached && !voiceTranscribing && Boolean(voiceStatus?.listening || liveStatus?.mic_streaming);
    voiceTranscribingRef.current = voiceTranscribing;
  }, [showFloatingResult, hasBlockingAlert, attached, voiceTranscribing, voiceStatus?.listening, liveStatus?.mic_streaming]);
  useEffect(() => {
    resultPausedRef.current = resultPaused;
  }, [resultPaused]);
  useLayoutEffect(() => {
    if (!showFloatingResult || !dialogResult) return;
    const node = floatingResultRef.current;
    if (!node) return;
    const currentId = dialogResult.id;
    const measure = () => {
      const naturalCardHeight = measureCardOuterHeight(node, '.result-card-body');
      if (naturalCardHeight > 0) {
        // main has 8px top + 8px bottom padding (16px) + 44px HudPill + 8px gap = 68px chrome.
        const next = clampPillResultHeight(68 + naturalCardHeight);
        setMeasuredPillResult((prev) =>
          prev && prev.id === currentId && prev.height === next
            ? prev
            : { id: currentId, height: next },
        );
      }
    };
    measure();
    const resizeObserver =
      typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(() => measure());
    if (resizeObserver) {
      resizeObserver.observe(node);
      const cardEl = node.firstElementChild;
      if (cardEl) resizeObserver.observe(cardEl);
      const bodyEl = node.querySelector('.result-card-body');
      if (bodyEl) resizeObserver.observe(bodyEl);
      const stepsEl = node.querySelector('.result-steps');
      if (stepsEl) resizeObserver.observe(stepsEl);
    }
    const mutationObserver =
      typeof MutationObserver === 'undefined' ? null : new MutationObserver(() => measure());
    mutationObserver?.observe(node, { childList: true, subtree: true });
    return () => {
      resizeObserver?.disconnect();
      mutationObserver?.disconnect();
    };
  }, [showFloatingResult, dialogResult]);
  useLayoutEffect(() => {
    if (!showFloatingAlert || !floatingAlertKey) return;
    const node = floatingAlertRef.current;
    if (!node) return;
    const measure = () => {
      const naturalCardHeight = measureCardOuterHeight(node, '.alert-card-body');
      if (naturalCardHeight > 0) {
        // main has 8px top + 8px bottom padding (16px) + 44px HudPill + 8px gap = 68px chrome.
        const next = clampPillAlertHeight(68 + naturalCardHeight);
        setMeasuredPillAlert((prev) =>
          prev && prev.key === floatingAlertKey && prev.height === next
            ? prev
            : { key: floatingAlertKey, height: next },
        );
      }
    };
    measure();
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(() => measure());
    observer.observe(node);
    const cardEl = node.firstElementChild;
    if (cardEl) observer.observe(cardEl);
    const bodyEl = node.querySelector('.alert-card-body');
    if (bodyEl) observer.observe(bodyEl);
    return () => observer.disconnect();
  }, [showFloatingAlert, floatingAlertKey]);
  useEffect(() => {
    if (!isTauriHost() || !hudLayoutReady) return;
    if (lastLayoutKeyRef.current === hudLayoutKey) return;
    const prev = lastLayoutKeyRef.current;
    const seq = ++layoutSeqRef.current;
    lastLayoutKeyRef.current = hudLayoutKey;
    void invoke('set_hud_layout', { mode: hudLayoutMode, height: hudLayoutHeight }).catch(() => {
      if (layoutSeqRef.current === seq) {
        lastLayoutKeyRef.current = prev;
      }
    });
  }, [hudLayoutKey, hudLayoutMode, hudLayoutHeight, hudLayoutReady]);
  useEffect(() => {
    if (!showFloatingResult || !dialogResult || dialogResult.autoDismissMs === null || resultPaused) {
      return;
    }
    const targetId = dialogResult.id;
    const timer = window.setTimeout(() => {
      setDialogResult((prev) => (prev && prev.id === targetId ? null : prev));
    }, dialogResult.autoDismissMs);
    return () => window.clearTimeout(timer);
  }, [showFloatingResult, dialogResult, resultPaused]);
  useEffect(() => {
    if (!showFloatingResult || isWorking) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.isComposing || e.keyCode === 229 || e.repeat) return;
      if (
        voiceStatus?.listening ||
        liveStatus?.mic_streaming ||
        talkHeldRef.current ||
        talkStoppingRef.current
      ) {
        return;
      }
      const focusInside = Boolean(
        floatingResultRef.current?.contains(document.activeElement),
      );
      setDialogResult(null);
      setResultPaused(false);
      if (focusInside) {
        document.getElementById('matedive-intent')?.focus();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [showFloatingResult, isWorking, voiceStatus?.listening, liveStatus?.mic_streaming]);

  const refresh = useCallback(async () => {
    if (!isTauriHost()) return;
    try {
      const prefsSeq = prefsSeqRef.current;
      const statusSeq = ++statusSeqRef.current;
      const [s, hk, a, p, w, pv, vs, lv, cp, tk, rh, an, caps, hub, ap] = await Promise.all([
        invoke<RuntimeStatus>('get_runtime_status'),
        invoke<HotkeyStatus>('get_hotkey_status'),
        invoke<AuditEvent[]>('get_recent_audits', { limit: 6 }),
        invoke<MacPermissions>('get_macos_permissions'),
        invoke<WindowInfo[]>('list_target_windows'),
        invoke<ProviderStatus | null>('get_provider_config'),
        invoke<VoiceStatus>('get_voice_status'),
        invoke<LiveUiStatus>('get_live_status'),
        invoke<ControlPlaneStatus>('get_control_plane_status'),
        invoke<TaskSummary[]>('get_session_tasks'),
        invoke<RunHistoryEntry[]>('get_run_history'),
        invoke<Record<string, AppNote[]>>('get_app_notes'),
        invoke<unknown>('get_platform_capabilities'),
        invoke<ModelHubState>('get_model_hub_state'),
        invoke<AssistantPreferences>('get_assistant_preferences'),
      ]);
      if (statusSeq === statusSeqRef.current) {
        statusRef.current = s;
        setStatus(s);
      }
      setHotkeys(hk);
      setAudits(a.slice().reverse());
      setPerms(p);
      setWindows(w);
      setProviderStatus(pv);
      setHubState(hub);
      if (hub.last_discovery && (hub.last_discovery.scanned_at_ms ?? 0) > 0) {
        const cached = hub.last_discovery;
        setDiscovery((prev) =>
          !prev || (cached.scanned_at_ms ?? 0) >= (prev.scanned_at_ms ?? 0) ? cached : prev,
        );
      }
      setVoiceStatus(vs);
      setLiveStatus(lv);
      setControlStatus(cp);
      setTasks(tk.slice().reverse());
      setHistory(rh);
      setAppNotes(an);
      setCapabilities(isPlatformCapabilities(caps) ? caps : null);
      if (prefsSeq === prefsSeqRef.current) {
        setAssistantPrefs(ap);
        soundCuesRef.current = ap.sound_cues_enabled;
      }
      // Do not clobber open unsaved config forms on background status refreshes.
      if (!liveOpenRef.current) {
        setLiveKind(lv.kind);
        setLiveModel(lv.model);
      }
      if (!voiceOpenRef.current) {
        if (vs.stt_model) setSttModel(vs.stt_model);
        if (vs.stt_base_url) setSttBaseUrl(vs.stt_base_url);
      }
      setAttached(true);
      if (firstConnectionRef.current) {
        firstConnectionRef.current = false;
        if (
          hub.providers.length === 0 ||
          (s.platform === 'macos' && (!p.accessibility || !p.screen_recording))
        ) {
          setExpanded(true);
        }
      }
    } catch {
      setAttached(false);
    }
  }, []);

  const refreshCore = useCallback(async () => {
    if (!isTauriHost()) return;
    try {
      const statusSeq = ++statusSeqRef.current;
      const [s, vs, lv, tk] = await Promise.all([
        invoke<RuntimeStatus>('get_runtime_status'),
        invoke<VoiceStatus>('get_voice_status'),
        invoke<LiveUiStatus>('get_live_status'),
        invoke<TaskSummary[]>('get_session_tasks'),
      ]);
      if (statusSeq === statusSeqRef.current) {
        statusRef.current = s;
        setStatus(s);
      }
      setVoiceStatus(vs);
      setLiveStatus(lv);
      setTasks(tk.slice().reverse());
      setAttached(true);
    } catch {
      setAttached(false);
    }
  }, []);

  const refreshMicrophone = useCallback(async () => {
    if (!isTauriHost()) return;
    try {
      const [voice, live] = await Promise.all([
        invoke<VoiceStatus>('get_voice_status'),
        invoke<LiveUiStatus>('get_live_status'),
      ]);
      setVoiceStatus(voice);
      setLiveStatus(live);
    } catch {
      // Never report a microphone as off because a status query failed.
    }
  }, []);

  const resetUiTalkState = useCallback(() => {
    talkGestureRef.current += 1;
    talkTokenRef.current = null;
    talkHeldRef.current = false;
    talkLatchedRef.current = false;
    talkDownAtRef.current = null;
    talkStopRequestedRef.current = false;
    talkCancelDiscardRef.current = false;
    talkStoppingRef.current = false;
    setVoicePartial('');
    setMicSilentWarning(false);
    setUiVoiceActive(false);
    setVoiceTranscribing(false);
    setVoiceStatus((prev) => (prev ? { ...prev, listening: false } : prev));
  }, []);

  useEffect(() => {
    if (!isTauriHost()) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void listen<string>('voice://ui-cancelled', ({ payload }) => {
      if (disposed || !/^\d{1,20}$/.test(payload)) return;
      const through = BigInt(payload);
      const isNewCancel = through > talkCancelledThroughRef.current;
      if (isNewCancel) talkCancelledThroughRef.current = through;
      const token = talkTokenRef.current;
      if (token && (BigInt(token) >> 2n) <= through) {
        if (voiceCallPhaseRef.current !== 'off') {
          voiceCallSeqRef.current += 1;
          clearVoiceCallTimer();
          resetVoiceCallLiveFlags();
          setVoiceCallMicMuted(false);
          setVoiceCallPhase('off');
          voiceCallErrorsRef.current = 0;
          void invoke('voice_stop_speaking').catch(() => undefined);
          void invoke('voice_set_tts_muted', { muted: false }).catch(() => undefined);
        }
        resetUiTalkState();
        setVisualState((previous) => (previous === 'listening' ? 'idle' : previous));
      } else if (isNewCancel && !token) {
        if (voiceCallPhaseRef.current !== 'off') {
          voiceCallSeqRef.current += 1;
          clearVoiceCallTimer();
          resetVoiceCallLiveFlags();
          setVoiceCallMicMuted(false);
          setVoiceCallPhase('off');
          voiceCallErrorsRef.current = 0;
          void invoke('voice_stop_speaking').catch(() => undefined);
          void invoke('voice_set_tts_muted', { muted: false }).catch(() => undefined);
        }
        if (talkStoppingRef.current) {
          resetUiTalkState();
          setVisualState((previous) => (previous === 'listening' ? 'idle' : previous));
        } else if (!talkHeldRef.current) {
          setVoicePartial('');
          setMicSilentWarning(false);
          setUiVoiceActive(false);
          setVoiceTranscribing(false);
          setVoiceStatus((prev) => (prev ? { ...prev, listening: false } : prev));
          setVisualState((previous) => (previous === 'listening' ? 'idle' : previous));
        }
      }
      void refreshMicrophone();
    }).then((stop) => { if (disposed) stop(); else unlisten = stop; });
    return () => { disposed = true; unlisten?.(); };
  }, [refreshMicrophone, resetUiTalkState, clearVoiceCallTimer, setVoiceCallPhase, setVoiceCallMicMuted]);

  useEffect(() => clearVoiceCallTimer, [clearVoiceCallTimer]);

  useEffect(() => {
    if (status?.killed && voiceCallPhaseRef.current !== 'off') {
      voiceCallExitRef.current();
    }
  }, [status?.killed]);

  useEffect(() => {
    if (!attached || !(voiceStatus?.listening || liveStatus?.mic_streaming || visualState === 'listening')) return;
    // Covers external hotkey cancellation / emergency stop, independent of local pointer state.
    const timer = window.setInterval(() => void refreshMicrophone(), 400);
    return () => window.clearInterval(timer);
  }, [attached, voiceStatus?.listening, liveStatus?.mic_streaming, visualState, refreshMicrophone]);

  useEffect(() => {
    if (!isTauriHost()) return;
    let cancelled = false;
    let unlistenTr: (() => void) | undefined;
    let unlistenPartial: (() => void) | undefined;
    let unlistenErr: (() => void) | undefined;
    void listen<TranscriptResult>('voice://transcript', (ev) => {
      if (cancelled) return;
      setVoicePartial('');
      const tr = ev.payload;
      if (!tr.cancelled && !tr.silence && !tr.stopped && tr.transcript.trim()) {
        setPrompt(tr.transcript);
        void handleRunRef.current(tr.transcript);
      }
    }).then((fn) => {
      if (cancelled) fn();
      else unlistenTr = fn;
    });
    void listen<{ source?: string; token?: string; text?: string } | string>(
      'voice://partial',
      (ev) => {
        if (cancelled) return;
        if (typeof ev.payload === 'string') {
          setVoicePartial(ev.payload);
          return;
        }
        const { source, token, text } = ev.payload ?? {};
        if (source === 'clear' || !text) {
          setVoicePartial('');
          return;
        }
        if (source === 'ui') {
          if (token && token === talkTokenRef.current) setVoicePartial(text);
          return;
        }
        if (source === 'hotkey' && !talkTokenRef.current) {
          setVoicePartial(text);
        }
      },
    ).then((fn) => {
      if (cancelled) fn();
      else unlistenPartial = fn;
    });
    void listen<string>('voice://error', (ev) => {
      if (cancelled) return;
      setVoicePartial('');
      showError(ev.payload);
      setSessionScrollSignal((n) => n + 1);
    }).then((fn) => {
      if (cancelled) fn();
      else unlistenErr = fn;
    });
    return () => {
      cancelled = true;
      unlistenTr?.();
      unlistenPartial?.();
      unlistenErr?.();
    };
  }, []);

  const handleCheckUpdate = useCallback(async (silent = false) => {
    if (!isTauriHost() || updateBusyRef.current) return;
    updateBusyRef.current = true;
    if (!silent) {
      setUpdateChecking(true);
      setUpdateError(null);
    }
    try {
      const res = await invoke<DesktopUpdateInfo>('check_desktop_update');
      setUpdateInfo(res);
      if (!silent) setUpdateError(null);
    } catch (err) {
      if (!silent) setUpdateError(String(err));
    } finally {
      updateBusyRef.current = false;
      if (!silent) setUpdateChecking(false);
    }
  }, []);

  const handleInstallUpdate = useCallback(async () => {
    if (!isTauriHost() || updateBusyRef.current) return;
    updateBusyRef.current = true;
    setUpdateInstalling(true);
    setUpdateError(null);
    setUpdateProgress({
      stage: 'downloading',
      downloaded_bytes: 0,
      total_bytes: null,
      percent: 0,
    });
    try {
      const res = await invoke<DesktopUpdateInstallResult>('install_desktop_update');
      if (!res.installed) {
        setUpdateInstalling(false);
        setUpdateProgress(null);
        setUpdateInfo((prev) =>
          prev ? { ...prev, update_available: false, latest_version: null } : prev,
        );
      }
    } catch (err) {
      setUpdateInstalling(false);
      setUpdateProgress(null);
      setUpdateError(String(err));
    } finally {
      updateBusyRef.current = false;
    }
  }, []);

  useEffect(() => {
    if (!isTauriHost()) return;
    let cancelled = false;
    let unlistenProgress: (() => void) | undefined;
    let unlistenReq: (() => void) | undefined;
    void listen<DesktopUpdateProgress>('updater://progress', (ev) => {
      if (!cancelled) setUpdateProgress(ev.payload);
    }).then((fn) => {
      if (cancelled) fn();
      else unlistenProgress = fn;
    });
    void listen<boolean>('updater://check-requested', () => {
      if (cancelled) return;
      setExpanded(true);
      setDeckTab('settings');
      void handleCheckUpdate(false);
    }).then((fn) => {
      if (cancelled) fn();
      else unlistenReq = fn;
    });
    return () => {
      cancelled = true;
      unlistenProgress?.();
      unlistenReq?.();
    };
  }, [handleCheckUpdate]);

  useEffect(() => {
    if (!attached || !isTauriHost() || updateAutoCheckedRef.current) return;
    const timer = window.setTimeout(() => {
      updateAutoCheckedRef.current = true;
      void handleCheckUpdate(true);
    }, 6_000);
    return () => window.clearTimeout(timer);
  }, [attached, handleCheckUpdate]);

  useEffect(() => {
    if (!isTauriHost()) return;
    let cancelled = false;
    let unlistenState: (() => void) | undefined;
    let unlistenActivity: (() => void) | undefined;
    let unlistenTx: (() => void) | undefined;
    let unlistenInkMode: (() => void) | undefined;
    let unlistenInkCommitted: (() => void) | undefined;
    void listen<LiveUiStatus>('live://state', (ev) => {
      if (cancelled) return;
      liveConnectedRef.current = Boolean(ev.payload.connected);
      liveLastErrorRef.current = ev.payload.last_error ?? null;
      setLiveStatus(ev.payload);
      if (
        voiceCallViaLiveRef.current &&
        !ev.payload.connected &&
        !liveReconnectingRef.current &&
        voiceCallPhaseRef.current !== 'off'
      ) {
        if (ev.payload.last_error) {
          showError(ev.payload.last_error);
        }
        voiceCallViaLiveRef.current = false;
        setVoiceCallViaLive(false);
        liveReconnectingRef.current = false;
        setLiveReconnecting(false);
        voiceCallExitRef.current();
      }
    }).then((fn) => {
      if (cancelled) fn();
      else unlistenState = fn;
    });
    void listen<string>('live://activity', (ev) => {
      if (cancelled || !voiceCallViaLiveRef.current) return;
      const act = ev.payload;
      if (act === 'reconnecting') {
        liveReconnectingRef.current = true;
        setLiveReconnecting(true);
        setVoiceCallPhase('thinking');
      } else if (act === 'idle') {
        liveReconnectingRef.current = false;
        setLiveReconnecting(false);
        // Only exit here if live://state already reported disconnected; otherwise keep
        // voiceCallViaLiveRef true so the immediately following live://state(last_error)
        // displays the error and exits cleanly.
        if (!liveConnectedRef.current && voiceCallPhaseRef.current !== 'off') {
          if (liveLastErrorRef.current) {
            showError(liveLastErrorRef.current);
          }
          voiceCallViaLiveRef.current = false;
          setVoiceCallViaLive(false);
          voiceCallExitRef.current();
        }
      } else {
        liveReconnectingRef.current = false;
        setLiveReconnecting(false);
        if (act === 'speaking') {
          setVoiceCallPhase('speaking');
        } else if (act === 'thinking') {
          setVoiceCallPhase('thinking');
        } else if (act === 'listening') {
          setVoiceCallPhase(voiceCallMicMutedRef.current ? 'paused' : 'listening');
        }
      }
    }).then((fn) => {
      if (cancelled) fn();
      else unlistenActivity = fn;
    });
    void listen<{ active?: boolean }>('overlay://ink-mode', (ev) => {
      if (cancelled) return;
      const active = Boolean(ev.payload?.active);
      inkModeActiveRef.current = active;
      setInkModeActive(active);
    }).then((fn) => {
      if (cancelled) fn();
      else unlistenInkMode = fn;
    });
    void listen<{ count?: number }>('overlay://ink-committed', (ev) => {
      if (cancelled) return;
      const count = typeof ev.payload?.count === 'number' ? Math.max(0, ev.payload.count) : 0;
      setInkCount(count);
      if (count > 0) {
        requestHudInputFocus(false);
      }
    }).then((fn) => {
      if (cancelled) fn();
      else unlistenInkCommitted = fn;
    });
    void listen<LiveTranscriptEvent>('live://transcript', (ev) => {
      if (cancelled) return;
      setLiveTranscripts((prev) => [...prev.slice(-11), ev.payload]);
      // Only show user speech transcripts in the floating ResultCard; agent deltas stream to
      // the overlay subtitle platter, and never overwrite active results or paused cards.
      if (
        ev.payload.role === 'user' &&
        !expandedRef.current &&
        !statusRef.current?.pending_approval &&
        !statusRef.current?.user_interrupted &&
        !dockActiveRef.current &&
        !runningRef.current &&
        !statusRef.current?.agent_busy &&
        !resultPausedRef.current &&
        ev.payload.text.trim()
      ) {
        setDialogResult((prev) => {
          if (prev !== null && prev.kind !== 'transcript') return prev;
          return buildTranscriptDialogResult(ev.payload);
        });
      }
    }).then((fn) => {
      if (cancelled) fn();
      else unlistenTx = fn;
    });
    return () => {
      cancelled = true;
      unlistenState?.();
      unlistenActivity?.();
      unlistenTx?.();
      unlistenInkMode?.();
      unlistenInkCommitted?.();
    };
  }, [requestHudInputFocus, setVoiceCallPhase, setVoiceCallMicMuted]);

  useEffect(() => {
    void refresh();
    if (!isTauriHost()) return;
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    let unlistenMode: (() => void) | undefined;
    let unlistenTakeover: (() => void) | undefined;
    let unlistenProgress: (() => void) | undefined;
    let unlistenBlur: (() => void) | undefined;
    let prevHasConfirm = false;
    void listen<{ state: BuddyVisualState; has_confirm: boolean; mic_level?: number }>(
      'overlay://hud-state',
      (ev) => {
        if (cancelled) return;
        const next = ev.payload.state;
        const nextLvl = ev.payload.mic_level;
        if (next === 'listening' && typeof nextLvl === 'number' && Number.isFinite(nextLvl)) {
          setMicLevel(nextLvl);
        } else if (next !== 'listening') {
          setMicLevel(0);
        }
        const prev = prevVisualStateRef.current;
        const hasConfirm = Boolean(ev.payload.has_confirm);
        const confirmCleared = prevHasConfirm && !hasConfirm;
        prevHasConfirm = hasConfirm;
        prevVisualStateRef.current = next;
        setVisualState(next);
        if (
          confirmCleared ||
          (next === 'working' && prev !== 'working') ||
          (next === 'listening' && prev !== 'listening') ||
          ((prev === 'working' || prev === 'listening') &&
            (next === 'done' || next === 'error' || next === 'idle')) ||
          (next === 'waiting-for-user' && prev !== 'waiting-for-user') ||
          (next === 'error' && prev !== 'error')
        ) {
          const terminalOrConfirm =
            confirmCleared ||
            ((prev === 'working' || prev === 'listening') &&
              (next === 'done' || next === 'error' || next === 'idle')) ||
            next === 'error';
          if (expandedRef.current && terminalOrConfirm) {
            void refresh();
          } else {
            void refreshCore();
          }
        }
      },
    ).then((fn) => {
      if (cancelled) fn();
      else unlisten = fn;
    });
    void listen<boolean>('session://mode-changed', () => {
      if (!cancelled) {
        void refreshCore();
      }
    }).then((fn) => {
      if (cancelled) fn();
      else unlistenMode = fn;
    });
    void listen<boolean>('session://takeover', () => {
      if (!cancelled) {
        setLiveProgress(null);
        if (expandedRef.current) {
          void refresh();
        } else {
          void refreshCore();
        }
      }
    }).then((fn) => {
      if (cancelled) fn();
      else unlistenTakeover = fn;
    });
    void listen<LiveProgress>('session://progress', (ev) => {
      if (cancelled) return;
      if (ev.payload.phase === 'done') {
        setLiveProgress(null);
      } else {
        setLiveProgress(ev.payload);
        if (ev.payload.phase === 'confirm') {
          void refreshCore();
        }
      }
    }).then((fn) => {
      if (cancelled) fn();
      else unlistenProgress = fn;
    });
    void listen<boolean>('hud://blurred', () => {
      if (cancelled) return;
      const recentlyRequestedFocus = Date.now() - lastInputFocusReqAtRef.current < 250;
      const activeEl = document.activeElement;
      const composingOrInput =
        activeEl?.id === 'matedive-intent' && recentlyRequestedFocus;
      if (
        !expandedRef.current &&
        !dockActiveRef.current &&
        !hasBlockingAlertRef.current &&
        !composingOrInput
      ) {
        void requestHudFocus(false, false);
      }
      if (
        !expandedRef.current ||
        providerOpenRef.current ||
        voiceOpenRef.current ||
        liveOpenRef.current ||
        runningRef.current ||
        runBusyRef.current ||
        statusRef.current?.agent_busy ||
        statusRef.current?.killed ||
        talkHeldRef.current ||
        talkStoppingRef.current ||
        voiceListeningRef.current ||
        voiceTranscribingRef.current ||
        voiceCallPhaseRef.current !== 'off' ||
        dockActiveRef.current ||
        statusRef.current?.pending_approval ||
        statusRef.current?.user_interrupted
      ) {
        return;
      }
      const active = document.activeElement;
      if (
        active &&
        (active.tagName === 'SELECT' ||
          active.tagName === 'TEXTAREA' ||
          (active.tagName === 'INPUT' && active.id !== 'matedive-intent'))
      ) {
        return;
      }
      setExpanded(false);
      if (!recentlyRequestedFocus) {
        void requestHudFocus(false, false);
      }
    }).then((fn) => {
      if (cancelled) fn();
      else unlistenBlur = fn;
    });
    return () => {
      cancelled = true;
      unlisten?.();
      unlistenMode?.();
      unlistenTakeover?.();
      unlistenProgress?.();
      unlistenBlur?.();
    };
  }, [refresh, refreshCore, requestHudFocus]);

  const handleSaveLiveConfig = async () => {
    if (!isTauriHost() || saveLiveBusyRef.current) return;
    saveLiveBusyRef.current = true;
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
      liveOpenRef.current = false;
      setLiveOpen(false);
    } catch (err) {
      setLiveApiKey('');
      showError(err);
    } finally {
      saveLiveBusyRef.current = false;
    }
  };

  const handleToggleLive = async () => {
    if (!isTauriHost() || liveBusyRef.current) return;
    liveBusyRef.current = true;
    try {
      if (liveStatus?.connected) {
        setLiveStatus(await invoke<LiveUiStatus>('live_stop'));
      } else {
        setLiveTranscripts([]);
        setLiveStatus(
          await invoke<LiveUiStatus>('live_start', {
            speakAudio: liveSpeakAudio,
            sendScreen: liveSendScreen,
          }),
        );
      }
    } catch (err) {
      showError(err);
    } finally {
      liveBusyRef.current = false;
    }
  };

  const handleLiveInterrupt = async () => {
    if (!isTauriHost()) return;
    try {
      await invoke('live_interrupt');
    } catch (err) {
      showError(err);
    }
  };

  const handleToggleMcp = async () => {
    if (!isTauriHost() || mcpBusyRef.current) return;
    mcpBusyRef.current = true;
    try {
      if (controlStatus?.mcp_running) {
        setControlStatus(await invoke<ControlPlaneStatus>('stop_mcp_server'));
        setMcpOnceToken(null);
      } else {
        setMcpOnceToken(await invoke<McpStartInfo>('start_mcp_server', { port: null }));
        await refresh();
      }
    } catch (err) {
      showError(err);
    } finally {
      mcpBusyRef.current = false;
    }
  };

  const handleToggleGov = async () => {
    if (!isTauriHost() || govBusyRef.current) return;
    govBusyRef.current = true;
    try {
      if (controlStatus?.gov_running) {
        setControlStatus(await invoke<ControlPlaneStatus>('stop_governance_server'));
        setGovOnceToken(null);
      } else {
        setGovOnceToken(await invoke<GovStartInfo>('start_governance_server', { port: null }));
        await refresh();
      }
    } catch (err) {
      showError(err);
    } finally {
      govBusyRef.current = false;
    }
  };

  const handleMode = async (mode: string) => {
    if (!isTauriHost()) return;
    try {
      await invoke('set_mode', { mode });
      await refresh();
    } catch (err) {
      showError(err);
    }
  };

  const handleKeepLocal = async (enabled: boolean) => {
    if (!isTauriHost()) return;
    try {
      await invoke('set_keep_local', { enabled });
      await refresh();
    } catch (err) {
      showError(err);
    }
  };

  const handleReplyApproval = async (confirmId: string, approved: boolean) => {
    if (!isTauriHost() || replyingApprovalRef.current) return;
    replyingApprovalRef.current = true;
    setReplyingApproval(true);
    // Clear the banner synchronously on frame 0 so the HUD feels instant; refresh() restores
    // backend truth if the IPC call fails.
    statusSeqRef.current += 1;
    setStatus((prev) => {
      if (!prev) return prev;
      const next = { ...prev, pending_approval: null };
      statusRef.current = next;
      return next;
    });
    try {
      await invoke<string>('reply_pending_approval', { confirmId, approved });
      await refresh();
    } catch (err) {
      showError(err);
      await refresh();
    } finally {
      replyingApprovalRef.current = false;
      setReplyingApproval(false);
    }
  };

  const fetchFreshStatus = useCallback(async (): Promise<RuntimeStatus | null> => {
    const seq = ++statusSeqRef.current;
    try {
      const fresh = await invoke<RuntimeStatus>('get_runtime_status');
      if (seq === statusSeqRef.current) {
        statusRef.current = fresh;
        setStatus(fresh);
      }
      return fresh;
    } catch {
      return null;
    }
  }, []);

  const dismissResult = useCallback(() => {
    const focusInside = Boolean(floatingResultRef.current?.contains(document.activeElement));
    setResultPaused(false);
    setDialogResult(null);
    if (focusInside) {
      requestHudInputFocus(false);
    }
  }, [requestHudInputFocus]);

  const showInfo = useCallback((text: string, kind: DialogResultKind = 'instant') => {
    setResultPaused(false);
    setDialogResult(buildInfoDialogResult(text, kind));
  }, []);

  const showError = useCallback((raw: unknown, sourcePrompt: string | null = null) => {
    setResultPaused(false);
    setDialogResult(
      buildErrorDialogResult(raw, {
        prompt: sourcePrompt,
        platform: statusRef.current?.platform,
        t: tRef.current,
      }),
    );
  }, []);

  const handleRun = async (
    textToRun: string,
    preserveDraftOnSteer = false,
    opts?: { suppressTts?: boolean },
  ): Promise<{
    status: string;
    replyText: string | null;
    fallbackText: string | null;
    spokeDuringRun: boolean;
    interrupted: boolean;
    killed: boolean;
  } | null> => {
    const trimmed = textToRun.trim();
    if (!trimmed) return null;
    if (!isTauriHost()) {
      setExpanded(true);
      setDeckTab('session');
      setSessionScrollSignal((n) => n + 1);
      showInfo(t('status.browserPreview'));
      return null;
    }
    if (shouldRouteToSteer(Boolean(statusRef.current?.agent_busy), runBusyRef.current)) {
      let steered = false;
      const retryDelaysMs = [80, 140];
      for (let attempt = 0; attempt < 3; attempt += 1) {
        try {
          const count = await invoke<number>('steer_agent_task', { text: trimmed });
          if (!preserveDraftOnSteer) setPrompt('');
          showInfo(t('hud.steered', { count }), 'instant');
          steered = true;
          break;
        } catch (err) {
          const msg = String(err);
          const noActiveRun = /no active agent run|not busy|inactive/i.test(msg);
          if (noActiveRun && runBusyRef.current && attempt < retryDelaysMs.length) {
            await new Promise((resolve) => window.setTimeout(resolve, retryDelaysMs[attempt]));
            continue;
          }
          if (noActiveRun && !runBusyRef.current) {
            break;
          }
          showError(err, trimmed);
          await refresh();
          return {
            status: 'Error',
            replyText: null,
            fallbackText: null,
            spokeDuringRun: false,
            interrupted: Boolean(statusRef.current?.user_interrupted),
            killed: Boolean(statusRef.current?.killed),
          };
        }
      }
      if (steered) {
        return {
          status: 'Steered',
          replyText: null,
          fallbackText: null,
          spokeDuringRun: false,
          interrupted: Boolean(statusRef.current?.user_interrupted),
          killed: Boolean(statusRef.current?.killed),
        };
      }
    }
    if (runBusyRef.current) return null;
    runBusyRef.current = true;
    const isDriveMode = statusRef.current?.mode === 'drive';
    if (isDriveMode) {
      if (document.activeElement instanceof HTMLElement) {
        document.activeElement.blur();
      }
      setExpanded(false);
      void requestHudFocus(false, false);
    }
    setRunning(true);
    if (!preserveDraftOnSteer) setPrompt('');
    setVisualState('working');
    setLiveProgress({ turn: 0, phase: 'observing', summary: '' });
    if (submitPulseTimerRef.current !== null) {
      window.clearTimeout(submitPulseTimerRef.current);
    }
    setSubmitPulse(true);
    submitPulseTimerRef.current = window.setTimeout(() => {
      submitPulseTimerRef.current = null;
      setSubmitPulse(false);
    }, 460);
    setResultPaused(false);
    setDialogResult(null);
    if (expandedRef.current) {
      setSessionScrollSignal((n) => n + 1);
    }
    try {
      const runPromise = invoke<AgentRunResult>('run_agent_prompt', {
        text: trimmed,
        suppressTts: Boolean(opts?.suppressTts),
      });
      // Sync live `agent_busy` promptly so subsequent submits/voice steer mid-flight.
      void refresh();
      const res = await runPromise;
      const isStopped = res.status === 'Stopped';
      const nextResult = buildRunDialogResult(res, {
        prompt: trimmed,
        currentMode: statusRef.current?.mode,
        platform: statusRef.current?.platform,
        t,
      });
      const isFailure =
        res.status === 'Denied' || res.status === 'Stuck' || nextResult.tone === 'error';
      let outcomeInterrupted = Boolean(statusRef.current?.user_interrupted);
      let outcomeKilled = Boolean(statusRef.current?.killed);
      if (isStopped) {
        const freshStatus = await fetchFreshStatus();
        outcomeInterrupted = Boolean(
          freshStatus ? freshStatus.user_interrupted : statusRef.current?.user_interrupted,
        );
        outcomeKilled = Boolean(freshStatus ? freshStatus.killed : statusRef.current?.killed);
        const takeoverActive = Boolean(outcomeInterrupted || outcomeKilled);
        if (takeoverActive) {
          dismissResult();
        } else {
          setResultPaused(false);
          setDialogResult(nextResult);
        }
        setVisualState(outcomeKilled || nextResult.tone === 'error' ? 'error' : 'idle');
        setSessionScrollSignal((n) => n + 1);
        void refresh();
      } else {
        if (res.status === 'NeedsConfirm') {
          const freshStatus = await fetchFreshStatus();
          outcomeInterrupted = Boolean(
            freshStatus ? freshStatus.user_interrupted : statusRef.current?.user_interrupted,
          );
          outcomeKilled = Boolean(freshStatus ? freshStatus.killed : statusRef.current?.killed);
          if (!expandedRef.current && freshStatus?.pending_approval) {
            dismissResult();
          } else {
            setResultPaused(false);
            setDialogResult(nextResult);
          }
        } else {
          setResultPaused(false);
          setDialogResult(nextResult);
        }
        if (isFailure) {
          setVisualState('error');
        } else if (res.status === 'NeedsConfirm') {
          setVisualState('waiting-for-user');
        } else {
          setVisualState('done');
          if (res.status === 'Completed') {
            playSoundCue('task-done', soundCuesRef.current);
          }
        }
        setSessionScrollSignal((n) => n + 1);
        await refresh();
      }
      return {
        status: res.status,
        replyText: res.reply_text ?? null,
        fallbackText: nextResult.text || null,
        spokeDuringRun: Boolean(res.spoke_during_run),
        interrupted: outcomeInterrupted,
        killed: outcomeKilled,
      };
    } catch (err) {
      const msg = String(err);
      showError(msg, trimmed);
      if (!msg.includes('already active')) {
        setVisualState('error');
      }
      setSessionScrollSignal((n) => n + 1);
      await refresh();
      return {
        status: 'Error',
        replyText: null,
        fallbackText: null,
        spokeDuringRun: false,
        interrupted: Boolean(statusRef.current?.user_interrupted),
        killed: Boolean(statusRef.current?.killed),
      };
    } finally {
      runBusyRef.current = false;
      setRunning(false);
      setLiveProgress(null);
    }
  };

  useEffect(() => {
    handleRunRef.current = async (text) => {
      await handleRun(text);
    };
  });

  const applyRoutesResult = (res: ApplyRoutesResult) => {
    setHubState(res.hub);
    if (res.hub.last_discovery && (res.hub.last_discovery.scanned_at_ms ?? 0) > 0) {
      const cached = res.hub.last_discovery;
      setDiscovery((prev) =>
        !prev || (cached.scanned_at_ms ?? 0) >= (prev.scanned_at_ms ?? 0) ? cached : prev,
      );
    }
    setProviderStatus(res.provider);
    setVoiceStatus(res.voice);
    setLiveStatus(res.live);
  };

  const handleScanModels = useCallback(async (force = false) => {
    if (!isTauriHost() || scanBusyRef.current) return;
    scanBusyRef.current = true;
    setScanningModels(true);
    try {
      const report = await invoke<DiscoveryReport>('discover_local_models', { force });
      const stamped = (report.scanned_at_ms ?? 0) > 0;
      if (force || stamped) {
        setDiscovery(report);
        setHubState((prev) => (prev ? { ...prev, last_discovery: report } : prev));
      }
      if (stamped) {
        autoScanAttemptedAtRef.current = null;
      } else {
        autoScanAttemptedAtRef.current = Date.now();
      }
    } catch {
      // Non-fatal: back off automatic retries until the next interval window.
      autoScanAttemptedAtRef.current = Date.now();
    } finally {
      scanBusyRef.current = false;
      setScanningModels(false);
    }
  }, []);

  const handleSetScanInterval = useCallback(async (intervalMins: number) => {
    if (!isTauriHost()) return;
    const next = await invoke<ModelHubState>('set_model_scan_interval', { intervalMins });
    autoScanAttemptedAtRef.current = null;
    setHubState((prev) => {
      const prevDisc = prev?.last_discovery;
      const nextDisc = next.last_discovery;
      const bestDisc =
        prevDisc && (!nextDisc || (prevDisc.scanned_at_ms ?? 0) > (nextDisc.scanned_at_ms ?? 0))
          ? prevDisc
          : nextDisc;
      return { ...next, last_discovery: bestDisc };
    });
  }, []);

  const scanIntervalMins = hubState?.scan_interval_mins ?? 60;
  const lastDiscoveryScannedAtMs =
    discovery?.scanned_at_ms ?? hubState?.last_discovery?.scanned_at_ms ?? null;
  const hasHubState = hubState !== null;

  useEffect(() => {
    if (!attached || !isTauriHost() || !hasHubState) return;
    if (!Number.isFinite(scanIntervalMins) || scanIntervalMins <= 0) return;

    const effectiveScannedAt = Math.max(
      lastDiscoveryScannedAtMs ?? 0,
      autoScanAttemptedAtRef.current ?? 0,
    );
    const referenceMs = effectiveScannedAt > 0 ? effectiveScannedAt : null;

    if (shouldAutoScanModels(referenceMs, scanIntervalMins)) {
      void handleScanModels(false);
      return;
    }

    const delay = nextAutoScanDelayMs(referenceMs, scanIntervalMins);
    if (delay === null) return;
    const timer = window.setTimeout(() => {
      void handleScanModels(false);
    }, delay);
    return () => window.clearTimeout(timer);
  }, [attached, hasHubState, scanIntervalMins, lastDiscoveryScannedAtMs, handleScanModels]);

  const handleUpsertProfile = async (
    input: UpsertProviderInput,
    activateAsBrain: boolean,
  ): Promise<string | null> => {
    if (!isTauriHost()) return null;
    const saved = await invoke<ApplyRoutesResult>('upsert_provider_profile', { input });
    applyRoutesResult(saved);
    if (activateAsBrain && !input.auto_wire_roles) {
      try {
        const nextRoutes: ModelRoutes = {
          ...saved.hub.routes,
          brain: { type: 'profile', provider_id: input.id, model: input.default_model },
        };
        const routed = await invoke<ApplyRoutesResult>('set_model_routes', { routes: nextRoutes });
        applyRoutesResult(routed);
      } catch (err) {
        return String(err);
      }
    }
    return null;
  };

  const handleProbeLiveRoute = async (
    providerId: string,
    model: string | null,
  ): Promise<LiveProbeResult> => {
    return invoke<LiveProbeResult>('probe_live_route', { providerId, model });
  };

  const handleSetBudgetLimit = async (limitMicroUsd: number | null): Promise<BudgetStatus> => {
    const budget = await invoke<BudgetStatus>('set_budget_limit', { limitMicroUsd });
    setHubState((prev) => (prev ? { ...prev, budget } : prev));
    return budget;
  };

  const handleResetSpend = async (): Promise<BudgetStatus> => {
    const budget = await invoke<BudgetStatus>('reset_session_spend');
    setHubState((prev) => (prev ? { ...prev, budget } : prev));
    return budget;
  };

  const handleExportConfig = async (): Promise<string> => {
    return invoke<string>('export_model_hub_config');
  };

  const handleImportConfig = async (json: string): Promise<void> => {
    const res = await invoke<ApplyRoutesResult>('import_model_hub_config', { json });
    applyRoutesResult(res);
  };

  const handleDeleteProfile = async (providerId: string) => {
    if (!isTauriHost()) return;
    const res = await invoke<ApplyRoutesResult>('delete_provider_profile', { providerId });
    applyRoutesResult(res);
  };

  const handleSetRoutes = async (routes: ModelRoutes) => {
    if (!isTauriHost()) return;
    const res = await invoke<ApplyRoutesResult>('set_model_routes', { routes });
    applyRoutesResult(res);
  };

  const handleProbeProfile = async (input: ProbeProfileInput): Promise<ProbeResult> => {
    return invoke<ProbeResult>('probe_provider_profile', { input });
  };

  const handleQuickSwitchBrain = async (providerId: string) => {
    if (!isTauriHost() || !hubState) return;
    const prof = hubState.providers.find((p) => p.id === providerId);
    if (!prof) return;
    const nextRoutes: ModelRoutes = {
      ...hubState.routes,
      brain: { type: 'profile', provider_id: providerId, model: prof.default_model },
    };
    const res = await invoke<ApplyRoutesResult>('set_model_routes', { routes: nextRoutes });
    applyRoutesResult(res);
  };

  const stopAndDiscard = async (gesture: number, token: string) => {
    talkHeldRef.current = false;
    talkLatchedRef.current = false;
    talkDownAtRef.current = null;
    talkStopRequestedRef.current = false;
    talkCancelDiscardRef.current = false;
    talkStoppingRef.current = true;
    setVoicePartial('');
    setMicSilentWarning(false);
    setUiVoiceActive(false);
    setVoiceTranscribing(false);
    setVoiceStatus((prev) => (prev ? { ...prev, listening: false } : prev));
    setVisualState((previous) =>
      restoreVisualStateAfterVoice(
        previous,
        shouldRouteToSteer(Boolean(statusRef.current?.agent_busy), runBusyRef.current),
      ),
    );
    try {
      await invoke('voice_cancel_listening', { token }).catch(() => undefined);
    } finally {
      if (gesture === talkGestureRef.current) {
        talkStoppingRef.current = false;
        talkTokenRef.current = null;
      }
      void refreshMicrophone();
    }
  };

  const stopAndTranscribe = async (gesture: number, token: string) => {
    const inVoiceCall = voiceCallPhaseRef.current !== 'off';
    const callSeq = voiceCallSeqRef.current;
    clearVoiceCallTimer();
    talkHeldRef.current = false;
    talkLatchedRef.current = false;
    talkDownAtRef.current = null;
    talkStopRequestedRef.current = false;
    talkCancelDiscardRef.current = false;
    talkStoppingRef.current = true;
    setVoicePartial('');
    setMicSilentWarning(false);
    setUiVoiceActive(false);
    setVoiceTranscribing(true);
    if (inVoiceCall && callSeq === voiceCallSeqRef.current) {
      setVoiceCallPhase('transcribing');
    }
    setVoiceStatus((prev) => (prev ? { ...prev, listening: false } : prev));
    playSoundCue('listen-end', soundCuesRef.current);
    try {
      const res = await invoke<TranscriptResult>('voice_stop_and_transcribe', { token });
      if (
        gesture !== talkGestureRef.current ||
        (BigInt(token) >> 2n) <= talkCancelledThroughRef.current ||
        res.cancelled
      ) {
        if (inVoiceCall && callSeq === voiceCallSeqRef.current && res.cancelled) {
          exitVoiceCall();
        }
        return;
      }
      // Clear transcription & talk lock BEFORE awaiting refresh()/handleRun() so live
      // progress, steer input, and voice steering are immediately available during the run.
      talkStoppingRef.current = false;
      talkTokenRef.current = null;
      setVoiceTranscribing(false);
      if (res.stopped) {
        if (inVoiceCall && callSeq === voiceCallSeqRef.current) {
          exitVoiceCall();
        }
        showInfo(t('voice.stopped'));
        setVisualState('error');
        await refresh();
      } else if (res.silence || !res.transcript.trim()) {
        if (inVoiceCall && callSeq === voiceCallSeqRef.current) {
          setVisualState((previous) =>
            restoreVisualStateAfterVoice(
              previous,
              shouldRouteToSteer(Boolean(statusRef.current?.agent_busy), runBusyRef.current),
            ),
          );
          voiceCallReArmTimerRef.current = window.setTimeout(() => {
            voiceCallReArmTimerRef.current = null;
            void startVoiceCallTurn(callSeq);
          }, VOICE_CALL_REARM_SILENCE_MS);
        } else {
          showInfo(t('voice.silence'));
          setVisualState((previous) =>
            restoreVisualStateAfterVoice(
              previous,
              shouldRouteToSteer(Boolean(statusRef.current?.agent_busy), runBusyRef.current),
            ),
          );
        }
      } else {
        const steeringNow = shouldRouteToSteer(
          Boolean(statusRef.current?.agent_busy),
          runBusyRef.current,
        );
        if (!steeringNow) {
          setPrompt(res.transcript);
        }
        if (inVoiceCall && callSeq === voiceCallSeqRef.current) {
          setVoiceCallPhase('thinking');
          const outcome = await handleRun(res.transcript, steeringNow, {
            suppressTts: voiceCallMutedRef.current,
          });
          if (callSeq !== voiceCallSeqRef.current || voiceCallPhaseRef.current === 'off') {
            return;
          }
          const nextAction = shouldAutoResumeVoiceCall(
            outcome?.status ?? 'Completed',
            Boolean(outcome?.interrupted),
            Boolean(outcome?.killed),
          );
          if (nextAction === 'exit') {
            exitVoiceCall();
          } else if (nextAction === 'pause') {
            setVoiceCallPhase('paused');
          } else if (!voiceCallMutedRef.current) {
            // Speak only clean assistant replyText (never dry-run/diagnostic fallbacks).
            const spoken = extractSpokenSummary(outcome?.replyText, null);
            if (outcome?.spokeDuringRun || spoken) {
              void waitForTtsDoneThenReArm(callSeq, spoken, Boolean(outcome?.spokeDuringRun));
            } else {
              voiceCallReArmTimerRef.current = window.setTimeout(() => {
                voiceCallReArmTimerRef.current = null;
                void startVoiceCallTurn(callSeq);
              }, VOICE_CALL_REARM_SILENCE_MS);
            }
          } else {
            voiceCallReArmTimerRef.current = window.setTimeout(() => {
              voiceCallReArmTimerRef.current = null;
              void startVoiceCallTurn(callSeq);
            }, VOICE_CALL_REARM_SILENCE_MS);
          }
        } else {
          await handleRun(res.transcript, steeringNow);
        }
      }
    } catch (err) {
      if (gesture === talkGestureRef.current) {
        if (inVoiceCall && callSeq === voiceCallSeqRef.current) {
          exitVoiceCall();
        }
        showError(err);
        setExpanded(true);
        setDeckTab('session');
        setSessionScrollSignal((n) => n + 1);
        setVisualState('error');
      }
    } finally {
      if (gesture === talkGestureRef.current) {
        talkStoppingRef.current = false;
        talkTokenRef.current = null;
        setVoiceTranscribing(false);
      }
      void refreshMicrophone();
    }
  };

  const resetVoiceCallLiveFlags = () => {
    voiceCallViaLiveRef.current = false;
    setVoiceCallViaLive(false);
    liveReconnectingRef.current = false;
    setLiveReconnecting(false);
  };

  const exitVoiceCall = () => {
    voiceCallSeqRef.current += 1;
    clearVoiceCallTimer();
    voiceCallErrorsRef.current = 0;
    const wasLive = voiceCallViaLiveRef.current;
    resetVoiceCallLiveFlags();
    setVoiceCallMicMuted(false);
    setMicSilentWarning(false);
    setVoiceCallPhase('off');
    if (isTauriHost()) {
      if (wasLive) {
        void invoke<LiveUiStatus>('live_stop')
          .then((st) => setLiveStatus(st))
          .catch(() => undefined);
      }
      void invoke('voice_stop_speaking').catch(() => undefined);
      void invoke('voice_set_tts_muted', { muted: false }).catch(() => undefined);
    }
    if (talkHeldRef.current && !talkStoppingRef.current) {
      const gesture = talkGestureRef.current;
      const token = talkTokenRef.current;
      if (!token) {
        talkStopRequestedRef.current = true;
        talkCancelDiscardRef.current = true;
      } else {
        void stopAndDiscard(gesture, token);
      }
    } else if (talkHeldRef.current && !talkTokenRef.current) {
      resetUiTalkState();
    }
  };

  const startVoiceCallTurn = async (callSeq: number) => {
    if (callSeq !== voiceCallSeqRef.current || !isTauriHost()) return;
    if (statusRef.current?.killed) {
      exitVoiceCall();
      return;
    }
    if (statusRef.current?.pending_approval || statusRef.current?.user_interrupted) {
      setVoiceCallPhase('paused');
      return;
    }
    if (talkStoppingRef.current) {
      clearVoiceCallTimer();
      voiceCallReArmTimerRef.current = window.setTimeout(() => {
        voiceCallReArmTimerRef.current = null;
        void startVoiceCallTurn(callSeq);
      }, 150);
      return;
    }
    if (talkHeldRef.current) {
      if (!talkTokenRef.current) {
        clearVoiceCallTimer();
        voiceCallReArmTimerRef.current = window.setTimeout(() => {
          voiceCallReArmTimerRef.current = null;
          void startVoiceCallTurn(callSeq);
        }, 150);
      }
      return;
    }
    const gesture = ++talkGestureRef.current;
    talkHeldRef.current = true;
    talkLatchedRef.current = true;
    talkStopRequestedRef.current = false;
    talkCancelDiscardRef.current = false;
    talkDownAtRef.current = null;
    talkTokenRef.current = null;
    talkStoppingRef.current = false;
    setVoiceCallMicMuted(false);
    setMicSilentWarning(false);
    setVoicePartial('');
    setUiVoiceActive(true);
    setVoiceCallPhase('listening');
    try {
      const token = await invoke<string>('voice_start_listening', { autoEndpoint: true });
      const cancelled = (BigInt(token) >> 2n) <= talkCancelledThroughRef.current;
      if (
        callSeq !== voiceCallSeqRef.current ||
        gesture !== talkGestureRef.current ||
        cancelled ||
        talkCancelDiscardRef.current ||
        talkStopRequestedRef.current
      ) {
        await invoke('voice_cancel_listening', { token }).catch(() => undefined);
        if (gesture === talkGestureRef.current) {
          talkHeldRef.current = false;
          talkLatchedRef.current = false;
          talkDownAtRef.current = null;
          talkStopRequestedRef.current = false;
          talkCancelDiscardRef.current = false;
          talkTokenRef.current = null;
          talkStoppingRef.current = false;
          setUiVoiceActive(false);
          void refreshMicrophone();
          if (cancelled && callSeq === voiceCallSeqRef.current) {
            exitVoiceCall();
          }
        }
        return;
      }
      talkTokenRef.current = token;
      voiceCallErrorsRef.current = 0;
      await refreshMicrophone();
      if (callSeq === voiceCallSeqRef.current && gesture === talkGestureRef.current) {
        setVisualState('listening');
      }
    } catch (err) {
      if (gesture !== talkGestureRef.current) return;
      const discarded = talkCancelDiscardRef.current || talkStopRequestedRef.current;
      talkHeldRef.current = false;
      talkLatchedRef.current = false;
      talkDownAtRef.current = null;
      talkStopRequestedRef.current = false;
      talkCancelDiscardRef.current = false;
      talkTokenRef.current = null;
      setMicSilentWarning(false);
      setUiVoiceActive(false);
      void refreshMicrophone();
      if (discarded || callSeq !== voiceCallSeqRef.current) return;
      voiceCallErrorsRef.current += 1;
      const msg = String(err);
      const fatal =
        /permission|denied|restricted|microphone|speech|kill switch|policy|disallowed|hidden|no audio/i.test(
          msg,
        ) || voiceCallErrorsRef.current >= VOICE_CALL_MAX_CONSECUTIVE_ERRORS;
      if (fatal) {
        exitVoiceCall();
        setVisualState('error');
        showError(err);
        setExpanded(true);
        setDeckTab('session');
        setSessionScrollSignal((n) => n + 1);
      } else {
        clearVoiceCallTimer();
        voiceCallReArmTimerRef.current = window.setTimeout(() => {
          voiceCallReArmTimerRef.current = null;
          void startVoiceCallTurn(callSeq);
        }, 600);
      }
    }
  };

  const waitForTtsDoneThenReArm = async (
    callSeq: number,
    textToSpeak: string | null,
    alreadySpeaking: boolean,
  ) => {
    if (callSeq !== voiceCallSeqRef.current || !isTauriHost()) return;
    clearVoiceCallTimer();
    setVoiceCallPhase('speaking');
    if (!alreadySpeaking && textToSpeak) {
      try {
        await invoke('voice_speak', { text: textToSpeak });
      } catch {
        // If native TTS is unavailable on this platform, continue the hands-free loop smoothly.
      }
    }
    const startedAt = Date.now();
    while (
      callSeq === voiceCallSeqRef.current &&
      voiceCallPhaseRef.current === 'speaking' &&
      Date.now() - startedAt < VOICE_CALL_TTS_MAX_WAIT_MS
    ) {
      await new Promise((resolve) => window.setTimeout(resolve, VOICE_CALL_TTS_POLL_MS));
      if (callSeq !== voiceCallSeqRef.current || voiceCallPhaseRef.current !== 'speaking') {
        return;
      }
      try {
        const vs = await invoke<VoiceStatus>('get_voice_status');
        setVoiceStatus(vs);
        if (!vs.speaking) break;
      } catch {
        break;
      }
    }
    if (callSeq !== voiceCallSeqRef.current || voiceCallPhaseRef.current !== 'speaking') return;
    clearVoiceCallTimer();
    voiceCallReArmTimerRef.current = window.setTimeout(() => {
      voiceCallReArmTimerRef.current = null;
      void startVoiceCallTurn(callSeq);
    }, VOICE_CALL_ECHO_TAIL_MS);
  };

  const handleStartVoiceCall = () => {
    if (!isTauriHost()) {
      showInfo(t('status.browserPreview'));
      return;
    }
    if (statusRef.current?.killed) return;
    clearVoiceCallTimer();
    voiceCallErrorsRef.current = 0;
    const seq = ++voiceCallSeqRef.current;
    setVoiceCallMuted(false);
    setVoiceCallMicMuted(false);
    setMicSilentWarning(false);
    void invoke('voice_set_tts_muted', { muted: false }).catch(() => undefined);
    void invoke('voice_stop_speaking').catch(() => undefined);
    playSoundCue('listen-start', soundCuesRef.current);
    const startLiveOrFallback = () => {
      if (shouldUseLiveForVoiceCall(liveStatus, Boolean(statusRef.current?.keep_local))) {
        voiceCallViaLiveRef.current = true;
        setVoiceCallViaLive(true);
        liveReconnectingRef.current = false;
        setLiveReconnecting(false);
        setVoiceCallPhase('listening');
        void invoke<LiveUiStatus>('live_start', { speakAudio: true, sendScreen: true })
          .then((st) => {
            if (seq === voiceCallSeqRef.current) {
              liveConnectedRef.current = Boolean(st.connected);
              liveLastErrorRef.current = st.last_error ?? null;
              setLiveStatus(st);
            } else {
              void invoke('live_stop').catch(() => undefined);
            }
          })
          .catch((err) => {
            if (seq !== voiceCallSeqRef.current) return;
            voiceCallViaLiveRef.current = false;
            setVoiceCallViaLive(false);
            const msg = String(err);
            if (
              statusRef.current?.killed ||
              /kill switch|policy|disallowed|keep_local|blocked|cancelled/i.test(msg)
            ) {
              showError(msg);
              exitVoiceCall();
            } else {
              void startVoiceCallTurn(seq);
            }
          });
        return;
      }
      setVoiceCallPhase('listening');
      void startVoiceCallTurn(seq);
    };
    if (liveStatus?.mic_streaming) {
      void invoke<LiveUiStatus>('live_stop')
        .then((st) => {
          setLiveStatus(st);
          startLiveOrFallback();
        })
        .catch((err) => {
          showError(err);
          exitVoiceCall();
        });
      return;
    }
    if (talkHeldRef.current && talkTokenRef.current && !talkStoppingRef.current) {
      const gesture = talkGestureRef.current;
      const token = talkTokenRef.current;
      void stopAndDiscard(gesture, token).then(() => {
        if (seq === voiceCallSeqRef.current) {
          startLiveOrFallback();
        }
      });
      return;
    }
    startLiveOrFallback();
  };

  const handleInterruptVoiceCall = async () => {
    const action = voiceOrbAction(
      voiceCallPhaseRef.current,
      Boolean(statusRef.current?.pending_approval || statusRef.current?.user_interrupted),
    );
    if (action === 'none') return;
    if (action === 'mute-mic') {
      if (voiceCallViaLiveRef.current) {
        setVoiceCallMicMuted(true);
        setVoiceCallPhase('paused');
        playSoundCue('listen-end', soundCuesRef.current);
        void invoke<LiveUiStatus>('live_set_mic_muted', { muted: true })
          .then((st) => setLiveStatus(st))
          .catch(() => undefined);
        return;
      }
      if (talkStoppingRef.current) return;
      voiceCallSeqRef.current += 1;
      clearVoiceCallTimer();
      setVoiceCallMicMuted(true);
      setVoiceCallPhase('paused');
      setMicSilentWarning(false);
      playSoundCue('listen-end', soundCuesRef.current);
      if (talkHeldRef.current && !talkStoppingRef.current) {
        const gesture = talkGestureRef.current;
        const token = talkTokenRef.current;
        if (!token) {
          talkStopRequestedRef.current = true;
          talkCancelDiscardRef.current = true;
        } else {
          void stopAndDiscard(gesture, token);
        }
      }
      return;
    }
    if (action === 'resume-listening') {
      if (voiceCallViaLiveRef.current) {
        setVoiceCallMicMuted(false);
        setVoiceCallPhase('listening');
        playSoundCue('listen-start', soundCuesRef.current);
        void invoke<LiveUiStatus>('live_set_mic_muted', { muted: false })
          .then((st) => setLiveStatus(st))
          .catch(() => undefined);
        return;
      }
      const seq = ++voiceCallSeqRef.current;
      clearVoiceCallTimer();
      playSoundCue('listen-start', soundCuesRef.current);
      void startVoiceCallTurn(seq);
      return;
    }
    if (voiceCallViaLiveRef.current) {
      setVoiceCallMicMuted(false);
      setVoiceCallPhase('listening');
      playSoundCue('listen-start', soundCuesRef.current);
      await invoke('live_interrupt').catch(() => undefined);
      await invoke<LiveUiStatus>('live_set_mic_muted', { muted: false })
        .then((st) => setLiveStatus(st))
        .catch(() => undefined);
      return;
    }
    setVoiceCallMicMuted(false);
    const seq = ++voiceCallSeqRef.current;
    clearVoiceCallTimer();
    await invoke('voice_stop_speaking').catch(() => undefined);
    if (seq !== voiceCallSeqRef.current) return;
    playSoundCue('listen-start', soundCuesRef.current);
    // Brief acoustic tail wait after killing `/usr/bin/say` so speaker residue isn't recorded.
    voiceCallReArmTimerRef.current = window.setTimeout(() => {
      voiceCallReArmTimerRef.current = null;
      void startVoiceCallTurn(seq);
    }, 180);
  };

  const handleToggleVoiceCallMute = async () => {
    const next = !voiceCallMutedRef.current;
    setVoiceCallMuted(next);
    if (voiceCallViaLiveRef.current) {
      await invoke<LiveUiStatus>('live_set_speaker_muted', { muted: next })
        .then((st) => setLiveStatus(st))
        .catch(() => undefined);
      return;
    }
    await invoke('voice_set_tts_muted', { muted: next }).catch(() => undefined);
    if (next && voiceCallPhaseRef.current === 'speaking') {
      const seq = voiceCallSeqRef.current;
      clearVoiceCallTimer();
      await invoke('voice_stop_speaking').catch(() => undefined);
      if (seq !== voiceCallSeqRef.current) return;
      voiceCallReArmTimerRef.current = window.setTimeout(() => {
        voiceCallReArmTimerRef.current = null;
        void startVoiceCallTurn(seq);
      }, 180);
    }
  };

  const handleSendVoiceCallEarly = () => {
    if (voiceCallPhaseRef.current !== 'hearing' && voiceCallPhaseRef.current !== 'listening') return;
    if (talkStoppingRef.current) return;
    const gesture = talkGestureRef.current;
    const token = talkTokenRef.current;
    if (!token) return;
    void stopAndTranscribe(gesture, token);
  };

  const stopAndTranscribeRef = useRef(stopAndTranscribe);
  useEffect(() => {
    stopAndTranscribeRef.current = stopAndTranscribe;
    voiceCallInterruptRef.current = handleInterruptVoiceCall;
    voiceCallExitRef.current = exitVoiceCall;
    voiceCallSendEarlyRef.current = handleSendVoiceCallEarly;
  });

  useEffect(() => {
    if (!isTauriHost()) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void listen<{ token?: string; state?: string; reason?: string }>('voice://vad', (ev) => {
      if (disposed) return;
      const { token, state, reason } = ev.payload ?? {};
      if (!token || token !== talkTokenRef.current) return;
      if (state === 'mic_silent') {
        setMicSilentWarning(true);
        return;
      }
      if (state === 'mic_active') {
        setMicSilentWarning(false);
        return;
      }
      if (voiceCallPhaseRef.current === 'off') return;
      if (state === 'speech_start') {
        setMicSilentWarning(false);
        setVoiceCallPhase('hearing');
      } else if (state === 'speech_end' && !talkStoppingRef.current) {
        if (reason === 'steady_noise') {
          const seq = voiceCallSeqRef.current;
          void stopAndDiscard(talkGestureRef.current, token).then(() => {
            if (seq === voiceCallSeqRef.current && voiceCallPhaseRef.current !== 'off') {
              clearVoiceCallTimer();
              voiceCallReArmTimerRef.current = window.setTimeout(() => {
                voiceCallReArmTimerRef.current = null;
                void startVoiceCallTurn(seq);
              }, VOICE_CALL_REARM_SILENCE_MS);
            }
          });
        } else {
          void stopAndTranscribeRef.current(talkGestureRef.current, token);
        }
      }
    }).then((fn) => {
      if (disposed) fn();
      else unlisten = fn;
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [setVoiceCallPhase]);

  const handleTalk = async (active: boolean) => {
    if (!isTauriHost()) {
      showInfo(t('status.browserPreview'));
      return;
    }
    if (active) {
      if (talkStoppingRef.current) return;
      if (talkHeldRef.current) {
        if (talkLatchedRef.current) {
          const gesture = talkGestureRef.current;
          const token = talkTokenRef.current;
          if (!token) {
            talkStopRequestedRef.current = true;
            return;
          }
          await stopAndTranscribe(gesture, token);
        }
        return;
      }
      const gesture = ++talkGestureRef.current;
      talkHeldRef.current = true;
      talkLatchedRef.current = false;
      talkStopRequestedRef.current = false;
      talkCancelDiscardRef.current = false;
      talkDownAtRef.current = Date.now();
      talkTokenRef.current = null;
      talkStoppingRef.current = false;
      setVoicePartial('');
      setMicSilentWarning(false);
      setUiVoiceActive(true);
      try {
        const token = await invoke<string>('voice_start_listening');
        const cancelled = (BigInt(token) >> 2n) <= talkCancelledThroughRef.current;
        if (gesture !== talkGestureRef.current || cancelled || talkCancelDiscardRef.current || talkStopRequestedRef.current) {
          // Released or cancelled before device finished opening: close quietly with zero STT call.
          await invoke('voice_cancel_listening', { token }).catch(() => undefined);
          if (gesture === talkGestureRef.current) {
            talkHeldRef.current = false;
            talkLatchedRef.current = false;
            talkDownAtRef.current = null;
            talkStopRequestedRef.current = false;
            talkCancelDiscardRef.current = false;
            talkTokenRef.current = null;
            talkStoppingRef.current = false;
            setUiVoiceActive(false);
            void refreshMicrophone();
            setVisualState((previous) =>
              restoreVisualStateAfterVoice(
                previous,
                shouldRouteToSteer(Boolean(statusRef.current?.agent_busy), runBusyRef.current),
              ),
            );
          }
          return;
        }
        talkTokenRef.current = token;
        playSoundCue('listen-start', soundCuesRef.current);
        await refreshMicrophone();
        if (gesture === talkGestureRef.current) setVisualState('listening');
      } catch (err) {
        if (gesture !== talkGestureRef.current) return;
        const discarded = talkCancelDiscardRef.current || talkStopRequestedRef.current;
        talkHeldRef.current = false;
        talkLatchedRef.current = false;
        talkDownAtRef.current = null;
        talkStopRequestedRef.current = false;
        talkCancelDiscardRef.current = false;
        talkTokenRef.current = null;
        setMicSilentWarning(false);
        setUiVoiceActive(false);
        void refreshMicrophone();
        if (discarded) {
          setVisualState((previous) =>
            restoreVisualStateAfterVoice(
              previous,
              shouldRouteToSteer(Boolean(statusRef.current?.agent_busy), runBusyRef.current),
            ),
          );
          return;
        }
        setVisualState('error');
        showError(err);
        setExpanded(true);
        setDeckTab('session');
        setSessionScrollSignal((n) => n + 1);
      }
    } else {
      if (talkStoppingRef.current) return;
      const action = decideTalkRelease(
        talkHeldRef.current,
        talkLatchedRef.current,
        talkDownAtRef.current,
        Date.now(),
      );
      if (action === 'noop') return;
      if (action === 'latch') {
        talkLatchedRef.current = true;
        return;
      }
      const gesture = talkGestureRef.current;
      const token = talkTokenRef.current;
      if (!token) {
        talkStopRequestedRef.current = true;
        return;
      }
      await stopAndTranscribe(gesture, token);
    }
  };

  const handleTalkCancel = (discardLatched = false) => {
    if (!isTauriHost() || talkStoppingRef.current) return;
    if (!talkHeldRef.current) {
      if (discardLatched && liveStatus?.mic_streaming) {
        void invoke<LiveUiStatus>('live_stop')
          .then((st) => setLiveStatus(st))
          .catch(() => undefined);
      }
      return;
    }
    if (talkLatchedRef.current && !discardLatched) return;
    const gesture = talkGestureRef.current;
    const token = talkTokenRef.current;
    if (!token) {
      talkStopRequestedRef.current = true;
      talkCancelDiscardRef.current = true;
      return;
    }
    void stopAndDiscard(gesture, token);
  };

  useEffect(() => {
    handleTalkCancelRef.current = () => handleTalkCancel(true);
    handleTalkFinishRef.current = () => {
      if (!isTauriHost() || talkStoppingRef.current) return;
      if (!talkHeldRef.current || !talkLatchedRef.current) return;
      const gesture = talkGestureRef.current;
      const token = talkTokenRef.current;
      if (!token) {
        talkStopRequestedRef.current = true;
        return;
      }
      void stopAndTranscribe(gesture, token);
    };
  });

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const active = document.activeElement;
      const inEditable = Boolean(
        active && (active.tagName === 'TEXTAREA' || active.tagName === 'INPUT')
      );
      if ((e.metaKey || e.ctrlKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === 'k') {
        if (talkHeldRef.current || e.isComposing || e.keyCode === 229) return;
        // Preserve native macOS Cocoa Ctrl+K (kill-to-EOL) inside text inputs/textareas.
        if (e.ctrlKey && !e.metaKey && inEditable && statusRef.current?.platform === 'macos') {
          return;
        }
        e.preventDefault();
        requestHudInputFocus(true);
        return;
      }
      if (
        e.key === ' ' &&
        !e.repeat &&
        !e.isComposing &&
        e.keyCode !== 229 &&
        !e.metaKey &&
        !e.ctrlKey &&
        !e.altKey &&
        !e.shiftKey &&
        !hasBlockingAlertRef.current &&
        !talkStoppingRef.current &&
        (voiceCallPhaseRef.current === 'listening' ||
          voiceCallPhaseRef.current === 'speaking' ||
          voiceCallPhaseRef.current === 'paused')
      ) {
        const tag = active?.tagName;
        if (
          tag === 'BUTTON' ||
          tag === 'INPUT' ||
          tag === 'TEXTAREA' ||
          tag === 'SELECT' ||
          tag === 'A'
        ) {
          return;
        }
        e.preventDefault();
        voiceCallInterruptRef.current();
        return;
      }
      if (
        e.key === 'Enter' &&
        !e.repeat &&
        !e.isComposing &&
        e.keyCode !== 229 &&
        !e.metaKey &&
        !e.ctrlKey &&
        !e.altKey &&
        !e.shiftKey &&
        voiceCallPhaseRef.current === 'hearing' &&
        !talkStoppingRef.current
      ) {
        const tag = active?.tagName;
        if (
          tag === 'BUTTON' ||
          tag === 'INPUT' ||
          tag === 'TEXTAREA' ||
          tag === 'SELECT' ||
          tag === 'A'
        ) {
          return;
        }
        e.preventDefault();
        voiceCallSendEarlyRef.current();
        return;
      }
      if (
        e.key === 'Enter' &&
        !e.repeat &&
        !e.isComposing &&
        e.keyCode !== 229 &&
        !e.metaKey &&
        !e.ctrlKey &&
        !e.altKey &&
        !e.shiftKey &&
        talkHeldRef.current &&
        talkLatchedRef.current &&
        !talkStoppingRef.current
      ) {
        const tag = active?.tagName;
        if (
          tag === 'BUTTON' ||
          tag === 'INPUT' ||
          tag === 'TEXTAREA' ||
          tag === 'SELECT' ||
          tag === 'A'
        ) {
          return;
        }
        e.preventDefault();
        handleTalkFinishRef.current();
        return;
      }
      if (e.key !== 'Escape') return;
      if (inkModeActiveRef.current) {
        e.preventDefault();
        inkModeActiveRef.current = false;
        setInkModeActive(false);
        if (isTauriHost()) {
          void invoke('clear_user_ink').catch(() => undefined);
        }
        return;
      }
      if (voiceCallPhaseRef.current !== 'off') {
        e.preventDefault();
        voiceCallExitRef.current();
        return;
      }
      if (talkHeldRef.current && !talkStoppingRef.current) {
        e.preventDefault();
        handleTalkCancelRef.current();
        return;
      }
      if (
        !e.repeat &&
        !e.isComposing &&
        e.keyCode !== 229 &&
        expandedRef.current &&
        !runningRef.current &&
        !statusRef.current?.agent_busy
      ) {
        // Never discard unsaved form edits or dismiss native select menus on Escape.
        if (
          active &&
          (active.tagName === 'SELECT' ||
            active.tagName === 'TEXTAREA' ||
            (active.tagName === 'INPUT' && active.id !== 'matedive-intent'))
        ) {
          return;
        }
        e.preventDefault();
        setExpanded(false);
        return;
      }
      if (
        !e.repeat &&
        !e.isComposing &&
        e.keyCode !== 229 &&
        !expandedRef.current &&
        !showFloatingResultRef.current &&
        !hasBlockingAlertRef.current &&
        !runningRef.current &&
        !runBusyRef.current &&
        !statusRef.current?.agent_busy &&
        !statusRef.current?.killed &&
        voiceCallPhaseRef.current === 'off' &&
        !talkHeldRef.current &&
        !talkStoppingRef.current &&
        !voiceListeningRef.current &&
        !voiceTranscribingRef.current
      ) {
        e.preventDefault();
        if (promptRef.current.length > 0) {
          setPrompt('');
        } else if (isTauriHost()) {
          void invoke('hide_assistant_window').catch(() => undefined);
        }
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, []);

  const handleSaveStt = async () => {
    if (!isTauriHost() || saveSttBusyRef.current) return;
    saveSttBusyRef.current = true;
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
      voiceOpenRef.current = false;
      setVoiceOpen(false);
    } catch (err) {
      setSttApiKey('');
      showError(err);
    } finally {
      saveSttBusyRef.current = false;
    }
  };

  const handleStopSpeaking = async () => {
    if (!isTauriHost()) return;
    try {
      await invoke('voice_stop_speaking');
      await refresh();
    } catch (err) {
      showError(err);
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

  const openPrivacy = (pane: 'screen' | 'accessibility' | 'input' | 'microphone' | 'speech') => {
    if (isTauriHost()) {
      void invoke('open_macos_privacy_pane', { pane }).catch((err) => showError(err));
    }
  };

  const pollPermissions = useCallback(() => {
    if (!isTauriHost()) return;
    void invoke<MacPermissions>('get_macos_permissions')
      .then((p) => {
        setPerms((prev) =>
          prev &&
          prev.screen_recording === p.screen_recording &&
          prev.accessibility === p.accessibility &&
          prev.listen_events === p.listen_events &&
          prev.post_events === p.post_events
            ? prev
            : p,
        );
      })
      .catch(() => undefined);
  }, []);

  const clearDockTimers = useCallback(() => {
    for (const id of dockTimersRef.current) {
      window.clearTimeout(id);
    }
    dockTimersRef.current = [];
  }, []);

  const dockBelowSettings = useCallback(() => {
    if (!isTauriHost()) return;
    clearDockTimers();
    const t1 = window.setTimeout(() => {
      void invoke<boolean>('dock_hud_below_system_settings')
        .then((docked) => {
          if (!docked) {
            const t2 = window.setTimeout(() => {
              void invoke<boolean>('dock_hud_below_system_settings').catch(() => undefined);
            }, 450);
            dockTimersRef.current.push(t2);
          }
        })
        .catch(() => undefined);
    }, 120);
    dockTimersRef.current.push(t1);
  }, [clearDockTimers]);

  useEffect(() => clearDockTimers, [clearDockTimers]);

  const startPermissionDock = useCallback(
    (pane: PrivacyPane) => {
      const stepId = guideStepForPane(pane);
      if (perms) {
        const step = computePermissionGuideSteps(perms).find((s) => s.id === stepId);
        prevDockStepRef.current = step ? { id: step.id, granted: step.granted } : null;
      } else {
        prevDockStepRef.current = null;
      }
      setPermissionDockStep(stepId);
      openPrivacy(pane);
      dockBelowSettings();
    },
    [perms, dockBelowSettings],
  );

  const exitPermissionDock = useCallback(() => {
    clearDockTimers();
    prevDockStepRef.current = null;
    setPermissionDockStep(null);
    setExpanded(true);
    if (isTauriHost()) {
      const tid = window.setTimeout(() => {
        void invoke('recenter_hud').catch(() => undefined);
      }, 60);
      dockTimersRef.current.push(tid);
    }
  }, [clearDockTimers]);

  // Cancel any pending dock repositioning timers immediately if a safety alert takes over.
  useEffect(() => {
    if (hasBlockingAlert) {
      clearDockTimers();
    }
  }, [hasBlockingAlert, clearDockTimers]);

  // Lightweight polling + focus refresh while Permission Dock is active.
  useEffect(() => {
    if (!dockActive || hasBlockingAlert || !isTauriHost()) return;
    const id = window.setInterval(pollPermissions, 1200);
    window.addEventListener('focus', pollPermissions);
    return () => {
      window.clearInterval(id);
      window.removeEventListener('focus', pollPermissions);
    };
  }, [dockActive, hasBlockingAlert, pollPermissions]);

  // Single-shot auto-advance while Permission Dock is active.
  useEffect(() => {
    if (!dockActive || hasBlockingAlert || !permissionDockStep || !perms) {
      prevDockStepRef.current = null;
      return;
    }
    const steps = computePermissionGuideSteps(perms);
    const active = steps.find((s) => s.id === permissionDockStep);
    if (steps.every((s) => s.granted)) {
      clearDockTimers();
      prevDockStepRef.current = null;
      setPermissionDockStep(null);
      setExpanded(true);
      setDeckTab('session');
      showInfo(tRef.current('readiness.guide.allDone'));
      void refresh();
      if (isTauriHost()) {
        const tid = window.setTimeout(() => {
          void invoke('recenter_hud').catch(() => undefined);
        }, 60);
        dockTimersRef.current.push(tid);
      }
      return;
    }
    if (!active) return;
    const prev = prevDockStepRef.current;
    prevDockStepRef.current = { id: active.id, granted: active.granted };
    if (prev && prev.id === active.id && !prev.granted && active.granted) {
      void refresh();
      const next = nextMissingGuideStep(perms);
      if (next) {
        prevDockStepRef.current = { id: next.id, granted: next.granted };
        setPermissionDockStep(next.id);
        openPrivacy(next.pane);
        dockBelowSettings();
      }
    }
  }, [dockActive, hasBlockingAlert, permissionDockStep, perms, clearDockTimers, dockBelowSettings, refresh, showInfo]);

  const handleTargetChange = async (value: string) => {
    setTargetPid(value);
    if (!isTauriHost()) return;
    try {
      const pidPart = value.split(':')[0] ?? '';
      const pid = pidPart ? Number(pidPart) : null;
      await invoke('set_target_window', { pid });
    } catch (err) {
      showError(err);
    }
  };

  const handleObserve = async () => {
    if (!isTauriHost()) return;
    try {
      setObserveInfo(await invoke<ObserveSummary>('probe_observe_once'));
    } catch (err) {
      showError(err);
    }
  };

  const handleResumeTakeover = async () => {
    if (!isTauriHost() || takeoverBusyRef.current || runBusyRef.current) return;
    takeoverBusyRef.current = true;
    runBusyRef.current = true;
    setTakeoverBusy(true);
    const pausedPreview = statusRef.current?.paused_prompt_preview ?? null;
    const isDriveMode = statusRef.current?.mode === 'drive';
    if (isDriveMode) {
      if (document.activeElement instanceof HTMLElement) {
        document.activeElement.blur();
      }
      setExpanded(false);
      void invoke('set_hud_focusable', { focusable: false, focus: false }).catch(() => undefined);
    }
    // Hide TakeoverBanner synchronously on click so the HUD shrinks back to the compact working
    // pill immediately instead of appearing frozen while the resumed task executes.
    statusSeqRef.current += 1;
    setStatus((prev) => {
      if (!prev) return prev;
      const next = {
        ...prev,
        user_interrupted: false,
        has_paused_task: false,
        paused_prompt_preview: null,
        agent_busy: true,
      };
      statusRef.current = next;
      return next;
    });
    setRunning(true);
    setVisualState('working');
    dismissResult();
    try {
      const res = await invoke<AgentRunResult>('resume_agent_task');
      const nextResult = buildRunDialogResult(res, {
        prompt: pausedPreview,
        currentMode: statusRef.current?.mode,
        platform: statusRef.current?.platform,
        t,
      });
      if (res.status === 'Stopped') {
        const freshStatus = await fetchFreshStatus();
        if (!freshStatus) {
          statusSeqRef.current += 1;
          setStatus((prev) => {
            if (!prev) return prev;
            const next = { ...prev, agent_busy: false };
            statusRef.current = next;
            return next;
          });
        }
        const takeoverActive = Boolean(
          freshStatus?.user_interrupted || freshStatus?.killed,
        );
        const isKilled = Boolean(freshStatus ? freshStatus.killed : statusRef.current?.killed);
        if (takeoverActive) {
          dismissResult();
        } else {
          setResultPaused(false);
          setDialogResult(nextResult);
        }
        setVisualState(isKilled || nextResult.tone === 'error' ? 'error' : 'idle');
        setSessionScrollSignal((n) => n + 1);
        void refresh();
      } else if (res.status === 'NeedsConfirm') {
        const freshStatus = await fetchFreshStatus();
        if (!expandedRef.current && freshStatus?.pending_approval) {
          dismissResult();
        } else {
          setResultPaused(false);
          setDialogResult(nextResult);
        }
        setVisualState('waiting-for-user');
        setSessionScrollSignal((n) => n + 1);
        await refresh();
      } else {
        const isFailure =
          res.status === 'Denied' || res.status === 'Stuck' || nextResult.tone === 'error';
        const resumedText =
          nextResult.tone === 'error'
            ? nextResult.text
            : `${t('takeover.resumed')}\n\n${nextResult.text}`;
        setResultPaused(false);
        setDialogResult(
          nextResult.tone === 'error'
            ? nextResult
            : {
                ...nextResult,
                text: resumedText,
                autoDismissMs: computeResultAutoDismissMs(
                  nextResult.kind,
                  resumedText,
                  nextResult.action,
                  true,
                ),
              },
        );
        if (isFailure) {
          setVisualState('error');
        } else {
          setVisualState('done');
          if (res.status === 'Completed') {
            playSoundCue('task-done', soundCuesRef.current);
          }
        }
        setSessionScrollSignal((n) => n + 1);
        await refresh();
      }
    } catch (err) {
      showError(err, pausedPreview);
      setVisualState('error');
      await refresh();
    } finally {
      runBusyRef.current = false;
      takeoverBusyRef.current = false;
      setRunning(false);
      setLiveProgress(null);
      setTakeoverBusy(false);
    }
  };

  const handleDismissTakeover = async () => {
    if (!isTauriHost() || takeoverBusyRef.current) return;
    takeoverBusyRef.current = true;
    setTakeoverBusy(true);
    const wasKilled = Boolean(statusRef.current?.killed);
    // Dismiss synchronously for zero perceived lag; refresh() reconciles on error.
    statusSeqRef.current += 1;
    setStatus((prev) => {
      if (!prev) return prev;
      const next = {
        ...prev,
        user_interrupted: false,
        has_paused_task: false,
        paused_prompt_preview: null,
      };
      statusRef.current = next;
      return next;
    });
    dismissResult();
    setVisualState(wasKilled ? 'error' : 'idle');
    try {
      await invoke('dismiss_takeover');
      await refresh();
    } catch (err) {
      showError(err);
      await refresh();
    } finally {
      takeoverBusyRef.current = false;
      setTakeoverBusy(false);
    }
  };

  const handleCancelTask = async () => {
    if (!isTauriHost()) return;
    try {
      await invoke('cancel_active_task');
      if (voiceCallPhaseRef.current !== 'off') {
        voiceCallSeqRef.current += 1;
        clearVoiceCallTimer();
        resetVoiceCallLiveFlags();
        setVoiceCallMicMuted(false);
        setVoiceCallPhase('off');
        voiceCallErrorsRef.current = 0;
        void invoke('voice_set_tts_muted', { muted: false }).catch(() => undefined);
      }
      resetUiTalkState();
      setRunning(false);
      setLiveProgress(null);
      setVisualState('idle');
      showInfo(t('hud.stoppedGracefully'), 'stopped');
    } catch (err) {
      showError(err);
    }
    await refresh();
  };

  const handleResetKill = async () => {
    if (!isTauriHost()) return;
    try {
      await invoke('reset_kill_switch');
      if (voiceCallPhaseRef.current !== 'off') {
        voiceCallSeqRef.current += 1;
        clearVoiceCallTimer();
        resetVoiceCallLiveFlags();
        setVoiceCallMicMuted(false);
        setVoiceCallPhase('off');
        voiceCallErrorsRef.current = 0;
        void invoke('voice_set_tts_muted', { muted: false }).catch(() => undefined);
      }
      resetUiTalkState();
      setLiveProgress(null);
      setVisualState('idle');
    } catch (err) {
      showError(err);
    }
    await refresh();
  };

  const handleRecenter = async () => {
    if (!isTauriHost()) return;
    try {
      await invoke('recenter_hud');
    } catch (err) {
      showError(err);
    }
  };

  const voiceListening = attached && Boolean(voiceStatus?.listening);
  const liveMicStreaming = attached && Boolean(liveStatus?.mic_streaming);
  const microphoneOn = !voiceTranscribing && (voiceListening || liveMicStreaming);
  const listeningMode: 'none' | 'record' | 'hotkey' | 'live' = voiceTranscribing
    ? 'none'
    : voiceListening
      ? uiVoiceActive
        ? 'record'
        : 'hotkey'
      : liveMicStreaming
        ? 'live'
        : 'none';
  const uiState = interactionState(attached, status, microphoneOn);
  const targetLabel = targetPid
    ? (windows.find(
        (w) =>
          `${w.pid}:${w.window_id}` === targetPid || String(w.pid) === (targetPid.split(':')[0] ?? ''),
      )?.owner_name ?? t('deck.targetNone'))
    : t('deck.targetNone');

  const currentModeDef = MODES.find((m) => m.id === (status?.mode ?? 'dry-run')) ?? MODES[0];

  const resolveResultAction = (spec: OutputActionSpec | null) =>
    spec
      ? {
          label: t(spec.labelKey),
          onClick: () => {
            if (spec.kind === 'privacy') {
              const pane = spec.pane;
              if (
                status?.platform === 'macos' &&
                pane !== 'microphone' &&
                pane !== 'speech' &&
                !hasBlockingAlert &&
                (!perms || computePermissionGuideSteps(perms).some((s) => !s.granted))
              ) {
                startPermissionDock(pane);
              } else {
                openPrivacy(pane);
              }
            } else {
              setExpanded(true);
              setDeckTab('settings');
              providerOpenRef.current = true;
              setProviderOpen(true);
            }
          },
        }
      : null;

  const activeResultAction = resolveResultAction(dialogResult?.action ?? null);
  const rerunDisabled =
    !attached || !status || Boolean(status.killed || status.pending_approval || status.user_interrupted);

  if (dockActive && !hasBlockingAlert && permissionDockStep) {
    return (
      <main className="assistant-shell flex h-screen flex-col p-1.5 text-slate-100">
        <PermissionDock
          perms={perms}
          activeStepId={permissionDockStep}
          onSelectStep={(pane) => startPermissionDock(pane)}
          onOpenPrivacy={(pane) => {
            openPrivacy(pane);
            dockBelowSettings();
          }}
          onExit={exitPermissionDock}
          t={t}
        />
      </main>
    );
  }

  return (
    <main
      className={`assistant-shell flex h-screen flex-col gap-2 text-slate-100 ${
        expanded || status?.pending_approval || status?.user_interrupted || showFloatingResult
          ? 'p-2'
          : 'justify-center px-2 py-2'
      }`}
    >
      <HudPill
        modeLabel={t(currentModeDef.labelKey)}
        liveConnected={Boolean(liveStatus?.connected)}
        agentBusy={Boolean(status?.agent_busy)}
        working={isWorking}
        submitPulse={submitPulse}
        liveProgress={liveProgress}
        killed={Boolean(status?.killed)}
        listening={microphoneOn}
        listeningMode={listeningMode}
        transcribing={voiceTranscribing}
        voicePartial={voicePartial}
        voiceCallPhase={voiceCallPhase}
        voiceCallMuted={voiceCallMuted}
        voiceCallMicMuted={voiceCallMicMuted}
        voiceCallBlockedByAlert={Boolean(status?.pending_approval || status?.user_interrupted)}
        voiceCallLive={voiceCallViaLive}
        voiceCallReconnecting={liveReconnecting}
        micSilentWarning={micSilentWarning}
        inkModeActive={inkModeActive}
        inkCount={inkCount}
        onToggleInk={() => {
          if (!isTauriHost()) return;
          const next = !inkModeActiveRef.current;
          void invoke<boolean>('set_user_ink_mode', { enabled: next }).catch((err) =>
            showError(err),
          );
        }}
        uiState={uiState}
        micLevel={micLevel}
        stateLabel={t(`deck.state.${uiState}`)}
        disabled={rerunDisabled}
        expanded={expanded}
        prompt={prompt}
        setPrompt={setPrompt}
        onSubmit={(text) => void handleRun(text)}
        onTalk={(active) => void handleTalk(active)}
        onTalkCancel={(discardLatched = false) => handleTalkCancel(discardLatched)}
        onStartVoiceCall={handleStartVoiceCall}
        onExitVoiceCall={exitVoiceCall}
        onInterruptVoiceCall={() => void handleInterruptVoiceCall()}
        onToggleVoiceCallMute={() => void handleToggleVoiceCallMute()}
        onSendVoiceCallEarly={handleSendVoiceCallEarly}
        onCancelTask={() => void handleCancelTask()}
        onResetKill={() => void handleResetKill()}
        onRecenter={() => void handleRecenter()}
        onRequestInputFocus={requestHudInputFocus}
        onToggleExpand={() =>
          setExpanded((prev) => {
            const next = !prev;
            if (next) void refresh();
            return next;
          })
        }
        t={t}
      />

      {showFloatingResult && dialogResult && (
        <div
          ref={floatingResultRef}
          className="flex min-h-0 max-h-[calc(100vh-68px)] shrink flex-col"
        >
          <ResultCard
            result={dialogResult}
            variant="floating"
            action={activeResultAction}
            disableRerun={rerunDisabled}
            onDismiss={dismissResult}
            onRerun={(text) => void handleRun(text)}
            onOpenWorkspace={() => {
              setExpanded(true);
              setDeckTab('session');
            }}
            onPauseAutoDismiss={setResultPaused}
            t={t}
          />
        </div>
      )}

      {(status?.pending_approval || status?.user_interrupted) && (
        <div
          ref={floatingAlertRef}
          className={
            expanded
              ? 'flex min-h-0 shrink-0 max-h-[min(260px,35vh)] flex-col'
              : 'flex min-h-0 max-h-[calc(100vh-68px)] shrink flex-col'
          }
        >
          {status?.pending_approval ? (
            <ApprovalBanner
              pending={status.pending_approval}
              replying={replyingApproval}
              variant={expanded ? 'embedded' : 'floating'}
              t={t}
              onReply={(id, ok) => void handleReplyApproval(id, ok)}
            />
          ) : (
            <TakeoverBanner
              preview={status?.paused_prompt_preview ?? null}
              hasPausedTask={Boolean(status?.has_paused_task)}
              busy={takeoverBusy}
              killed={Boolean(status?.killed)}
              variant={expanded ? 'embedded' : 'floating'}
              t={t}
              onResume={() => void handleResumeTakeover()}
              onDismiss={() => void handleDismissTakeover()}
            />
          )}
        </div>
      )}

      {expanded && (
        <ControlDeck
          localeControl={
            <LocalePicker
              value={locale}
              options={locales}
              label={t('locale.label')}
              onChange={setLocale}
            />
          }
          state={uiState}
          microphoneOn={microphoneOn}
          attached={attached}
          keepLocal={Boolean(status?.keep_local)}
          updateAvailable={Boolean(updateInfo?.update_available)}
          activeTab={deckTab}
          onTabChange={setDeckTab}
          sessionScrollSignal={sessionScrollSignal}
          onHide={isTauriHost() ? () => void invoke('toggle_assistant_window').catch(() => undefined) : undefined}
          t={t}
          session={
            <>
              <IntentOverview
                target={targetLabel}
                result={dialogResult}
                working={isWorking}
                workingText={formatLiveProgress(liveProgress, t) ?? t('command.running')}
                resultAction={activeResultAction}
                disableRerun={rerunDisabled}
                onDismissResult={dismissResult}
                onRerun={(text) => void handleRun(text)}
                hub={hubState}
                discovery={discovery}
                onQuickConnect={async (input) => {
                  const warn = await handleUpsertProfile(input, false);
                  if (warn) showInfo(warn);
                }}
                onOpenModelHub={() => {
                  setDeckTab('settings');
                  providerOpenRef.current = true;
                  setProviderOpen(true);
                }}
                onDraft={(text) => {
                  setPrompt(text);
                  requestHudInputFocus(false);
                }}
                t={t}
              />
              <ModeControls
                status={status}
                attached={attached}
                onMode={(mode) => void handleMode(mode)}
                onKeepLocal={(enabled) => void handleKeepLocal(enabled)}
                t={t}
              />
              <ReadinessPanel
          perms={perms}
          isMacos={status?.platform === 'macos'}
          keepLocal={Boolean(status?.keep_local)}
          capabilities={capabilities}
          onRefresh={() => void refresh()}
          onPollPermissions={pollPermissions}
          onOpenPrivacy={openPrivacy}
          onStartDockGuide={startPermissionDock}
          t={t}
        />
            </>
          }
          activity={
            <>
              <SessionActivity tasks={tasks} output={dialogResult?.text ?? ''} t={t} />
              <HistoryAndNotesPanel
          history={history}
          notes={appNotes}
          disabled={!status || status.agent_busy || status.killed}
          onRerun={(text) => void handleRun(text)}
          onFillDraft={(text) => {
            setPrompt(text);
            requestHudInputFocus(false);
          }}
          onClearHistory={() => {
            if (!isTauriHost()) return;
            void invoke('clear_run_history')
              .then(() => refresh())
              .catch((err) => showError(err));
          }}
          onClearNotes={(appKey) => {
            if (!isTauriHost()) return;
            void invoke('clear_app_notes', { appKey: appKey ?? null })
              .then(() => refresh())
              .catch((err) => showError(err));
          }}
          onRefresh={() => void refresh()}
          t={t}
        />
            </>
          }
          settings={
            <div className="deck-settings">
              <p className="deck-help">{t('deck.settingsHint')}</p>
              <ProviderPanel
          open={providerOpen}
          onToggleOpen={() => {
            const next = !providerOpenRef.current;
            providerOpenRef.current = next;
            setProviderOpen(next);
          }}
          status={providerStatus}
          hub={hubState}
          discovery={discovery}
          scanning={scanningModels}
          onScan={() => void handleScanModels(true)}
          scanIntervalMins={scanIntervalMins}
          onSetScanInterval={handleSetScanInterval}
          onUpsert={handleUpsertProfile}
          onDelete={handleDeleteProfile}
          onSetRoutes={handleSetRoutes}
          onProbe={handleProbeProfile}
          onProbeLive={handleProbeLiveRoute}
          onQuickSwitchBrain={handleQuickSwitchBrain}
          onSetBudgetLimit={handleSetBudgetLimit}
          onResetSpend={handleResetSpend}
          onExportConfig={handleExportConfig}
          onImportConfig={handleImportConfig}
          t={t}
        />
<VoicePanel
          open={voiceOpen}
          onToggleOpen={() => {
            const next = !voiceOpenRef.current;
            voiceOpenRef.current = next;
            if (!next) setSttApiKey('');
            setVoiceOpen(next);
          }}
          status={voiceStatus}
          sttModel={sttModel}
          setSttModel={setSttModel}
          sttBaseUrl={sttBaseUrl}
          setSttBaseUrl={setSttBaseUrl}
          sttApiKey={sttApiKey}
          setSttApiKey={setSttApiKey}
          onSave={() => void handleSaveStt()}
          onStopSpeaking={() => void handleStopSpeaking()}
          managedByModelHub={Boolean(hubState && hubState.providers.length > 0)}
          onOpenModelHub={() => {
            voiceOpenRef.current = false;
            setSttApiKey('');
            setVoiceOpen(false);
            providerOpenRef.current = true;
            setProviderOpen(true);
          }}
          t={t}
        />
<LivePanel
          open={liveOpen}
          onToggleOpen={() => {
            const next = !liveOpenRef.current;
            liveOpenRef.current = next;
            if (!next) setLiveApiKey('');
            setLiveOpen(next);
          }}
          status={liveStatus}
          kind={liveKind}
          setKind={setLiveKind}
          model={liveModel}
          setModel={setLiveModel}
          url={liveUrl}
          setUrl={setLiveUrl}
          apiKey={liveApiKey}
          setApiKey={setLiveApiKey}
          sendScreen={liveSendScreen}
          setSendScreen={setLiveSendScreen}
          speakAudio={liveSpeakAudio}
          setSpeakAudio={setLiveSpeakAudio}
          transcripts={liveTranscripts}
          onToggleLive={() => void handleToggleLive()}
          onInterrupt={() => void handleLiveInterrupt()}
          onSave={() => void handleSaveLiveConfig()}
          managedByModelHub={Boolean(hubState && hubState.providers.length > 0)}
          onOpenModelHub={() => {
            liveOpenRef.current = false;
            setLiveApiKey('');
            setLiveOpen(false);
            providerOpenRef.current = true;
            setProviderOpen(true);
          }}
          t={t}
        />
<PermissionsAndTargetPanel
          perms={perms}
          windows={windows}
          targetPid={targetPid}
          observeInfo={observeInfo}
          onRefresh={() => void refresh()}
          onOpenPrivacy={openPrivacy}
          onTargetChange={(v) => void handleTargetChange(v)}
          onObserve={() => void handleObserve()}
          t={t}
        />
<ControlPlanePanel
          status={controlStatus}
          mcpOnceToken={mcpOnceToken}
          govOnceToken={govOnceToken}
          onDismissMcpToken={() => setMcpOnceToken(null)}
          onDismissGovToken={() => setGovOnceToken(null)}
          onToggleMcp={() => void handleToggleMcp()}
          onToggleGov={() => void handleToggleGov()}
          t={t}
        />
        <AssistantPreferencesPanel
          prefs={assistantPrefs}
          isMacos={status?.platform === 'macos'}
          disabled={!attached || !isTauriHost()}
          onSave={async (next) => {
            if (!isTauriHost()) return;
            const saved = await invoke<AssistantPreferences>('set_assistant_preferences', {
              prefs: next,
            });
            prefsSeqRef.current += 1;
            setAssistantPrefs(saved);
            soundCuesRef.current = saved.sound_cues_enabled;
          }}
          onClearMemory={async () => {
            if (!isTauriHost()) return;
            await invoke('clear_task_memory');
            await refresh();
          }}
          t={t}
        />
        <UpdatePanel
          info={updateInfo}
          checking={updateChecking}
          installing={updateInstalling}
          progress={updateProgress}
          error={updateError}
          agentBusy={Boolean(running || status?.agent_busy)}
          disabled={!attached || !isTauriHost()}
          onCheck={() => void handleCheckUpdate(false)}
          onInstall={() => void handleInstallUpdate()}
          t={t}
        />
<HotkeysPanel
          hotkeys={hotkeys}
          audits={audits}
          auditCount={status?.audit_count ?? 0}
          isMacos={status ? status.platform === 'macos' : undefined}
          onSave={async (next) => {
            if (!isTauriHost()) return;
            const updated = await invoke<HotkeyStatus>('update_hotkeys', next);
            setHotkeys(updated);
            showInfo(t('hotkey.saved'));
          }}
          t={t}
        />
              <details className="deck-tools"><summary>{t('overlay.title')}</summary>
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

              </details>
            </div>
          }
        />
      )}
    </main>
  );
}
