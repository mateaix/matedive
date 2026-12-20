import {
  ChevronUp,
  Mic,
  Minimize2,
  OctagonX,
  RotateCcw,
  Send,
  SlidersHorizontal,
} from 'lucide-react';
import { stateColor, type BuddyVisualState } from '../lib/overlayMath';
import type { TranslateFn } from '../lib/types';

export interface HudPillProps {
  visualState: BuddyVisualState;
  modeLabel: string;
  liveConnected: boolean;
  agentBusy: boolean;
  killed: boolean;
  listening: boolean;
  attached: boolean;
  expanded: boolean;
  prompt: string;
  setPrompt: (value: string) => void;
  onSubmit: (text: string) => void;
  onTalk: (active: boolean) => void;
  onToggleKill: () => void;
  onToggleExpand: () => void;
  onHide: () => void;
  t: TranslateFn;
}

export function HudPill({
  visualState,
  modeLabel,
  liveConnected,
  agentBusy,
  killed,
  listening,
  attached,
  expanded,
  prompt,
  setPrompt,
  onSubmit,
  onTalk,
  onToggleKill,
  onToggleExpand,
  onHide,
  t,
}: HudPillProps) {
  const accent = stateColor(visualState);
  const pulsing =
    visualState === 'working' || visualState === 'thinking' || visualState === 'listening';

  return (
    <div
      data-tauri-drag-region
      className="flex h-[56px] shrink-0 items-center gap-2 rounded-full border border-slate-700/75 bg-slate-950/92 px-2.5 shadow-2xl backdrop-blur-xl"
    >
      <div
        data-tauri-drag-region
        title={t('brand.name')}
        className="relative flex h-8 w-8 shrink-0 items-center justify-center rounded-full"
        style={{
          backgroundColor: `${accent}24`,
          border: `1px solid ${accent}88`,
        }}
      >
        <span
          className={`pointer-events-none h-3 w-3 rounded-full ${pulsing ? 'animate-pulse' : ''}`}
          style={{ backgroundColor: accent }}
        />
        {liveConnected && (
          <span
            aria-label={t('live.connected')}
            className="pointer-events-none absolute -right-0.5 -bottom-0.5 h-2.5 w-2.5 rounded-full border border-slate-950 bg-emerald-400"
          />
        )}
      </div>

      <span
        data-tauri-drag-region
        className="inline-flex shrink-0 rounded-full border border-slate-700/80 bg-slate-900/90 px-2 py-0.5 text-[10px] font-medium text-slate-300"
      >
        {modeLabel}
      </span>

      <form
        onSubmit={(e) => {
          e.preventDefault();
          onSubmit(prompt);
        }}
        className="flex min-w-0 flex-1 items-center gap-1.5"
      >
        <input
          value={prompt}
          onChange={(e) => setPrompt(e.target.value)}
          placeholder={agentBusy ? t('hud.steerPlaceholder') : t('command.placeholder')}
          className={`min-w-0 flex-1 rounded-full border bg-slate-900/90 px-3 py-1.5 text-xs text-slate-100 placeholder:text-slate-500 focus:outline-none ${
            agentBusy
              ? 'border-sky-400/70 ring-1 ring-sky-400/40 focus:border-sky-300'
              : 'border-slate-700/80 focus:border-sky-500'
          }`}
        />
        <button
          type="submit"
          title={agentBusy ? t('hud.steer') : t('command.run')}
          aria-label={agentBusy ? t('hud.steer') : t('command.run')}
          className={`flex h-7 shrink-0 items-center gap-1 rounded-full px-2.5 text-[11px] font-semibold transition ${
            agentBusy
              ? 'bg-sky-400 text-slate-950 hover:bg-sky-300'
              : 'bg-sky-500 text-slate-950 hover:bg-sky-400'
          }`}
        >
          <Send className="h-3 w-3" />
          <span>{agentBusy ? t('hud.steer') : t('command.run')}</span>
        </button>
      </form>

      <button
        type="button"
        title={t('command.talk')}
        aria-label={t('command.talk')}
        onPointerDown={(e) => {
          e.currentTarget.setPointerCapture(e.pointerId);
          onTalk(true);
        }}
        onPointerUp={() => onTalk(false)}
        onPointerCancel={() => onTalk(false)}
        onBlur={() => onTalk(false)}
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
        className={`flex h-7 w-7 shrink-0 items-center justify-center rounded-full border transition ${
          listening
            ? 'border-emerald-400 bg-emerald-500/25 text-emerald-300'
            : 'border-slate-700/80 bg-slate-900 text-slate-300 hover:border-slate-500 hover:text-white'
        }`}
      >
        <Mic className="h-3.5 w-3.5" />
      </button>

      <button
        type="button"
        title={killed ? t('status.reset') : t('status.stop')}
        aria-label={killed ? t('status.reset') : t('status.stop')}
        onClick={onToggleKill}
        className={`flex h-7 w-7 shrink-0 items-center justify-center rounded-full border transition ${
          killed
            ? 'border-emerald-400/60 bg-emerald-500/20 text-emerald-300 hover:bg-emerald-500/30'
            : 'border-rose-400/60 bg-rose-500/20 text-rose-300 hover:bg-rose-500/35'
        }`}
      >
        {killed ? <RotateCcw className="h-3.5 w-3.5" /> : <OctagonX className="h-3.5 w-3.5" />}
      </button>

      <button
        type="button"
        aria-expanded={expanded}
        title={expanded ? t('hud.collapse') : t('hud.expand')}
        aria-label={expanded ? t('hud.collapse') : t('hud.expand')}
        onClick={onToggleExpand}
        className={`flex h-7 w-7 shrink-0 items-center justify-center rounded-full border transition ${
          expanded
            ? 'border-sky-400/70 bg-sky-500/20 text-sky-200'
            : 'border-slate-700/80 bg-slate-900 text-slate-300 hover:border-slate-500 hover:text-white'
        }`}
      >
        {expanded ? (
          <ChevronUp className="h-3.5 w-3.5" />
        ) : (
          <SlidersHorizontal className="h-3.5 w-3.5" />
        )}
      </button>

      {attached && (
        <button
          type="button"
          title={t('window.hide')}
          aria-label={t('window.hide')}
          onClick={onHide}
          className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full border border-slate-800 bg-slate-900 text-slate-400 hover:border-slate-600 hover:text-white"
        >
          <Minimize2 className="h-3.5 w-3.5" />
        </button>
      )}
    </div>
  );
}
