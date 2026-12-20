import enMessages from './locales/en.json';
import esMessages from './locales/es.json';
import jaMessages from './locales/ja.json';
import koMessages from './locales/ko.json';
import zhCnMessages from './locales/zh-CN.json';

export type LocaleCode = 'en' | 'zh-CN' | 'ja' | 'es' | 'ko';

export interface LocaleOption {
  code: LocaleCode;
  displayName: string;
  primary: boolean;
}

export const SUPPORTED_LOCALES: LocaleOption[] = [
  { code: 'en', displayName: 'English', primary: true },
  { code: 'zh-CN', displayName: '简体中文', primary: false },
  { code: 'ja', displayName: '日本語', primary: false },
  { code: 'es', displayName: 'Español', primary: false },
  { code: 'ko', displayName: '한국어', primary: false },
];

export type Dictionary = Record<string, string>;
export type I18nParams = Record<string, string | number>;

export const LOCALE_BUNDLES: Record<LocaleCode, Dictionary> = {
  en: enMessages,
  'zh-CN': zhCnMessages,
  ja: jaMessages,
  es: esMessages,
  ko: koMessages,
};

export function interpolate(template: string, params?: I18nParams): string {
  if (!params) return template;
  return template.replace(/\{(\w+)\}/g, (match, token: string) =>
    Object.prototype.hasOwnProperty.call(params, token) ? String(params[token]) : match,
  );
}

export function normalizeSupportedLocale(raw?: string | null): LocaleCode | null {
  if (!raw) return null;
  const trimmed = raw.trim();
  const exact = SUPPORTED_LOCALES.find((l) => l.code === trimmed);
  if (exact) return exact.code;
  const lower = trimmed.toLowerCase();
  if (lower.startsWith('zh')) return 'zh-CN';
  if (lower.startsWith('ja')) return 'ja';
  if (lower.startsWith('ko')) return 'ko';
  if (lower.startsWith('es')) return 'es';
  if (lower.startsWith('en')) return 'en';
  return null;
}

export function translate(
  locale: LocaleCode | string | null | undefined,
  key: string,
  params?: I18nParams,
): string {
  const normalized = normalizeSupportedLocale(locale ?? 'en') ?? 'en';
  const raw = LOCALE_BUNDLES[normalized]?.[key] ?? LOCALE_BUNDLES.en[key] ?? key;
  return interpolate(raw, params);
}
