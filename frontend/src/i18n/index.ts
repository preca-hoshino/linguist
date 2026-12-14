import i18n from "i18next";
import { initReactI18next } from "react-i18next";
import { en } from "./locales/en";
import { ja } from "./locales/ja";
import { zhCN } from "./locales/zh-CN";
import { zhTW } from "./locales/zh-TW";

export const SUPPORTED_LOCALES = ["zh-CN", "zh-TW", "en", "ja"] as const;
export type AppLocale = (typeof SUPPORTED_LOCALES)[number];
export const LOCALE_STORAGE_KEY = "linguist-locale";

function normalizeLocale(raw: string | null | undefined): AppLocale | null {
  if (!raw) return null;
  const lower = raw.toLowerCase();
  if (
    lower.startsWith("zh-tw") ||
    lower.startsWith("zh-hk") ||
    lower.startsWith("zh-mo") ||
    lower.includes("hant")
  ) {
    return "zh-TW";
  }
  if (lower.startsWith("zh")) return "zh-CN";
  if (lower.startsWith("ja")) return "ja";
  if (lower.startsWith("en")) return "en";
  return null;
}

function resolveInitialLocale(): AppLocale {
  if (typeof window !== "undefined") {
    const saved = normalizeLocale(window.localStorage.getItem(LOCALE_STORAGE_KEY));
    if (saved) return saved;
    const browserList: readonly string[] =
      navigator.languages.length > 0 ? navigator.languages : [navigator.language];
    for (const candidate of browserList) {
      const normalized = normalizeLocale(candidate);
      if (normalized) return normalized;
    }
  }
  return "zh-CN";
}

function syncHtmlLang(locale: AppLocale) {
  if (typeof document !== "undefined") {
    document.documentElement.lang = locale;
  }
}

const initialLocale = resolveInitialLocale();
syncHtmlLang(initialLocale);

void i18n.use(initReactI18next).init({
  resources: {
    en: { translation: en },
    "zh-CN": { translation: zhCN },
    "zh-TW": { translation: zhTW },
    ja: { translation: ja },
  },
  lng: initialLocale,
  fallbackLng: "zh-CN",
  interpolation: { escapeValue: false },
  react: { useSuspense: false },
});

export function getActiveLocale(): AppLocale {
  return normalizeLocale(i18n.resolvedLanguage || i18n.language) ?? "zh-CN";
}

export async function setAppLocale(locale: AppLocale): Promise<void> {
  if (typeof window !== "undefined") {
    window.localStorage.setItem(LOCALE_STORAGE_KEY, locale);
  }
  syncHtmlLang(locale);
  await i18n.changeLanguage(locale);
}

export { i18n };
export default i18n;
