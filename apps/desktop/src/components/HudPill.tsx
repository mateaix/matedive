import { useEffect, useRef, useState } from 'react';
import { defersIntentSubmit } from '../lib/intentComposition';
import {
  AlertTriangle,
  ArrowUp,
  AudioLines,
  ChevronDown,
  Loader2,
  Mic,
  MicOff,
  PenTool,
  RotateCcw,
  SlidersHorizontal,
  Square,
  Volume2,
  VolumeX,
  X,
} from 'lucide-react';
import { formatLiveProgress, hudPillAction, type InteractionState } from '../lib/interactionState';
import { formatProgressAction } from '../lib/progressLabel';
import { isTauriHost } from '../lib/overlayMath';
import { formatElapsedSeconds } from '../lib/talkGesture';
import { voiceOrbAction, type VoiceCallPhase } from '../lib/voiceSession';
import type { LiveProgress, TranslateFn } from '../lib/types';
import { BrandIcon } from './BrandIcon';

export type VoiceListeningMode = 'none' | 'record' | 'hotkey' | 'live';

export interface HudPillProps {
  modeLabel: string;
  stateLabel: string;
  uiState: InteractionState;
  micLevel?: number;
  disabled: boolean;
  liveConnected: boolean;
  agentBusy: boolean;
  working?: boolean;
  submitPulse?: boolean;
  liveProgress?: LiveProgress | null;
  killed: boolean;
  listening: boolean;
  listeningMode?: VoiceListeningMode;
  transcribing?: boolean;
  voicePartial?: string;
  voiceCallPhase?: VoiceCallPhase;
  voiceCallMuted?: boolean;
  voiceCallMicMuted?: boolean;
  voiceCallBlockedByAlert?: boolean;
  voiceCallLive?: boolean;
  voiceCallReconnecting?: boolean;
  micSilentWarning?: boolean;
  inkModeActive?: boolean;
  inkCount?: number;
  expanded: boolean;
  prompt: string;
  setPrompt: (value: string) => void;
  onSubmit: (text: string) => void;
  onTalk: (active: boolean) => void;
  onTalkCancel?: (discardLatched?: boolean) => void;
  onStartVoiceCall?: () => void;
  onExitVoiceCall?: () => void;
  onInterruptVoiceCall?: () => void;
  onToggleVoiceCallMute?: () => void;
  onSendVoiceCallEarly?: () => void;
  onToggleInk?: () => void;
  onCancelTask: () => void;
  onResetKill: () => void;
  onRecenter?: () => void;
  onRequestInputFocus?: () => void;
  onToggleExpand: () => void;
  t: TranslateFn;
}

const WAVE_FACTORS = [0.45, 0.8, 1.0, 0.72, 0.4];

export function HudPill({
  modeLabel, stateLabel, uiState, micLevel = 0, disabled, liveConnected, agentBusy, working = false,
  submitPulse = false, liveProgress = null, listening, listeningMode, transcribing = false, voicePartial = '',
  voiceCallPhase = 'off', voiceCallMuted = false, voiceCallMicMuted = false, voiceCallBlockedByAlert = false, voiceCallLive = false, voiceCallReconnecting = false, micSilentWarning = false, inkModeActive = false, inkCount = 0, expanded, prompt,
  setPrompt, onSubmit, onTalk, onTalkCancel, onStartVoiceCall, onExitVoiceCall,
  onInterruptVoiceCall, onToggleVoiceCallMute, onSendVoiceCallEarly, onToggleInk,
  onCancelTask, onResetKill, onRecenter, onRequestInputFocus, onToggleExpand, t,
}: HudPillProps) {
  const composing = useRef(false);
  const isWorking = Boolean(working || agentBusy);
  const rawProgressText = isWorking ? formatLiveProgress(liveProgress, t) : null;
  const progressText = rawProgressText ? formatProgressAction(rawProgressText, t) : null;
  const inVoiceCall = voiceCallPhase !== 'off';
  const effectiveListeningMode: VoiceListeningMode =
    listeningMode ?? (listening ? 'record' : 'none');
  const isRecordingMode = effectiveListeningMode === 'record';
  const isExternalListening =
    effectiveListeningMode === 'hotkey' || effectiveListeningMode === 'live';
  const showTimer =
    (!inVoiceCall && (isRecordingMode || effectiveListeningMode === 'hotkey')) ||
    voiceCallPhase === 'hearing';
  const [elapsedMs, setElapsedMs] = useState(0);
  const [workElapsedMs, setWorkElapsedMs] = useState(0);

  useEffect(() => {
    if (!isWorking) {
      setWorkElapsedMs(0);
      return;
    }
    const startedAt = Date.now();
    setWorkElapsedMs(0);
    const id = window.setInterval(() => {
      setWorkElapsedMs(Date.now() - startedAt);
    }, 1000);
    return () => window.clearInterval(id);
  }, [isWorking]);

  useEffect(() => {
    if (!showTimer) {
      setElapsedMs(0);
      return;
    }
    const startedAt = Date.now();
    setElapsedMs(0);
    const id = window.setInterval(() => {
      setElapsedMs(Date.now() - startedAt);
    }, 500);
    return () => window.clearInterval(id);
  }, [showTimer]);

  const effectiveState: InteractionState =
    uiState === 'ready' && isWorking && !listening ? 'working' : uiState;
  const action = hudPillAction(effectiveState);
  const submitLabel = isWorking ? t('hud.steer') : t('command.run');
  const expandLabel = expanded ? t('hud.collapse') : t('hud.expand');
  const clampedLevel = Number.isFinite(micLevel) ? Math.max(0, Math.min(1, micLevel)) : 0;
  const listeningHint =
    effectiveListeningMode === 'hotkey'
      ? t('hud.listeningHotkeyHint')
      : effectiveListeningMode === 'live'
        ? t('deck.state.listening')
        : t('hud.listeningHint');
  const talkBtnLabel = isRecordingMode
    ? t('hud.finishVoice')
    : effectiveListeningMode === 'hotkey'
      ? t('hud.listeningHotkeyHint')
      : effectiveListeningMode === 'live'
        ? t('deck.state.listening')
        : t('command.talk');
  const triggerSubmit = (forceFromButton = false) => {
    if (disabled) return;
    if (forceFromButton) composing.current = false;
    if (composing.current) return;
    if (!prompt.trim()) return;
    onSubmit(prompt);
  };
  if (inVoiceCall) {
    const orbAction = voiceOrbAction(voiceCallPhase, voiceCallBlockedByAlert);
    const orbInteractive = orbAction !== 'none';
    const orbScale =
      voiceCallPhase === 'hearing' ? (1 + clampedLevel * 0.24).toFixed(3) : '1';
    const orbLabel = voiceCallBlockedByAlert
      ? t('deck.state.paused')
      : orbAction === 'mute-mic'
        ? t('voiceCall.muteMic')
        : orbAction === 'interrupt-and-listen'
          ? t('voiceCall.interrupt')
          : orbAction === 'resume-listening'
            ? voiceCallMicMuted
              ? t('voiceCall.unmuteMic')
              : t('voiceCall.resume')
            : t('brand.name');
    const centerText =
      voiceCallReconnecting
        ? t('voiceCall.reconnecting')
        : voiceCallPhase === 'hearing'
          ? voicePartial.trim() || t('voiceCall.hearing')
        : voiceCallPhase === 'transcribing'
          ? t('hud.transcribing')
          : voiceCallPhase === 'thinking'
            ? progressText || t('voiceCall.thinking')
            : voiceCallPhase === 'speaking'
              ? t('voiceCall.speaking')
              : voiceCallPhase === 'paused'
                ? voiceCallBlockedByAlert
                  ? t('deck.state.paused')
                  : voiceCallMicMuted
                    ? t('voiceCall.micMuted')
                    : t('voiceCall.paused')
                : micSilentWarning
                  ? t('voiceCall.micSilent')
                  : t('voiceCall.listening');
    return (
      <div
        data-tauri-drag-region
        className={`intent-bar intent-bar--voice-call intent-bar--voice-${voiceCallPhase}`}
      >
        <button
          type="button"
          className={`voice-orb voice-orb--${voiceCallPhase}${orbInteractive ? ' voice-orb--interactive' : ''}`}
          style={{ transform: `scale(${orbScale})` }}
          title={orbLabel}
          aria-label={orbLabel}
          disabled={!orbInteractive}
          onClick={() => onInterruptVoiceCall?.()}
        >
          {voiceCallPhase === 'paused' ? (
            <MicOff aria-hidden="true" size={14} strokeWidth={2.3} className="voice-orb-icon" />
          ) : (
            <span className="voice-orb-core" aria-hidden="true" />
          )}
        </button>
        <div className="hud-voice-inline" role="status" aria-live="polite">
          {voiceCallPhase === 'hearing' ? (
            <span className="hud-voice-wave" aria-hidden="true">
              {WAVE_FACTORS.map((f, idx) => (
                <span
                  key={idx}
                  className="hud-voice-bar"
                  style={{ height: `${Math.round(5 + Math.max(0.14, clampedLevel) * f * 14)}px` }}
                />
              ))}
            </span>
          ) : voiceCallPhase === 'speaking' ? (
            <span className="voice-speak-wave" aria-hidden="true">
              <span /><span /><span /><span />
            </span>
          ) : voiceCallPhase === 'transcribing' || voiceCallPhase === 'thinking' ? (
            <Loader2 aria-hidden="true" size={14} className="shrink-0 motion-safe:animate-spin text-sky-200" />
          ) : voiceCallPhase === 'listening' ? (
            micSilentWarning ? (
              <AlertTriangle aria-hidden="true" size={14} className="hud-voice-silent-icon shrink-0" />
            ) : (
              <span className="hud-voice-wave hud-voice-wave--idle" aria-hidden="true">
                {WAVE_FACTORS.map((_, idx) => (
                  <span key={idx} className="hud-voice-bar" />
                ))}
              </span>
            )
          ) : null}
          <span
            className={
              voiceCallPhase === 'listening' && micSilentWarning
                ? 'hud-voice-silent-text truncate text-[12px]'
                : 'truncate text-[12px] text-slate-100'
            }
            title={
              voiceCallPhase === 'hearing'
                ? voicePartial.trim() || undefined
                : voiceCallPhase === 'paused' ||
                    (voiceCallPhase === 'listening' && micSilentWarning)
                  ? centerText
                  : undefined
            }
          >
            {centerText}
          </span>
          {voiceCallLive && (
            <span className="shrink-0 rounded-full border border-emerald-400/45 bg-emerald-500/20 px-1.5 py-0.5 text-[10px] font-semibold uppercase tracking-wide text-emerald-200">
              {t('voiceCall.liveBadge')}
            </span>
          )}
          {showTimer && (
            <span className="hud-voice-timer" aria-hidden="true">
              {formatElapsedSeconds(elapsedMs)}
            </span>
          )}
        </div>
        {voiceCallPhase === 'hearing' && voicePartial.trim() && (
          <button
            type="button"
            className="intent-send"
            title={t('hud.finishVoice')}
            aria-label={t('hud.finishVoice')}
            onClick={() => onSendVoiceCallEarly?.()}
          >
            <ArrowUp aria-hidden="true" size={14} strokeWidth={2.4} />
          </button>
        )}
        <button
          type="button"
          className={`intent-tool ${voiceCallMuted ? 'intent-tool--muted' : ''}`}
          title={voiceCallMuted ? t('voiceCall.unmute') : t('voiceCall.mute')}
          aria-label={voiceCallMuted ? t('voiceCall.unmute') : t('voiceCall.mute')}
          aria-pressed={voiceCallMuted}
          onClick={() => onToggleVoiceCallMute?.()}
        >
          {voiceCallMuted ? <VolumeX aria-hidden="true" size={15} /> : <Volume2 aria-hidden="true" size={15} />}
        </button>
        <button
          type="button"
          className="intent-tool intent-tool--hangup"
          title={t('voiceCall.end')}
          aria-label={t('voiceCall.end')}
          onClick={() => onExitVoiceCall?.()}
        >
          <X aria-hidden="true" size={15} strokeWidth={2.4} />
        </button>
        <button
          type="button"
          className={`intent-tool ${expanded ? 'intent-tool--selected' : ''}`}
          title={expandLabel}
          aria-label={expandLabel}
          aria-expanded={expanded}
          onClick={onToggleExpand}
        >
          {expanded ? <ChevronDown aria-hidden="true" size={16} /> : <SlidersHorizontal aria-hidden="true" size={16} />}
        </button>
      </div>
    );
  }

  return (
    <div
      data-tauri-drag-region
      className={`intent-bar intent-bar--${effectiveState}${submitPulse ? ' intent-bar--submitted' : ''}`}
    >
      <div
        data-tauri-drag-region
        className="intent-bar-identity"
        title={`${t('brand.name')} · ${stateLabel} · ${modeLabel}${liveConnected ? ' · Live' : ''} · ${t('hud.recenterHint')}`}
        onMouseDown={(e) => {
          if (e.button === 0 && e.detail === 2) {
            e.nativeEvent.stopPropagation();
            e.stopPropagation();
          }
        }}
        onMouseUp={(e) => {
          if (e.button === 0 && e.detail === 2) {
            e.nativeEvent.stopPropagation();
            e.stopPropagation();
          }
        }}
        onDoubleClick={() => onRecenter?.()}
      >
        <BrandIcon active className="h-7 w-7" label={t('brand.name')} />
        <span className="sr-only" role="status">{stateLabel} · {modeLabel}</span>
      </div>
      {transcribing ? (
        <div className="hud-voice-inline" role="status" aria-live="polite">
          <Loader2 aria-hidden="true" size={14} className="shrink-0 motion-safe:animate-spin text-teal-200" />
          <span className="truncate text-[12px] text-teal-100">
            {t('hud.transcribing')}
          </span>
        </div>
      ) : listening ? (
        <div className="hud-voice-inline" role="status" aria-live="polite">
          {isRecordingMode && micSilentWarning && !voicePartial.trim() ? (
            <>
              <AlertTriangle aria-hidden="true" size={14} className="hud-voice-silent-icon shrink-0" />
              <span
                className="hud-voice-silent-text truncate text-[12px]"
                title={t('voiceCall.micSilent')}
              >
                {t('voiceCall.micSilent')}
              </span>
            </>
          ) : (
            <>
              <span className="hud-voice-wave" aria-hidden="true">
                {WAVE_FACTORS.map((f, idx) => (
                  <span
                    key={idx}
                    className="hud-voice-bar"
                    style={{ height: `${Math.round(5 + Math.max(0.12, clampedLevel) * f * 13)}px` }}
                  />
                ))}
              </span>
              <span
                className="truncate text-[12px] text-emerald-100"
                title={voicePartial.trim() || undefined}
              >
                {voicePartial.trim() || listeningHint}
              </span>
            </>
          )}
          {voiceCallLive && (
            <span className="shrink-0 rounded-full border border-emerald-400/45 bg-emerald-500/20 px-1.5 py-0.5 text-[10px] font-semibold uppercase tracking-wide text-emerald-200">
              {t('voiceCall.liveBadge')}
            </span>
          )}
          {showTimer && (
            <span className="hud-voice-timer" aria-hidden="true">
              {formatElapsedSeconds(elapsedMs)}
            </span>
          )}
        </div>
      ) : (
        <div className="intent-input">
          <input
            id="matedive-intent"
            aria-label={isWorking ? t('hud.steerPlaceholder') : t('command.placeholder')}
            value={prompt}
            onChange={(e) => setPrompt(e.target.value)}
            onPointerDown={() => onRequestInputFocus?.()}
            onCompositionStart={() => { composing.current = true; }}
            onCompositionEnd={() => { composing.current = false; }}
            onBlur={() => { composing.current = false; }}
            onKeyDown={(e) => {
              if (e.key !== 'Enter') return;
              if (defersIntentSubmit(e.nativeEvent, composing.current)) {
                e.preventDefault();
                return;
              }
              e.preventDefault();
              triggerSubmit(false);
            }}
            placeholder={isWorking ? t('hud.steerPlaceholder') : t('deck.inputPlaceholder')}
            autoComplete="off"
            spellCheck={false}
          />
          {prompt.trim() ? (
            <button
              type="button"
              className="intent-send"
              title={submitLabel}
              aria-label={submitLabel}
              disabled={disabled}
              onClick={() => triggerSubmit(true)}
            >
              <ArrowUp aria-hidden="true" size={15} />
            </button>
          ) : isWorking ? (
            <span
              className="intent-working intent-working--labeled"
              title={progressText ? `${t('command.running')} · ${progressText}` : t('command.running')}
            >
              <Loader2 aria-hidden="true" size={14} className="shrink-0 motion-safe:animate-spin" />
              {progressText && (
                <span className="intent-working-text" aria-hidden="true">
                  {progressText}
                </span>
              )}
              <span className="intent-working-timer" aria-hidden="true">
                {formatElapsedSeconds(workElapsedMs)}
              </span>
              {!expanded && (
                <span className="sr-only" role="status">
                  {t('command.running')}
                </span>
              )}
            </span>
          ) : null}
        </div>
      )}
      {action === 'cancel-voice' && (isRecordingMode || effectiveListeningMode === 'live') && (
        <button
          type="button"
          className="intent-tool intent-tool--cancel"
          title={isRecordingMode ? t('hud.cancelVoiceHint') : t('hud.cancelVoice')}
          aria-label={isRecordingMode ? t('hud.cancelVoiceHint') : t('hud.cancelVoice')}
          onClick={() => onTalkCancel?.(true)}
          disabled={!isTauriHost()}
        >
          <X aria-hidden="true" size={15} />
        </button>
      )}
      <button
        id="hud-talk-btn"
        key="hud-talk-btn"
        type="button"
        className={`intent-tool ${
          isRecordingMode
            ? 'intent-tool--finish'
            : isExternalListening
              ? 'intent-tool--listening'
              : ''
        }`}
        title={talkBtnLabel}
        aria-label={talkBtnLabel}
        aria-pressed={isRecordingMode ? undefined : effectiveListeningMode !== 'none'}
        disabled={
          isExternalListening
            ? true
            : isRecordingMode
              ? disabled && !listening
              : disabled || transcribing
        }
        onPointerDown={(e) => {
          if (e.button !== 0) return;
          e.stopPropagation();
          try {
            e.currentTarget.setPointerCapture(e.pointerId);
          } catch {
            // Pointer capture can throw on synthetic or cancelled events in WebKit.
          }
          onTalk(true);
        }}
        onPointerUp={(e) => {
          if (e.button !== 0) return;
          e.stopPropagation();
          onTalk(false);
        }}
        onPointerCancel={() => {
          onTalkCancel?.(false);
        }}
        onKeyDown={(e) => {
          if (
            (e.key === ' ' || e.key === 'Enter') &&
            !e.repeat &&
            !e.nativeEvent.isComposing &&
            e.nativeEvent.keyCode !== 229 &&
            !e.metaKey &&
            !e.ctrlKey &&
            !e.altKey &&
            !e.shiftKey
          ) {
            e.preventDefault();
            onTalk(true);
          }
        }}
        onKeyUp={(e) => {
          if (
            (e.key === ' ' || e.key === 'Enter') &&
            !e.nativeEvent.isComposing &&
            e.nativeEvent.keyCode !== 229 &&
            !e.metaKey &&
            !e.ctrlKey &&
            !e.altKey &&
            !e.shiftKey
          ) {
            e.preventDefault();
            onTalk(false);
          }
        }}
      >
        {isRecordingMode ? (
          <>
            <ArrowUp aria-hidden="true" size={14} strokeWidth={2.4} />
            <span>{t('hud.finishVoiceShort')}</span>
          </>
        ) : (
          <Mic aria-hidden="true" size={16} />
        )}
      </button>
      {action === 'stop-task' && (
        <button
          type="button"
          className="intent-tool intent-tool--stop"
          title={t('hud.cancelTask')}
          aria-label={t('hud.cancelTask')}
          onClick={onCancelTask}
          disabled={!isTauriHost()}
        >
          <Square aria-hidden="true" size={13} fill="currentColor" />
        </button>
      )}
      {action === 'reset-kill' && (
        <button
          type="button"
          className="intent-tool intent-tool--reset"
          title={t('status.reset')}
          aria-label={t('status.reset')}
          onClick={onResetKill}
          disabled={!isTauriHost()}
        >
          <RotateCcw aria-hidden="true" size={16} />
        </button>
      )}
      {!listening && !transcribing && effectiveState !== 'stopped' && onToggleInk && (
        <button
          id="hud-ink-btn"
          type="button"
          className={`intent-tool relative${
            inkModeActive || inkCount > 0
              ? ' intent-tool--selected'
              : !expanded && !isWorking && !prompt.trim()
                ? ' intent-tool--secondary'
                : ''
          }`}
          title={t('ink.toggle')}
          aria-label={t('ink.toggle')}
          aria-pressed={inkModeActive}
          disabled={disabled}
          onClick={() => onToggleInk()}
        >
          <PenTool aria-hidden="true" size={15} />
          {inkCount > 0 && !inkModeActive && (
            <span className="pointer-events-none absolute -top-0.5 -right-0.5 flex h-3.5 min-w-[14px] items-center justify-center rounded-full bg-[#ff5c38] px-1 text-[9px] font-bold leading-none text-white">
              {inkCount}
            </span>
          )}
        </button>
      )}
      {!listening && !transcribing && effectiveState !== 'stopped' && onStartVoiceCall && (
        <button
          id="hud-voice-call-btn"
          type="button"
          className={`intent-tool intent-tool--voice-call${
            !expanded && !isWorking && !prompt.trim() ? ' intent-tool--secondary' : ''
          }`}
          title={t('voiceCall.start')}
          aria-label={t('voiceCall.start')}
          disabled={disabled}
          onClick={() => onStartVoiceCall()}
        >
          <AudioLines aria-hidden="true" size={16} />
        </button>
      )}
      <button
        type="button"
        className={`intent-tool ${expanded ? 'intent-tool--selected' : ''}${
          !expanded && !isWorking && !prompt.trim() && !listening && !transcribing
            ? ' intent-tool--secondary'
            : ''
        }`}
        title={expandLabel}
        aria-label={expandLabel}
        aria-expanded={expanded}
        onClick={onToggleExpand}
      >
        {expanded ? <ChevronDown aria-hidden="true" size={16} /> : <SlidersHorizontal aria-hidden="true" size={16} />}
      </button>
    </div>
  );
}
