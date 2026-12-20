import { describe, expect, it } from 'vitest';
import {
  LOCALE_BUNDLES,
  normalizeSupportedLocale,
  SUPPORTED_LOCALES,
  translate,
} from './translate';

describe('5-language i18n (mateone standard)', () => {
  it('supports exactly en, zh-CN, ja, es, ko', () => {
    expect(SUPPORTED_LOCALES.map((l) => l.code)).toEqual(['en', 'zh-CN', 'ja', 'es', 'ko']);
  });

  it('maintains 100% key and placeholder parity across all 5 locale bundles', () => {
    const enKeys = Object.keys(LOCALE_BUNDLES.en).sort();
    const placeholders = (text: string) =>
      Array.from(text.matchAll(/\{([a-zA-Z0-9_]+)\}/g), (m) => m[1]).sort();
    for (const loc of SUPPORTED_LOCALES) {
      expect(Object.keys(LOCALE_BUNDLES[loc.code]).sort(), loc.code).toEqual(enKeys);
      for (const key of enKeys) {
        expect(
          placeholders(LOCALE_BUNDLES[loc.code][key]),
          `${loc.code}:${key}`,
        ).toEqual(placeholders(LOCALE_BUNDLES.en[key]));
      }
    }
  });

  it('normalizes regional locale tags and interpolates parameters', () => {
    expect(normalizeSupportedLocale('zh-Hans-CN')).toBe('zh-CN');
    expect(normalizeSupportedLocale('ja-JP')).toBe('ja');
    expect(normalizeSupportedLocale('es-ES')).toBe('es');
    expect(normalizeSupportedLocale('ko-KR')).toBe('ko');
    expect(normalizeSupportedLocale('en-GB')).toBe('en');
    expect(normalizeSupportedLocale('fr-FR')).toBeNull();
    expect(translate('zh-CN', 'command.error', { error: 'boom' })).toBe('执行失败：boom');
  });
});
