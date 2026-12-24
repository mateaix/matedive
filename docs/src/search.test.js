import assert from 'node:assert/strict';
import test from 'node:test';
import { findPages, indexPages, plain } from './search.js';

const sample = [
  {
    id: 'install',
    menu: 'Install',
    title: 'Install MateDive',
    lead: 'Download **signed** installers from [v0.1.0](https://github.com/mateaix/matedive/releases/tag/v0.1.0).',
    sections: [
      {
        heading: 'macOS Apple Silicon',
        body: 'Verify `SHA256SUMS` and open `MateDive_0.1.0_aarch64.dmg` (Developer ID notarized).',
      },
      {
        heading: 'Build from source',
        body: '```bash\n./scripts/verify.sh\n```',
      },
    ],
  },
  {
    id: 'safety',
    menu: 'Safety',
    title: 'Safety & Control',
    lead: 'Double-tap `Esc` to stop all actions immediately.',
    sections: [
      {
        heading: 'Auto-Updates',
        body: 'Pinned Ed25519 key with `requireSignedVersion: true`.',
      },
    ],
  },
];

test('plain strips markdown formatting, link URLs, and code fences', () => {
  assert.equal(plain('See [Guide](./install.md) and **bold** `code`.'), 'See Guide and bold code.');
  assert.equal(plain('```bash\ncargo test\n```'), 'cargo test');
});

test('indexPages emits one page-level entry plus each section', () => {
  const entries = indexPages(sample);
  assert.equal(entries.length, 5);
  assert.equal(entries[0].i, '');
  assert.equal(entries[1].i, 0);
  assert.equal(entries[1].title, 'macOS Apple Silicon');
});

test('findPages returns page entries on empty query and ranks title matches first', () => {
  const entries = indexPages(sample);
  assert.equal(findPages(entries, '   ').length, 2);
  const hits = findPages(entries, 'install');
  assert.equal(hits[0].p.id, 'install');
  assert.equal(hits[0].i, '');
  const exactSec = findPages(entries, 'ed25519 requiresignedversion');
  assert.equal(exactSec.length, 1);
  assert.equal(exactSec[0].p.id, 'safety');
  assert.equal(exactSec[0].i, 0);
  assert.equal(findPages(entries, 'nonexistent-token').length, 0);
});
