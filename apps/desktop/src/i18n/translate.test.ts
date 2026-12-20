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

  it('maintains 100% key parity across all 5 locale bundles', () => {
    const enKeys = Object.keys(LOCALE_BUNDLES.en).sort();
    for (const loc of SUPPORTED_LOCALES) {
      expect(Object.keys(LOCALE_BUNDLES[loc.code]).sort(), loc.code).toEqual(enKeys);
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
