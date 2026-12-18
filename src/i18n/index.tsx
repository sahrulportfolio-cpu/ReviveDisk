import { useCallback, useMemo } from "react";
import { useSettings, type LanguageCode, type TemperatureUnit } from "../settings";
import { en, type TranslationDict, type TranslationKey } from "./locales/en";
import { es } from "./locales/es";
import { id } from "./locales/id";
import { ko } from "./locales/ko";
import { ru } from "./locales/ru";
import { zh } from "./locales/zh";

export type { TranslationKey };

export interface LanguageOption {
  code: LanguageCode;
  shortCode: string;
  nativeName: string;
  englishName: string;
  locale: string;
}

export const LANGUAGES: LanguageOption[] = [
  {
    code: "en",
    shortCode: "EN",
    nativeName: "English",
    englishName: "English",
    locale: "en-US",
  },
  {
    code: "id",
    shortCode: "ID",
    nativeName: "Bahasa Indonesia",
    englishName: "Indonesian",
    locale: "id-ID",
  },
  {
    code: "ko",
    shortCode: "KO",
    nativeName: "한국어",
    englishName: "Korean",
    locale: "ko-KR",
  },
  {
    code: "zh",
    shortCode: "ZH",
    nativeName: "简体中文",
    englishName: "Chinese (Simplified)",
    locale: "zh-CN",
  },
  {
    code: "es",
    shortCode: "ES",
    nativeName: "Español",
    englishName: "Spanish",
    locale: "es-ES",
  },
  {
    code: "ru",
    shortCode: "RU",
    nativeName: "Русский",
    englishName: "Russian",
    locale: "ru-RU",
  },
];

const DICTS: Record<LanguageCode, TranslationDict> = {
  en,
  id,
  ko,
  zh,
  es,
  ru,
};

export function getLocaleTag(lang: LanguageCode): string {
  return LANGUAGES.find((l) => l.code === lang)?.locale ?? "en-US";
}

export function formatTemperature(
  celsius: number | null,
  unit: TemperatureUnit
): string | null {
  if (celsius === null || !Number.isFinite(celsius)) return null;
  if (unit === "F") {
    const f = Math.round((celsius * 9) / 5 + 32);
    return `${f} °F`;
  }
  return `${celsius} °C`;
}

export function useI18n() {
  const { settings, updateSettings } = useSettings();
  const lang = settings.language;
  const locale = useMemo(() => getLocaleTag(lang), [lang]);
  const dict = DICTS[lang] ?? en;

  const setLang = useCallback(
    (next: LanguageCode) => {
      updateSettings({ language: next });
    },
    [updateSettings]
  );

  const t = useCallback(
    (key: TranslationKey, vars?: Record<string, string | number>): string => {
      let text = dict[key] ?? en[key] ?? key;
      if (vars) {
        for (const [k, v] of Object.entries(vars)) {
          text = text.replace(new RegExp(`\\{${k}\\}`, "g"), String(v));
        }
      }
      return text;
    },
    [dict]
  );

  return { lang, locale, setLang, t };
}
