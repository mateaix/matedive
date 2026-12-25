import { useEffect, useRef, useState } from 'react';
import { ArrowRight, Copy, Download } from 'lucide-react';
import { labels } from './catalog-data.js';
import { homeCopy } from './home-content.js';
import { guideURL } from './routes.js';

function summarizeLead(lead) {
  const clean = lead
    .replace(/!\[[^\]]*\]\([^)]+\)/g, '')
    .replace(/\[([^\]]+)\]\([^)]+\)/g, '$1')
    .replace(/[`*]/g, '')
    .replace(/\s+/g, ' ')
    .trim();
  return clean.length > 96 ? clean.slice(0, 95).trimEnd() + '…' : clean;
}

const HERO_INSTALL_CMD =
  'curl -fsSL https://raw.githubusercontent.com/mateaix/matedive/main/scripts/install.sh | sh';

export function Home({ lang, pages }) {
  const copy = homeCopy[lang] || homeCopy.en;
  const copyFailLabel = (labels[lang] || labels.en).split('|')[21];
  const [modeIdx, setModeIdx] = useState(3);
  const [installIdx, setInstallIdx] = useState(0);
  const [copyState, setCopyState] = useState('idle');
  const [copyTarget, setCopyTarget] = useState(null);
  const timerRef = useRef(null);

  useEffect(() => () => clearTimeout(timerRef.current), []);

  const handleCopy = async (text, target) => {
    setCopyTarget(target);
    try {
      await navigator.clipboard.writeText(text);
      setCopyState('ok');
    } catch {
      setCopyState('fail');
    }
    clearTimeout(timerRef.current);
    timerRef.current = setTimeout(() => {
      setCopyState('idle');
      setCopyTarget(null);
    }, 1600);
  };

  return (
    <article className="landing" id="content" tabIndex={-1}>
      <section className="hero">
        <div className="hero-pill">{copy.badge}</div>
        <h1>{copy.headline}</h1>
        <p className="lead">{copy.lead}</p>
        <div className="hero-actions">
          <a
            className="btn-primary"
            href="https://github.com/mateaix/matedive/releases/tag/v0.1.0"
            target="_blank"
            rel="noopener noreferrer"
          >
            <Download />
            {copy.ctaDownload}
          </a>
          <a className="btn-secondary" href={guideURL(lang, 'install')}>
            {copy.ctaInstall}
            <ArrowRight />
          </a>
        </div>
        <div className="home-code hero-install-cmd" role="group" aria-label={copy.heroInstallLabel}>
          <code tabIndex={0}>{HERO_INSTALL_CMD}</code>
          <button
            type="button"
            data-copy={HERO_INSTALL_CMD}
            data-copy-label={copy.copyLabel}
            data-copied-label={copy.copiedLabel}
            aria-live="polite"
            onClick={() => handleCopy(HERO_INSTALL_CMD, 'hero')}
          >
            <Copy />
            {copyTarget === 'hero' && copyState === 'ok'
              ? copy.copiedLabel
              : copyTarget === 'hero' && copyState === 'fail'
                ? copyFailLabel
                : copy.copyLabel}
          </button>
        </div>
        <p className="hero-trust">{copy.heroTrust}</p>
      </section>

      <figure className="demo-frame">
        <video
          src="./media/matedive-demo.mp4"
          poster="./media/matedive-demo-poster.jpg"
          width="1280"
          height="720"
          autoPlay
          muted
          loop
          playsInline
          controls
          preload="metadata"
          aria-label={copy.demoAlt}
        />
        <figcaption className="demo-caption">{copy.demoCaption}</figcaption>
      </figure>

      <section className="home-section">
        <h2>{copy.pillarsTitle}</h2>
        <p className="section-sub">{copy.pillarsSub}</p>
        <div className="pillars">
          {copy.pillars.map(([title, body]) => (
            <div className="pillar-card" key={title}>
              <h3>{title}</h3>
              <p>{body}</p>
            </div>
          ))}
        </div>
      </section>

      <section className="home-section" aria-labelledby="compare-heading">
        <h2 id="compare-heading">{copy.compareTitle}</h2>
        <p className="section-sub">{copy.compareSub}</p>
        <div className="compare-shell" tabIndex={0} role="region" aria-label={copy.compareTitle}>
          <table className="compare-table">
            <thead>
              <tr>
                {copy.compareCols.map((col, idx) => (
                  <th
                    key={col}
                    scope="col"
                    className={idx === 1 ? 'is-featured' : undefined}
                  >
                    {col}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {copy.compareRows.map(([dim, matedive, skydive, freefall]) => (
                <tr key={dim}>
                  <th scope="row">{dim}</th>
                  <td className="is-featured">{matedive}</td>
                  <td>{skydive}</td>
                  <td>{freefall}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </section>

      <section className="home-section" data-tabs="modes">
        <h2 id="modes-heading">{copy.modesTitle}</h2>
        <p className="section-sub">{copy.modesSub}</p>
        <div className="tabs-shell">
          <div className="tab-bar" role="tablist" aria-labelledby="modes-heading">
            {copy.modes.map(([id, label], i) => (
              <button
                key={id}
                id={`modes-tab-${i}`}
                type="button"
                role="tab"
                data-tab-btn={String(i)}
                aria-selected={modeIdx === i}
                aria-controls={`modes-panel-${i}`}
                tabIndex={modeIdx === i ? 0 : -1}
                onClick={() => setModeIdx(i)}
              >
                {label}
              </button>
            ))}
          </div>
          {copy.modes.map(([id, label, meta, desc], i) => (
            <div
              key={id}
              id={`modes-panel-${i}`}
              className="tab-panel"
              role="tabpanel"
              aria-labelledby={`modes-tab-${i}`}
              data-tab-panel={String(i)}
              hidden={modeIdx !== i}
            >
              <span className="mode-meta">{meta}</span>
              <p>
                <strong>{label}</strong> — {desc}
              </p>
            </div>
          ))}
        </div>
      </section>

      <section className="home-section" data-tabs="install">
        <h2 id="install-heading">{copy.installTitle}</h2>
        <p className="section-sub">{copy.installSub}</p>
        <div className="tabs-shell">
          <div className="tab-bar" role="tablist" aria-labelledby="install-heading">
            {copy.installTabs.map(([id, label], i) => (
              <button
                key={id}
                id={`install-tab-${i}`}
                type="button"
                role="tab"
                data-tab-btn={String(i)}
                aria-selected={installIdx === i}
                aria-controls={`install-panel-${i}`}
                tabIndex={installIdx === i ? 0 : -1}
                onClick={() => {
                  setInstallIdx(i);
                  clearTimeout(timerRef.current);
                  setCopyState('idle');
                  setCopyTarget(null);
                }}
              >
                {label}
              </button>
            ))}
          </div>
          {copy.installTabs.map(([id, _label, note, cmd], i) => (
            <div
              key={id}
              id={`install-panel-${i}`}
              className="tab-panel"
              role="tabpanel"
              aria-labelledby={`install-tab-${i}`}
              data-tab-panel={String(i)}
              hidden={installIdx !== i}
            >
              <p>{note}</p>
              <div className="home-code">
                <code tabIndex={0}>{cmd}</code>
                <button
                  type="button"
                  data-copy={cmd}
                  data-copy-label={copy.copyLabel}
                  data-copied-label={copy.copiedLabel}
                  aria-live="polite"
                  onClick={() => handleCopy(cmd, 'tab')}
                >
                  <Copy />
                  {copyTarget === 'tab' && installIdx === i && copyState === 'ok'
                    ? copy.copiedLabel
                    : copyTarget === 'tab' && installIdx === i && copyState === 'fail'
                      ? copyFailLabel
                      : copy.copyLabel}
                </button>
              </div>
            </div>
          ))}
        </div>
      </section>

      <section className="home-section">
        <h2>{copy.archTitle}</h2>
        <p className="section-sub">{copy.archSub}</p>
        <a className="arch-card" href={guideURL(lang, 'architecture')}>
          <img
            src="./diagrams/architecture.svg"
            alt={copy.archAlt}
            width="1120"
            height="680"
            loading="lazy"
            decoding="async"
          />
        </a>
      </section>

      <section className="home-section">
        <h2>{copy.exploreTitle}</h2>
        <p className="section-sub">{copy.exploreSub}</p>
        <div className="topic-grid">
          {pages
            .filter((p) => p.id !== 'home' && !p.id.startsWith('changelog-'))
            .map((p) => (
              <a className="topic-card" key={p.id} href={guideURL(lang, p.id)}>
                <strong>{p.title}</strong>
                <span>{summarizeLead(p.lead)}</span>
              </a>
            ))}
        </div>
      </section>

      <footer className="home-footer">
        <span>{copy.licenseNote}</span>
        <div className="home-footer-links">
          <a href="https://github.com/mateaix/matedive" target="_blank" rel="noopener noreferrer">
            GitHub
          </a>
          <a
            href="https://github.com/mateaix/matedive/releases/tag/v0.1.0"
            target="_blank"
            rel="noopener noreferrer"
          >
            {copy.releasesLabel}
          </a>
          <a
            href="https://github.com/mateaix/matedive/releases/latest/download/latest.json"
            target="_blank"
            rel="noopener noreferrer"
          >
            latest.json
          </a>
        </div>
      </footer>
    </article>
  );
}
