import { Check, SlidersHorizontal, Trash2, Volume2, VolumeX } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import type {
  AssistantPreferences,
  BareModifierSummon,
  CursorSpeedPreset,
  ModelSpeedPreset,
  PointerTolerancePreset,
  TranslateFn,
  TypeWhileWorkingMode,
} from '../../lib/types';

const SPEED_OPTIONS: CursorSpeedPreset[] = ['slow', 'normal', 'fast'];
const MODEL_SPEED_OPTIONS: ModelSpeedPreset[] = ['fast', 'default', 'detailed'];
const TYPE_WHILE_WORKING_OPTIONS: TypeWhileWorkingMode[] = ['automatic', 'pause'];
const TOLERANCE_OPTIONS: PointerTolerancePreset[] = ['standard', 'sensitive', 'assistive'];
const SUMMON_OPTIONS: BareModifierSummon[] = [
  'off',
  'double-option',
  'double-command',
  'double-control',
];
const MAX_INSTRUCTIONS_CHARS = 1200;

interface AssistantPreferencesPanelProps {
  prefs: AssistantPreferences | null;
  isMacos: boolean;
  disabled: boolean;
  onSave: (next: AssistantPreferences) => Promise<void>;
  onClearMemory?: () => Promise<void>;
  t: TranslateFn;
}

export function AssistantPreferencesPanel({
  prefs,
  isMacos,
  disabled,
  onSave,
  onClearMemory,
  t,
}: AssistantPreferencesPanelProps) {
  const [instructions, setInstructions] = useState(prefs?.custom_instructions ?? '');
  const [saving, setSaving] = useState(false);
  const [clearingMemory, setClearingMemory] = useState(false);
  const [memoryClearedFlash, setMemoryClearedFlash] = useState(false);
  const [savedFlash, setSavedFlash] = useState(false);
  const [errMsg, setErrMsg] = useState<string | null>(null);
  const flashTimerRef = useRef<number | null>(null);
  const memoryTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (flashTimerRef.current !== null) {
        window.clearTimeout(flashTimerRef.current);
      }
      if (memoryTimerRef.current !== null) {
        window.clearTimeout(memoryTimerRef.current);
      }
    };
  }, []);

  useEffect(() => {
    setInstructions(prefs?.custom_instructions ?? '');
  }, [prefs?.custom_instructions]);

  const current: AssistantPreferences = {
    cursor_speed: prefs?.cursor_speed ?? 'normal',
    model_speed: prefs?.model_speed ?? 'default',
    type_while_working: prefs?.type_while_working ?? 'automatic',
    pointer_tolerance: prefs?.pointer_tolerance ?? 'standard',
    bare_modifier_summon: prefs?.bare_modifier_summon ?? (isMacos ? 'double-option' : 'off'),
    sound_cues_enabled: prefs?.sound_cues_enabled ?? true,
    custom_instructions: prefs?.custom_instructions ?? '',
  };

  const handleClearMemory = async () => {
    if (!onClearMemory || disabled || clearingMemory) return;
    setClearingMemory(true);
    setErrMsg(null);
    try {
      await onClearMemory();
      setMemoryClearedFlash(true);
      if (memoryTimerRef.current !== null) {
        window.clearTimeout(memoryTimerRef.current);
      }
      memoryTimerRef.current = window.setTimeout(() => {
        setMemoryClearedFlash(false);
        memoryTimerRef.current = null;
      }, 1800);
    } catch (err) {
      setErrMsg(String(err));
    } finally {
      setClearingMemory(false);
    }
  };

  const commit = async (next: AssistantPreferences) => {
    if (disabled || saving) return;
    setSaving(true);
    setErrMsg(null);
    setSavedFlash(false);
    try {
      await onSave(next);
      setSavedFlash(true);
      if (flashTimerRef.current !== null) {
        window.clearTimeout(flashTimerRef.current);
      }
      flashTimerRef.current = window.setTimeout(() => {
        setSavedFlash(false);
        flashTimerRef.current = null;
      }, 1800);
    } catch (err) {
      setErrMsg(String(err));
    } finally {
      setSaving(false);
    }
  };

  const dirty = instructions.trim() !== current.custom_instructions.trim();

  return (
    <section className="rounded-xl border border-slate-800/80 bg-slate-900/60 p-3 text-[11px]">
      <div className="mb-2.5 flex items-center justify-between gap-2">
        <div className="flex items-center gap-1.5 font-semibold text-slate-100">
          <SlidersHorizontal className="h-3.5 w-3.5 text-sky-400" />
          <span>{t('prefs.title')}</span>
        </div>
        {savedFlash && (
          <span className="inline-flex items-center gap-1 text-[10px] font-medium text-emerald-400">
            <Check className="h-3 w-3" />
            {t('prefs.saved')}
          </span>
        )}
      </div>

      {/* Model Speed (Global Brain Tuning Override) */}
      <div className="mb-2.5">
        <div className="mb-1 text-[10px] font-medium text-slate-400">{t('prefs.modelSpeed')}</div>
        <div className="grid grid-cols-3 gap-1 rounded-lg bg-slate-950/70 p-0.5">
          {MODEL_SPEED_OPTIONS.map((opt) => {
            const active = current.model_speed === opt;
            return (
              <button
                key={opt}
                type="button"
                disabled={disabled || saving}
                aria-pressed={active}
                onClick={() => void commit({ ...current, model_speed: opt })}
                className={`rounded-md px-2 py-1 text-[10px] font-medium transition-colors disabled:opacity-50 ${
                  active
                    ? 'bg-sky-500/25 text-sky-200 ring-1 ring-sky-400/40'
                    : 'text-slate-400 hover:text-slate-200'
                }`}
              >
                {t(`prefs.modelSpeed.${opt}`)}
              </button>
            );
          })}
        </div>
        <p className="mt-1 text-[9px] text-slate-500">
          {t(`prefs.modelSpeed.hint.${current.model_speed}`)}
        </p>
      </div>

      {/* Type While Working (Seamless HUD Steering vs Strict Pause) */}
      <div className="mb-2.5">
        <div className="mb-1 text-[10px] font-medium text-slate-400">
          {t('prefs.typeWhileWorking')}
        </div>
        <div className="grid grid-cols-2 gap-1 rounded-lg bg-slate-950/70 p-0.5">
          {TYPE_WHILE_WORKING_OPTIONS.map((opt) => {
            const active = current.type_while_working === opt;
            return (
              <button
                key={opt}
                type="button"
                disabled={disabled || saving}
                aria-pressed={active}
                onClick={() => void commit({ ...current, type_while_working: opt })}
                className={`rounded-md px-2 py-1 text-[10px] font-medium transition-colors disabled:opacity-50 ${
                  active
                    ? 'bg-sky-500/25 text-sky-200 ring-1 ring-sky-400/40'
                    : 'text-slate-400 hover:text-slate-200'
                }`}
              >
                {t(`prefs.typeWhileWorking.${opt}`)}
              </button>
            );
          })}
        </div>
        <p className="mt-1 text-[9px] text-slate-500">
          {t(`prefs.typeWhileWorking.hint.${current.type_while_working}`)}
        </p>
      </div>

      {/* AI Cursor Speed */}
      <div className="mb-2.5">
        <div className="mb-1 text-[10px] font-medium text-slate-400">{t('prefs.cursorSpeed')}</div>
        <div className="grid grid-cols-3 gap-1 rounded-lg bg-slate-950/70 p-0.5">
          {SPEED_OPTIONS.map((opt) => {
            const active = current.cursor_speed === opt;
            return (
              <button
                key={opt}
                type="button"
                disabled={disabled || saving}
                aria-pressed={active}
                onClick={() => void commit({ ...current, cursor_speed: opt })}
                className={`rounded-md px-2 py-1 text-[10px] font-medium transition-colors disabled:opacity-50 ${
                  active
                    ? 'bg-sky-500/25 text-sky-200 ring-1 ring-sky-400/40'
                    : 'text-slate-400 hover:text-slate-200'
                }`}
              >
                {t(`prefs.cursorSpeed.${opt}`)}
              </button>
            );
          })}
        </div>
      </div>

      {/* Human Takeover Sensitivity (cross-platform InputArbiter) */}
      <div className="mb-2.5">
        <div className="mb-1 text-[10px] font-medium text-slate-400">
          {t('prefs.takeoverSensitivity')}
        </div>
        <div className="grid grid-cols-3 gap-1 rounded-lg bg-slate-950/70 p-0.5">
          {TOLERANCE_OPTIONS.map((opt) => {
            const active = current.pointer_tolerance === opt;
            return (
              <button
                key={opt}
                type="button"
                disabled={disabled || saving}
                aria-pressed={active}
                onClick={() => void commit({ ...current, pointer_tolerance: opt })}
                className={`rounded-md px-2 py-1 text-[10px] font-medium transition-colors disabled:opacity-50 ${
                  active
                    ? 'bg-sky-500/25 text-sky-200 ring-1 ring-sky-400/40'
                    : 'text-slate-400 hover:text-slate-200'
                }`}
              >
                {t(`prefs.takeoverSensitivity.${opt}`)}
              </button>
            );
          })}
        </div>
        <p className="mt-1 text-[9px] text-slate-500">
          {t(`prefs.takeoverSensitivity.hint.${current.pointer_tolerance}`)}
        </p>
      </div>

      {/* Bare-Modifier Double-Tap Summon (macOS) */}
      {isMacos && (
        <div className="mb-2.5">
          <div className="mb-1 text-[10px] font-medium text-slate-400">
            {t('prefs.doubleTapSummon')}
          </div>
          <div className="grid grid-cols-2 gap-1 rounded-lg bg-slate-950/70 p-0.5">
            {SUMMON_OPTIONS.map((opt) => {
              const active = current.bare_modifier_summon === opt;
              return (
                <button
                  key={opt}
                  type="button"
                  disabled={disabled || saving}
                  aria-pressed={active}
                  onClick={() => void commit({ ...current, bare_modifier_summon: opt })}
                  className={`rounded-md px-2 py-1 text-[10px] font-medium transition-colors disabled:opacity-50 ${
                    active
                      ? 'bg-sky-500/25 text-sky-200 ring-1 ring-sky-400/40'
                      : 'text-slate-400 hover:text-slate-200'
                  }`}
                >
                  {t(`prefs.summon.${opt}`)}
                </button>
              );
            })}
          </div>
        </div>
      )}

      {/* Sound Cues Toggle */}
      <button
        type="button"
        disabled={disabled || saving}
        aria-pressed={current.sound_cues_enabled}
        onClick={() => void commit({ ...current, sound_cues_enabled: !current.sound_cues_enabled })}
        className="mb-2.5 flex w-full items-center justify-between rounded-lg border border-slate-800/80 bg-slate-950/60 px-2.5 py-1.5 text-left transition-colors hover:border-slate-700 disabled:opacity-50"
      >
        <span className="flex items-center gap-1.5 text-slate-200">
          {current.sound_cues_enabled ? (
            <Volume2 className="h-3.5 w-3.5 text-sky-400" />
          ) : (
            <VolumeX className="h-3.5 w-3.5 text-slate-500" />
          )}
          <span>{t('prefs.soundCues')}</span>
        </span>
        <span
          className={`h-4 w-7 rounded-full p-0.5 transition-colors ${
            current.sound_cues_enabled ? 'bg-sky-500' : 'sound-toggle-track--off bg-slate-700'
          }`}
        >
          <span
            className={`block h-3 w-3 rounded-full bg-[#ffffff] transition-transform ${
              current.sound_cues_enabled ? 'translate-x-3' : 'translate-x-0'
            }`}
          />
        </span>
      </button>

      {/* Custom Instructions */}
      <div>
        <div className="mb-1 flex items-center justify-between">
          <label htmlFor="matedive-custom-instructions" className="text-[10px] font-medium text-slate-400">
            {t('prefs.customInstructions')}
          </label>
          <span className="font-mono text-[9px] text-slate-500">
            {instructions.length}/{MAX_INSTRUCTIONS_CHARS}
          </span>
        </div>
        <textarea
          id="matedive-custom-instructions"
          value={instructions}
          maxLength={MAX_INSTRUCTIONS_CHARS}
          rows={3}
          disabled={disabled || saving}
          placeholder={t('prefs.customInstructionsPlaceholder')}
          onChange={(e) => setInstructions(e.target.value)}
          className="w-full resize-none rounded-lg border border-slate-800 bg-slate-950/70 px-2 py-1.5 text-[11px] leading-relaxed text-slate-100 placeholder:text-slate-500 focus:border-sky-500/60 focus:outline-none disabled:opacity-50"
        />
        <div className="mt-1 flex items-center justify-between gap-2">
          <span className="text-[9px] text-slate-500">{t('prefs.customInstructionsHint')}</span>
          <button
            type="button"
            disabled={disabled || saving || !dirty}
            onClick={() => void commit({ ...current, custom_instructions: instructions })}
            className="shrink-0 rounded-md border border-sky-500/40 bg-sky-500/15 px-2.5 py-0.5 text-[10px] font-medium text-sky-200 transition-colors hover:bg-sky-500/25 disabled:opacity-40"
          >
            {t('prefs.save')}
          </button>
        </div>
        {errMsg && <p className="mt-1 text-[10px] text-rose-400">{errMsg}</p>}
      </div>

      {/* Clear Task Memory */}
      {onClearMemory && (
        <div className="mt-2.5 flex items-center justify-between gap-2 border-t border-slate-800/80 pt-2.5">
          <span className="text-[10px] font-medium text-slate-400">{t('prefs.clearMemory')}</span>
          <button
            type="button"
            disabled={disabled || clearingMemory}
            onClick={() => void handleClearMemory()}
            className="inline-flex items-center gap-1 rounded-md border border-slate-700 bg-slate-950/70 px-2.5 py-1 text-[10px] font-medium text-slate-200 transition-colors hover:border-rose-500/50 hover:text-rose-200 disabled:opacity-40"
          >
            {memoryClearedFlash ? (
              <>
                <Check aria-hidden="true" className="h-3 w-3 text-emerald-400" />
                {t('prefs.memoryCleared')}
              </>
            ) : (
              <>
                <Trash2 aria-hidden="true" className="h-3 w-3" />
                {t('prefs.clearMemoryAction')}
              </>
            )}
          </button>
        </div>
      )}
    </section>
  );
}
