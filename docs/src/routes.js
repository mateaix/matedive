// Use hash routes in Vite dev mode and standalone HTML files in production builds.
export function guideURL(lang, id, section = '') {
  if (import.meta.env.DEV && !import.meta.env.SSR) {
    return '#' + lang + '/' + id + (section === '' ? '' : '/' + section);
  }
  return './' + lang + '-' + id + '.html' + (section === '' ? '' : '#part-' + section);
}

const RELEASE_ID_RE = /^changelog-v\d+\.\d+\.\d+(?:-[\w.]+)?$/;
const SEMVER_RE = /^v(\d+)\.(\d+)\.(\d+)(?:-([\w.]+))?$/;

export function isReleaseTopicId(id) {
  return RELEASE_ID_RE.test(id);
}

// Sort release tags newest-first (stable > prerelease, higher semver first).
export function compareSemverDesc(a, b) {
  const ma = SEMVER_RE.exec(a);
  const mb = SEMVER_RE.exec(b);
  if (!ma && !mb) return b.localeCompare(a);
  if (!ma) return 1;
  if (!mb) return -1;
  for (let i = 1; i <= 3; i++) {
    const diff = Number(mb[i]) - Number(ma[i]);
    if (diff !== 0) return diff;
  }
  const pa = ma[4] || '';
  const pb = mb[4] || '';
  if (pa === pb) return 0;
  if (!pa) return -1;
  if (!pb) return 1;
  return pb.localeCompare(pa, undefined, { numeric: true });
}
