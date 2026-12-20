import { Keyboard } from 'lucide-react';
import { useState, type KeyboardEvent } from 'react';
import { isTauriHost } from '../../lib/overlayMath';
import type { AuditEvent, HotkeyStatus, TranslateFn } from '../../lib/types';

interface HotkeysPanelProps {
  hotkeys: HotkeyStatus | null;
  audits: AuditEvent[];
  auditCount: number;
  isMacos?: boolean;
  onSave: (next: {
    toggleAssistant: string;
    holdToTalk: string;
    emergencyStop: string;
  }) => Promise<void>;
  t: TranslateFn;
}

function defaultToggleChord(isMacos?: boolean): string {
  const isMac =
    isMacos ??
    (typeof navigator !== 'undefined' && /mac|iphone|ipad/i.test(navigator.platform ?? ''));
  return isMac ? 'Shift+Cmd+Space' : 'Shift+Ctrl+Space';
}

function keyFromCode(e: KeyboardEvent<HTMLInputElement>): string | null {
  const code = e.code;
  if (code.startsWith('Key') && code.length === 4) {
    return code.slice(3).toUpperCase();
  }
  if (code.startsWith('Digit') && code.length === 6) {
    return code.slice(5);
  }
  if (code === 'Space') return 'Space';
  if (code === 'Escape') return 'Esc';
  if (code === 'Enter') return 'Enter';
  if (code === 'Tab') return 'Tab';
  if (code === 'Backspace') return 'Backspace';
  if (code === 'Delete') return 'Delete';
  if (/^F([1-9]|1[0-9]|2[0-4])$/.test(code)) return code;
  if (e.key.length === 1 && /^[a-z0-9]$/i.test(e.key)) {
    return e.key.toUpperCase();
  }
  return null;
}

function captureChord(e: KeyboardEvent<HTMLInputElement>): string | null {
  if (['Shift', 'Control', 'Alt', 'Meta'].includes(e.key)) {
    return null;
  }
  const mods: string[] = [];
  if (e.metaKey) mods.push('Cmd');
  if (e.ctrlKey) mods.push('Ctrl');
  if (e.altKey) mods.push('Alt');
  if (e.shiftKey) mods.push('Shift');
  if (mods.length === 0) {
    return null;
  }
  // Reject Shift-only chords so normal typing is never hijacked globally.
  if (mods.length === 1 && mods[0] === 'Shift') {
    return null;
  }
  const key = keyFromCode(e);
  if (!key) {
    return null;
  }
  return [...mods, key].join('+');
}

export function HotkeysPanel({
  hotkeys,
  audits,
  auditCount,
  isMacos,
  onSave,
  t,
}: HotkeysPanelProps) {
  const inTauri = isTauriHost();
  const [editing, setEditing] = useState(false);
  const [busy, setBusy] = useState(false);
  const [toggleDraft, setToggleDraft] = useState('');
  const [talkDraft, setTalkDraft] = useState('');
  const [stopDraft, setStopDraft] = useState('');
  const [error, setError] = useState<string | null>(null);

  const openEditor = () => {
    setToggleDraft(hotkeys?.toggle_assistant ?? defaultToggleChord(isMacos));
    setTalkDraft(hotkeys?.hold_to_talk ?? 'Ctrl+Shift+M');
    setStopDraft(hotkeys?.emergency_stop ?? 'Alt+Shift+Esc');
    setError(null);
    setEditing(true);
  };

  const handleSave = async () => {
    setBusy(true);
    setError(null);
    try {
      await onSave({
        toggleAssistant: toggleDraft.trim(),
        holdToTalk: talkDraft.trim(),
        emergencyStop: stopDraft.trim(),
      });
      setEditing(false);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleReset = () => {
    setToggleDraft(defaultToggleChord(isMacos));
    setTalkDraft('Ctrl+Shift+M');
    setStopDraft('Alt+Shift+Esc');
    setError(null);
  };

  const bindKeyDown = (setter: (v: string) => void) => (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === 'Tab') return;
    if (e.key === 'Escape' && !e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey) {
      e.preventDefault();
      setEditing(false);
      return;
    }
    e.preventDefault();
    const chord = captureChord(e);
    if (chord) {
      setter(chord);
      setError(null);
    }
  };

  return (
    <section className="rounded-xl border border-slate-800/80 bg-slate-900/70 p-3 text-[11px]">
      <div className="mb-1.5 flex items-center justify-between gap-2">
        <h2 className="inline-flex items-center gap-1.5 font-medium text-slate-200">
          <Keyboard aria-hidden="true" className="h-3.5 w-3.5 text-sky-400" />
          {t('hotkey.title')}
        </h2>
        {!editing ? (
          <button
            type="button"
            disabled={!inTauri}
            onClick={openEditor}
            className="rounded border border-slate-700 bg-slate-950/60 px-1.5 py-0.5 text-[10px] text-slate-300 hover:border-slate-600 hover:text-white disabled:cursor-not-allowed disabled:opacity-40"
          >
            {t('hotkey.edit')}
          </button>
        ) : (
          <div className="flex items-center gap-1">
            <button
              type="button"
              disabled={busy}
              onClick={handleReset}
              className="rounded border border-slate-700 px-1.5 py-0.5 text-[10px] text-slate-400 hover:text-slate-200 disabled:opacity-40"
            >
              {t('hotkey.reset')}
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={() => setEditing(false)}
              className="rounded border border-slate-700 px-1.5 py-0.5 text-[10px] text-slate-400 hover:text-slate-200 disabled:opacity-40"
            >
              {t('hotkey.cancel')}
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={() => void handleSave()}
              className="rounded border border-sky-500/60 bg-sky-500/20 px-1.5 py-0.5 text-[10px] text-sky-200 hover:bg-sky-500/30 disabled:opacity-40"
            >
              {t('hotkey.save')}
            </button>
          </div>
        )}
      </div>

      {!editing ? (
        <div className="grid grid-cols-3 gap-1 text-[10px] text-slate-400">
          <div>
            <span className="block text-slate-500">{t('hotkey.toggle')}</span>
            <code className="text-slate-200">
              {hotkeys?.toggle_assistant ?? defaultToggleChord(isMacos)}
            </code>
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
      ) : (
        <div className="space-y-1.5">
          <p className="text-[10px] text-slate-400">{t('hotkey.pressHint')}</p>
          <div className="grid grid-cols-3 gap-1.5 text-[10px]">
            <label className="space-y-0.5">
              <span className="block text-slate-500">{t('hotkey.toggle')}</span>
              <input
                type="text"
                disabled={busy}
                value={toggleDraft}
                onKeyDown={bindKeyDown(setToggleDraft)}
                onChange={(e) => setToggleDraft(e.target.value)}
                className="w-full rounded border border-slate-700 bg-slate-950 px-1.5 py-1 font-mono text-[10px] text-slate-100 focus:border-sky-500 focus:outline-none disabled:opacity-40"
              />
            </label>
            <label className="space-y-0.5">
              <span className="block text-slate-500">{t('hotkey.talk')}</span>
              <input
                type="text"
                disabled={busy}
                value={talkDraft}
                onKeyDown={bindKeyDown(setTalkDraft)}
                onChange={(e) => setTalkDraft(e.target.value)}
                className="w-full rounded border border-slate-700 bg-slate-950 px-1.5 py-1 font-mono text-[10px] text-slate-100 focus:border-sky-500 focus:outline-none disabled:opacity-40"
              />
            </label>
            <label className="space-y-0.5">
              <span className="block text-slate-500">{t('hotkey.stop')}</span>
              <input
                type="text"
                disabled={busy}
                value={stopDraft}
                onKeyDown={bindKeyDown(setStopDraft)}
                onChange={(e) => setStopDraft(e.target.value)}
                className="w-full rounded border border-slate-700 bg-slate-950 px-1.5 py-1 font-mono text-[10px] text-slate-100 focus:border-sky-500 focus:outline-none disabled:opacity-40"
              />
            </label>
          </div>
          {error && (
            <p role="alert" className="text-[10px] text-rose-300">
              {error}
            </p>
          )}
        </div>
      )}

      {hotkeys && hotkeys.warnings.length > 0 && (
        <p className="mt-1.5 text-[10px] text-amber-300">{hotkeys.warnings.join(' · ')}</p>
      )}

      <div className="mt-3 border-t border-slate-800 pt-2">
        <h3 className="mb-1 font-medium text-slate-300">
          {t('audit.title')} ({auditCount})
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
  );
}
