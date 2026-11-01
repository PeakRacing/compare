import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";
import { zh } from "./zh";

export type Locale = "en" | "zh-CN";
export type LocalePref = "system" | Locale;

const STORAGE_KEY = "ccmp.locale";

declare global {
  interface Window {
    __ccmpI18nMissing?: string[];
  }
}

/** Resolve the locale preference against the browser/OS language list. */
export function detectLocale(pref: LocalePref): Locale {
  if (pref !== "system") return pref;
  const languages =
    Array.isArray(navigator.languages) && navigator.languages.length > 0
      ? navigator.languages
      : [navigator.language];
  for (const language of languages) {
    if (!language) continue;
    if (/^zh(\b|-)/i.test(language)) return "zh-CN";
    if (/^en(\b|-)/i.test(language)) return "en";
  }
  return "en";
}

export function loadLocalePref(): LocalePref {
  try {
    const stored = window.localStorage.getItem(STORAGE_KEY);
    if (stored === "en" || stored === "zh-CN" || stored === "system") return stored;
  } catch {
    // Ignore unavailable storage.
  }
  return "system";
}

function interpolate(template: string, params?: Record<string, string | number>): string {
  if (!params) return template;
  return template.replace(/\{(\w+)\}/g, (match, name: string) => {
    const value = params[name];
    return value === undefined ? match : String(value);
  });
}

type I18nContextValue = {
  locale: Locale;
  localePref: LocalePref;
  setLocalePref: (pref: LocalePref) => void;
  /** Translate an English source string (source strings are the keys). */
  t: (source: string, params?: Record<string, string | number>) => string;
  /** Pick a plural source string, then translate and interpolate `count`. */
  tp: (
    one: string,
    other: string,
    count: number,
    params?: Record<string, string | number>,
  ) => string;
};

const I18nContext = createContext<I18nContextValue | null>(null);

const reportedMissing = new Set<string>();

export function I18nProvider({ children }: { children: ReactNode }) {
  const [localePref, setLocalePrefState] = useState<LocalePref>(loadLocalePref);
  const locale = useMemo(() => detectLocale(localePref), [localePref]);

  useEffect(() => {
    document.documentElement.lang = locale;
    try {
      window.localStorage.setItem(STORAGE_KEY, localePref);
    } catch {
      // Ignore unavailable storage.
    }
  }, [locale, localePref]);

  const t = useCallback(
    (source: string, params?: Record<string, string | number>) => {
      let text = source;
      if (locale === "zh-CN") {
        const translated = zh[source];
        if (translated === undefined) {
          if (import.meta.env.DEV && !reportedMissing.has(source)) {
            reportedMissing.add(source);
            window.__ccmpI18nMissing ??= [];
            window.__ccmpI18nMissing.push(source);
            console.warn("[i18n] missing Chinese text:", source);
          }
        } else {
          text = translated;
        }
      }
      return interpolate(text, params);
    },
    [locale],
  );

  const tp = useCallback(
    (
      one: string,
      other: string,
      count: number,
      params?: Record<string, string | number>,
    ) => t(count === 1 ? one : other, { ...params, count }),
    [t],
  );

  const setLocalePref = useCallback((pref: LocalePref) => setLocalePrefState(pref), []);

  const value = useMemo(
    () => ({ locale, localePref, setLocalePref, t, tp }),
    [locale, localePref, setLocalePref, t, tp],
  );

  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

export function useI18n(): I18nContextValue {
  const value = useContext(I18nContext);
  if (!value) throw new Error("useI18n must be used inside <I18nProvider>");
  return value;
}

/** Strip the Tauri command prefix from backend errors and translate the wrapper. */
export function formatError(error: unknown): string {
  const message = error instanceof Error ? error.message : String(error);
  return message;
}
