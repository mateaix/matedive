import { Eye, MousePointer2, ScanEye, ShieldCheck, LockKeyhole, Layers } from 'lucide-react';
import type { RuntimeStatus, TranslateFn } from '../../lib/types';

const MODES = [
  { id: 'dry-run', key: 'dryRun', icon: ScanEye },
  { id: 'guide', key: 'guide', icon: Eye },
  { id: 'background', key: 'background', icon: Layers },
  { id: 'drive', key: 'drive', icon: MousePointer2 },
];

interface ModeControlsProps {
  status: RuntimeStatus | null;
  attached: boolean;
  onMode: (mode: string) => void;
  onConsent: (allowed: boolean) => void;
  onKeepLocal: (enabled: boolean) => void;
  t: TranslateFn;
}

export function ModeControls({ status, attached, onMode, onConsent, onKeepLocal, t }: ModeControlsProps) {
  const disabled = !attached || !status || status.agent_busy;
  return (
    <section className="deck-card mode-controls">
      <div className="deck-section-heading"><h2>{t('deck.modeTitle')}</h2><span>{t('deck.youDecide')}</span></div>
      <div className="mode-grid" role="group" aria-label={t('status.mode')}>
        {MODES.map(({ id, key, icon: Icon }) => {
          const locked = id === 'drive' && !status?.drive_consent;
          return (
            <button
              key={id}
              type="button"
              className="mode-card"
              aria-pressed={Boolean(status && status.mode === id)}
              disabled={disabled || locked}
              title={locked ? t('mode.driveLocked') : t(`deck.mode.${key}`)}
              onClick={() => onMode(id)}
            >
              <Icon aria-hidden="true" size={16} />
              <strong>{t(`mode.${key}`)}</strong>
              <span>{t(`deck.mode.${key}`)}</span>
              {locked && <LockKeyhole aria-hidden="true" size={11} className="mode-lock" />}
            </button>
          );
        })}
      </div>
      <label className="deck-setting-row">
        <span><ShieldCheck aria-hidden="true" size={15} />{t('mode.driveConsent')}</span>
        <input type="checkbox" checked={Boolean(status?.drive_consent)} disabled={disabled} onChange={(e) => onConsent(e.target.checked)} />
      </label>
      <label className="deck-setting-row">
        <span>{t('security.keepLocal')}</span>
        <input type="checkbox" checked={Boolean(status?.keep_local)} disabled={disabled} onChange={(e) => onKeepLocal(e.target.checked)} />
      </label>
    </section>
  );
}
