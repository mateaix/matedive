import { compareSemverDesc, guideURL, isReleaseTopicId } from './routes.js';

export const languages = {
  en: 'English',
  'zh-CN': '简体中文',
  ja: '日本語',
  es: 'Español',
  ko: '한국어',
};

// Pipe-delimited UI strings keep cold-load HTML compact.
// Index map:
//  0:Docs 1:Search 2:GetStarted 3:Guide 4:Engineering 5:OnThisPage 6:Prev 7:Next
//  8:Appearance 9:Dark 10:Light 11:System 12:Copy 13:Copied 14:NoResults 15:Close
//  16:OpenMenu 17:Language 18:EnlargeImage 19:BackToTop 20:Screenshot 21:CopyFail
//  22:Support 23:SourceRepo
export const labels = {
  en: 'Docs|Search docs|Get started|Using MateDive|Engineering|On this page|Previous|Next|Appearance|Dark|Light|System|Copy|Copied|No results|Close|Open navigation|Language|Enlarge image|Back to top|Real UI capture|Select and copy manually|Changelog|Source repository|Skip to content',
  'zh-CN':
    '文档中心|搜索文档|快速入门|使用指南|工程与安全|本页目录|上一页|下一页|外观|暗黑|浅色|跟随系统|复制|已复制|没有找到相关内容|关闭|展开导航|语言|放大截图|返回顶部|真实界面截图|复制失败，请手动复制|更新日志|源代码仓库|跳转到正文',
  ja: 'ドキュメント|ドキュメントを検索|はじめに|使い方|設計と安全|このページの内容|前へ|次へ|外観|ダーク|ライト|システム|コピー|コピーしました|該当する記事はありません|閉じる|メニュー|言語|画像を拡大|トップへ|実画面キャプチャ|手動でコピーしてください|変更履歴|ソースコード|本文へスキップ',
  es: 'Documentación|Buscar en la guía|Primeros pasos|Uso diario|Ingeniería y seguridad|En esta página|Anterior|Siguiente|Apariencia|Oscuro|Claro|Sistema|Copiar|Copiado|Sin resultados|Cerrar|Abrir menú|Idioma|Ampliar imagen|Volver arriba|Captura real|Copia el texto manualmente|Cambios|Repositorio|Ir al contenido',
  ko: '문서|문서 검색|시작하기|사용 가이드|설계 및 안전|이 페이지에서|이전|다음|화면 설정|다크|라이트|시스템|복사|복사됨|검색 결과 없음|닫기|메뉴 열기|언어|이미지 확대|맨 위로|실제 UI 캡처|직접 복사하세요|변경 로그|소스 저장소|본문으로 건너뛰기',
};

export const homeMenus = {
  en: 'Home',
  'zh-CN': '首页',
  ja: 'ホーム',
  es: 'Inicio',
  ko: '홈',
};

export const changelogMenus = {
  en: 'All releases',
  'zh-CN': '全部版本',
  ja: 'すべてのリリース',
  es: 'Todas las versiones',
  ko: '전체 릴리스',
};

export const topicsMeta = [
  ['home', 'start'],
  ['install', 'start'],
  ['permissions', 'start'],
  ['modes', 'guide'],
  ['models', 'guide'],
  ['mcp', 'guide'],
  ['architecture', 'engineering'],
  ['safety', 'engineering'],
  ['updates', 'engineering'],
  ['changelog', 'changelog', 'index.md'],
];

export const groups = { start: 2, guide: 3, engineering: 4, changelog: 22 };
export const sectionOrder = [2, 3, 4, 22];

export function topicId(id) {
  return topicsMeta.some(([key]) => key === id) || isReleaseTopicId(id) ? id : 'home';
}

const bundles = import.meta.glob('./guides/guide-*.js', { import: 'default' });

export function slug(heading) {
  return heading
    .normalize('NFC')
    .toLowerCase()
    .replace(/[^\p{L}\p{M}\p{N}_ -]/gu, '')
    .replaceAll(' ', '-');
}

function fenceState(line, current) {
  const m = line.match(/^\s*(`{3,}|~{3,})/);
  if (!m) return current;
  const marker = m[1];
  if (!current) return { ch: marker[0], len: marker.length };
  if (marker[0] === current.ch && marker.length >= current.len && /^\s*(?:`{3,}|~{3,})\s*$/.test(line)) {
    return null;
  }
  return current;
}

function parsePage(files, lang, [id, folder, fileName, menuOverride]) {
  const path = folder + '/' + (fileName || id + '.md');
  const source = files['../../content/' + lang + '/' + path];
  if (!source?.startsWith('# ')) throw Error('Missing article or title: ' + lang + '/' + path);

  const lines = source.trim().split('\n');
  const title = lines[0].slice(2).trim();
  const leadLines = [];
  const sections = [];
  let active = null;
  let fence = null;

  for (let i = 1; i < lines.length; i++) {
    const line = lines[i];
    fence = fenceState(line, fence);
    if (!fence && line.startsWith('## ')) {
      if (active) sections.push({ heading: active.heading, body: active.lines.join('\n').trim() });
      active = { heading: line.slice(3).trim(), lines: [] };
      continue;
    }
    if (active) active.lines.push(line);
    else leadLines.push(line);
  }
  if (active) sections.push({ heading: active.heading, body: active.lines.join('\n').trim() });

  return {
    id,
    path,
    group: groups[folder],
    title,
    menu:
      menuOverride ||
      (id === 'home' ? homeMenus[lang] : id === 'changelog' ? changelogMenus[lang] : title),
    isRelease: Boolean(menuOverride),
    lead: leadLines.join('\n').trim(),
    sections,
  };
}

function resolveMarkdown(markdown, page, pages, lang, base) {
  const out = [];
  let fence = null;
  for (const line of markdown.split('\n')) {
    const nextFence = fenceState(line, fence);
    const toggled = nextFence !== fence;
    fence = nextFence;
    if (fence || toggled) {
      out.push(line);
      continue;
    }
    out.push(
      line
        .replaceAll('../../../public/', './')
        .replace(/\]\(((?!https?:\/\/)[^)\s]+\.md(?:#[^)]+)?|#[^)]+)\)/g, (_, href) => {
          const url = new URL(href, base);
          const target = pages.find((p) => '/' + p.path === url.pathname);
          if (!target) throw Error('Broken article link in ' + page.path + ': ' + href);
          const route = guideURL(lang, target.id);
          if (!url.hash) return '](' + route + ')';
          let key;
          try {
            key = decodeURIComponent(url.hash.slice(1)).normalize('NFC');
          } catch {
            throw Error('Invalid percent-encoding in ' + page.path + ': ' + href);
          }
          const i = target.sections.findIndex((s) => slug(s.heading) === key);
          if (i < 0) throw Error('Unknown heading in ' + target.path + ': ' + key);
          return '](' + guideURL(lang, target.id, i) + ')';
        }),
    );
  }
  return out.join('\n');
}

async function buildGuideData(lang) {
  const files = await bundles['./guides/guide-' + lang + '.js']();
  const prefix = '../../content/' + lang + '/changelog/';
  const releaseVersions = Object.keys(files)
    .filter((key) => key.startsWith(prefix) && /^v\d+\.\d+\.\d+(?:-[\w.]+)?\.md$/.test(key.slice(prefix.length)))
    .map((key) => key.slice(prefix.length, -3))
    .sort(compareSemverDesc);
  const allTopics = [
    ...topicsMeta,
    ...releaseVersions.map((ver) => ['changelog-' + ver, 'changelog', ver + '.md', ver]),
  ];
  const pages = allTopics.map((topic) => parsePage(files, lang, topic));
  for (const page of pages) {
    const base = new URL(page.path, 'https://docs.invalid/');
    page.lead = resolveMarkdown(page.lead, page, pages, lang, base);
    page.sections.forEach((section) => {
      section.body = resolveMarkdown(section.body, page, pages, lang, base);
    });
  }
  return pages;
}

const guides = new Map();
export function loadGuideData(lang) {
  if (!guides.has(lang)) {
    guides.set(
      lang,
      buildGuideData(lang).catch((error) => {
        guides.delete(lang);
        throw error;
      }),
    );
  }
  return guides.get(lang);
}
