import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from 'react';
import { invoke } from '@tauri-apps/api/core';
import {
  interpolate,
  LOCALE_BUNDLES,
  normalizeSupportedLocale,
  SUPPORTED_LOCALES,
  translate,
  type I18nParams,
  type LocaleCode,
  type LocaleOption,
} from './translate';

export {
  normalizeSupportedLocale,
  SUPPORTED_LOCALES,
  translate,
  type I18nParams,
  type LocaleCode,
  type LocaleOption,
};

interface I18nContextValue {
  locale: LocaleCode;
  setLocale: (next: LocaleCode) => void;
  t: (key: string, params?: I18nParams) => string;
  locales: LocaleOption[];
}

const I18nContext = createContext<I18nContextValue | null>(null);
const STORAGE_KEY = 'matedive.locale';

export function I18nProvider({ children }: { children: ReactNode }) {
  const [locale, setLocaleState] = useState<LocaleCode>(() => {
    try {
      const saved = normalizeSupportedLocale(localStorage.getItem(STORAGE_KEY));
      if (saved) return saved;
    } catch {
      // default to English primary
    }
    return 'en';
  });

  const setLocale = useCallback((next: LocaleCode) => {
    setLocaleState(next);
    document.documentElement.lang = next;
    try {
      localStorage.setItem(STORAGE_KEY, next);
    } catch {
      // ignore storage errors
    }
    void invoke('set_locale', { locale: next }).catch(() => undefined);
  }, []);

  useEffect(() => {
    document.documentElement.lang = locale;
    void invoke('set_locale', { locale }).catch(() => undefined);
  }, [locale]);

  const t = useCallback(
    (key: string, params?: I18nParams) => {
      const raw = LOCALE_BUNDLES[locale]?.[key] ?? LOCALE_BUNDLES.en[key] ?? key;
      return interpolate(raw, params);
    },
    [locale],
  );

  const value = useMemo(
    () => ({ locale, setLocale, t, locales: SUPPORTED_LOCALES }),
    [locale, setLocale, t],
  );

  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

export function useI18n(): I18nContextValue {
  const ctx = useContext(I18nContext);
  if (!ctx) throw new Error('useI18n must be used inside I18nProvider');
  return ctx;
}
