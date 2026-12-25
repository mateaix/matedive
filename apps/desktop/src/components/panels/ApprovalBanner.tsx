import { useId } from 'react';
import { ShieldAlert } from 'lucide-react';
import type { PendingApprovalView, TranslateFn } from '../../lib/types';

interface ApprovalBannerProps {
  pending: PendingApprovalView;
  replying: boolean;
  variant?: 'floating' | 'embedded';
  t: TranslateFn;
  onReply: (confirmId: string, approved: boolean) => void;
}

export function ApprovalBanner({
  pending,
  replying,
  variant = 'floating',
  t,
  onReply,
}: ApprovalBannerProps) {
  const descId = useId();
  return (
    <section
      className={`alert-card alert-card--approval alert-card--${variant}`}
      role="alertdialog"
      aria-modal="false"
      aria-live="assertive"
      aria-label={t('security.pendingTitle')}
      aria-describedby={descId}
    >
      <header className="alert-card-header">
        <div className="alert-card-title-group">
          <span className="alert-card-dot" aria-hidden="true" />
          <ShieldAlert aria-hidden="true" size={13} className="shrink-0 text-amber-300" />
          <h2 className="alert-card-title">{t('security.pendingTitle')}</h2>
        </div>
      </header>

      <div id={descId} className="alert-card-body">
        <p className="alert-card-preview alert-card-preview--mono">{pending.summary}</p>
        {pending.reason && <p className="alert-card-subtitle">{pending.reason}</p>}
      </div>

      <footer className="alert-card-actions">
        <button
          type="button"
          className="alert-btn alert-btn--primary"
          disabled={replying}
          onClick={() => onReply(pending.confirm_id, true)}
        >
          {t('confirm.approve')}
        </button>
        <button
          type="button"
          className="alert-btn alert-btn--danger"
          disabled={replying}
          onClick={() => onReply(pending.confirm_id, false)}
        >
          {t('confirm.cancel')}
        </button>
      </footer>
    </section>
  );
}
