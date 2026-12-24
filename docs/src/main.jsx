import React, { useEffect, useMemo, useRef, useState } from 'react';
import { createRoot } from 'react-dom/client';
import {
  ArrowLeft,
  ArrowRight,
  ArrowUp,
  Check,
  ChevronDown,
  Copy,
  Languages,
  Menu,
  Monitor,
  Moon,
  Search,
  Sun,
  X,
  ZoomIn,
} from 'lucide-react';
import { Home } from './Home.jsx';
import { labels, languages, loadGuide, sectionOrder, topicId } from './catalog.js';
import { topNavLabels } from './home-content.js';
import { guideURL } from './routes.js';
import { findPages, indexPages } from './search.js';
import './base.css';
import './article.css';
import './home.css';
import './modals.css';

const fallback = import.meta.env.SSR
  ? 'en'
  : Object.keys(languages).find((l) => navigator.language.startsWith(l.split('-')[0])) || 'en';

const themes = ['dark', 'light', 'system'];
const themeIcons = [Moon, Sun, Monitor];

function hashParts() {
  if (import.meta.env.SSR) return ['en', 'home', ''];
  if (location.hash.includes('/')) {
    const [rLang, rId, rSec] = location.hash.slice(1).split('/');
    return [rLang, topicId(rId), rSec ?? ''];
  }
  return [fallback, 'home', ''];
}

function preference(key, value) {
  try {
    if (value === undefined) return localStorage.getItem(key);
    localStorage.setItem(key, value);
  } catch {
    return null;
  }
}

function Code({ children, t }) {
  const [state, set] = useState(12);
  const timerRef = useRef(null);
  const raw = typeof children?.props?.children === 'string' ? children.props.children : '';
  useEffect(() => () => clearTimeout(timerRef.current), []);
  async function copy() {
    try {
      await navigator.clipboard.writeText(raw.trimEnd());
      set(13);
    } catch {
      set(21);
    }
    clearTimeout(timerRef.current);
    timerRef.current = setTimeout(() => set(12), 1800);
  }
  return (
    <div className="code">
      <div className="code-tools">
        <span>{children?.props?.className?.replace('language-', '') || 'text'}</span>
        <button type="button" onClick={copy} aria-live="polite">
          {state === 13 ? <Check /> : <Copy />}
          {t[state]}
        </button>
      </div>
      <pre tabIndex={0}>{children}</pre>
    </div>
  );
}

export function App({ start, guide, sizes, MarkdownComp }) {
  const [[route, id, anchor], navigate] = useState(start ?? hashParts);
  const saved = start ? null : preference('docs.language');
  const lang = Object.hasOwn(languages, route)
    ? route
    : Object.hasOwn(languages, saved)
      ? saved
      : fallback;
  const pages = guide ?? React.use(loadGuide(lang));
  const t = useMemo(() => labels[lang].split('|'), [lang]);
  const index = Math.max(
    0,
    pages.findIndex((p) => p.id === id),
  );
  const page = pages[index];
  const isHome = page.id === 'home';
  const prevPage = index > 1 ? pages[index - 1] : null;
  const nextPage = index < pages.length - 1 ? pages[index + 1] : null;
  const topNav = topNavLabels[lang] || topNavLabels.en;
  const [panel, setPanel] = useState('');
  const [theme, setTheme] = useState(0);
  const [query, setQuery] = useState('');
  const [photo, setPhoto] = useState(null);
  const dialogRef = useRef(null);
  const ThemeIcon = themeIcons[theme];

  useEffect(() => {
    if (import.meta.env.SSR) return;
    setTheme(Math.max(0, themes.indexOf(preference('docs.theme'))));
    const onHash = () => navigate(hashParts());
    const onKey = (e) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        setPanel('search');
      } else if (e.key === 'Escape') {
        setPanel('');
        setPhoto(null);
      }
    };
    window.addEventListener('hashchange', onHash);
    window.addEventListener('keydown', onKey);
    return () => {
      window.removeEventListener('hashchange', onHash);
      window.removeEventListener('keydown', onKey);
    };
  }, []);

  useEffect(() => {
    if (import.meta.env.SSR) return;
    const media = matchMedia('(prefers-color-scheme: dark)');
    const apply = () => {
      document.documentElement.dataset.theme =
        theme === 2 ? (media.matches ? 'dark' : 'light') : themes[theme];
    };
    apply();
    preference('docs.theme', themes[theme]);
    media.addEventListener('change', apply);
    return () => media.removeEventListener('change', apply);
  }, [theme]);

  useEffect(() => {
    if (import.meta.env.SSR) return;
    document.title = page.id === 'home' ? page.title : page.title + ' · MateDive ' + t[0];
    document.documentElement.lang = lang;
    preference('docs.language', lang);
    const el = anchor !== '' ? document.getElementById('part-' + anchor) : null;
    if (el) el.scrollIntoView();
    else window.scrollTo(0, 0);
  }, [lang, page, anchor, t]);

  useEffect(() => {
    const d = dialogRef.current;
    if (!d) return;
    if (panel === 'search' || panel === 'nav' || photo) {
      if (!d.open) d.showModal();
    } else if (d.open) {
      d.close();
    }
  }, [panel, photo]);

  const entries = useMemo(() => (panel === 'search' ? indexPages(pages) : []), [panel, pages]);
  const results = useMemo(() => findPages(entries, query), [entries, query]);
  const link = (p = page, i = '', locale = lang) => guideURL(locale, p.id, i);

  const mdComponents = useMemo(
    () => ({
      table: ({ children }) => (
        <div className="table-wrap" tabIndex={0}>
          <table>{children}</table>
        </div>
      ),
      pre: (props) => <Code t={t}>{props.children}</Code>,
      img: ({ src: path, alt }) => {
        const info = sizes?.[path] ?? {};
        const src = info.vector ?? path;
        const ratio = info.height ? info.width / info.height : 16 / 9;
        return (
          <button
            type="button"
            className="shot"
            title={path?.includes('/screens/') ? t[20] : t[18]}
            aria-label={t[18] + ' · ' + (alt || '')}
            data-src={src}
            data-alt={alt || ''}
            data-ratio={String(ratio)}
            onClick={() => setPhoto({ src, alt: alt || '', ratio })}
          >
            <img
              src={src}
              alt=""
              width={info.width}
              height={info.height}
              loading="lazy"
              decoding="async"
            />
            <span>
              <ZoomIn />
              {alt}
            </span>
          </button>
        );
      },
    }),
    [sizes, t],
  );

  const navContent = (
    <nav aria-label={t[0]}>
      {sectionOrder.map((group) => {
        const items = pages.filter((p) => p.group === group && p.id !== 'home');
        if (!items.length) return null;
        return (
          <details
            key={group}
            className="nav-group"
            open={group === page.group || (isHome && group === 2)}
          >
            <summary>
              <strong>{t[group]}</strong>
              <span className="nav-count">{items.length}</span>
              <ChevronDown />
            </summary>
            <div className="nav-items">
              {items.map((p) => (
                <a
                  key={p.id}
                  href={link(p)}
                  aria-current={p === page ? 'page' : undefined}
                  onClick={() => setPanel('')}
                >
                  <p.Icon />
                  {p.menu}
                </a>
              ))}
            </div>
          </details>
        );
      })}
    </nav>
  );

  return (
    <>
      <a className="skip" href="#content">
        {t[24]}
      </a>
      <header className={isHome ? 'is-home' : undefined}>
        <div className="header-inner">
          {!isHome && <div className="reading-progress" aria-hidden="true" />}
          <button
            type="button"
            className="mobile"
            aria-haspopup="dialog"
            aria-label={t[16]}
            onClick={() => setPanel('nav')}
          >
            <Menu />
          </button>
          <a className="brand" href={link(pages[0])}>
            <img width="28" height="28" src="./logo.svg" alt="" />
            <span>
              MateDive<span className="brand-dot">.</span>
            </span>
          </a>
          <nav className="top-nav" aria-label={topNav.aria}>
            {isHome ? (
              topNav.homeLinks.map(([target, label]) => (
                <a key={target} href={guideURL(lang, target)}>
                  {label}
                </a>
              ))
            ) : (
              <>
                {topNav.groupTabs.map(([group, label, targetId]) => (
                  <a
                    key={group}
                    href={guideURL(lang, targetId)}
                    aria-current={page.id !== 'changelog' && page.group === group ? 'true' : undefined}
                  >
                    {label}
                  </a>
                ))}
                <a
                  href={guideURL(lang, 'changelog')}
                  aria-current={page.id === 'changelog' ? 'page' : undefined}
                >
                  {topNav.changelogLabel}
                </a>
              </>
            )}
          </nav>
          <div className="controls">
            <button
              type="button"
              className="find"
              aria-haspopup="dialog"
              aria-label={t[1]}
              onClick={() => setPanel('search')}
            >
              <Search />
              <span>{t[1]}</span>
              <kbd aria-hidden="true">⌘K</kbd>
            </button>
            <a
              className="repo"
              href="https://github.com/mateaix/matedive"
              target="_blank"
              rel="noopener noreferrer"
              title={`GitHub · ${t[23]}`}
              aria-label={`GitHub · ${t[23]}`}
            >
              GitHub
            </a>
            <button
              type="button"
              aria-label={languages[lang] + ' · ' + t[17]}
              aria-expanded={panel === 'lang'}
              onClick={() => setPanel(panel === 'lang' ? '' : 'lang')}
            >
              <Languages />
              <span lang={lang}>{languages[lang]}</span>
              <ChevronDown />
            </button>
            <button
              type="button"
              aria-label={t[8]}
              aria-expanded={panel === 'theme'}
              onClick={() => setPanel(panel === 'theme' ? '' : 'theme')}
            >
              <ThemeIcon />
            </button>
            {panel === 'lang' && (
              <div className="pop">
                {Object.entries(languages).map(([code, name]) => (
                  <a key={code} lang={code} hrefLang={code} href={link(page, anchor, code)}>
                    {name}
                    {code === lang && <Check />}
                  </a>
                ))}
              </div>
            )}
            {panel === 'theme' && (
              <div className="pop">
                {themeIcons.map((Icon, i) => (
                  <button
                    key={i}
                    type="button"
                    aria-pressed={i === theme}
                    onClick={() => {
                      setTheme(i);
                      setPanel('');
                    }}
                  >
                    <Icon />
                    {t[i + 9]}
                    {theme === i && <Check />}
                  </button>
                ))}
              </div>
            )}
          </div>
        </div>
      </header>

      {!isHome && <aside>{navContent}</aside>}

      <main className={isHome ? 'is-home' : undefined}>
        {isHome ? (
          <Home lang={lang} pages={pages} />
        ) : (
          <>
            <article id="content" tabIndex={-1}>
              <h1>{page.title}</h1>
              {page.lead && (
                <div className="lead">
                  <MarkdownComp components={mdComponents}>{page.lead}</MarkdownComp>
                </div>
              )}
              {page.sections.length > 0 && (
                <details className="outline">
                  <summary>
                    <span>{t[5]}</span>
                    <ChevronDown />
                  </summary>
                  {page.sections.map(({ heading }, i) => (
                    <a key={i} href={link(page, i)}>
                      {heading}
                    </a>
                  ))}
                </details>
              )}
              {page.sections.map(({ heading, body }, i) => (
                <section key={i}>
                  <h2 id={'part-' + i}>
                    <a href={link(page, i)}>{heading}</a>
                  </h2>
                  <MarkdownComp components={mdComponents}>{body}</MarkdownComp>
                </section>
              ))}
              <button type="button" className="read-top">
                <ArrowUp />
                {t[19]}
              </button>
              {(prevPage || nextPage) && (
                <footer>
                  {prevPage ? (
                    <a href={link(prevPage)}>
                      <span>
                        <ArrowLeft />
                        {t[6]}
                      </span>
                      {prevPage.title}
                    </a>
                  ) : (
                    <div />
                  )}
                  {nextPage ? (
                    <a href={link(nextPage)}>
                      <span>
                        {t[7]}
                        <ArrowRight />
                      </span>
                      {nextPage.title}
                    </a>
                  ) : (
                    <div />
                  )}
                </footer>
              )}
            </article>
            <nav className="toc" aria-label={t[5]}>
              <strong>{t[5]}</strong>
              {page.sections.map(({ heading }, i) => (
                <a key={i} href={link(page, i)}>
                  {heading}
                </a>
              ))}
              <button type="button">
                <ArrowUp />
                {t[19]}
              </button>
            </nav>
          </>
        )}
      </main>

      {!import.meta.env.SSR && (panel === 'search' || panel === 'nav' || photo) && (
        <dialog
          ref={dialogRef}
          className={photo ? 'zoom' : panel === 'nav' ? 'drawer' : 'search'}
          aria-label={photo ? photo.alt || t[18] : panel === 'nav' ? t[0] : t[1]}
          onCancel={() => {
            setPanel('');
            setPhoto(null);
          }}
          onClick={(e) => {
            if (e.target === dialogRef.current) {
              setPanel('');
              setPhoto(null);
            }
          }}
        >
          {panel === 'nav' && (
            <div>
              <button type="button" aria-label={t[15]} onClick={() => setPanel('')}>
                <X />
              </button>
              {navContent}
            </div>
          )}
          {panel === 'search' && (
            <div>
              <div className="search-bar">
                <Search />
                <input
                  autoFocus
                  aria-label={t[1]}
                  value={query}
                  placeholder={t[1]}
                  onChange={(e) => setQuery(e.target.value)}
                />
                <output>{results.length}</output>
                <button type="button" aria-label={t[15]} onClick={() => setPanel('')}>
                  <X />
                </button>
              </div>
              <div>
                {results.length === 0 ? (
                  <p>{t[14]}</p>
                ) : (
                  results.map((item) => (
                    <a
                      key={item.p.id + ':' + item.i}
                      href={link(item.p, item.i)}
                      onClick={() => {
                        setPanel('');
                        setQuery('');
                      }}
                    >
                      <item.p.Icon />
                      <div>
                        {item.i !== '' && <small>{item.p.menu}</small>}
                        {item.title}
                        <small>{item.body}</small>
                      </div>
                    </a>
                  ))
                )}
              </div>
            </div>
          )}
          {photo && (
            <div className="viewer">
              <div className="viewer-bar">
                <a href={photo.src} target="_blank" rel="noopener noreferrer" aria-label={t[18]} title={t[18]}>
                  ↗
                </a>
                <button type="button" aria-label={t[15]} onClick={() => setPhoto(null)}>
                  <X />
                </button>
              </div>
              <div className="viewer-pan">
                <img
                  src={photo.src}
                  alt={photo.alt}
                  style={{ '--scale': 1, '--ratio': photo.ratio }}
                />
              </div>
              <div className="viewer-caption">{photo.alt}</div>
            </div>
          )}
        </dialog>
      )}
    </>
  );
}

if (!import.meta.env.SSR) {
  import('./markdown.jsx').then(({ Markdown, imageSizes }) => {
    const root = document.getElementById('root');
    if (root) {
      createRoot(root).render(
        <React.Suspense fallback={<div className="loading">MateDive Docs…</div>}>
          <App sizes={imageSizes} MarkdownComp={Markdown} />
        </React.Suspense>,
      );
    }
  });
}
