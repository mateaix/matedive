import { useEffect, useId, useRef } from 'react';
import { ShieldAlert } from 'lucide-react';
import type { PendingApprovalView, TranslateFn } from '../../lib/types';

interface ApprovalBannerProps {
  pending: PendingApprovalView;
  replying: boolean;
  variant?: 'floating' | 'embedded';
  t: TranslateFn;
  onReply: (confirmId: string, approved: boolean) => void;
}

function isEditableTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  const tag = target.tagName;
  return tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT' || target.isContentEditable;
}

export function ApprovalBanner({
  pending,
  replying,
  variant = 'floating',
  t,
  onReply,
}: ApprovalBannerProps) {
  const descId = useId();
  const onReplyRef = useRef(onReply);
  onReplyRef.current = onReply;

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (replying || e.isComposing || e.keyCode === 229 || e.repeat) return;
      if (isEditableTarget(e.target) || isEditableTarget(document.activeElement)) return;
      if (e.key === 'Escape') {
        onReplyRef.current(pending.confirm_id, false);
      } else if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) {
        e.preventDefault();
        onReplyRef.current(pending.confirm_id, true);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [pending.confirm_id, replying]);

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
        <p className="mt-1 text-[10px] text-amber-200/70">{t('confirm.shortcutHint')}</p>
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
