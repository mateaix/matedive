import type {
  ControlPlaneStatus,
  GovStartInfo,
  McpStartInfo,
  TranslateFn,
} from '../../lib/types';

interface ControlPlanePanelProps {
  status: ControlPlaneStatus | null;
  mcpOnceToken: McpStartInfo | null;
  govOnceToken: GovStartInfo | null;
  onDismissMcpToken: () => void;
  onDismissGovToken: () => void;
  onToggleMcp: () => void;
  onToggleGov: () => void;
  t: TranslateFn;
}

export function ControlPlanePanel({
  status,
  mcpOnceToken,
  govOnceToken,
  onDismissMcpToken,
  onDismissGovToken,
  onToggleMcp,
  onToggleGov,
  t,
}: ControlPlanePanelProps) {
  return (
    <section className="rounded-xl border border-slate-800/80 bg-slate-900/70 p-3 text-[11px]">
      <div className="mb-2 flex items-center justify-between gap-2">
        <h2 className="font-medium text-slate-200">{t('control.title')}</h2>
        {status?.audit_path && (
          <span className="truncate text-[9px] text-emerald-400">{t('control.auditFile')}</span>
        )}
      </div>
      <div className="space-y-1.5 text-[10px]">
        <div className="flex items-center justify-between gap-2 rounded-md border border-slate-800 bg-slate-950/60 px-2 py-1.5">
          <div className="min-w-0 truncate">
            <span className="font-medium text-slate-200">{t('control.mcp')}</span>{' '}
            <span className="font-mono text-slate-400">
              {status?.mcp_running && status.mcp_addr
                ? `${t('control.running')} ${status.mcp_addr}`
                : t('control.stopped')}
            </span>
          </div>
          <button
            type="button"
            onClick={onToggleMcp}
            className={`shrink-0 rounded border px-2 py-0.5 font-medium ${
              status?.mcp_running
                ? 'border-rose-500/40 bg-rose-500/15 text-rose-200 hover:bg-rose-500/25'
                : 'border-sky-500/40 bg-sky-500/15 text-sky-200 hover:bg-sky-500/25'
            }`}
          >
            {status?.mcp_running ? t('control.stop') : t('control.start')}
          </button>
        </div>
        {mcpOnceToken && (
          <div className="rounded-md border border-amber-500/40 bg-amber-500/10 p-2 font-mono text-[9px] text-amber-100">
            <div className="mb-1 flex items-center justify-between">
              <span>{t('control.tokenOnce')}</span>
              <button
                type="button"
                onClick={onDismissMcpToken}
                className="rounded border border-amber-400/40 px-1.5 py-0.5 text-amber-200"
              >
                {t('control.dismissToken')}
              </button>
            </div>
            <p className="break-all">http://{mcpOnceToken.addr}/mcp</p>
            <p className="mt-0.5 break-all">Bearer {mcpOnceToken.bearer_token}</p>
          </div>
        )}

        <div className="flex items-center justify-between gap-2 rounded-md border border-slate-800 bg-slate-950/60 px-2 py-1.5">
          <div className="min-w-0 truncate">
            <span className="font-medium text-slate-200">{t('control.governance')}</span>{' '}
            <span className="font-mono text-slate-400">
              {status?.gov_running && status.gov_addr
                ? `${t('control.running')} ${status.gov_addr}`
                : t('control.stopped')}
            </span>
          </div>
          <button
            type="button"
            onClick={onToggleGov}
            className={`shrink-0 rounded border px-2 py-0.5 font-medium ${
              status?.gov_running
                ? 'border-rose-500/40 bg-rose-500/15 text-rose-200 hover:bg-rose-500/25'
                : 'border-sky-500/40 bg-sky-500/15 text-sky-200 hover:bg-sky-500/25'
            }`}
          >
            {status?.gov_running ? t('control.stop') : t('control.start')}
          </button>
        </div>
        {govOnceToken && (
          <div className="rounded-md border border-amber-500/40 bg-amber-500/10 p-2 font-mono text-[9px] text-amber-100">
            <div className="mb-1 flex items-center justify-between">
              <span>{t('control.tokenOnce')}</span>
              <button
                type="button"
                onClick={onDismissGovToken}
                className="rounded border border-amber-400/40 px-1.5 py-0.5 text-amber-200"
              >
                {t('control.dismissToken')}
              </button>
            </div>
            <p className="break-all">http://{govOnceToken.addr}/v1/governance</p>
            <p className="mt-0.5 break-all">Bearer {govOnceToken.bearer_token}</p>
            <p className="mt-0.5 break-all">HMAC {govOnceToken.hmac_secret}</p>
          </div>
        )}
      </div>
    </section>
  );
}
