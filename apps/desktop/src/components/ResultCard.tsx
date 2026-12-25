import { useEffect, useId, useRef, useState } from 'react';
import {
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  Loader2,
  Maximize2,
  RotateCcw,
  X,
} from 'lucide-react';
import {
  parseInlineSegments,
  parseResultBlocks,
  type DialogResult,
  type DialogResultKind,
} from '../lib/dialogResult';
import type { TranslateFn } from '../lib/types';

export interface ResultCardProps {
  result: DialogResult | null;
  working?: boolean;
  workingText?: string | null;
  variant: 'floating' | 'embedded';
  action?: { label: string; onClick: () => void } | null;
  disableRerun?: boolean;
  onDismiss?: () => void;
  onRerun?: (prompt: string) => void;
  onOpenWorkspace?: () => void;
  onPauseAutoDismiss?: (paused: boolean) => void;
  t: TranslateFn;
}

const KICKER_KEYS: Record<DialogResultKind, string> = {
  reply: 'result.kicker.reply',
  instant: 'result.kicker.instant',
  'dry-run': 'result.kicker.dryRun',
  transcript: 'result.kicker.transcript',
  working: 'result.kicker.working',
  stopped: 'result.kicker.stopped',
  confirm: 'result.kicker.confirm',
  error: 'result.kicker.error',
};

function renderInline(text: string, keyPrefix: string) {
  return parseInlineSegments(text).map((seg, idx) => {
    const key = `${keyPrefix}-${idx}`;
    if (seg.kind === 'strong') {
      return (
        <strong key={key} className="result-strong">
          {seg.value}
        </strong>
      );
    }
    if (seg.kind === 'code') {
      return (
        <code key={key} className="result-code">
          {seg.value}
        </code>
      );
    }
    return <span key={key}>{seg.value}</span>;
  });
}

async function copyTextSafe(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // Fall through to legacy textarea copy.
  }
  const previousActive = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  try {
    const ta = document.createElement('textarea');
    ta.value = text;
    ta.setAttribute('readonly', '');
    ta.style.position = 'fixed';
    ta.style.opacity = '0';
    ta.style.pointerEvents = 'none';
    document.body.appendChild(ta);
    ta.select();
    const ok = document.execCommand('copy');
    document.body.removeChild(ta);
    previousActive?.focus({ preventScroll: true });
    return ok;
  } catch {
    previousActive?.focus({ preventScroll: true });
    return false;
  }
}

export function ResultCard({
  result,
  working = false,
  workingText = null,
  variant,
  action = null,
  disableRerun = false,
  onDismiss,
  onRerun,
  onOpenWorkspace,
  onPauseAutoDismiss,
  t,
}: ResultCardProps) {
  const [copied, setCopied] = useState(false);
  const [detailsOpen, setDetailsOpen] = useState(false);
  const [hovered, setHovered] = useState(false);
  const [focused, setFocused] = useState(false);
  const copyTimerRef = useRef<number | null>(null);
  const detailsId = useId();
  const resultId = result?.id ?? null;

  useEffect(() => {
    setCopied(false);
    setDetailsOpen(false);
    if (copyTimerRef.current !== null) {
      window.clearTimeout(copyTimerRef.current);
      copyTimerRef.current = null;
    }
  }, [resultId]);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  useEffect(() => {
    onPauseAutoDismiss?.(hovered || focused || detailsOpen);
  }, [hovered, focused, detailsOpen, resultId, onPauseAutoDismiss]);

  useEffect(() => {
    return () => {
      onPauseAutoDismiss?.(false);
    };
  }, [onPauseAutoDismiss]);

  if (!working && !result) return null;

  const isWorking = working;
  const kind: DialogResultKind = isWorking ? 'working' : (result?.kind ?? 'reply');
  const tone = !isWorking && result?.tone === 'error' ? 'error' : 'info';
  const bodyText = isWorking ? (workingText || t('command.running')) : (result?.text ?? '');
  const blocks = isWorking ? [] : parseResultBlocks(bodyText);
  const details = !isWorking ? (result?.details ?? []) : [];
  const hasMetaInstant = !isWorking && Boolean(result?.meta?.instant);
  const metaTurns = !isWorking ? (result?.meta?.turns ?? 0) : 0;
  const showTurnsBadge = !hasMetaInstant && metaTurns > 0;
  const showPrompt = !isWorking && Boolean(result?.prompt) && kind !== 'transcript';
  const canCopy = !isWorking && bodyText.length > 0;
  const canRerun = !isWorking && Boolean(result?.prompt && onRerun);
  const canOpenWorkspace = variant === 'floating' && Boolean(onOpenWorkspace);
  const canDismiss = Boolean(onDismiss && (!isWorking || variant === 'floating'));

  const modifierClass = isWorking
    ? 'result-card--working'
    : tone === 'error'
      ? 'result-card--error'
      : `result-card--${kind}`;

  const handleCopy = async () => {
    if (!canCopy) return;
    const ok = await copyTextSafe(bodyText);
    if (!ok) return;
    setCopied(true);
    if (copyTimerRef.current !== null) {
      window.clearTimeout(copyTimerRef.current);
    }
    copyTimerRef.current = window.setTimeout(() => {
      setCopied(false);
      copyTimerRef.current = null;
    }, 1800);
  };

  return (
    <article
      className={`result-card result-card--${variant} ${modifierClass}`}
      role={!isWorking && tone === 'error' ? 'alert' : 'status'}
      aria-live={!isWorking && tone === 'error' ? 'assertive' : 'polite'}
      onMouseEnter={() => setHovered(true)}
      onMouseLeave={() => setHovered(false)}
      onFocusCapture={() => setFocused(true)}
      onBlurCapture={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node | null)) {
          setFocused(false);
        }
      }}
    >
      <header className="result-card-header">
        <div className="result-card-kicker-group">
          {isWorking ? (
            <Loader2
              aria-hidden="true"
              size={12}
              className="shrink-0 text-sky-300 motion-safe:animate-spin"
            />
          ) : (
            <span className="result-card-dot" aria-hidden="true" />
          )}
          <span className="result-card-kicker">{t(KICKER_KEYS[kind])}</span>
          {hasMetaInstant && (
            <span className="result-card-badge">{t('result.instantBadge')}</span>
          )}
          {showTurnsBadge && (
            <span className="result-card-badge">
              {t('result.turns', { count: metaTurns })}
            </span>
          )}
        </div>
        <div className="result-card-actions">
          {canCopy && (
            <button
              type="button"
              className="result-icon-btn"
              title={copied ? t('result.copied') : t('result.copy')}
              aria-label={copied ? t('result.copied') : t('result.copy')}
              onClick={() => void handleCopy()}
            >
              {copied ? (
                <Check aria-hidden="true" size={13} className="text-emerald-300" />
              ) : (
                <Copy aria-hidden="true" size={13} />
              )}
            </button>
          )}
          {canRerun && result?.prompt && onRerun && (
            <button
              type="button"
              className="result-icon-btn"
              disabled={disableRerun}
              title={t('result.rerun')}
              aria-label={t('result.rerun')}
              onClick={() => onRerun(result.prompt!)}
            >
              <RotateCcw aria-hidden="true" size={13} />
            </button>
          )}
          {canOpenWorkspace && onOpenWorkspace && (
            <button
              type="button"
              className="result-icon-btn"
              title={t('result.openDeck')}
              aria-label={t('result.openDeck')}
              onClick={onOpenWorkspace}
            >
              <Maximize2 aria-hidden="true" size={12.5} />
            </button>
          )}
          {canDismiss && onDismiss && (
            <button
              type="button"
              className="result-icon-btn"
              title={t('result.dismiss')}
              aria-label={t('result.dismiss')}
              onClick={onDismiss}
            >
              <X aria-hidden="true" size={13.5} />
            </button>
          )}
        </div>
      </header>

      {showPrompt && result?.prompt && (
        <p className="result-card-prompt" title={result.prompt}>
          {result.prompt}
        </p>
      )}

      <div className="result-card-body select-text">
        {isWorking ? (
          <p className="result-paragraph">{bodyText}</p>
        ) : (
          blocks.map((block, bIdx) => {
            if (block.kind === 'heading') {
              return (
                <h3 key={`h-${bIdx}`} className="result-heading">
                  {renderInline(block.text, `h-${bIdx}`)}
                </h3>
              );
            }
            if (block.kind === 'list') {
              const ListTag = block.ordered ? 'ol' : 'ul';
              return (
                <ListTag
                  key={`l-${bIdx}`}
                  className={block.ordered ? 'result-list result-list--ordered' : 'result-list'}
                >
                  {block.items.map((item, iIdx) => (
                    <li key={`li-${bIdx}-${iIdx}`}>
                      {renderInline(item, `li-${bIdx}-${iIdx}`)}
                    </li>
                  ))}
                </ListTag>
              );
            }
            return (
              <p key={`p-${bIdx}`} className="result-paragraph">
                {block.text.split('\n').map((line, lIdx) => (
                  <span key={`ln-${bIdx}-${lIdx}`}>
                    {lIdx > 0 && <br />}
                    {renderInline(line, `ln-${bIdx}-${lIdx}`)}
                  </span>
                ))}
              </p>
            );
          })
        )}
      </div>

      {details.length > 0 && (
        <div className="result-steps">
          <button
            type="button"
            className="result-steps-toggle"
            aria-expanded={detailsOpen}
            aria-controls={detailsId}
            onClick={() => setDetailsOpen((prev) => !prev)}
          >
            {detailsOpen ? (
              <ChevronDown aria-hidden="true" size={12} />
            ) : (
              <ChevronRight aria-hidden="true" size={12} />
            )}
            <span>{t('result.steps', { count: details.length })}</span>
          </button>
          {detailsOpen && (
            <ol id={detailsId} className="result-steps-list">
              {details.map((step, idx) => (
                <li key={`s-${idx}`}>{step}</li>
              ))}
            </ol>
          )}
        </div>
      )}

      {!isWorking && action && (
        <div className="result-card-footer">
          <button
            type="button"
            className={
              tone === 'error'
                ? 'deck-output-action'
                : 'result-action-btn'
            }
            onClick={action.onClick}
          >
            {action.label}
          </button>
        </div>
      )}
    </article>
  );
}
