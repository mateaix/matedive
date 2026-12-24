import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { defineConfig } from 'vite';

// Reserve final image layout dimensions before offscreen images load.
const sizes = {};
const folder = new URL('./public/', import.meta.url);
if (existsSync(folder)) {
  for (const file of readdirSync(folder, { recursive: true })) {
    if (!/\.(png|gif)$/.test(file)) continue;
    const rel = String(file).replaceAll('\\', '/');
    if (!/^(screens|diagrams|media)\//.test(rel)) continue;
    const bytes = readFileSync(new URL(rel, folder));
    if (rel.endsWith('.png') && bytes.length >= 24 && bytes.toString('ascii', 1, 4) === 'PNG') {
      const vector = rel.replace(/\.png$/, '.svg');
      sizes['./' + rel] = {
        width: bytes.readUInt32BE(16),
        height: bytes.readUInt32BE(20),
        vector: existsSync(new URL(vector, folder)) ? './' + vector : undefined,
      };
    } else if (rel.endsWith('.gif') && bytes.length >= 10 && bytes.toString('ascii', 0, 3) === 'GIF') {
      sizes['./' + rel] = {
        width: bytes.readUInt16LE(6),
        height: bytes.readUInt16LE(8),
      };
    }
  }
}

export default defineConfig({
  build: {
    manifest: true,
    rolldownOptions: {
      input: {
        index: 'index.html',
        article: 'src/article-runtime.js',
        home: 'src/home-runtime.js',
        'css-base': 'src/base.css',
        'css-article': 'src/article.css',
        'css-home': 'src/home.css',
      },
    },
  },
  define: { __IMAGE_SIZES__: JSON.stringify(sizes) },
});
