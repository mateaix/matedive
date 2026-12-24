import './modals.css';
import { loadGuideData } from './catalog-data.js';
import { indexPages, findPages } from './search.js';
import { guideURL } from './routes.js';
import { iconSvg } from './shell-runtime.js';

const SEARCH_ICON = [
  ['circle', { cx: 11, cy: 11, r: 8 }],
  ['path', { d: 'm21 21-4.3-4.3' }],
];
const CLOSE_ICON = [
  ['path', { d: 'M18 6 6 18' }],
  ['path', { d: 'm6 6 12 12' }],
];
const DOC_ICON = [
  ['path', { d: 'M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z' }],
  ['path', { d: 'M14 2v6h6' }],
];

const loadErrorLabels = {
  en: 'Failed to load search index. Please retry.',
  'zh-CN': '搜索索引加载失败，请重试。',
  ja: '検索インデックスを読み込めませんでした。再試行してください。',
  es: 'No se pudo cargar el índice de búsqueda. Inténtalo de nuevo.',
  ko: '검색 인덱스를 불러오지 못했습니다. 다시 시도하세요.',
};

function highlightNodes(text, regex) {
  const frag = document.createDocumentFragment();
  if (!regex) {
    frag.append(text);
    return frag;
  }
  const parts = text.split(regex);
  for (let i = 0; i < parts.length; i++) {
    if (i % 2) {
      const mark = document.createElement('mark');
      mark.textContent = parts[i];
      frag.append(mark);
    } else if (parts[i]) {
      frag.append(parts[i]);
    }
  }
  return frag;
}

export function openSearchModal({ lang, t, onClose }) {
  const prevFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  const dialog = document.createElement('dialog');
  dialog.className = 'search';
  dialog.setAttribute('aria-label', t[1]);

  const container = document.createElement('div');
  const label = document.createElement('div');
  label.className = 'search-bar';
  const input = document.createElement('input');
  input.autofocus = true;
  input.setAttribute('aria-label', t[1]);
  input.maxLength = 120;
  input.autocomplete = 'off';
  input.placeholder = t[1];

  const output = document.createElement('output');
  output.setAttribute('aria-busy', 'true');
  output.textContent = '…';

  const closeBtn = document.createElement('button');
  closeBtn.type = 'button';
  closeBtn.setAttribute('aria-label', t[15]);
  closeBtn.append(iconSvg(CLOSE_ICON));

  label.append(iconSvg(SEARCH_ICON), input, output, closeBtn);
  const list = document.createElement('div');
  container.append(label, list);
  dialog.append(container);

  let entries = [];
  let loaded = false;
  let loadError = false;
  let currentResults = [];
  let closed = false;

  const close = (restoreFocus = true) => {
    if (closed) return;
    closed = true;
    dialog.close();
    dialog.remove();
    onClose?.();
    if (restoreFocus && prevFocus?.isConnected) prevFocus.focus();
  };

  const openResult = ({ p, i }) => {
    const target = guideURL(lang, p.id, i);
    close(false);
    const resolved = new URL(target, location.href).href;
    if (location.href !== resolved) location.assign(target);
    else if (i === '') window.scrollTo(0, 0);
    else document.getElementById('part-' + i)?.scrollIntoView();
  };

  const render = () => {
    const query = input.value;
    const trimmed = query.trim();
    const terms = trimmed
      ? [...new Set(trimmed.split(/\s+/))].sort((a, b) => b.length - a.length)
      : [];
    const regex = terms.length
      ? new RegExp('(' + terms.map((w) => w.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')).join('|') + ')', 'gi')
      : null;

    currentResults = findPages(entries, query);
    output.setAttribute('aria-busy', String(!loaded));
    output.textContent = loaded ? String(currentResults.length) : '…';
    list.replaceChildren();

    if (loadError) {
      const p = document.createElement('p');
      p.setAttribute('role', 'alert');
      p.textContent = loadErrorLabels[lang] || loadErrorLabels.en;
      list.append(p);
      return;
    }

    if (!currentResults.length) {
      const p = document.createElement('p');
      p.setAttribute('role', 'status');
      p.textContent = loaded ? t[14] : t[1] + '…';
      list.append(p);
      return;
    }

    for (const item of currentResults) {
      const { p, i, title, body } = item;
      const a = document.createElement('a');
      a.href = guideURL(lang, p.id, i);
      a.append(iconSvg(DOC_ICON));
      const textWrap = document.createElement('div');
      if (i !== '') {
        const smallMenu = document.createElement('small');
        smallMenu.textContent = p.menu;
        textWrap.append(smallMenu);
      }
      textWrap.append(highlightNodes(title, regex));
      const smallBody = document.createElement('small');
      smallBody.append(highlightNodes(body, regex));
      textWrap.append(smallBody);
      a.append(textWrap);

      a.addEventListener('click', (e) => {
        if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
        e.preventDefault();
        openResult(item);
      });
      a.addEventListener('keydown', (e) => {
        if (e.key === 'ArrowDown') {
          e.preventDefault();
          a.nextElementSibling?.focus();
        } else if (e.key === 'ArrowUp') {
          e.preventDefault();
          if (a.previousElementSibling) a.previousElementSibling.focus();
          else input.focus();
        }
      });
      list.append(a);
    }
  };

  input.addEventListener('input', render);
  input.addEventListener('keydown', (e) => {
    if (e.isComposing) return;
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      list.querySelector('a')?.focus();
    } else if (e.key === 'Enter' && currentResults.length) {
      e.preventDefault();
      openResult(currentResults[0]);
    }
  });
  closeBtn.addEventListener('click', () => close(true));
  dialog.addEventListener('cancel', (e) => {
    e.preventDefault();
    close(true);
  });
  dialog.addEventListener('click', (e) => {
    if (e.target === dialog) close(true);
  });

  document.body.append(dialog);
  dialog.showModal();
  render();

  loadGuideData(lang)
    .then((pages) => {
      if (closed) return;
      entries = indexPages(pages);
      loaded = true;
      render();
    })
    .catch(() => {
      if (closed) return;
      loaded = true;
      loadError = true;
      render();
    });

  return () => close(true);
}
