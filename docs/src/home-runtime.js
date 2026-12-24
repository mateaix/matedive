import { iconSvg, initShell } from './shell-runtime.js';

const COPY_ICON = [
  ['rect', { width: 14, height: 14, x: 8, y: 8, rx: 2, ry: 2 }],
  ['path', { d: 'M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2' }],
];
const CHECK_ICON = [['path', { d: 'M20 6 9 17l-5-5' }]];

try {
  const session = initShell();
  if (session) {
    const { t } = session;
    for (const group of document.querySelectorAll('[data-tabs]')) {
      const buttons = [...group.querySelectorAll('[data-tab-btn]')];
      const panels = [...group.querySelectorAll('[data-tab-panel]')];
      const select = (target, focusBtn = false) => {
        for (const b of buttons) {
          const active = b.dataset.tabBtn === target;
          b.setAttribute('aria-selected', String(active));
          b.tabIndex = active ? 0 : -1;
          if (active && focusBtn) b.focus();
        }
        for (const p of panels) p.hidden = p.dataset.tabPanel !== target;
      };
      for (let i = 0; i < buttons.length; i++) {
        const b = buttons[i];
        b.addEventListener('click', () => select(b.dataset.tabBtn));
        b.addEventListener('keydown', (e) => {
          let next = -1;
          if (e.key === 'ArrowRight') next = (i + 1) % buttons.length;
          else if (e.key === 'ArrowLeft') next = (i - 1 + buttons.length) % buttons.length;
          else if (e.key === 'Home') next = 0;
          else if (e.key === 'End') next = buttons.length - 1;
          if (next >= 0) {
            e.preventDefault();
            select(buttons[next].dataset.tabBtn, true);
          }
        });
      }
    }

    document.addEventListener('click', async (e) => {
      const btn = e.target.closest('.home-code button[data-copy]');
      if (!btn) return;
      const text = btn.dataset.copy || '';
      const copyLabel = btn.dataset.copyLabel || t[12];
      const copiedLabel = btn.dataset.copiedLabel || t[13];
      let ok = false;
      try {
        await navigator.clipboard.writeText(text);
        ok = true;
      } catch {
        ok = false;
      }
      clearTimeout(btn._timer);
      btn.replaceChildren(iconSvg(ok ? CHECK_ICON : COPY_ICON), document.createTextNode(ok ? copiedLabel : t[21]));
      btn._timer = setTimeout(() => {
        btn.replaceChildren(iconSvg(COPY_ICON), document.createTextNode(copyLabel));
      }, 1600);
    });
  }
} catch {
  document.documentElement.dataset.static = 'true';
}
