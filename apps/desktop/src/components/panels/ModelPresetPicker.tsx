import { useState } from 'react';
import { filterPresetsByRegion } from '../../lib/modelHub';
import type { PresetRegion, ProviderPreset, TranslateFn } from '../../lib/types';

interface ModelPresetPickerProps {
  presets: readonly ProviderPreset[];
  onSelectPreset: (preset: ProviderPreset) => void;
  onSelectCustom: () => void;
  t: TranslateFn;
}

type TabKey = PresetRegion | 'custom';

export function ModelPresetPicker({
  presets,
  onSelectPreset,
  onSelectCustom,
  t,
}: ModelPresetPickerProps) {
  const [tab, setTab] = useState<TabKey>('global');
  const shown = tab === 'custom' ? [] : filterPresetsByRegion(presets, tab);

  const tabs: Array<{ id: TabKey; label: string }> = [
    { id: 'global', label: t('models.tabGlobal') },
    { id: 'china', label: t('models.tabChina') },
    { id: 'local', label: t('models.tabLocal') },
    { id: 'custom', label: t('models.tabCustom') },
  ];

  return (
    <div className="space-y-2 rounded-lg border border-slate-800 bg-slate-950/70 p-2">
      <div className="flex gap-1" role="tablist" aria-label={t('models.presetGallery')}>
        {tabs.map((item) => {
          const active = tab === item.id;
          return (
            <button
              key={item.id}
              type="button"
              role="tab"
              aria-selected={active}
              onClick={() => {
                setTab(item.id);
                if (item.id === 'custom') onSelectCustom();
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
        <div className="grid grid-cols-2 gap-1.5">
          {shown.map((preset) => (
            <button
              key={preset.id}
              type="button"
              onClick={() => onSelectPreset(preset)}
              className="flex flex-col items-start rounded-md border border-slate-800 bg-slate-900/80 px-2 py-1.5 text-left transition hover:border-sky-500/40 hover:bg-slate-800/80"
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
          ))}
        </div>
      )}
    </div>
  );
}
