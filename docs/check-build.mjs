// Validate every prerendered static HTML page and asset hygiene in docs/dist/.
import assert from 'node:assert/strict';
import { existsSync } from 'node:fs';
import { readdir, readFile } from 'node:fs/promises';
import path from 'node:path';

const files = await readdir('dist');
const pages = new Map();
for (const file of files.filter((name) => name.endsWith('.html'))) {
  pages.set(file, await readFile(path.join('dist', file), 'utf8'));
}

const repository = 'https://github.com/mateaix/matedive';
const languages = ['en', 'zh-CN', 'ja', 'es', 'ko'];
const topics = [...pages.keys()].filter((file) => file.startsWith('en-')).map((file) => file.slice(3));
assert.ok(topics.includes('home.html'), 'missing en-home.html');
assert.equal(pages.size, topics.length * languages.length + 1, 'unexpected HTML page count');
for (const topic of topics) {
  for (const lang of languages) {
    assert.ok(pages.has(lang + '-' + topic), 'missing ' + lang + '-' + topic);
  }
}

const siteRaw = process.env.DOCS_SITE_URL?.trim() || '';
const site = siteRaw ? new URL(siteRaw.endsWith('/') ? siteRaw : siteRaw + '/').href : '';
const referencedAssets = new Set();
const seenTitles = new Map();

for (const [file, html] of pages) {
  const canonical = file === 'index.html' ? 'en-home.html' : file;
  const lang = languages.find((code) => canonical.startsWith(code + '-'));
  const topic = canonical.slice(lang.length + 1);
  assert.ok(html.includes(`href="${repository}"`), file + ': missing repository link');
  assert.ok(html.includes(`<html lang="${lang}"`), file + ': lang attribute mismatch');
  assert.equal((html.match(/<h1\b/g) || []).length, 1, file + ': expected exactly one <h1>');
  assert.ok(!html.includes('href="./logo.svg"'), file + ': redundant logo.svg preload/link found');
  assert.match(html, /<meta name="description" content="[^"]+">/, file + ': missing description');

  const titles = [...html.matchAll(/<title>([^<]+)<\/title>/g)];
  assert.equal(titles.length, 1, file + ': expected exactly one <title>');
  const titleText = titles[0][1].trim();
  assert.ok(titleText.length > 0, file + ': empty <title>');
  if (file !== 'index.html') {
    assert.ok(!seenTitles.has(titleText), `${file}: duplicate <title> "${titleText}" (same as ${seenTitles.get(titleText)})`);
    seenTitles.set(titleText, file);
  }

  const ids = new Set();
  for (const [, id] of html.matchAll(/\bid="([^"]+)"/g)) {
    assert.ok(!ids.has(id), `${file}: duplicate id="${id}"`);
    ids.add(id);
  }

  for (const [tag] of html.matchAll(/<a\b[^>]*target="_blank"[^>]*>/g)) {
    assert.match(tag, /rel="[^"]*noopener[^"]*"/, `${file}: target="_blank" missing noopener: ${tag}`);
  }

  const expectedCanon = site ? new URL('./' + canonical, site).href : './' + canonical;
  const canonMatch = html.match(/rel="canonical" href="([^"]+)"/);
  assert.equal(canonMatch?.[1], expectedCanon, file + ': bad canonical URL');

  for (const code of [...languages, 'x-default']) {
    const target = (code === 'x-default' ? 'en' : code) + '-' + topic;
    const expectedAlt = site ? new URL('./' + target, site).href : './' + target;
    const alt = html.match(new RegExp(`hreflang="${code}" href="([^"]+)"`))?.[1];
    assert.equal(alt, expectedAlt, file + ' -> ' + code);
  }

  for (const [, target, anchor] of html.matchAll(/href="\.\/([\w.-]+\.html)(?:#([^"]+))?"/g)) {
    assert.ok(pages.has(target), file + ' -> missing ' + target);
    if (anchor) assert.ok(pages.get(target).includes(`id="${anchor}"`), file + ' -> missing anchor ' + target + '#' + anchor);
  }

  for (const [, asset] of html.matchAll(/(?:src|href|poster|data-src)="\.\/((?:assets|diagrams|screens|media)\/[^"#?]+)"/g)) {
    assert.ok(existsSync(path.join('dist', asset)), file + ' -> missing asset ' + asset);
    if (asset.startsWith('assets/')) referencedAssets.add(path.basename(asset));
  }
}

// Verify no unreferenced dead JS/CSS chunks remain in dist/assets/.
const assetsDir = path.join('dist', 'assets');
if (existsSync(assetsDir)) {
  const queue = [...referencedAssets];
  while (queue.length) {
    const name = queue.pop();
    const full = path.join(assetsDir, name);
    if (!existsSync(full) || !name.endsWith('.js')) continue;
    const content = await readFile(full, 'utf8');
    for (const [, dep] of content.matchAll(/(?:from|import\(|["'`])\.\/([^"'`?#)]+\.(?:js|css))/g)) {
      const base = path.basename(dep);
      if (!referencedAssets.has(base)) {
        referencedAssets.add(base);
        queue.push(base);
      }
    }
    for (const [, dep] of content.matchAll(/["'`]assets\/([^"'`?#)]+\.(?:js|css))["'`]/g)) {
      const base = path.basename(dep);
      if (!referencedAssets.has(base)) {
        referencedAssets.add(base);
        queue.push(base);
      }
    }
  }
  const actualAssets = await readdir(assetsDir);
  const dead = actualAssets.filter((name) => !referencedAssets.has(name));
  assert.equal(dead.length, 0, 'unreferenced dead assets in dist/assets/: ' + dead.join(', '));
}

if (site) {
  const sitemapPath = path.join('dist', 'sitemap.xml');
  assert.ok(existsSync(sitemapPath), 'DOCS_SITE_URL is set but dist/sitemap.xml is missing');
  const sitemap = await readFile(sitemapPath, 'utf8');
  const locs = [...sitemap.matchAll(/<loc>([^<]+)<\/loc>/g)].map((m) => m[1]);
  assert.equal(locs.length, topics.length * languages.length, 'unexpected sitemap <loc> count');
  assert.equal(new Set(locs).size, locs.length, 'duplicate sitemap <loc> entries');
  for (const loc of locs) {
    assert.ok(loc.startsWith(site), 'sitemap entry outside DOCS_SITE_URL: ' + loc);
    assert.ok(!loc.endsWith('/index.html'), 'sitemap should use en-home.html, not index.html');
  }
}

console.log(`Verified ${pages.size} static HTML pages across ${languages.length} languages (${topics.length} topics).`);
