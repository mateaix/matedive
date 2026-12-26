import { useEffect, useRef, useState } from 'react';
import { defersIntentSubmit } from '../lib/intentComposition';
import {
  ArrowUp,
  ChevronDown,
  Loader2,
  Mic,
  RotateCcw,
  SlidersHorizontal,
  Square,
  X,
} from 'lucide-react';
import { formatLiveProgress, hudPillAction, type InteractionState } from '../lib/interactionState';
import { isTauriHost } from '../lib/overlayMath';
import { formatElapsedSeconds } from '../lib/talkGesture';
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
  liveProgress?: LiveProgress | null;
  killed: boolean;
  listening: boolean;
  listeningMode?: VoiceListeningMode;
  transcribing?: boolean;
  voicePartial?: string;
  expanded: boolean;
  prompt: string;
  setPrompt: (value: string) => void;
  onSubmit: (text: string) => void;
  onTalk: (active: boolean) => void;
  onTalkCancel?: (discardLatched?: boolean) => void;
  onCancelTask: () => void;
  onResetKill: () => void;
  onRecenter?: () => void;
  onToggleExpand: () => void;
  t: TranslateFn;
}

const WAVE_FACTORS = [0.45, 0.8, 1.0, 0.72, 0.4];

export function HudPill({
  modeLabel, stateLabel, uiState, micLevel = 0, disabled, liveConnected, agentBusy, working = false,
  liveProgress = null, listening, listeningMode, transcribing = false, voicePartial = '', expanded, prompt,
  setPrompt, onSubmit, onTalk, onTalkCancel, onCancelTask, onResetKill, onRecenter, onToggleExpand, t,
}: HudPillProps) {
  const composing = useRef(false);
  const isWorking = Boolean(working || agentBusy);
  const progressText = isWorking ? formatLiveProgress(liveProgress, t) : null;
  const effectiveListeningMode: VoiceListeningMode =
    listeningMode ?? (listening ? 'record' : 'none');
  const isRecordingMode = effectiveListeningMode === 'record';
  const isExternalListening =
    effectiveListeningMode === 'hotkey' || effectiveListeningMode === 'live';
  const showTimer = isRecordingMode || effectiveListeningMode === 'hotkey';
  const [elapsedMs, setElapsedMs] = useState(0);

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
  return (
    <div data-tauri-drag-region className={`intent-bar intent-bar--${effectiveState}`}>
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
        <BrandIcon active className="h-9 w-9" label={t('brand.name')} />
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
              className={progressText ? 'intent-working intent-working--labeled' : 'intent-working'}
              title={progressText ? `${t('command.running')} · ${progressText}` : t('command.running')}
            >
              <Loader2 aria-hidden="true" size={14} className="shrink-0 motion-safe:animate-spin" />
              {progressText && (
                <span className="intent-working-text" aria-hidden="true">
                  {progressText}
                </span>
              )}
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
      <button type="button" className={`intent-tool ${expanded ? 'intent-tool--selected' : ''}`} title={expandLabel} aria-label={expandLabel} aria-expanded={expanded} onClick={onToggleExpand}>
        {expanded ? <ChevronDown aria-hidden="true" size={16} /> : <SlidersHorizontal aria-hidden="true" size={16} />}
      </button>
    </div>
  );
}
