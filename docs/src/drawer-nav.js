import { loadGuideData, sectionOrder } from './catalog-data.js';
import { guideURL } from './routes.js';
import { iconSvg } from './shell-runtime.js';

const CHEVRON_DOWN = [['path', { d: 'm6 9 6 6 6-6' }]];
const DOC_ICON = [
  ['path', { d: 'M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z' }],
  ['path', { d: 'M14 2v6h6' }],
];

export async function buildDrawerNav(lang, pageId, t) {
  const pages = await loadGuideData(lang);
  const nav = document.createElement('nav');
  nav.setAttribute('aria-label', t[0]);

  for (const group of sectionOrder) {
    const items = pages.filter((p) => p.group === group && p.id !== 'home');
    if (!items.length) continue;
    const details = document.createElement('details');
    details.className = 'nav-group';
    if (group === 2) details.open = true;

    const summary = document.createElement('summary');
    const strong = document.createElement('strong');
    strong.textContent = t[group];
    const count = document.createElement('span');
    count.className = 'nav-count';
    count.textContent = String(items.length);
    summary.append(strong, count, iconSvg(CHEVRON_DOWN));

    const wrap = document.createElement('div');
    wrap.className = 'nav-items';
    for (const p of items) {
      const a = document.createElement('a');
      a.href = guideURL(lang, p.id);
      if (p.id === pageId) a.setAttribute('aria-current', 'page');
      a.append(iconSvg(DOC_ICON), document.createTextNode(p.menu));
      wrap.append(a);
    }

    details.append(summary, wrap);
    nav.append(details);
  }
  return nav;
}
