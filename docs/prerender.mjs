// Prerender all 5-language MateDive docs pages to standalone static HTML files.
import { readdir, readFile, rm, writeFile } from 'node:fs/promises';
import { createServer } from 'vite';
import { createElement } from 'react';
import { renderToStaticMarkup, renderToString } from 'react-dom/server';
import { plain } from './src/search.js';

const site = process.env.DOCS_SITE_URL ? new URL(process.env.DOCS_SITE_URL) : null;
if (site && (!/^https?:$/.test(site.protocol) || site.search || site.hash || site.username || site.password)) {
  throw Error('DOCS_SITE_URL must be a public HTTP(S) directory URL');
}
if (site && !site.pathname.endsWith('/')) site.pathname += '/';

const sitemap = [];
const manifest = JSON.parse(await readFile('dist/.vite/manifest.json', 'utf8'));
const articleEntry = manifest['src/article-runtime.js'];
const homeEntry = manifest['src/home-runtime.js'];
if (!articleEntry) throw Error('Missing article runtime entry in Vite manifest');
if (!homeEntry) throw Error('Missing home runtime entry in Vite manifest');

const entryPreloads = (entry) => {
  const seen = new Set();
  const list = [];
  const visit = (item) => {
    for (const key of item.imports ?? []) {
      if (seen.has(key)) continue;
      seen.add(key);
      const dep = manifest[key];
      if (dep) {
        list.push(dep.file);
        visit(dep);
      }
    }
  };
  visit(entry);
  return list.map((file) => `<link rel="modulepreload" fetchpriority="low" href="./${file}">`).join('');
};
const entryTags = (entry) =>
  entryPreloads(entry) + `<script type="module" fetchpriority="low" src="./${entry.file}"></script>`;

const loadCss = async (key) => {
  const entry = manifest[key];
  const cssFile = entry?.css?.[0] ?? (entry?.file?.endsWith('.css') ? entry.file : null);
  if (!cssFile) throw Error('Missing CSS entry in Vite manifest: ' + key);
  return readFile('dist/' + cssFile, 'utf8');
};

const [baseCss, articleCss, homeCss] = await Promise.all([
  loadCss('src/base.css'),
  loadCss('src/article.css'),
  loadCss('src/home.css'),
]);

const template = await readFile('dist/index.html', 'utf8');
const icon = await readFile('public/logo.svg', 'base64');
const iconUri = 'data:image/svg+xml;base64,' + icon;

const baseShell = template
  .replace('href="./logo.svg"', 'href="' + iconUri + '"')
  .replace(/<link rel="stylesheet"[^>]*>\s*/g, '')
  .replace(/<link rel="modulepreload"[^>]*>\s*/g, '')
  .replace(/<script type="module"[^>]*><\/script>\s*/g, '');

const noscriptStyle =
  '<noscript><style>.static-nav{display:block;position:fixed;inset:0 0 auto;z-index:5;background:var(--panel);max-height:85vh;overflow-y:auto;border-bottom:1px solid var(--line)}</style></noscript>';

const makeShell = (css, scripts) =>
  baseShell.replace('</head>', () => `<style>${css}</style>${noscriptStyle}${scripts}</head>`);

const homeShell = makeShell(baseCss + homeCss, entryTags(homeEntry));
const articleShell = makeShell(baseCss + articleCss, entryTags(articleEntry));

const escape = (value) => renderToStaticMarkup(createElement('span', null, value)).slice(6, -7);

const compactSvg = (html) =>
  html.replace(/<svg\b([^>]*)>/g, (match, attrs) => {
    if (!/lucide/.test(attrs)) return match;
    const keptClass = attrs.match(/lucide-(?:check|chevron-down)\b/)?.[0];
    const clean = attrs
      .replace(/\s+xmlns="http:\/\/www\.w3\.org\/2000\/svg"/g, '')
      .replace(/\s+(?:width|height)="24"/g, '')
      .replace(/\s+fill="none"/g, '')
      .replace(/\s+stroke="currentColor"/g, '')
      .replace(/\s+stroke-width="2"/g, '')
      .replace(/\s+stroke-linecap="round"/g, '')
      .replace(/\s+stroke-linejoin="round"/g, '')
      .replace(/\s+class="[^"]*"/g, keptClass ? ` class="${keptClass}"` : '');
    return `<svg${clean}>`;
  });

const dedupeSvgs = (html) => {
  const counts = new Map();
  for (const m of html.matchAll(/<svg\b[^>]*>([\s\S]*?)<\/svg>/g)) {
    const body = m[1];
    if (body.length < 24 || body.includes('<use')) continue;
    counts.set(body, (counts.get(body) ?? 0) + 1);
  }
  const symbols = new Map();
  let n = 0;
  for (const [body, count] of counts) {
    if (count >= 2) symbols.set(body, 'i' + n++);
  }
  if (!symbols.size) return { html, sprite: '' };
  const sprite =
    '<svg hidden aria-hidden="true"><defs>' +
    [...symbols].map(([body, id]) => `<symbol id="${id}" viewBox="0 0 24 24">${body}</symbol>`).join('') +
    '</defs></svg>';
  const next = html.replace(/<svg\b([^>]*)>([\s\S]*?)<\/svg>/g, (match, attrs, body) => {
    const id = symbols.get(body);
    return id ? `<svg${attrs}><use href="#${id}"/></svg>` : match;
  });
  return { html: next, sprite };
};

const server = await createServer({
  server: { middlewareMode: true, hmr: false, watch: null },
  optimizeDeps: { noDiscovery: true },
  appType: 'custom',
});

try {
  const { Markdown, imageSizes } = await server.ssrLoadModule('/src/markdown.jsx');
  const { App } = await server.ssrLoadModule('/src/main.jsx');
  const { languages, labels, loadGuide } = await server.ssrLoadModule('/src/catalog.js');

  const pathFor = (lang, id) => {
    const file = './' + lang + '-' + id + '.html';
    return site ? new URL(file, site).href : file;
  };

  for (const lang of Object.keys(languages)) {
    const pages = await loadGuide(lang);
    for (const page of pages) {
      const title = escape(
        page.id === 'home' ? page.title : page.title + ' · MateDive ' + labels[lang].split('|')[0],
      );
      const rawDesc = plain(page.lead.split(/\n\n/)[0]) || page.title;
      const clippedDesc =
        rawDesc.length > 160
          ? (rawDesc.slice(0, 159).match(/^[\s\S]*[\s、。.,;:!?]/)?.[0] || rawDesc.slice(0, 159)).trimEnd() + '…'
          : rawDesc;
      const description = escape(clippedDesc);
      const rawBody = renderToString(
        createElement(App, {
          start: [lang, page.id, ''],
          guide: pages,
          sizes: imageSizes,
          MarkdownComp: Markdown,
        }),
      );
      const { html: body, sprite } = dedupeSvgs(
        compactSvg(
          rawBody
            .replaceAll('<link rel="preload" as="image" href="./logo.svg"/>', '')
            .replaceAll('src="./logo.svg"', 'src="' + iconUri + '"'),
        ),
      );
      const alternates = [...Object.keys(languages), 'x-default']
        .map(
          (code) =>
            `<link rel="alternate" hreflang="${code}" href="${escape(pathFor(code === 'x-default' ? 'en' : code, page.id))}">`,
        )
        .join('');
      const canonical = pathFor(lang, page.id);
      sitemap.push('<url><loc>' + escape(canonical) + '</loc></url>');
      const social = [
        ['og:type', 'article'],
        ['og:title', title],
        ['og:description', description],
        ['og:site_name', 'MateDive'],
        ['og:url', escape(canonical)],
      ]
        .map(([key, value]) => `<meta property="${key}" content="${value}">`)
        .join('');

      const links = pages.map((p) => `<a href="./${lang}-${p.id}.html">${escape(p.menu)}</a>`).join('');
      const translations = Object.entries(languages)
        .map(([code, name]) => `<a lang="${escape(code)}" href="./${escape(code)}-${page.id}.html">${escape(name)}</a>`)
        .join('');
      const fallback = `<details class="static-nav"><summary>MateDive · ${escape(labels[lang].split('|')[0])}</summary><nav aria-label="${escape(labels[lang].split('|')[0])}">${translations}${links}</nav></details>`;
      const uiAttr = escape(labels[lang]);
      const shell = page.id === 'home' ? homeShell : articleShell;
      const html = shell
        .replace('lang="en"', () => `lang="${lang}" data-page="${page.id}" data-ui="${uiAttr}"`)
        .replace(
          '<title>MateDive Docs</title>',
          () =>
            `<title>${title}</title><link rel="canonical" href="${escape(canonical)}">${alternates}<meta name="description" content="${description}">${social}`,
        )
        .replace('<div id="root"></div>', () => `${sprite}${fallback}<div id="root">${body}</div>`);
      await writeFile(`dist/${lang}-${page.id}.html`, html);
      if (lang === 'en' && page.id === 'home') {
        await writeFile(
          'dist/index.html',
          html.replace(' data-page="home"', ' data-page="home" data-index="true"'),
        );
      }
    }
  }

  if (site) {
    await writeFile(
      'dist/sitemap.xml',
      `<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n${sitemap.join('\n')}\n</urlset>\n`,
    );
  }
} finally {
  await server.close();
  // Prune unreferenced SPA-only bundles and already-inlined CSS files from dist/assets/.
  const byFile = new Map(
    Object.values(manifest)
      .filter((entry) => entry?.file)
      .map((entry) => [entry.file, entry]),
  );
  const keep = new Set();
  const visit = (keyOrFile) => {
    const entry = manifest[keyOrFile] || byFile.get(keyOrFile);
    if (!entry?.file || keep.has(entry.file)) return;
    keep.add(entry.file);
    for (const css of entry.css || []) keep.add(css);
    for (const dep of [...(entry.imports || []), ...(entry.dynamicImports || [])]) visit(dep);
  };
  visit('src/article-runtime.js');
  visit('src/home-runtime.js');
  const assetFiles = await readdir('dist/assets').catch(() => []);
  for (const name of assetFiles) {
    if (!keep.has('assets/' + name)) await rm('dist/assets/' + name, { force: true });
  }
  await rm('dist/.vite', { recursive: true, force: true });
}
