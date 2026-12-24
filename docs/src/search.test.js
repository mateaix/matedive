import assert from 'node:assert/strict';
import test from 'node:test';
import { compareSemverDesc, isReleaseTopicId } from './routes.js';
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
  {
    id: 'models',
    menu: '模型',
    title: '模型、CLI 与实时语音',
    lead: '![MateDive 设置截图](../../../public/screens/settings-models.png)\n内置 17 个预设，开启 `keep_local` 拦截云端 CLI。',
    sections: [],
  },
];

test('plain strips markdown formatting, images, link URLs, and backtick/tilde code fences', () => {
  assert.equal(plain('See [Guide](./install.md) and **bold** `code`.'), 'See Guide and bold code.');
  assert.equal(plain('Before ![alt text](../../../public/screens/foo.png) after'), 'Before after');
  assert.equal(plain('```objective-c\ncargo test\n```'), 'cargo test');
  assert.equal(plain('~~~bash\necho hi\n~~~'), 'echo hi');
});

test('indexPages emits one page-level entry plus each section without image alt noise', () => {
  const entries = indexPages(sample);
  assert.equal(entries.length, 6);
  assert.equal(entries[0].i, '');
  assert.equal(entries[1].i, 0);
  assert.equal(entries[1].title, 'macOS Apple Silicon');
  const zh = entries.find((e) => e.p.id === 'models');
  assert.ok(!zh.body.includes('设置截图'));
  assert.ok(zh.body.includes('keep_local'));
});

test('findPages handles empty queries, CJK+ASCII multi-word AND matching, and regex metacharacters', () => {
  const entries = indexPages(sample);
  assert.equal(findPages(entries, '   ').length, 3);
  const hits = findPages(entries, 'install');
  assert.equal(hits[0].p.id, 'install');
  assert.equal(hits[0].i, '');
  const exactSec = findPages(entries, 'ed25519 requiresignedversion');
  assert.equal(exactSec.length, 1);
  assert.equal(exactSec[0].p.id, 'safety');
  assert.equal(exactSec[0].i, 0);
  const cjk = findPages(entries, '预设 keep_local keep_local');
  assert.equal(cjk.length, 1);
  assert.equal(cjk[0].p.id, 'models');
  assert.equal(findPages(entries, 'nonexistent-token').length, 0);
  assert.equal(findPages(entries, '[.*+?').length, 0);
});

test('compareSemverDesc sorts newest stable releases first and isReleaseTopicId validates tags', () => {
  const sorted = ['v0.1.0-rc.1', 'v0.1.0', 'v1.0.0', 'v0.1.1', 'v0.2.0', 'v0.1.0-beta.2'].sort(compareSemverDesc);
  assert.deepEqual(sorted, ['v1.0.0', 'v0.2.0', 'v0.1.1', 'v0.1.0', 'v0.1.0-rc.1', 'v0.1.0-beta.2']);
  assert.equal(isReleaseTopicId('changelog-v0.1.0'), true);
  assert.equal(isReleaseTopicId('changelog-v0.2.0-rc.1'), true);
  assert.equal(isReleaseTopicId('changelog'), false);
  assert.equal(isReleaseTopicId('changelog-latest'), false);
});
