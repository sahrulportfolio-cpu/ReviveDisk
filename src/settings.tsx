import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";
import type { ScanMode } from "./types";

export type LanguageCode = "en" | "id" | "ko" | "zh" | "es" | "ru";
export type TemperatureUnit = "C" | "F";
export type DefaultSortOption =
  | "relevance"
  | "modified_desc"
  | "modified_asc"
  | "size_desc"
  | "name_asc";

export interface AppSettings {
  // General
  language: LanguageCode;
  temperatureUnit: TemperatureUnit;
  showScanCompleteModal: boolean;
  autoRefreshSmart: boolean;

  // Scanning defaults
  defaultScanMode: ScanMode;
  defaultHideCorrupted: boolean;
  defaultHideSystemNoise: boolean;
  defaultDeletedOnly: boolean;
  defaultShowFolderTree: boolean;
  defaultSortBy: DefaultSortOption;

  // Recovery & Safety defaults
  defaultRecoveryDir: string;
  defaultPreserveStructure: boolean;
  defaultOnlyVerified: boolean;
  autoOpenFolderAfterRecovery: boolean;
}

export const DEFAULT_SETTINGS: AppSettings = {
  language: "en",
  temperatureUnit: "C",
  showScanCompleteModal: true,
  autoRefreshSmart: true,

  defaultScanMode: "combined",
  defaultHideCorrupted: true,
  defaultHideSystemNoise: true,
  defaultDeletedOnly: true,
  defaultShowFolderTree: true,
  defaultSortBy: "relevance",

  defaultRecoveryDir: "",
  defaultPreserveStructure: true,
  defaultOnlyVerified: true,
  autoOpenFolderAfterRecovery: false,
};

const STORAGE_KEY = "revivedisk.settings.v1";

const VALID_LANGS: ReadonlySet<string> = new Set([
  "en",
  "id",
  "ko",
  "zh",
  "es",
  "ru",
]);

function loadStoredSettings(): AppSettings {
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) return DEFAULT_SETTINGS;
    const parsed = JSON.parse(raw) as Partial<AppSettings>;
    return {
      ...DEFAULT_SETTINGS,
      ...parsed,
      language:
        parsed.language && VALID_LANGS.has(parsed.language)
          ? parsed.language
          : DEFAULT_SETTINGS.language,
      temperatureUnit: parsed.temperatureUnit === "F" ? "F" : "C",
    };
  } catch {
    return DEFAULT_SETTINGS;
  }
}

interface SettingsContextValue {
  settings: AppSettings;
  updateSettings: (patch: Partial<AppSettings>) => void;
  resetSettings: () => void;
}

const SettingsContext = createContext<SettingsContextValue | null>(null);

export function SettingsProvider({ children }: { children: ReactNode }) {
  const [settings, setSettings] = useState<AppSettings>(() =>
    loadStoredSettings()
  );

  useEffect(() => {
    try {
      window.localStorage.setItem(STORAGE_KEY, JSON.stringify(settings));
    } catch {
      // Ignore storage quota / private mode errors
    }
  }, [settings]);

  const updateSettings = useCallback((patch: Partial<AppSettings>) => {
    setSettings((prev) => ({ ...prev, ...patch }));
  }, []);

  const resetSettings = useCallback(() => {
    setSettings(DEFAULT_SETTINGS);
  }, []);

  const value = useMemo(
    () => ({ settings, updateSettings, resetSettings }),
    [settings, updateSettings, resetSettings]
  );

  return (
    <SettingsContext.Provider value={value}>
      {children}
    </SettingsContext.Provider>
  );
}

export function useSettings(): SettingsContextValue {
  const ctx = useContext(SettingsContext);
  if (!ctx) {
    throw new Error("useSettings must be used inside SettingsProvider");
  }
  return ctx;
}
