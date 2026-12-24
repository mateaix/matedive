// Use hash routes in Vite dev mode and standalone HTML files in production builds.
export function guideURL(lang, id, section = '') {
  if (import.meta.env.DEV && !import.meta.env.SSR) {
    return '#' + lang + '/' + id + (section === '' ? '' : '/' + section);
  }
  return './' + lang + '-' + id + '.html' + (section === '' ? '' : '#part-' + section);
}
