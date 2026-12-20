import { ArrowUpRight, CornerDownLeft, AppWindow } from 'lucide-react';
import type { TranslateFn } from '../../lib/types';

interface IntentOverviewProps {
  target: string;
  output: string;
  onDraft: (text: string) => void;
  t: TranslateFn;
}

export function IntentOverview({ target, output, onDraft, t }: IntentOverviewProps) {
  return (
    <>
      <div className="intent-hero">
        <div className="deck-eyebrow">{t('deck.eyebrow')}</div>
        <h2>{t('deck.title')}</h2>
        <p>{t('deck.subtitle')}</p>
        <div className="intent-target"><AppWindow aria-hidden="true" size={13} /><span>{target}</span></div>
      </div>
      <section className="deck-card intent-starters">
        <div className="deck-section-heading"><h2>{t('deck.startTitle')}</h2><CornerDownLeft aria-hidden="true" size={13} /></div>
        <div className="intent-suggestions">
          {['scroll', 'zoom', 'undo'].map((key) => (
            <button type="button" key={key} onClick={() => onDraft({ scroll: 'scroll down', zoom: 'zoom in', undo: 'undo' }[key]!)}>
              {t(`deck.example.${key}`)}<ArrowUpRight aria-hidden="true" size={13} />
            </button>
          ))}
        </div>
        <p className="deck-help">{t('deck.draftHint')}</p>
      </section>
      {output && <div className="deck-output" role="status">{output}</div>}
    </>
  );
}
