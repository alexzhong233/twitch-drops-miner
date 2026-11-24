import { createContext, useContext, useEffect, useState, type ReactNode } from 'react';
import english from '../../../../lang/English.json';
import zhCN from '../../../../lang/zh-CN.json';

export type Locale = 'en' | 'zh-CN';
type Dictionary = { [key: string]: string | string[] | Dictionary };
type Translate = (key: string, parameters?: Record<string, string | number>) => string;

const LOCALE_KEY = 'tdm.locale';
const dictionaries: Record<Locale, Dictionary> = {
  en: english,
  'zh-CN': zhCN,
};

export function detectLocale(): Locale {
  try {
    const saved = localStorage.getItem(LOCALE_KEY);
    if (saved === 'en' || saved === 'zh-CN') return saved;
  } catch {
    /* Browser storage may be unavailable. */
  }
  if (typeof navigator !== 'undefined' && navigator.language.toLowerCase().startsWith('zh')) {
    return 'zh-CN';
  }
  return 'en';
}

function lookup(dictionary: Dictionary, key: string): string | undefined {
  let value: string | string[] | Dictionary | undefined = dictionary;
  for (const part of key.split('.'))
    value = value && typeof value === 'object' && !Array.isArray(value) ? value[part] : undefined;
  return typeof value === 'string' ? value : undefined;
}
// Keep log/status presentation consistent with the neutral interface.
export const plainText = (text: string) =>
  text
    .replace(/[\p{Extended_Pictographic}\uFE0F\u2713\u2714\u274C\u23F3]/gu, '')
    .replace(/ {2,}/g, ' ')
    .trim();
export function translator(dictionary: Dictionary, fallback: Dictionary = english): Translate {
  return (key, parameters = {}) => {
    const path = key.includes('.') ? key : `gui.redesign.${key}`;
    const text = lookup(dictionary, path) ?? lookup(fallback, path) ?? lookup(english, path) ?? key;
    return plainText(
      text.replace(/\{(\w+)\}/g, (match: string, name: string) =>
        String(parameters[name] ?? match),
      ),
    );
  };
}
const Context = createContext<Translate>(translator(english));
const LocaleContext = createContext<{ locale: Locale; setLocale: (locale: Locale) => void }>({
  locale: 'en',
  setLocale: () => {},
});

export function LocaleProvider({
  initialLocale,
  children,
}: {
  initialLocale?: Locale;
  children: ReactNode;
}) {
  const [locale, setLocaleState] = useState<Locale>(() => initialLocale ?? detectLocale());
  useEffect(() => {
    document.documentElement.lang = locale;
    try {
      localStorage.setItem(LOCALE_KEY, locale);
    } catch {
      /* Browser storage may be unavailable. */
    }
  }, [locale]);
  const setLocale = (next: Locale) => setLocaleState(next);
  return (
    <LocaleContext value={{ locale, setLocale }}>
      <Context value={translator(dictionaries[locale])}>{children}</Context>
    </LocaleContext>
  );
}

export function I18n({ messages, children }: { messages?: Dictionary; children: ReactNode }) {
  const { locale } = useLocale();
  const base = dictionaries[locale];
  if (locale === 'zh-CN') {
    return <Context value={translator(base, messages ?? english)}>{children}</Context>;
  }
  return <Context value={translator(messages ?? base)}>{children}</Context>;
}
export const useT = () => useContext(Context);
export const useLocale = () => useContext(LocaleContext);
