import { useRef } from 'react';
import { defersIntentSubmit } from '../lib/intentComposition';
import {
  ArrowUp,
  ChevronDown,
  Loader2,
  Mic,
  OctagonX,
  RotateCcw,
  SlidersHorizontal,
} from 'lucide-react';
import { isTauriHost } from '../lib/overlayMath';
import type { TranslateFn } from '../lib/types';
import { BrandIcon } from './BrandIcon';

export interface HudPillProps {
  modeLabel: string;
  stateLabel: string;
  disabled: boolean;
  liveConnected: boolean;
  agentBusy: boolean;
  working?: boolean;
  killed: boolean;
  listening: boolean;
  expanded: boolean;
  prompt: string;
  setPrompt: (value: string) => void;
  onSubmit: (text: string) => void;
  onTalk: (active: boolean) => void;
  onTalkCancel?: () => void;
  onToggleKill: () => void;
  onToggleExpand: () => void;
  t: TranslateFn;
}

export function HudPill({
  modeLabel, stateLabel, disabled, liveConnected, agentBusy, working = false, killed,
  listening, expanded, prompt, setPrompt, onSubmit, onTalk, onTalkCancel,
  onToggleKill, onToggleExpand, t,
}: HudPillProps) {
  const composing = useRef(false);
  const isWorking = Boolean(working || agentBusy);
  const submitLabel = agentBusy ? t('hud.steer') : t('command.run');
  const stopLabel = killed ? t('status.reset') : t('status.stop');
  const expandLabel = expanded ? t('hud.collapse') : t('hud.expand');
  const triggerSubmit = (forceFromButton = false) => {
    if (disabled) return;
    if (forceFromButton) composing.current = false;
    if (composing.current) return;
    if (!prompt.trim()) return;
    onSubmit(prompt);
  };
  return (
    <div data-tauri-drag-region className="intent-bar">
      <div data-tauri-drag-region className="intent-bar-identity" title={`${t('brand.name')} · ${stateLabel} · ${modeLabel}${liveConnected ? ' · Live' : ''}`}>
        <BrandIcon active className="h-9 w-9" label={t('brand.name')} />
        <span className="sr-only" role="status">{stateLabel} · {modeLabel}</span>
      </div>
      <div className="intent-input">
        <input
          id="matedive-intent"
          aria-label={agentBusy ? t('hud.steerPlaceholder') : t('command.placeholder')}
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
          placeholder={agentBusy ? t('hud.steerPlaceholder') : isWorking ? t('command.running') : t('deck.inputPlaceholder')}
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
            className="intent-working"
            role={expanded ? undefined : 'status'}
            aria-hidden={expanded ? true : undefined}
            title={t('command.running')}
          >
            <Loader2 aria-hidden="true" size={15} className="animate-spin" />
            {!expanded && <span className="sr-only">{t('command.running')}</span>}
          </span>
        ) : null}
      </div>
      <button
        type="button"
        className={`intent-tool ${listening ? 'intent-tool--listening' : ''}`}
        title={t('command.talk')}
        aria-label={t('command.talk')}
        aria-pressed={listening}
        disabled={disabled && !listening}
        onPointerDown={(e) => {
          e.stopPropagation();
          try {
            e.currentTarget.setPointerCapture(e.pointerId);
          } catch {
            // Pointer capture can throw on synthetic or cancelled events in WebKit.
          }
          onTalk(true);
        }}
        onPointerUp={(e) => {
          e.stopPropagation();
          onTalk(false);
        }}
        onPointerCancel={() => {
          if (onTalkCancel) onTalkCancel();
        }}
        onKeyDown={(e) => {
          if ((e.key === ' ' || e.key === 'Enter') && !e.repeat) {
            e.preventDefault();
            onTalk(true);
          }
        }}
        onKeyUp={(e) => {
          if (e.key === ' ' || e.key === 'Enter') {
            e.preventDefault();
            onTalk(false);
          }
        }}
      ><Mic aria-hidden="true" size={16} /></button>
      <button type="button" className={`intent-tool ${killed ? 'intent-tool--reset' : agentBusy || listening || liveConnected ? 'intent-tool--stop' : 'intent-tool--quiet-stop'}`} title={stopLabel} aria-label={stopLabel} onClick={onToggleKill} disabled={!isTauriHost()}>
        {killed ? <RotateCcw aria-hidden="true" size={16} /> : <OctagonX aria-hidden="true" size={17} />}
      </button>
      <button type="button" className={`intent-tool ${expanded ? 'intent-tool--selected' : ''}`} title={expandLabel} aria-label={expandLabel} aria-expanded={expanded} onClick={onToggleExpand}>
        {expanded ? <ChevronDown aria-hidden="true" size={16} /> : <SlidersHorizontal aria-hidden="true" size={16} />}
      </button>
    </div>
  );
}
