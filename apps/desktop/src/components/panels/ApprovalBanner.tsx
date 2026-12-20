import type { PendingApprovalView, TranslateFn } from '../../lib/types';

interface ApprovalBannerProps {
  pending: PendingApprovalView;
  replying: boolean;
  t: TranslateFn;
  onReply: (confirmId: string, approved: boolean) => void;
}

export function ApprovalBanner({ pending, replying, t, onReply }: ApprovalBannerProps) {
  return (
    <div className="mt-2 rounded-lg border border-amber-500/40 bg-amber-500/10 p-2 text-[10px]">
      <p className="font-semibold text-amber-200">{t('security.pendingTitle')}</p>
      <p className="mt-0.5 font-mono text-amber-100">{pending.summary}</p>
      <p className="mt-0.5 text-amber-200/80">{pending.reason}</p>
      <div className="mt-2 flex gap-1.5">
        <button
          type="button"
          disabled={replying}
          onClick={() => onReply(pending.confirm_id, true)}
          className="rounded border border-emerald-500/50 bg-emerald-500/20 px-2 py-0.5 font-medium text-emerald-200 hover:bg-emerald-500/30 disabled:opacity-50"
        >
          {t('confirm.approve')}
        </button>
        <button
          type="button"
          disabled={replying}
          onClick={() => onReply(pending.confirm_id, false)}
          className="rounded border border-rose-500/50 bg-rose-500/20 px-2 py-0.5 font-medium text-rose-200 hover:bg-rose-500/30 disabled:opacity-50"
        >
          {t('confirm.cancel')}
        </button>
      </div>
    </div>
  );
}
