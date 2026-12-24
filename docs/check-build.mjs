// Validate every prerendered static HTML page in docs/dist/.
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

for (const [file, html] of pages) {
  const canonical = file === 'index.html' ? 'en-home.html' : file;
  const lang = languages.find((code) => canonical.startsWith(code + '-'));
  const topic = canonical.slice(lang.length + 1);
  assert.ok(html.includes(`href="${repository}"`), file + ': missing repository link');
  assert.ok(html.includes(`<html lang="${lang}"`), file + ': lang attribute mismatch');
  assert.equal((html.match(/<h1\b/g) || []).length, 1, file + ': expected exactly one <h1>');
  assert.match(html, /<meta name="description" content="[^"]+">/, file + ': missing description');
  const canonMatch = html.match(/rel="canonical" href="([^"]+)"/);
  assert.ok(canonMatch && canonMatch[1].endsWith('/' + canonical), file + ': bad canonical URL');

  for (const code of [...languages, 'x-default']) {
    const target = (code === 'x-default' ? 'en' : code) + '-' + topic;
    const alt = html.match(new RegExp(`hreflang="${code}" href="([^"]+)"`))?.[1];
    assert.ok(alt && alt.endsWith('/' + target), file + ' -> ' + code);
  }

  for (const [, target, anchor] of html.matchAll(/href="\.\/([\w-]+\.html)(?:#([^"]+))?"/g)) {
    assert.ok(pages.has(target), file + ' -> missing ' + target);
    if (anchor) assert.ok(pages.get(target).includes(`id="${anchor}"`), file + ' -> missing anchor ' + target + '#' + anchor);
  }

  for (const [, asset] of html.matchAll(/(?:src|href)="\.\/((?:assets|diagrams|screens|media)\/[^"#?]+)"/g)) {
    assert.ok(existsSync(path.join('dist', asset)), file + ' -> missing asset ' + asset);
  }
}

console.log(`Verified ${pages.size} static HTML pages across ${languages.length} languages (${topics.length} topics).`);
