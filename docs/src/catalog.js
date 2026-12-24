import {
  Boxes,
  Download,
  History,
  House,
  Network,
  RefreshCw,
  ShieldCheck,
  ShieldHalf,
  SlidersHorizontal,
  Tag,
  Terminal,
} from 'lucide-react';
import {
  groups,
  homeMenus,
  labels,
  languages,
  loadGuideData,
  sectionOrder,
  topicId,
  topicsMeta,
} from './catalog-data.js';

export { groups, homeMenus, labels, languages, sectionOrder, topicId };

const ICONS = {
  home: House,
  install: Download,
  permissions: ShieldCheck,
  modes: SlidersHorizontal,
  models: Boxes,
  mcp: Terminal,
  architecture: Network,
  safety: ShieldHalf,
  updates: RefreshCw,
  changelog: History,
};

const guides = new Map();
export function loadGuide(lang) {
  if (!guides.has(lang)) {
    guides.set(
      lang,
      loadGuideData(lang)
        .then((pages) =>
          pages.map((p) => ({
            ...p,
            Icon: p.id.startsWith('changelog-') ? Tag : (ICONS[p.id] ?? House),
          })),
        )
        .catch((error) => {
          guides.delete(lang);
          throw error;
        }),
    );
  }
  return guides.get(lang);
}

export function topicCount() {
  return topicsMeta.length;
}
