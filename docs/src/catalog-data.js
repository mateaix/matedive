import { guideURL } from './routes.js';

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
  en: 'Docs|Search docs|Get started|Using MateDive|Engineering|On this page|Previous|Next|Appearance|Dark|Light|System|Copy|Copied|No results|Close|Open navigation|Language|Enlarge image|Back to top|Real UI capture|Select and copy manually|Support|Source repository',
  'zh-CN':
    '文档中心|搜索文档|快速入门|使用指南|工程与安全|本页目录|上一页|下一页|外观|暗黑|浅色|跟随系统|复制|已复制|没有找到相关内容|关闭|展开导航|语言|放大截图|返回顶部|真实界面截图|复制失败，请手动复制|支持与更新|源代码仓库',
  ja: 'ドキュメント|ドキュメントを検索|はじめに|使い方|設計と安全|このページの内容|前へ|次へ|外観|ダーク|ライト|システム|コピー|コピーしました|該当する記事はありません|閉じる|メニュー|言語|画像を拡大|トップへ|実画面キャプチャ|手動でコピーしてください|サポートと更新|ソースコード',
  es: 'Documentación|Buscar en la guía|Primeros pasos|Uso diario|Ingeniería y seguridad|En esta página|Anterior|Siguiente|Apariencia|Oscuro|Claro|Sistema|Copiar|Copiado|Sin resultados|Cerrar|Abrir menú|Idioma|Ampliar imagen|Volver arriba|Captura real|Copia el texto manualmente|Soporte y cambios|Repositorio',
  ko: '문서|문서 검색|시작하기|사용 가이드|설계 및 안전|이 페이지에서|이전|다음|화면 설정|다크|라이트|시스템|복사|복사됨|검색 결과 없음|닫기|메뉴 열기|언어|이미지 확대|맨 위로|실제 UI 캡처|직접 복사하세요|지원 및 변경 로그|소스 저장소',
};

export const homeMenus = {
  en: 'Home',
  'zh-CN': '首页',
  ja: 'ホーム',
  es: 'Inicio',
  ko: '홈',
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
  ['changelog', 'support'],
];

export const groups = { start: 2, guide: 3, engineering: 4, support: 22 };
export const sectionOrder = [2, 3, 4, 22];

export function topicId(id) {
  return topicsMeta.some(([key]) => key === id) ? id : 'home';
}

const bundles = import.meta.glob('./guides/guide-*.js', { import: 'default' });

export function slug(heading) {
  return heading
    .toLowerCase()
    .replace(/[^\p{L}\p{M}\p{N}_ -]/gu, '')
    .replaceAll(' ', '-');
}

function parsePage(files, lang, [id, folder]) {
  const path = folder + '/' + id + '.md';
  const source = files['../../content/' + lang + '/' + path];
  if (!source?.startsWith('# ')) throw Error('Missing article or title: ' + lang + '/' + path);
  const [header, ...blocks] = source.trim().split(/^## /m);
  const [title, ...lead] = header.slice(2).trim().split('\n');
  const sections = blocks.map((block) => {
    const [heading, ...lines] = block.trim().split('\n');
    return { heading, body: lines.join('\n').trim() };
  });
  return {
    id,
    path,
    group: groups[folder],
    title: title.trim(),
    menu: id === 'home' ? homeMenus[lang] : title.trim(),
    lead: lead.join('\n').trim(),
    sections,
  };
}

async function buildGuideData(lang) {
  const files = await bundles['./guides/guide-' + lang + '.js']();
  const pages = topicsMeta.map((topic) => parsePage(files, lang, topic));
  for (const page of pages) {
    const base = new URL(page.path, 'https://docs.invalid/');
    const resolve = (markdown) =>
      markdown
        .replaceAll('../../../public/', './')
        .replace(/\]\(((?!https?:\/\/)[^)\s]+\.md(?:#[^)]+)?|#[^)]+)\)/g, (_, href) => {
          const url = new URL(href, base);
          const target = pages.find((p) => '/' + p.path === url.pathname);
          if (!target) throw Error('Broken article link in ' + page.path + ': ' + href);
          const route = guideURL(lang, target.id);
          if (!url.hash) return '](' + route + ')';
          const key = decodeURIComponent(url.hash.slice(1));
          const i = target.sections.findIndex((s) => slug(s.heading) === key);
          if (i < 0) throw Error('Unknown heading in ' + target.path + ': ' + key);
          return '](' + guideURL(lang, target.id, i) + ')';
        });
    page.lead = resolve(page.lead);
    page.sections.forEach((section) => (section.body = resolve(section.body)));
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
