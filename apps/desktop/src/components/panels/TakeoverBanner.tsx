import { Pause, Play, X } from 'lucide-react';
import type { TranslateFn } from '../../lib/types';

interface TakeoverBannerProps {
  preview: string | null;
  hasPausedTask: boolean;
  busy: boolean;
  killed: boolean;
  variant?: 'floating' | 'embedded';
  t: TranslateFn;
  onResume: () => void;
  onDismiss: () => void;
}

export function TakeoverBanner({
  preview,
  hasPausedTask,
  busy,
  killed,
  variant = 'floating',
  t,
  onResume,
  onDismiss,
}: TakeoverBannerProps) {
  return (
    <section
      className={`alert-card alert-card--takeover alert-card--${variant}`}
      role="status"
      aria-live="polite"
    >
      <header className="alert-card-header">
        <div className="alert-card-title-group">
          <span className="alert-card-dot" aria-hidden="true" />
          <Pause aria-hidden="true" size={12.5} className="shrink-0 text-sky-300" />
          <h2 className="alert-card-title">{t('takeover.title')}</h2>
        </div>
        <button
          type="button"
          className="result-icon-btn"
          disabled={busy}
          title={t('takeover.dismiss')}
          aria-label={t('takeover.dismiss')}
          onClick={onDismiss}
        >
          <X aria-hidden="true" size={13.5} />
        </button>
      </header>

      <div className="alert-card-body">
        <p className="alert-card-subtitle">{t('takeover.subtitle')}</p>
        {preview && (
          <p className="alert-card-preview" title={preview}>
            {preview}
          </p>
        )}
      </div>

      <footer className="alert-card-actions">
        {hasPausedTask && !killed && (
          <button
            type="button"
            className="alert-btn alert-btn--primary"
            disabled={busy}
            onClick={onResume}
          >
            <Play aria-hidden="true" size={12} fill="currentColor" />
            <span>{t('takeover.resume')}</span>
          </button>
        )}
        <button
          type="button"
          className="alert-btn alert-btn--ghost"
          disabled={busy}
          onClick={onDismiss}
        >
          <span>{t('takeover.dismiss')}</span>
        </button>
      </footer>
    </section>
  );
}
