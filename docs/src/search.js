// Index readable prose rather than image alt text, link destinations, or code fences.
export function plain(text) {
  return text
    .replace(/!\[[^\]]*\]\([^)]+\)/g, '')
    .replace(/\[([^\]]*)\]\([^)]+\)/g, '$1')
    .replace(/^(?:```|~~~)[^\n]*$/gm, '')
    .replace(/^#{1,6} |\*\*|~~|`/gm, '')
    .replace(/\s+/g, ' ')
    .trim();
}

export function indexPages(pages) {
  return pages.flatMap((p) => [
    { p, i: '', title: p.title, body: plain(p.lead) },
    ...p.sections.map(({ heading, body }, i) => ({ p, i, title: heading, body: plain(body) })),
  ]);
}

export function findPages(entries, query) {
  const term = query.trim().toLowerCase();
  if (!term) return entries.filter(({ i }) => i === '');
  const words = [...new Set(term.split(/\s+/))];
  return entries
    .flatMap((entry) => {
      const title = entry.title.toLowerCase();
      const body = entry.body.toLowerCase();
      const menu = entry.p.menu.toLowerCase();
      const combined = [title, body, menu].join(' ');
      if (!words.every((word) => combined.includes(word))) return [];
      const score =
        (title === term || (entry.i === '' && menu === term) ? 100 : 0) +
        (title.includes(term) ? 40 : 0) +
        words.reduce((sum, word) => sum + (title.includes(word) ? 10 : body.includes(word) ? 3 : 0), 0);
      const match = words.find((word) => body.includes(word));
      const start = match ? Math.max(0, body.indexOf(match) - 24) : 0;
      const snippet = entry.body.slice(start, start + 160);
      return [{ ...entry, score, body: (start ? '…' : '') + snippet }];
    })
    .sort((a, b) => b.score - a.score);
}
