import { useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import {
  Check,
  FolderOpen,
  Globe,
  Info,
  RotateCcw,
  ScanSearch,
  Settings,
  ShieldCheck,
  Sliders,
  Thermometer,
  X,
} from "lucide-react";
import appIconUrl from "../assets/app-icon.png";
import { LANGUAGES, useI18n } from "../i18n";
import { APP_VERSION } from "../version";
import { LanguageFlag } from "./LanguageFlag";
import {
  useSettings,
  type DefaultSortOption,
  type TemperatureUnit,
} from "../settings";
import type { ScanMode } from "../types";

interface SettingsModalProps {
  isAdmin: boolean;
  onClose: () => void;
}

type SettingsTab = "general" | "scanning" | "recovery" | "about";

function ToggleRow({
  checked,
  onChange,
  title,
  description,
}: {
  checked: boolean;
  onChange: (next: boolean) => void;
  title: string;
  description: string;
}) {
  return (
    <label className="flex items-start justify-between gap-4 py-2.5 cursor-pointer select-none">
      <div className="space-y-0.5 min-w-0">
        <div className="text-[13px] font-medium text-[#102336]">{title}</div>
        <div className="text-[12px] text-[#526a82] leading-snug">
          {description}
        </div>
      </div>
      <button
        type="button"
        role="switch"
        aria-checked={checked}
        onClick={(e) => {
          e.preventDefault();
          onChange(!checked);
        }}
        className={`relative shrink-0 mt-0.5 w-10 h-5.5 rounded-full transition-colors cursor-pointer ${
          checked ? "bg-[#0086e6]" : "bg-[#cbd8e6]"
        }`}
      >
        <span
          className={`absolute top-0.5 left-0.5 w-4.5 h-4.5 rounded-full bg-white shadow-xs transition-transform ${
            checked ? "translate-x-4.5" : "translate-x-0"
          }`}
        />
      </button>
    </label>
  );
}

export function SettingsModal({ isAdmin, onClose }: SettingsModalProps) {
  const { settings, updateSettings, resetSettings } = useSettings();
  const { t } = useI18n();
  const [tab, setTab] = useState<SettingsTab>("general");
  const [resetToast, setResetToast] = useState(false);

  async function handlePickDefaultDir() {
    const picked = await open({
      directory: true,
      multiple: false,
      title: t("dialog.pickRecoveryDir"),
    });
    if (typeof picked === "string") {
      updateSettings({ defaultRecoveryDir: picked });
    }
  }

  function handleReset() {
    resetSettings();
    setResetToast(true);
    window.setTimeout(() => setResetToast(false), 2600);
  }

  const tabs: Array<{
    id: SettingsTab;
    label: string;
    Icon: typeof Settings;
  }> = [
    { id: "general", label: t("settings.tab.general"), Icon: Sliders },
    { id: "scanning", label: t("settings.tab.scanning"), Icon: ScanSearch },
    { id: "recovery", label: t("settings.tab.recovery"), Icon: ShieldCheck },
    { id: "about", label: t("settings.tab.about"), Icon: Info },
  ];

  const scanModes: Array<{ id: ScanMode; label: string }> = [
    { id: "combined", label: t("scanMode.combined") },
    { id: "quick", label: t("scanMode.quick") },
    { id: "deep", label: t("scanMode.deep") },
    { id: "camera", label: t("scanMode.camera") },
  ];

  const sortOptions: Array<{ id: DefaultSortOption; label: string }> = [
    { id: "relevance", label: t("scan.sortRelevance") },
    { id: "modified_desc", label: t("scan.sortNewest") },
    { id: "modified_asc", label: t("scan.sortOldest") },
    { id: "size_desc", label: t("scan.sortLargest") },
    { id: "name_asc", label: t("scan.sortName") },
  ];

  return (
    <div
      className="fixed inset-0 z-50 bg-[#102336]/40 backdrop-blur-[2px] flex items-center justify-center p-6"
      onClick={onClose}
    >
      <div
        className="bg-white border border-[#cfe0f2] rounded-2xl shadow-[0_24px_60px_rgba(16,35,54,0.2)] w-full max-w-3xl h-[82vh] max-h-[640px] flex flex-col overflow-hidden"
        onClick={(e) => e.stopPropagation()}
      >
        {/* Top Modal Header */}
        <div className="px-6 py-4 border-b border-[#e2ecf5] bg-[#f7fbff] flex items-center justify-between gap-4 shrink-0">
          <div className="flex items-center gap-3">
            <div className="w-9 h-9 rounded-xl bg-[#e3f1fe] text-[#0070d2] flex items-center justify-center">
              <Settings className="w-4.5 h-4.5" />
            </div>
            <div>
              <h2 className="font-semibold text-[16px] text-[#102336]">
                {t("settings.title")}
              </h2>
              <p className="text-[12px] text-[#526a82]">
                {t("settings.subtitle")}
              </p>
            </div>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="p-1.5 rounded-lg text-[#526a82] hover:text-[#102336] hover:bg-[#e3eef8] cursor-pointer"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        {/* Body: Left Tab Rail + Right Settings Content */}
        <div className="flex-1 flex min-h-0">
          <nav className="w-[204px] shrink-0 border-r border-[#e4edf6] bg-[#f7fbff] p-3 space-y-1">
            {tabs.map(({ id, label, Icon }) => {
              const active = tab === id;
              return (
                <button
                  key={id}
                  type="button"
                  onClick={() => setTab(id)}
                  className={`w-full flex items-center gap-2.5 px-3 py-2 rounded-xl text-[13px] transition-colors cursor-pointer text-left ${
                    active
                      ? "bg-[#e2f1fe] text-[#0070d2] font-semibold"
                      : "text-[#395169] hover:bg-[#ebf3fb] hover:text-[#102336] font-medium"
                  }`}
                >
                  <Icon
                    className={`w-4 h-4 shrink-0 ${
                      active ? "text-[#0086e6]" : "text-[#6c849d]"
                    }`}
                  />
                  <span className="truncate">{label}</span>
                </button>
              );
            })}
          </nav>

          <div className="flex-1 overflow-y-auto p-6 space-y-5">
            {/* ==================== TAB 1: GENERAL ==================== */}
            {tab === "general" && (
              <>
                <div className="space-y-2.5">
                  <div className="flex items-center gap-2">
                    <Globe className="w-4 h-4 text-[#0086e6]" />
                    <h3 className="text-[13.5px] font-semibold text-[#102336]">
                      {t("settings.general.langTitle")}
                    </h3>
                  </div>
                  <p className="text-[12px] text-[#526a82]">
                    {t("settings.general.langDesc")}
                  </p>
                  <div className="grid grid-cols-2 sm:grid-cols-3 gap-2.5 pt-1">
                    {LANGUAGES.map((lang) => {
                      const selected = settings.language === lang.code;
                      return (
                        <button
                          key={lang.code}
                          type="button"
                          onClick={() =>
                            updateSettings({ language: lang.code })
                          }
                          className={`relative px-3.5 py-2.5 rounded-xl border text-left transition-all cursor-pointer ${
                            selected
                              ? "bg-[#eef7ff] border-[#0086e6] ring-1 ring-[#0086e6]/20"
                              : "bg-white border-[#dce7f3] hover:border-[#b5d2ed] hover:bg-[#fafdff]"
                          }`}
                        >
                          <div className="flex items-center justify-between gap-2">
                            <span className="flex items-center gap-2 min-w-0">
                              <LanguageFlag
                                code={lang.code}
                                className="w-5 h-3.5"
                              />
                              <span className="font-semibold text-[13px] text-[#102336] truncate">
                                {lang.nativeName}
                              </span>
                            </span>
                            {selected && (
                              <Check className="w-3.5 h-3.5 text-[#0086e6] shrink-0" />
                            )}
                          </div>
                          <div className="text-[11px] text-[#6d849c] mt-0.5 pl-7">
                            {lang.englishName}
                          </div>
                        </button>
                      );
                    })}
                  </div>
                </div>

                <div className="border-t border-[#e8f0f8] pt-4 space-y-2.5">
                  <div className="flex items-center justify-between gap-4">
                    <div>
                      <div className="flex items-center gap-1.5 text-[13px] font-medium text-[#102336]">
                        <Thermometer className="w-3.5 h-3.5 text-[#0086e6]" />
                        <span>{t("settings.general.tempTitle")}</span>
                      </div>
                      <p className="text-[12px] text-[#526a82] mt-0.5">
                        {t("settings.general.tempDesc")}
                      </p>
                    </div>
                    <div className="inline-flex p-1 rounded-xl bg-[#ebf2fa] border border-[#dce7f3] text-[12px] shrink-0">
                      {(["C", "F"] as TemperatureUnit[]).map((u) => (
                        <button
                          key={u}
                          type="button"
                          onClick={() => updateSettings({ temperatureUnit: u })}
                          className={`px-3 py-1 rounded-lg font-semibold cursor-pointer transition-colors ${
                            settings.temperatureUnit === u
                              ? "bg-white text-[#0070d2] shadow-xs"
                              : "text-[#526a82] hover:text-[#102336]"
                          }`}
                        >
                          °{u}
                        </button>
                      ))}
                    </div>
                  </div>
                </div>

                <div className="border-t border-[#e8f0f8] pt-2 divide-y divide-[#edf3f9]">
                  <ToggleRow
                    checked={settings.showScanCompleteModal}
                    onChange={(v) =>
                      updateSettings({ showScanCompleteModal: v })
                    }
                    title={t("settings.general.completeModalTitle")}
                    description={t("settings.general.completeModalDesc")}
                  />
                  <ToggleRow
                    checked={settings.autoRefreshSmart}
                    onChange={(v) => updateSettings({ autoRefreshSmart: v })}
                    title={t("settings.general.autoSmartTitle")}
                    description={t("settings.general.autoSmartDesc")}
                  />
                </div>
              </>
            )}

            {/* ==================== TAB 2: SCANNING ==================== */}
            {tab === "scanning" && (
              <>
                <div className="space-y-2">
                  <h3 className="text-[13.5px] font-semibold text-[#102336]">
                    {t("settings.scan.defaultModeTitle")}
                  </h3>
                  <p className="text-[12px] text-[#526a82]">
                    {t("settings.scan.defaultModeDesc")}
                  </p>
                  <div className="grid grid-cols-2 sm:grid-cols-4 gap-2 pt-1">
                    {scanModes.map((m) => {
                      const active = settings.defaultScanMode === m.id;
                      return (
                        <button
                          key={m.id}
                          type="button"
                          onClick={() =>
                            updateSettings({ defaultScanMode: m.id })
                          }
                          className={`px-3 py-2 rounded-xl border text-[12.5px] font-medium cursor-pointer transition-colors ${
                            active
                              ? "bg-[#eef7ff] border-[#0086e6] text-[#0070d2] font-semibold"
                              : "bg-white border-[#dce7f3] text-[#395169] hover:bg-[#fafdff]"
                          }`}
                        >
                          {m.label}
                        </button>
                      );
                    })}
                  </div>
                </div>

                <div className="border-t border-[#e8f0f8] pt-4 space-y-2">
                  <div className="flex items-center justify-between gap-4">
                    <div>
                      <div className="text-[13px] font-medium text-[#102336]">
                        {t("settings.scan.sortTitle")}
                      </div>
                      <p className="text-[12px] text-[#526a82]">
                        {t("settings.scan.sortDesc")}
                      </p>
                    </div>
                    <select
                      value={settings.defaultSortBy}
                      onChange={(e) =>
                        updateSettings({
                          defaultSortBy: e.target.value as DefaultSortOption,
                        })
                      }
                      className="px-3 py-1.5 rounded-xl border border-[#cfe0f0] bg-white text-[#102336] text-[12.5px] focus:outline-none focus:border-[#0086e6]"
                    >
                      {sortOptions.map((opt) => (
                        <option key={opt.id} value={opt.id}>
                          {opt.label}
                        </option>
                      ))}
                    </select>
                  </div>
                </div>

                <div className="border-t border-[#e8f0f8] pt-4">
                  <h3 className="text-[13.5px] font-semibold text-[#102336] mb-1">
                    {t("settings.scan.filtersTitle")}
                  </h3>
                  <div className="divide-y divide-[#edf3f9]">
                    <ToggleRow
                      checked={settings.defaultHideCorrupted}
                      onChange={(v) =>
                        updateSettings({ defaultHideCorrupted: v })
                      }
                      title={t("settings.scan.hideCorrupt")}
                      description={t("settings.scan.hideCorruptDesc")}
                    />
                    <ToggleRow
                      checked={settings.defaultHideSystemNoise}
                      onChange={(v) =>
                        updateSettings({ defaultHideSystemNoise: v })
                      }
                      title={t("settings.scan.hideSystem")}
                      description={t("settings.scan.hideSystemDesc")}
                    />
                    <ToggleRow
                      checked={settings.defaultDeletedOnly}
                      onChange={(v) =>
                        updateSettings({ defaultDeletedOnly: v })
                      }
                      title={t("settings.scan.deletedOnly")}
                      description={t("settings.scan.deletedOnlyDesc")}
                    />
                    <ToggleRow
                      checked={settings.defaultShowFolderTree}
                      onChange={(v) =>
                        updateSettings({ defaultShowFolderTree: v })
                      }
                      title={t("settings.scan.showTree")}
                      description={t("settings.scan.showTreeDesc")}
                    />
                  </div>
                </div>
              </>
            )}

            {/* ==================== TAB 3: RECOVERY & SAFETY ==================== */}
            {tab === "recovery" && (
              <>
                <div className="space-y-2">
                  <h3 className="text-[13.5px] font-semibold text-[#102336]">
                    {t("settings.recovery.dirTitle")}
                  </h3>
                  <p className="text-[12px] text-[#526a82]">
                    {t("settings.recovery.dirDesc")}
                  </p>
                  <div className="flex items-center gap-2 pt-1">
                    <input
                      type="text"
                      value={settings.defaultRecoveryDir}
                      onChange={(e) =>
                        updateSettings({ defaultRecoveryDir: e.target.value })
                      }
                      placeholder={t("settings.recovery.dirPlaceholder")}
                      className="flex-1 px-3 py-2 rounded-xl border border-[#cfe0f0] text-[12.5px] font-mono-tech focus:outline-none focus:border-[#0086e6]"
                    />
                    <button
                      type="button"
                      onClick={handlePickDefaultDir}
                      className="px-3.5 py-2 rounded-xl border border-[#c4d8ec] bg-[#f6fbff] hover:bg-[#e8f4fe] text-[#0070d2] text-[12.5px] font-medium flex items-center gap-1.5 cursor-pointer"
                    >
                      <FolderOpen className="w-4 h-4" />
                      <span>{t("app.browse")}</span>
                    </button>
                    {settings.defaultRecoveryDir && (
                      <button
                        type="button"
                        onClick={() =>
                          updateSettings({ defaultRecoveryDir: "" })
                        }
                        className="px-2.5 py-2 rounded-xl border border-[#dce7f3] bg-white hover:bg-[#f2f6fa] text-[#526a82] text-[12px] cursor-pointer"
                      >
                        {t("app.clear")}
                      </button>
                    )}
                  </div>
                </div>

                <div className="border-t border-[#e8f0f8] pt-2 divide-y divide-[#edf3f9]">
                  <ToggleRow
                    checked={settings.defaultPreserveStructure}
                    onChange={(v) =>
                      updateSettings({ defaultPreserveStructure: v })
                    }
                    title={t("settings.recovery.preserveTitle")}
                    description={t("settings.recovery.preserveDesc")}
                  />
                  <ToggleRow
                    checked={settings.defaultOnlyVerified}
                    onChange={(v) =>
                      updateSettings({ defaultOnlyVerified: v })
                    }
                    title={t("settings.recovery.onlyVerifiedTitle")}
                    description={t("settings.recovery.onlyVerifiedDesc")}
                  />
                  <ToggleRow
                    checked={settings.autoOpenFolderAfterRecovery}
                    onChange={(v) =>
                      updateSettings({ autoOpenFolderAfterRecovery: v })
                    }
                    title={t("settings.recovery.autoOpenTitle")}
                    description={t("settings.recovery.autoOpenDesc")}
                  />
                </div>

                <div className="rounded-xl bg-[#eefaf5] border border-[#bde6d6] p-4 space-y-2">
                  <div className="flex items-center gap-2 text-[13px] font-semibold text-[#0a6b52]">
                    <ShieldCheck className="w-4 h-4 text-[#0ea882]" />
                    <span>{t("settings.recovery.safetyBoxTitle")}</span>
                  </div>
                  <ul className="text-[12px] text-[#1a5d4a] list-disc pl-5 space-y-1">
                    <li>{t("settings.recovery.safetyItem1")}</li>
                    <li>{t("settings.recovery.safetyItem2")}</li>
                    <li>{t("settings.recovery.safetyItem3")}</li>
                  </ul>
                </div>
              </>
            )}

            {/* ==================== TAB 4: ABOUT ==================== */}
            {tab === "about" && (
              <div className="space-y-5">
                <div className="flex items-start gap-4">
                  <img
                    src={appIconUrl}
                    alt="ReviveDisk"
                    className="w-14 h-14 rounded-2xl shadow-sm shrink-0"
                  />
                  <div>
                    <h3 className="text-[17px] font-bold text-[#102336]">
                      ReviveDisk
                    </h3>
                    <p className="mt-1 text-[12.5px] text-[#526a82] leading-relaxed">
                      {t("settings.about.desc")}
                    </p>
                  </div>
                </div>

                <div className="grid grid-cols-3 gap-3 text-[12.5px]">
                  <div className="rounded-xl border border-[#dce7f3] bg-[#fafdff] p-3">
                    <div className="text-[11px] text-[#6d849c]">
                      {t("settings.about.version")}
                    </div>
                    <div className="mt-0.5 font-semibold text-[#102336] tabular-nums">
                      {APP_VERSION}
                    </div>
                  </div>
                  <div className="rounded-xl border border-[#dce7f3] bg-[#fafdff] p-3">
                    <div className="text-[11px] text-[#6d849c]">
                      {t("settings.about.engine")}
                    </div>
                    <div className="mt-0.5 font-semibold text-[#102336]">
                      Rust · Tauri v2
                    </div>
                  </div>
                  <div className="rounded-xl border border-[#dce7f3] bg-[#fafdff] p-3">
                    <div className="text-[11px] text-[#6d849c]">
                      {t("settings.about.privilege")}
                    </div>
                    <div className="mt-0.5 font-semibold text-[#102336]">
                      {isAdmin
                        ? t("app.adminBadge")
                        : t("settings.about.standard")}
                    </div>
                  </div>
                </div>

                <div className="border-t border-[#e8f0f8] pt-4 flex flex-wrap items-center justify-between gap-3">
                  <button
                    type="button"
                    onClick={handleReset}
                    className="px-4 py-2 rounded-xl border border-[#f5c0c6] bg-[#fef4f5] hover:bg-[#fde4e7] text-[#b42333] text-[12.5px] font-medium flex items-center gap-2 cursor-pointer transition-colors"
                  >
                    <RotateCcw className="w-3.5 h-3.5" />
                    <span>{t("settings.about.resetBtn")}</span>
                  </button>
                  {resetToast && (
                    <span className="text-[12px] font-medium text-[#0a7a5e]">
                      {t("settings.about.resetDone")}
                    </span>
                  )}
                </div>
              </div>
            )}
          </div>
        </div>

        {/* Footer */}
        <div className="px-6 py-3.5 border-t border-[#e2ecf5] bg-[#f7fbff] flex items-center justify-end shrink-0">
          <button
            type="button"
            onClick={onClose}
            className="btn-brand-primary px-5 py-2 rounded-xl text-white text-[13px] font-semibold cursor-pointer"
          >
            {t("app.done")}
          </button>
        </div>
      </div>
    </div>
  );
}
