import './modals.css';
import { iconSvg, safeImageURL } from './shell-runtime.js';

const CLOSE_ICON = [
  ['path', { d: 'M18 6 6 18' }],
  ['path', { d: 'm6 6 12 12' }],
];

const viewerLabels = {
  en: ['Zoom out', 'Fit to window', 'Zoom in', 'Open original'],
  'zh-CN': ['缩小', '适应窗口', '放大', '打开原图'],
  ja: ['縮小', '画面に合わせる', '拡大', '原寸で開く'],
  es: ['Reducir', 'Ajustar a la ventana', 'Ampliar', 'Abrir original'],
  ko: ['축소', '창에 맞추기', '확대', '원본 열기'],
};

export function openViewerModal({ src, alt, ratio, lang, dismiss }) {
  const safeSrc = safeImageURL(src);
  if (!safeSrc) return false;

  const prevFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  const [out, fit, enlarge, original] = viewerLabels[lang] || viewerLabels.en;
  let scale = 1;

  const dialog = document.createElement('dialog');
  dialog.className = 'zoom';
  dialog.setAttribute('aria-label', alt || original);

  const viewer = document.createElement('div');
  viewer.className = 'viewer';

  const bar = document.createElement('div');
  bar.className = 'viewer-bar';

  const outBtn = document.createElement('button');
  outBtn.type = 'button';
  outBtn.title = out;
  outBtn.setAttribute('aria-label', out);
  outBtn.textContent = '−';

  const fitBtn = document.createElement('button');
  fitBtn.type = 'button';
  fitBtn.title = fit;
  fitBtn.setAttribute('aria-label', fit);

  const inBtn = document.createElement('button');
  inBtn.type = 'button';
  inBtn.title = enlarge;
  inBtn.setAttribute('aria-label', enlarge);
  inBtn.textContent = '+';

  const origLink = document.createElement('a');
  origLink.href = safeSrc;
  origLink.target = '_blank';
  origLink.rel = 'noopener noreferrer';
  origLink.title = original;
  origLink.setAttribute('aria-label', original);
  origLink.textContent = '↗';

  const closeBtn = document.createElement('button');
  closeBtn.type = 'button';
  closeBtn.setAttribute('aria-label', dismiss);
  closeBtn.append(iconSvg(CLOSE_ICON));

  bar.append(outBtn, fitBtn, inBtn, origLink, closeBtn);

  const pan = document.createElement('div');
  pan.className = 'viewer-pan';
  pan.tabIndex = 0;

  const img = document.createElement('img');
  img.src = safeSrc;
  img.alt = alt;
  img.style.setProperty('--ratio', String(ratio || 16 / 9));
  pan.append(img);

  const caption = document.createElement('div');
  caption.className = 'viewer-caption';
  caption.textContent = alt;

  viewer.append(bar, pan, caption);
  dialog.append(viewer);

  const update = () => {
    fitBtn.textContent = scale + '×';
    outBtn.disabled = scale === 1;
    inBtn.disabled = scale === 6;
    img.style.setProperty('--scale', String(scale));
  };
  const change = (step) => {
    scale = Math.min(6, Math.max(1, scale + step));
    update();
  };
  const close = () => {
    dialog.close();
    dialog.remove();
    if (prevFocus?.isConnected) prevFocus.focus();
  };

  outBtn.addEventListener('click', () => change(-1));
  fitBtn.addEventListener('click', () => {
    scale = 1;
    update();
  });
  inBtn.addEventListener('click', () => change(1));
  closeBtn.addEventListener('click', close);
  viewer.addEventListener('keydown', (e) => {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.key === '0') {
      scale = 1;
      update();
    } else if (e.key === '-') change(-1);
    else if (e.key === '+' || e.key === '=') change(1);
  });
  dialog.addEventListener('cancel', (e) => {
    e.preventDefault();
    close();
  });
  dialog.addEventListener('click', (e) => {
    if (e.target === dialog) close();
  });

  update();
  document.body.append(dialog);
  dialog.showModal();
  closeBtn.focus();
  return true;
}
