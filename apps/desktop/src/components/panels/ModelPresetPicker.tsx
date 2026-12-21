import { useId, useRef, useState } from 'react';
import { filterPresetsByRegion } from '../../lib/modelHub';
import type { PresetRegion, ProviderPreset, TranslateFn } from '../../lib/types';

interface ModelPresetPickerProps {
  presets: readonly ProviderPreset[];
  selectedPresetId?: string | null;
  onSelectPreset: (preset: ProviderPreset) => void;
  onSelectCustom: () => void;
  t: TranslateFn;
}

type TabKey = PresetRegion | 'custom';

export function ModelPresetPicker({
  presets,
  selectedPresetId = null,
  onSelectPreset,
  onSelectCustom,
  t,
}: ModelPresetPickerProps) {
  const baseId = useId();
  const tabRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const [tab, setTab] = useState<TabKey>('global');
  const shown = tab === 'custom' ? [] : filterPresetsByRegion(presets, tab);

  const tabs: Array<{ id: TabKey; label: string }> = [
    { id: 'global', label: t('models.tabGlobal') },
    { id: 'china', label: t('models.tabChina') },
    { id: 'local', label: t('models.tabLocal') },
    { id: 'custom', label: t('models.tabCustom') },
  ];

  const activateTab = (idx: number, focus = false) => {
    const next = tabs[idx];
    if (!next) return;
    setTab(next.id);
    if (next.id === 'custom') onSelectCustom();
    if (focus) tabRefs.current[idx]?.focus();
  };

  return (
    <div className="space-y-2 rounded-lg border border-slate-800 bg-slate-950/70 p-2">
      <div className="flex gap-1" role="tablist" aria-label={t('models.presetGallery')}>
        {tabs.map((item, idx) => {
          const active = tab === item.id;
          return (
            <button
              key={item.id}
              ref={(el) => {
                tabRefs.current[idx] = el;
              }}
              id={`${baseId}-tab-${item.id}`}
              type="button"
              role="tab"
              aria-selected={active}
              aria-controls={item.id !== 'custom' ? `${baseId}-panel` : undefined}
              tabIndex={active ? 0 : -1}
              onClick={() => activateTab(idx)}
              onKeyDown={(e) => {
                if (e.key === 'ArrowRight') {
                  e.preventDefault();
                  activateTab((idx + 1) % tabs.length, true);
                } else if (e.key === 'ArrowLeft') {
                  e.preventDefault();
                  activateTab((idx - 1 + tabs.length) % tabs.length, true);
                } else if (e.key === 'Home') {
                  e.preventDefault();
                  activateTab(0, true);
                } else if (e.key === 'End') {
                  e.preventDefault();
                  activateTab(tabs.length - 1, true);
                }
              }}
              className={`rounded-md border px-2 py-1 text-[10px] font-medium transition ${
                active
                  ? 'border-sky-500/50 bg-sky-500/20 text-sky-200'
                  : 'border-slate-800 bg-slate-900/60 text-slate-400 hover:text-slate-200'
              }`}
            >
              {item.label}
            </button>
          );
        })}
      </div>
      {tab !== 'custom' && (
        <div
          id={`${baseId}-panel`}
          role="tabpanel"
          aria-labelledby={`${baseId}-tab-${tab}`}
          className="grid grid-cols-2 gap-1.5"
        >
          {shown.map((preset) => {
            const isSelected = selectedPresetId === preset.id;
            return (
              <button
                key={preset.id}
                type="button"
                aria-pressed={isSelected}
                onClick={() => onSelectPreset(preset)}
                className={`flex flex-col items-start rounded-md border px-2 py-1.5 text-left transition ${
                  isSelected
                    ? 'border-sky-400 bg-sky-500/15 ring-1 ring-sky-400/40'
                    : 'border-slate-800 bg-slate-900/80 hover:border-sky-500/40 hover:bg-slate-800/80'
                }`}
              >
                <div className="flex w-full items-center justify-between gap-1">
                  <span className="truncate text-[10px] font-medium text-slate-100">
                    {preset.name}
                  </span>
                  <span
                    className={`shrink-0 rounded px-1 py-0.5 text-[8px] font-medium ${
                      preset.is_local
                        ? 'bg-emerald-500/15 text-emerald-300'
                        : 'bg-sky-500/15 text-sky-300'
                    }`}
                  >
                    {preset.is_local ? t('models.badgeLocal') : t('models.badgeCloud')}
                  </span>
                </div>
                <span className="mt-0.5 w-full truncate font-mono text-[9px] text-slate-500">
                  {preset.default_model}
                </span>
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}
