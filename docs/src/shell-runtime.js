const guideURL = (lang, id, section = '') =>
  './' + lang + '-' + id + '.html' + (section === '' ? '' : '#part-' + section);

export const languages = {
  en: 'English',
  'zh-CN': '简体中文',
  ja: '日本語',
  es: 'Español',
  ko: '한국어',
};

const fallbackUI =
  'Docs|Search docs|Get started|Using MateDive|Engineering|On this page|Previous|Next|Appearance|Dark|Light|System|Copy|Copied|No results|Close|Open navigation|Language|Enlarge image|Back to top|Real UI capture|Select and copy manually|Changelog|Source repository|Skip to content';

export const themes = ['dark', 'light', 'system'];

export function pref(key, value) {
  try {
    if (value === undefined) return localStorage.getItem(key);
    localStorage.setItem(key, value);
  } catch {
    return null;
  }
}

export function fallbackLang() {
  return Object.keys(languages).find((l) => navigator.language.startsWith(l.split('-')[0])) || 'en';
}

export function iconSvg(shapes, className = '') {
  const ns = 'http://www.w3.org/2000/svg';
  const svg = document.createElementNS(ns, 'svg');
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('aria-hidden', 'true');
  if (className) svg.setAttribute('class', className);
  for (const [tag, attrs] of shapes) {
    const el = document.createElementNS(ns, tag);
    for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, String(v));
    svg.append(el);
  }
  return svg;
}

export function safeImageURL(raw) {
  if (!raw || typeof raw !== 'string') return null;
  try {
    const url = new URL(raw, location.href);
    if ((url.protocol === 'https:' || url.protocol === 'http:') && url.origin === location.origin) {
      return url.href;
    }
    return null;
  } catch {
    return null;
  }
}

const ICONS = {
  check: [['path', { d: 'M20 6 9 17l-5-5' }]],
  x: [
    ['path', { d: 'M18 6 6 18' }],
    ['path', { d: 'm6 6 12 12' }],
  ],
  moon: [
    [
      'path',
      {
        d: 'M20.985 12.486a9 9 0 1 1-9.473-9.472c.405-.022.617.46.402.803a6 6 0 0 0 8.268 8.268c.344-.215.825-.004.803.401',
      },
    ],
  ],
  sun: [
    ['circle', { cx: 12, cy: 12, r: 4 }],
    [
      'path',
      {
        d: 'M12 2v2m0 16v2M4.93 4.93l1.41 1.41m11.32 11.32 1.41 1.41M2 12h2m16 0h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41',
      },
    ],
  ],
  monitor: [
    ['rect', { width: 20, height: 14, x: 2, y: 3, rx: 2 }],
    ['path', { d: 'M8 21h8m-4-4v4' }],
  ],
};
const THEME_ICONS = [ICONS.moon, ICONS.sun, ICONS.monitor];

const VALID_IDS = new Set([
  'home',
  'install',
  'permissions',
  'modes',
  'models',
  'mcp',
  'architecture',
  'safety',
  'updates',
  'changelog',
]);

export function initShell({ onRedirect } = {}) {
  const html = document.documentElement;
  const lang = Object.hasOwn(languages, html.lang) ? html.lang : 'en';
  const pageId = html.dataset.page || 'home';
  const t = (html.dataset.ui || fallbackUI).split('|');

  // Redirect legacy hash URLs (#en/install/1) to prerendered static pages.
  if (location.hash.includes('/')) {
    const [rLang, rId, rSec] = location.hash.slice(1).split('/');
    if (Object.hasOwn(languages, rLang)) {
      const targetId = VALID_IDS.has(rId) || /^changelog-v\d+\.\d+\.\d+(?:-[\w.]+)?$/.test(rId) ? rId : 'home';
      location.replace(guideURL(rLang, targetId, /^\d+$/.test(rSec) ? rSec : ''));
      if (onRedirect) onRedirect();
      return null;
    }
  }

  // Redirect index.html to preferred language when saved in localStorage.
  if (html.dataset.index) {
    const saved = pref('docs.language');
    const preferred = Object.hasOwn(languages, saved) ? saved : fallbackLang();
    if (preferred !== lang) {
      const section = location.hash.match(/^#part-(\d+)$/)?.[1] || '';
      location.replace(guideURL(preferred, 'home', section));
      if (onRedirect) onRedirect();
      return null;
    }
  }

  delete html.dataset.static;
  pref('docs.language', lang);

  const media = matchMedia('(prefers-color-scheme: dark)');
  let themeIndex = Math.max(0, themes.indexOf(pref('docs.theme')));
  const header = document.querySelector('header');
  const controls = header?.querySelector('.controls');
  const langBtn = controls?.querySelectorAll('button[aria-expanded]')[0];
  const themeBtn = controls?.querySelectorAll('button[aria-expanded]')[1];

  const applyTheme = () => {
    html.dataset.theme = themeIndex === 2 ? (media.matches ? 'dark' : 'light') : themes[themeIndex];
    if (themeBtn) {
      themeBtn.replaceChildren(iconSvg(THEME_ICONS[themeIndex]));
    }
  };
  applyTheme();
  media.addEventListener('change', () => {
    if (themeIndex === 2) applyTheme();
  });

  const findBtn = controls?.querySelector('.find');
  if (findBtn) {
    const plat = navigator.userAgentData?.platform || navigator.platform || '';
    const isMac = /Mac/i.test(plat);
    const kbd = findBtn.querySelector('kbd');
    if (kbd) kbd.textContent = isMac ? '⌘K' : 'Ctrl K';
    findBtn.setAttribute('aria-label', t[1] + (isMac ? ' ⌘K' : ' Ctrl+K'));
  }

  let openMenu = '';
  let menuPop = null;
  let menuTrigger = null;

  const closeMenu = (restoreFocus = false) => {
    if (menuPop) {
      const pop = menuPop;
      menuPop = null;
      pop.remove();
    }
    langBtn?.setAttribute('aria-expanded', 'false');
    themeBtn?.setAttribute('aria-expanded', 'false');
    openMenu = '';
    const trigger = menuTrigger;
    menuTrigger = null;
    if (restoreFocus && trigger?.isConnected) trigger.focus();
  };

  const renderLangMenu = () => {
    const section = location.hash.match(/^#part-(\d+)$/)?.[1] || '';
    const pop = document.createElement('div');
    pop.className = 'pop';
    for (const [key, name] of Object.entries(languages)) {
      const a = document.createElement('a');
      a.lang = key;
      a.hreflang = key;
      a.href = guideURL(key, pageId, section);
      a.textContent = name;
      if (key === lang) a.append(iconSvg(ICONS.check, 'lucide-check'));
      a.addEventListener('click', () => closeMenu());
      pop.append(a);
    }
    return pop;
  };

  const renderThemeMenu = () => {
    const pop = document.createElement('div');
    pop.className = 'pop';
    THEME_ICONS.forEach((paths, i) => {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.setAttribute('aria-pressed', String(i === themeIndex));
      btn.append(iconSvg(paths), document.createTextNode(t[i + 9]));
      if (i === themeIndex) btn.append(iconSvg(ICONS.check, 'lucide-check'));
      btn.addEventListener('click', () => {
        themeIndex = i;
        pref('docs.theme', themes[i]);
        applyTheme();
        closeMenu(true);
      });
      pop.append(btn);
    });
    return pop;
  };

  const toggleMenu = (btn, name) => {
    if (openMenu === name) {
      closeMenu();
      return;
    }
    closeMenu();
    openMenu = name;
    menuTrigger = btn;
    btn.setAttribute('aria-expanded', 'true');
    menuPop = name === 'lang' ? renderLangMenu() : renderThemeMenu();
    controls.append(menuPop);
  };

  langBtn?.addEventListener('click', () => toggleMenu(langBtn, 'lang'));
  themeBtn?.addEventListener('click', () => toggleMenu(themeBtn, 'theme'));
  controls?.addEventListener('focusout', (e) => {
    if (!controls.contains(e.relatedTarget)) closeMenu();
  });
  window.addEventListener('pointerdown', (e) => {
    if (openMenu && !e.target.closest('.controls')) closeMenu();
  });

  let drawer = null;
  let drawerLoading = false;
  let drawerPrevFocus = null;
  const closeDrawer = () => {
    if (!drawer) return;
    drawer.close();
    drawer.remove();
    drawer = null;
    const prev = drawerPrevFocus;
    drawerPrevFocus = null;
    if (prev?.isConnected) prev.focus();
  };
  const openDrawer = async () => {
    if (drawer || drawerLoading) return;
    drawerPrevFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    let sourceNav = document.querySelector('aside nav');
    if (sourceNav) {
      sourceNav = sourceNav.cloneNode(true);
    } else {
      drawerLoading = true;
      try {
        const { buildDrawerNav } = await import('./drawer-nav.js');
        sourceNav = await buildDrawerNav(lang, pageId, t);
      } catch {
        drawerPrevFocus = null;
        return;
      } finally {
        drawerLoading = false;
      }
    }
    if (!sourceNav) return;
    drawer = document.createElement('dialog');
    drawer.className = 'drawer';
    drawer.setAttribute('aria-label', t[0]);
    const wrap = document.createElement('div');
    const closeBtn = document.createElement('button');
    closeBtn.type = 'button';
    closeBtn.setAttribute('aria-label', t[15]);
    closeBtn.append(iconSvg(ICONS.x));
    closeBtn.addEventListener('click', closeDrawer);
    sourceNav.addEventListener('click', (e) => {
      if (e.target.closest('a')) closeDrawer();
    });
    wrap.append(closeBtn, sourceNav);
    drawer.append(wrap);
    drawer.addEventListener('cancel', (e) => {
      e.preventDefault();
      closeDrawer();
    });
    drawer.addEventListener('click', (e) => {
      if (e.target === drawer) closeDrawer();
    });
    document.body.append(drawer);
    drawer.showModal();
    drawer.querySelector('[aria-current]')?.scrollIntoView({ block: 'center' });
  };
  header?.querySelector('.mobile')?.addEventListener('click', openDrawer);

  document.querySelector('.skip')?.addEventListener('click', (e) => {
    e.preventDefault();
    document.getElementById('content')?.focus({ preventScroll: true });
    window.scrollTo(0, 0);
  });
  for (const topBtn of document.querySelectorAll('.read-top, .toc button')) {
    topBtn.addEventListener('click', () => {
      if (location.hash) history.replaceState(null, '', guideURL(lang, pageId));
      window.scrollTo(0, 0);
    });
  }

  let searchLoading = false;
  let closeActiveSearch = null;
  const openSearch = async () => {
    if (searchLoading || document.querySelector('dialog.search')) return;
    closeMenu();
    closeDrawer();
    const zoom = document.querySelector('dialog.zoom');
    if (zoom) {
      zoom.close();
      zoom.remove();
    }
    searchLoading = true;
    try {
      const { openSearchModal } = await import('./search-modal.js');
      closeActiveSearch = openSearchModal({ lang, t, onClose: () => (closeActiveSearch = null) });
    } catch {
      closeActiveSearch = null;
    } finally {
      searchLoading = false;
    }
  };
  findBtn?.addEventListener('click', openSearch);

  window.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && openMenu) closeMenu(true);
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
      e.preventDefault();
      if (closeActiveSearch) closeActiveSearch();
      else openSearch();
    }
  });

  return { lang, pageId, t };
}
