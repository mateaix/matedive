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
  const [tab, setTab] = useState<TabKey>('cli');
  const shown = tab === 'custom' ? [] : filterPresetsByRegion(presets, tab);

  const tabs: Array<{ id: TabKey; label: string }> = [
    { id: 'cli', label: t('models.tabCli') },
    { id: 'local', label: t('models.tabLocal') },
    { id: 'global', label: t('models.tabGlobal') },
    { id: 'china', label: t('models.tabChina') },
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
    <div className="space-y-2 rounded-lg border border-white/10 bg-white/[0.02] p-2">
      <div className="flex flex-wrap gap-1" role="tablist" aria-label={t('models.presetGallery')}>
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
                  ? 'border-white/25 bg-white/10 text-slate-100'
                  : 'border-transparent bg-transparent text-slate-400 hover:bg-white/[0.04] hover:text-slate-200'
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
            const isCli = preset.kind === 'cli';
            const badgeText = isCli
              ? t('models.badgeCli')
              : preset.is_local
                ? t('models.badgeLocal')
                : t('models.badgeCloud');
            return (
              <button
                key={preset.id}
                type="button"
                aria-pressed={isSelected}
                onClick={() => onSelectPreset(preset)}
                className={`flex flex-col items-start rounded-md border px-2.5 py-1.5 text-left transition ${
                  isSelected
                    ? 'border-white/30 bg-white/10 text-slate-50'
                    : 'border-white/10 bg-white/[0.02] hover:border-white/20 hover:bg-white/[0.05]'
                }`}
              >
                <div className="flex w-full items-center justify-between gap-1">
                  <span className="truncate text-[10px] font-medium text-slate-100">
                    {preset.name}
                  </span>
                  <span className="shrink-0 rounded border border-white/10 bg-white/[0.04] px-1 py-0.5 text-[8px] font-medium text-slate-300">
                    {badgeText}
                  </span>
                </div>
                {!isCli && (
                  <span className="mt-0.5 w-full truncate font-mono text-[9px] text-slate-500">
                    {preset.default_model}
                  </span>
                )}
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}
