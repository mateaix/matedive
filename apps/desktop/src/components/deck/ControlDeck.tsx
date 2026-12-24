import { useEffect, useId, useRef, useState, type ReactNode } from 'react';
import { Activity, Settings2, Sparkles, ShieldCheck, Mic, MicOff, Minus } from 'lucide-react';
import { BrandIcon } from '../BrandIcon';
import type { InteractionState } from '../../lib/interactionState';
import type { TranslateFn } from '../../lib/types';

const TABS = [
  { id: 'session', icon: Sparkles },
  { id: 'activity', icon: Activity },
  { id: 'settings', icon: Settings2 },
] as const;
export type DeckTab = (typeof TABS)[number]['id'];

interface ControlDeckProps {
  session: ReactNode;
  activity: ReactNode;
  settings: ReactNode;
  localeControl: ReactNode;
  state: InteractionState;
  microphoneOn: boolean;
  attached: boolean;
  keepLocal: boolean;
  updateAvailable?: boolean;
  activeTab?: DeckTab;
  onTabChange?: (tab: DeckTab) => void;
  sessionScrollSignal?: number;
  onHide?: () => void;
  t: TranslateFn;
}

export function ControlDeck(props: ControlDeckProps) {
  const { t, state, microphoneOn, attached, keepLocal } = props;
  const [internalTab, setInternalTab] = useState<DeckTab>('session');
  const tab = props.activeTab ?? internalTab;
  const setTab = (next: DeckTab) => {
    setInternalTab(next);
    props.onTabChange?.(next);
  };
  const id = useId();
  const buttons = useRef<Array<HTMLButtonElement | null>>([]);
  const sessionPanelRef = useRef<HTMLDivElement | null>(null);
  const { sessionScrollSignal } = props;

  useEffect(() => {
    if (sessionScrollSignal && sessionScrollSignal > 0) {
      const reduced = window.matchMedia?.('(prefers-reduced-motion: reduce)').matches;
      sessionPanelRef.current?.scrollTo({ top: 0, behavior: reduced ? 'auto' : 'smooth' });
    }
  }, [sessionScrollSignal]);

  return (
    <section className="control-deck" aria-label={t('deck.controls')}>
      <header className="deck-header" data-tauri-drag-region>
        <div className="deck-identity" data-tauri-drag-region>
          <BrandIcon active className="h-14 w-14" />
          <div data-tauri-drag-region>
            <h1 data-tauri-drag-region>MateDive<span className="deck-wordmark-dot">.</span></h1>
            <p className={`deck-state deck-state--${state}`} role="status">
              <span aria-hidden="true" />{t(`deck.state.${state}`)}
            </p>
          </div>
        </div>
        <div className="deck-header-actions">
          {props.localeControl}
          {props.onHide && <button type="button" className="intent-tool" title={t('window.hide')} aria-label={t('window.hide')} onClick={props.onHide}><Minus aria-hidden="true" size={16} /></button>}
        </div>
      </header>
      <div className="deck-tabs" role="tablist" aria-label={t('deck.navigation')}>
        {TABS.map(({ id: key, icon: Icon }, index) => (
          <button
            key={key}
            ref={(button) => { buttons.current[index] = button; }}
            id={`${id}-tab-${key}`}
            role="tab"
            type="button"
            aria-selected={tab === key}
            aria-controls={`${id}-panel-${key}`}
            tabIndex={tab === key ? 0 : -1}
            onClick={() => setTab(key)}
            onKeyDown={(event) => {
              const next = event.key === 'ArrowRight' ? (index + 1) % TABS.length
                : event.key === 'ArrowLeft' ? (index + TABS.length - 1) % TABS.length
                : event.key === 'Home' ? 0 : event.key === 'End' ? TABS.length - 1 : -1;
              if (next < 0) return;
              event.preventDefault();
              setTab(TABS[next].id);
              buttons.current[next]?.focus();
            }}
          >
            <Icon aria-hidden="true" size={15} />
            {t(`deck.tab.${key}`)}
            {key === 'settings' && props.updateAvailable && (
              <span
                aria-hidden="true"
                className="ml-1 inline-block h-1.5 w-1.5 rounded-full bg-emerald-400"
              />
            )}
          </button>
        ))}
      </div>
      {TABS.map(({ id: key }) => (
        <div
          key={key}
          ref={key === 'session' ? sessionPanelRef : undefined}
          className="deck-page"
          id={`${id}-panel-${key}`}
          role="tabpanel"
          aria-labelledby={`${id}-tab-${key}`}
          hidden={tab !== key}
          tabIndex={0}
        >
          {props[key]}
        </div>
      ))}
      <footer className="deck-footer">
        <span><ShieldCheck aria-hidden="true" size={13} />{t(keepLocal ? 'deck.localOnly' : 'deck.policyOn')}</span>
        <span className={microphoneOn ? 'deck-mic-on' : ''}>
          {microphoneOn ? <Mic aria-hidden="true" size={13} /> : <MicOff aria-hidden="true" size={13} />}
          {t(!attached ? 'deck.micUnknown' : microphoneOn ? 'deck.micOn' : 'deck.micOff')}
        </span>
      </footer>
    </section>
  );
}
