import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  AlertTriangle,
  Camera,
  Check,
  ChevronRight,
  Copy,
  KeyRound,
  Layers,
  Lock,
  Plus,
  Radar,
  RefreshCw,
  ScanSearch,
  ShieldAlert,
  ShieldCheck,
  Thermometer,
  X,
  Zap,
} from "lucide-react";
import { formatTemperature, useI18n } from "../i18n";
import { useSettings } from "../settings";
import type {
  BitLockerUnlockResult,
  DiskSmartReport,
  ImageProgress,
  ImageReport,
  LostPartition,
  RaidConfig,
  ScanMode,
  ScanProgress,
  VolumeInfo,
} from "../types";
import { formatBytes, mediaLabel } from "../utils/format";
import {
  DesktopIllustration,
  DocumentsIllustration,
  DriveIllustration,
  LostPartitionIllustration,
  RecycleBinIllustration,
  SelectFolderIllustration,
} from "./DriveIllustrations";
import { RaidPanel } from "./RaidPanel";
import { RepairWorkbench } from "./RepairWorkbench";
import { WinPePanel } from "./WinPePanel";
import { SmartHealthPanel } from "./SmartHealthPanel";
import { VaultPanel } from "./VaultPanel";
import type { NavSection } from "./Sidebar";

interface DriveOverviewProps {
  activeSection: NavSection;
  volumes: VolumeInfo[];
  selectedVolume: VolumeInfo | null;
  isAdmin: boolean;
  error: string | null;
  backingUp: boolean;
  backupProgress: ImageProgress | null;
  backupReport: ImageReport | null;
  searchingPartitions: boolean;
  lostPartProgress: ScanProgress | null;
  lostPartitions: LostPartition[] | null;
  smartReports: DiskSmartReport[];
  smartLoading: boolean;
  onRefreshSmart: () => void;
  onJumpToBackup: (driveLetters: string[]) => void;
  onOpenFolder: (path: string) => void;
  onSelectVolume: (vol: VolumeInfo) => void;
  onRefreshVolumes: () => void;
  onStartScan: (
    volume: VolumeInfo,
    mode: ScanMode,
    options?: {
      partitionOverride?: { offset: number; length: number };
      initialFolderFilter?: string | null;
      quickTargetLabel?: string | null;
    }
  ) => void;
  onQuickLocation: (kind: "recycle_bin" | "desktop" | "documents" | "folder") => void;
  onStartBackup: (volume: VolumeInfo) => void;
  onCancelTask: () => void;
  onSearchLostPartitions: (volume: VolumeInfo) => void;
  onRelaunchAdmin: () => void;
  onOpenImage: () => void;
  onRemoveImage: (id: string) => void;
  onScanRaid: (config: RaidConfig, mode: ScanMode) => void;
}

export function DriveOverview({
  activeSection,
  volumes,
  selectedVolume,
  isAdmin,
  error,
  backingUp,
  backupProgress,
  backupReport,
  searchingPartitions,
  lostPartProgress,
  lostPartitions,
  smartReports,
  smartLoading,
  onRefreshSmart,
  onJumpToBackup,
  onOpenFolder,
  onSelectVolume,
  onRefreshVolumes,
  onStartScan,
  onQuickLocation,
  onStartBackup,
  onCancelTask,
  onSearchLostPartitions,
  onRelaunchAdmin,
  onOpenImage,
  onRemoveImage,
  onScanRaid,
}: DriveOverviewProps) {
  const { settings } = useSettings();
  const { t, locale } = useI18n();
  const [scanMode, setScanMode] = useState<ScanMode>(
    () => settings.defaultScanMode
  );
  const [blOpen, setBlOpen] = useState(false);
  const [blSecret, setBlSecret] = useState("");
  const [blUsePass, setBlUsePass] = useState(false);
  const [blBusy, setBlBusy] = useState(false);
  const [blMsg, setBlMsg] = useState<{ ok: boolean; text: string } | null>(null);

  async function handleUnlockBitLocker() {
    if (!selectedVolume?.mount_point || !blSecret.trim()) return;
    setBlBusy(true);
    setBlMsg(null);
    try {
      const res = await invoke<BitLockerUnlockResult>("unlock_bitlocker", {
        driveLetter: selectedVolume.mount_point.slice(0, 2),
        secret: blSecret.trim(),
        usePassword: blUsePass,
      });
      setBlMsg({ ok: res.success, text: res.message });
      if (res.success) {
        setBlSecret("");
        onRefreshVolumes();
      }
    } catch (err) {
      setBlMsg({ ok: false, text: String(err) });
    } finally {
      setBlBusy(false);
    }
  }

  useEffect(() => {
    setScanMode(settings.defaultScanMode);
  }, [settings.defaultScanMode]);

  const systemDrives = volumes.filter((v) => v.media_type !== "disk_image");
  const diskImages = volumes.filter((v) => v.media_type === "disk_image");
  const busy = backingUp || searchingPartitions;

  const fsUpper = (selectedVolume?.file_system ?? "").toUpperCase();
  const supportsQuick =
    fsUpper.includes("NTFS") ||
    fsUpper.includes("FAT32") ||
    fsUpper.includes("EXFAT") ||
    fsUpper.includes("EXT4") ||
    fsUpper.includes("HFS+");
  const effectiveMode: ScanMode =
    scanMode === "quick" && !supportsQuick ? "deep" : scanMode;
  const canScan = Boolean(selectedVolume && !selectedVolume.requires_admin);

  function renderDriveCard(vol: VolumeInfo, removableBadge = false) {
    const selected = selectedVolume?.id === vol.id;
    const isImage = vol.media_type === "disk_image";
    const usedBytes = Math.max(0, vol.total_bytes - vol.free_bytes);
    const usedPct =
      vol.total_bytes > 0
        ? Math.min(100, Math.round((usedBytes / vol.total_bytes) * 100))
        : 0;
    const diskSmart =
      vol.physical_disk_index !== null
        ? smartReports.find(
            (r) => r.physical_disk_index === vol.physical_disk_index
          )
        : undefined;

    return (
      <div
        key={vol.id}
        role="button"
        tabIndex={0}
        onClick={() => onSelectVolume(vol)}
        onDoubleClick={() => {
          if (!vol.requires_admin && !busy) {
            const isQuickCapable =
              vol.file_system.toUpperCase().includes("NTFS") ||
              vol.file_system.toUpperCase().includes("FAT32") ||
              vol.file_system.toUpperCase().includes("EXFAT") ||
              vol.file_system.toUpperCase().includes("EXT4") ||
              vol.file_system.toUpperCase().includes("HFS+");
            const modeToRun: ScanMode =
              scanMode === "quick" && !isQuickCapable ? "deep" : scanMode;
            onStartScan(vol, modeToRun);
          }
        }}
        onKeyDown={(e) => {
          if (e.key === "Enter" || e.key === " ") {
            e.preventDefault();
            onSelectVolume(vol);
          }
        }}
        className={`group relative rounded-2xl border p-4 text-left transition-all cursor-pointer flex items-center gap-3.5 ${
          selected
            ? "bg-[#f4faff] border-[#0086e6] shadow-[0_3px_12px_rgba(0,134,230,0.12)] ring-1 ring-[#0086e6]/20"
            : "bg-white border-[#e0eaf4] hover:border-[#b8d4ee] hover:bg-[#fafdff]"
        }`}
      >
        {/* Top-right selection checkmark like EaseUS */}
        {selected && !removableBadge && (
          <span className="absolute top-2.5 right-2.5 w-5 h-5 rounded-full bg-[#0086e6] text-white flex items-center justify-center shadow-sm">
            <Check className="w-3.5 h-3.5 stroke-[2.75]" />
          </span>
        )}

        {removableBadge && (
          <button
            type="button"
            onClick={(e) => {
              e.stopPropagation();
              onRemoveImage(vol.id);
            }}
            title={t("drives.closeImageTitle")}
            className="absolute top-2.5 right-2.5 p-1 rounded-full text-[#7d94ab] hover:text-[#102336] hover:bg-[#e5eff9] cursor-pointer"
          >
            <X className="w-3.5 h-3.5" />
          </button>
        )}

        <DriveIllustration
          mediaType={vol.media_type}
          isSystemDrive={vol.is_system_drive}
          className="w-12 h-12 shrink-0"
        />

        <div className="min-w-0 flex-1 pr-4">
          <div className="font-semibold text-[13.5px] text-[#102336] truncate">
            {vol.display_name}
          </div>

          {!isImage ? (
            <>
              <div className="mt-2 h-1.5 w-full bg-[#e4edf6] rounded-full overflow-hidden">
                <div
                  className={`h-full rounded-full ${
                    usedPct > 90
                      ? "bg-[#d63649]"
                      : "bg-gradient-to-r from-[#0096ee] to-[#0076dc]"
                  }`}
                  style={{ width: `${Math.max(2, usedPct)}%` }}
                />
              </div>
              <div className="mt-1.5 flex items-center justify-between gap-2 text-[11.5px] text-[#526a82] tabular-nums">
                <span className="truncate">
                  {formatBytes(usedBytes)} / {formatBytes(vol.total_bytes)}
                </span>
                <span className="shrink-0 text-[11px] font-medium text-[#6d849c]">
                  {vol.file_system}
                </span>
              </div>
            </>
          ) : (
            <div className="mt-1.5 flex items-center justify-between gap-2 text-[11.5px] text-[#526a82] tabular-nums">
              <span className="truncate">{formatBytes(vol.total_bytes)}</span>
              <span className="shrink-0 px-1.5 py-0.5 rounded bg-[#e8f4fe] text-[#0070d2] text-[10.5px] font-medium">
                {vol.file_system}
              </span>
            </div>
          )}

          <div className="mt-1 flex flex-wrap items-center gap-2 text-[11px]">
            <span className="text-[#7d94ab]">{mediaLabel(vol.media_type, t)}</span>
            {vol.is_bitlocker && (
              <span
                title={vol.bitlocker_info ?? t("drives.bitlockerTitle")}
                className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded bg-[#fff3df] text-[#a85100] font-semibold"
              >
                <Lock className="w-3 h-3" />
                BitLocker
              </span>
            )}
            {vol.media_type === "ssd" && vol.trim_enabled === true && (
              <span
                title={t("drives.trimTitle")}
                className="inline-flex items-center gap-1 text-[#da6f04] font-medium"
              >
                <span className="w-1.5 h-1.5 rounded-full bg-[#f5820d]" />
                {t("drives.trimBadge")}
              </span>
            )}
            {diskSmart && diskSmart.temperature_celsius !== null && (
              <span
                title={t("drives.smartTooltip", {
                  score: diskSmart.health_score,
                  temp:
                    formatTemperature(
                      diskSmart.temperature_celsius,
                      settings.temperatureUnit
                    ) ?? "",
                })}
                className={`inline-flex items-center gap-0.5 font-medium tabular-nums ${
                  diskSmart.health_level === "critical"
                    ? "text-[#c02638]"
                    : diskSmart.health_level === "caution"
                      ? "text-[#da6f04]"
                      : "text-[#0a7a5e]"
                }`}
              >
                <Thermometer className="w-3 h-3" />
                {formatTemperature(
                  diskSmart.temperature_celsius,
                  settings.temperatureUnit
                )}
              </span>
            )}
            {vol.requires_admin && (
              <span className="text-[#da6f04] font-medium">
                {t("drives.needsAdmin")}
              </span>
            )}
          </div>
        </div>
      </div>
    );
  }

  function renderScanActionBar() {
    return (
      <div className="shrink-0 px-8 py-4 border-b border-[#e2ecf5] bg-[#fafdff] flex flex-wrap items-center justify-between gap-4">
        {/* Segmented Scan Mode selector */}
        <div className="flex flex-wrap items-center gap-3.5">
          <div className="inline-flex p-1 rounded-xl bg-[#ebf2fa] border border-[#dce7f3] text-[12.5px]">
            <button
              type="button"
              onClick={() => setScanMode("combined")}
              title={t("scanMode.combinedTitle")}
              className={`px-3.5 py-2 rounded-lg font-medium flex items-center gap-1.5 transition-all cursor-pointer ${
                effectiveMode === "combined"
                  ? "bg-white text-[#0070d2] shadow-xs font-semibold"
                  : "text-[#526a82] hover:text-[#102336]"
              }`}
            >
              <Layers className="w-3.5 h-3.5" />
              <span>{t("scanMode.combined")}</span>
            </button>
            <button
              type="button"
              disabled={!supportsQuick}
              onClick={() => setScanMode("quick")}
              title={t("scanMode.quickTitle")}
              className={`px-3.5 py-2 rounded-lg font-medium flex items-center gap-1.5 transition-all cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed ${
                effectiveMode === "quick"
                  ? "bg-white text-[#0070d2] shadow-xs font-semibold"
                  : "text-[#526a82] hover:text-[#102336]"
              }`}
            >
              <Zap className="w-3.5 h-3.5" />
              <span>{t("scanMode.quick")}</span>
            </button>
            <button
              type="button"
              onClick={() => setScanMode("deep")}
              title={t("scanMode.deepTitle")}
              className={`px-3.5 py-2 rounded-lg font-medium flex items-center gap-1.5 transition-all cursor-pointer ${
                effectiveMode === "deep"
                  ? "bg-white text-[#0070d2] shadow-xs font-semibold"
                  : "text-[#526a82] hover:text-[#102336]"
              }`}
            >
              <ScanSearch className="w-3.5 h-3.5" />
              <span>{t("scanMode.deep")}</span>
            </button>
            <button
              type="button"
              onClick={() => setScanMode("camera")}
              title={t("scanMode.cameraTitle")}
              className={`px-3.5 py-2 rounded-lg font-medium flex items-center gap-1.5 transition-all cursor-pointer ${
                effectiveMode === "camera"
                  ? "bg-white text-[#0070d2] shadow-xs font-semibold"
                  : "text-[#526a82] hover:text-[#102336]"
              }`}
            >
              <Camera className="w-3.5 h-3.5" />
              <span>{t("scanMode.camera")}</span>
            </button>
          </div>

          {selectedVolume && (
            <span className="text-[12.5px] text-[#6d849c] hidden lg:inline truncate max-w-[260px]">
              {t("scanMode.selected")}{" "}
              <strong className="text-[#102336] font-semibold">
                {selectedVolume.display_name}
              </strong>
            </span>
          )}
        </div>

        {/* Enlarged prominent primary CTA */}
        <button
          type="button"
          disabled={!canScan || busy}
          onClick={() => {
            if (selectedVolume) {
              onStartScan(selectedVolume, effectiveMode);
            }
          }}
          className="btn-brand-primary px-8 py-3.5 rounded-2xl text-white font-bold text-[15px] tracking-[-0.01em] shadow-[0_6px_18px_rgba(0,134,230,0.28)] flex items-center gap-2.5 cursor-pointer disabled:cursor-not-allowed"
        >
          <span>
            {effectiveMode === "combined"
              ? t("scanMode.cta.combined")
              : effectiveMode === "quick"
                ? t("scanMode.cta.quick")
                : effectiveMode === "camera"
                  ? t("scanMode.cta.camera")
                  : t("scanMode.cta.deep")}
          </span>
          <ChevronRight className="w-5 h-5 stroke-[2.75]" />
        </button>
      </div>
    );
  }

  return (
    <div className="flex-1 flex flex-col min-w-0 h-full bg-white rounded-tl-2xl border-t border-l border-[#dce7f3] shadow-[-2px_0_12px_rgba(16,35,54,0.03)] overflow-hidden">
      {/* Sticky top action bar on Drives & Disk Images views */}
      {(activeSection === "drives" || activeSection === "images") &&
        renderScanActionBar()}

      {/* Main scrollable content sheet */}
      <div className="flex-1 overflow-y-auto px-8 py-7">
        <div className="max-w-5xl mx-auto space-y-7">
          {/* ============ SECTION 1: DRIVES & QUICK LOCATIONS ============ */}
          {activeSection === "drives" && (
            <>
              <div className="flex items-center justify-between gap-4">
                <div className="flex items-center gap-2.5">
                  <h1 className="text-[21px] font-semibold text-[#102336] tracking-[-0.015em]">
                    {t("drives.title")}
                  </h1>
                  <button
                    type="button"
                    onClick={onRefreshVolumes}
                    title={t("drives.refreshTitle")}
                    className="p-1.5 rounded-lg text-[#6d849c] hover:text-[#0086e6] hover:bg-[#eaf5ff] transition-colors cursor-pointer"
                  >
                    <RefreshCw className="w-4 h-4" />
                  </button>
                </div>
              </div>

              {/* Contextual compact Admin banner (only when needed) */}
              {selectedVolume?.requires_admin && !isAdmin && (
                <div className="rounded-xl bg-[#fff7ec] border border-[#f8d4a6] px-4 py-3 flex flex-wrap items-center justify-between gap-3">
                  <div className="flex items-center gap-2.5 text-[12.5px] text-[#7c4304]">
                    <ShieldAlert className="w-4 h-4 text-[#f5820d] shrink-0" />
                    <span>
                      {t("drives.adminBanner")}{" "}
                      <span className="font-mono-tech font-semibold">
                        {selectedVolume.device_path}
                      </span>
                      .
                    </span>
                  </div>
                  <button
                    type="button"
                    onClick={onRelaunchAdmin}
                    className="px-3.5 py-1.5 rounded-lg bg-[#f5820d] hover:bg-[#da6f04] text-white text-[12px] font-semibold cursor-pointer transition-colors"
                  >
                    {t("app.runAsAdmin")}
                  </button>
                </div>
              )}

              {/* Internal & External Drives Grid */}
              <div className="space-y-3">
                <div className="text-[12.5px] font-medium text-[#6d849c]">
                  {t("drives.detected", { count: systemDrives.length })}
                </div>
                {systemDrives.length === 0 ? (
                  <div className="rounded-2xl border border-dashed border-[#c8dcf0] p-8 text-center text-[#526a82]">
                    {t("drives.empty")}
                  </div>
                ) : (
                  <div className="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-3.5">
                    {systemDrives.map((vol) => renderDriveCard(vol))}
                  </div>
                )}
              </div>

              {/* Quick Locations (Specify a location) */}
              <div className="space-y-3">
                <div className="text-[12.5px] font-medium text-[#6d849c]">
                  {t("drives.specificLocation")}
                </div>
                <div className="grid grid-cols-2 lg:grid-cols-4 gap-3.5">
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => onQuickLocation("recycle_bin")}
                    className="group rounded-2xl border border-[#e0eaf4] bg-white hover:border-[#8ec5f3] hover:bg-[#f6fbff] p-4 flex items-center gap-3.5 text-left transition-all cursor-pointer disabled:opacity-50"
                  >
                    <RecycleBinIllustration className="w-11 h-11 shrink-0" />
                    <div className="min-w-0">
                      <div className="font-semibold text-[13.5px] text-[#102336] group-hover:text-[#0070d2]">
                        {t("drives.loc.recycleBin")}
                      </div>
                      <div className="text-[11.5px] text-[#6d849c] truncate">
                        {t("drives.loc.recycleBinSub")}
                      </div>
                    </div>
                  </button>

                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => onQuickLocation("desktop")}
                    className="group rounded-2xl border border-[#e0eaf4] bg-white hover:border-[#8ec5f3] hover:bg-[#f6fbff] p-4 flex items-center gap-3.5 text-left transition-all cursor-pointer disabled:opacity-50"
                  >
                    <DesktopIllustration className="w-11 h-11 shrink-0" />
                    <div className="min-w-0">
                      <div className="font-semibold text-[13.5px] text-[#102336] group-hover:text-[#0070d2]">
                        {t("drives.loc.desktop")}
                      </div>
                      <div className="text-[11.5px] text-[#6d849c] truncate">
                        {t("drives.loc.desktopSub")}
                      </div>
                    </div>
                  </button>

                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => onQuickLocation("documents")}
                    className="group rounded-2xl border border-[#e0eaf4] bg-white hover:border-[#8ec5f3] hover:bg-[#f6fbff] p-4 flex items-center gap-3.5 text-left transition-all cursor-pointer disabled:opacity-50"
                  >
                    <DocumentsIllustration className="w-11 h-11 shrink-0" />
                    <div className="min-w-0">
                      <div className="font-semibold text-[13.5px] text-[#102336] group-hover:text-[#0070d2]">
                        {t("drives.loc.documents")}
                      </div>
                      <div className="text-[11.5px] text-[#6d849c] truncate">
                        {t("drives.loc.documentsSub")}
                      </div>
                    </div>
                  </button>

                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => onQuickLocation("folder")}
                    className="group rounded-2xl border border-[#e0eaf4] bg-white hover:border-[#8ec5f3] hover:bg-[#f6fbff] p-4 flex items-center gap-3.5 text-left transition-all cursor-pointer disabled:opacity-50"
                  >
                    <SelectFolderIllustration className="w-11 h-11 shrink-0" />
                    <div className="min-w-0">
                      <div className="font-semibold text-[13.5px] text-[#102336] group-hover:text-[#0070d2]">
                        {t("drives.loc.selectFolder")}
                      </div>
                      <div className="text-[11.5px] text-[#6d849c] truncate">
                        {t("drives.loc.selectFolderSub")}
                      </div>
                    </div>
                  </button>
                </div>
              </div>

              {/* BitLocker Lock Info Banner + Recovery Key Unlock */}
              {selectedVolume?.is_bitlocker && (
                <div className="rounded-xl bg-[#fff7ec] border border-[#f8d4a6] px-4 py-3 space-y-3 text-[12.5px] text-[#7c4304]">
                  <div className="flex flex-wrap items-center justify-between gap-3">
                    <div className="flex items-start gap-2.5 flex-1 min-w-0">
                      <Lock className="w-4 h-4 text-[#f5820d] shrink-0 mt-0.5" />
                      <span>
                        <strong>{t("drives.bitlockerDetected")}</strong>{" "}
                        {selectedVolume.bitlocker_info ??
                          t("drives.bitlockerFallback")}
                      </span>
                    </div>
                    {selectedVolume.mount_point && (
                      <button
                        type="button"
                        onClick={() => {
                          setBlOpen((v) => !v);
                          setBlMsg(null);
                        }}
                        className="shrink-0 px-3 py-1.5 rounded-lg bg-[#f5820d] hover:bg-[#da6f04] text-white text-[12px] font-semibold flex items-center gap-1.5 cursor-pointer"
                      >
                        <KeyRound className="w-3.5 h-3.5" />
                        <span>{t("bitlocker.unlockBtn")}</span>
                      </button>
                    )}
                  </div>

                  {blOpen && selectedVolume.mount_point && (
                    <div className="pt-2 border-t border-[#f3d4a7] space-y-2.5">
                      <div className="flex flex-wrap items-center gap-2">
                        <div className="inline-flex rounded-lg bg-white border border-[#e7c593] p-0.5 text-[11.5px]">
                          <button
                            type="button"
                            onClick={() => setBlUsePass(false)}
                            className={`px-2.5 py-1 rounded-md font-medium cursor-pointer ${
                              !blUsePass
                                ? "bg-[#f5820d] text-white"
                                : "text-[#7c4304]"
                            }`}
                          >
                            {t("bitlocker.useKey")}
                          </button>
                          <button
                            type="button"
                            onClick={() => setBlUsePass(true)}
                            className={`px-2.5 py-1 rounded-md font-medium cursor-pointer ${
                              blUsePass
                                ? "bg-[#f5820d] text-white"
                                : "text-[#7c4304]"
                            }`}
                          >
                            {t("bitlocker.usePass")}
                          </button>
                        </div>

                        <input
                          type={blUsePass ? "password" : "text"}
                          value={blSecret}
                          onChange={(e) => setBlSecret(e.target.value)}
                          placeholder={
                            blUsePass
                              ? t("bitlocker.passPlaceholder")
                              : t("bitlocker.keyPlaceholder")
                          }
                          className="flex-1 min-w-[240px] px-3 py-1.5 rounded-lg border border-[#e7c593] bg-white text-[#102336] text-[12px] font-mono-tech focus:outline-none focus:border-[#f5820d]"
                        />

                        <button
                          type="button"
                          disabled={blBusy || !blSecret.trim()}
                          onClick={handleUnlockBitLocker}
                          className="px-3.5 py-1.5 rounded-lg bg-[#0086e6] hover:bg-[#006ec4] text-white text-[12px] font-semibold cursor-pointer disabled:opacity-50"
                        >
                          {blBusy
                            ? t("bitlocker.unlocking")
                            : t("bitlocker.unlockAction")}
                        </button>
                      </div>

                      {blMsg && (
                        <div
                          className={`text-[12px] font-medium ${
                            blMsg.ok ? "text-[#0a7a5e]" : "text-[#b42333]"
                          }`}
                        >
                          {blMsg.text}
                        </div>
                      )}
                    </div>
                  )}
                </div>
              )}

              {/* Subtle SSD TRIM note */}
              {selectedVolume?.media_type === "ssd" &&
                selectedVolume.trim_enabled === true && (
                  <div className="rounded-xl bg-[#f7fafd] border border-[#dce7f3] px-4 py-2.5 flex items-center gap-2.5 text-[12px] text-[#526a82]">
                    <AlertTriangle className="w-4 h-4 text-[#f5820d] shrink-0" />
                    <span>
                      <strong>{selectedVolume.display_name}</strong>{" "}
                      {t("drives.ssdTrimNotice")}
                    </span>
                  </div>
                )}
            </>
          )}

          {/* ============ SECTION 2: DISK IMAGES ============ */}
          {activeSection === "images" && (
            <>
              <div className="flex items-center justify-between gap-4">
                <div>
                  <h1 className="text-[21px] font-semibold text-[#102336] tracking-[-0.015em]">
                    {t("images.title")}
                  </h1>
                  <p className="mt-1 text-[13px] text-[#526a82]">
                    {t("images.subtitle")}
                  </p>
                </div>
                <button
                  type="button"
                  onClick={onOpenImage}
                  className="px-4 py-2 rounded-xl border border-[#0086e6] bg-[#eaf5ff] hover:bg-[#daeeff] text-[#0070d2] text-[13px] font-semibold flex items-center gap-1.5 cursor-pointer"
                >
                  <Plus className="w-4 h-4" />
                  <span>{t("images.addBtn")}</span>
                </button>
              </div>

              <div className="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-3.5">
                {diskImages.map((img) => renderDriveCard(img, true))}

                <button
                  type="button"
                  onClick={onOpenImage}
                  className="rounded-2xl border-2 border-dashed border-[#c5dbf0] hover:border-[#0086e6] hover:bg-[#f4faff] p-5 flex items-center justify-center gap-2.5 text-[#0070d2] font-medium text-[13px] transition-colors cursor-pointer min-h-[104px]"
                >
                  <Plus className="w-5 h-5" />
                  <span>{t("images.openCard")}</span>
                </button>
              </div>
            </>
          )}

          {/* ============ SECTION 3: ADVANCED CAMERA RECOVERY ============ */}
          {activeSection === "camera" && (
            <>
              <div>
                <h1 className="text-[21px] font-semibold text-[#102336] tracking-[-0.015em]">
                  {t("camera.title")}
                </h1>
                <p className="mt-1 text-[13px] text-[#526a82] max-w-3xl">
                  {t("camera.subtitle")}
                </p>
              </div>

              <div className="space-y-3">
                <div className="text-[12.5px] font-medium text-[#6d849c]">
                  {t("camera.selectMedia", { count: volumes.length })}
                </div>
                <div className="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-3.5">
                  {volumes.map((vol) => renderDriveCard(vol))}
                </div>
              </div>

              <div className="rounded-2xl bg-[#f6faff] border border-[#dce7f3] p-5 flex flex-wrap items-center justify-between gap-4">
                <div className="flex items-start gap-3 max-w-xl">
                  <Camera className="w-5 h-5 text-[#0086e6] shrink-0 mt-0.5" />
                  <div className="text-[12.5px] text-[#526a82]">
                    {t("camera.verifyNote")}
                  </div>
                </div>
                <div className="flex items-center gap-2">
                  {selectedVolume?.requires_admin && !isAdmin && (
                    <button
                      type="button"
                      onClick={onRelaunchAdmin}
                      className="px-4 py-2.5 rounded-xl bg-[#f5820d] hover:bg-[#da6f04] text-white text-[12.5px] font-semibold cursor-pointer"
                    >
                      {t("app.runAsAdmin")}
                    </button>
                  )}
                  <button
                    type="button"
                    disabled={!canScan || busy}
                    onClick={() => {
                      if (selectedVolume) onStartScan(selectedVolume, "camera");
                    }}
                    className="btn-brand-primary px-5 py-2.5 rounded-xl text-white font-semibold text-[13px] flex items-center gap-2 cursor-pointer disabled:cursor-not-allowed"
                  >
                    <Camera className="w-4 h-4" />
                    <span>{t("camera.startBtn")}</span>
                  </button>
                </div>
              </div>
            </>
          )}

          {/* ============ SECTION 4: VIDEO REPAIR ============ */}
          {activeSection === "video_repair" && (
            <RepairWorkbench mode="video" onOpenFolder={onOpenFolder} />
          )}

          {/* ============ SECTION 5: DOCUMENT & PHOTO REPAIR ============ */}
          {activeSection === "doc_repair" && (
            <RepairWorkbench mode="document" onOpenFolder={onOpenFolder} />
          )}

          {/* ============ SECTION 5B: RECOVERY VAULT ============ */}
          {activeSection === "vault" && (
            <VaultPanel onOpenFolder={onOpenFolder} />
          )}

          {/* ============ SECTION 5C: RAID RECONSTRUCTOR ============ */}
          {activeSection === "raid" && (
            <RaidPanel volumes={volumes} onScanRaid={onScanRaid} />
          )}

          {/* ============ SECTION 5D: WINPE BOOTABLE USB ============ */}
          {activeSection === "winpe" && (
            <WinPePanel
              isAdmin={isAdmin}
              onRelaunchAdmin={onRelaunchAdmin}
              onOpenFolder={onOpenFolder}
            />
          )}

          {/* ============ SECTION 6: S.M.A.R.T. DISK HEALTH ============ */}
          {activeSection === "smart" && (
            <SmartHealthPanel
              reports={smartReports}
              loading={smartLoading}
              isAdmin={isAdmin}
              onRefresh={onRefreshSmart}
              onRelaunchAdmin={onRelaunchAdmin}
              onJumpToBackup={onJumpToBackup}
            />
          )}

          {/* ============ SECTION 7: LOST PARTITION RESCUE ============ */}
          {activeSection === "lost_partitions" && (
            <>
              <div>
                <h1 className="text-[21px] font-semibold text-[#102336] tracking-[-0.015em]">
                  {t("lost.title")}
                </h1>
                <p className="mt-1 text-[13px] text-[#526a82]">
                  {t("lost.subtitle")}
                </p>
              </div>

              <div className="space-y-3">
                <div className="text-[12.5px] font-medium text-[#6d849c]">
                  {t("lost.selectMedia", { count: volumes.length })}
                </div>
                <div className="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-3.5">
                  {volumes.map((vol) => renderDriveCard(vol))}
                </div>
              </div>

              <div className="flex flex-wrap items-center gap-3">
                <button
                  type="button"
                  disabled={!canScan || busy}
                  onClick={() => {
                    if (selectedVolume) onSearchLostPartitions(selectedVolume);
                  }}
                  className="btn-brand-primary px-5 py-2.5 rounded-xl text-white font-semibold text-[13px] flex items-center gap-2 cursor-pointer disabled:cursor-not-allowed"
                >
                  <Radar className="w-4 h-4" />
                  <span>{t("lost.startBtn")}</span>
                </button>
                {selectedVolume?.requires_admin && !isAdmin && (
                  <button
                    type="button"
                    onClick={onRelaunchAdmin}
                    className="px-4 py-2.5 rounded-xl bg-[#f5820d] hover:bg-[#da6f04] text-white text-[12.5px] font-semibold cursor-pointer"
                  >
                    {t("app.runAsAdmin")}
                  </button>
                )}
              </div>

              {searchingPartitions && (
                <div className="p-5 rounded-2xl bg-[#f4faff] border border-[#cde3f8] space-y-2.5">
                  <div className="flex items-center justify-between text-[13px] tabular-nums">
                    <span className="font-medium text-[#102336]">
                      {lostPartProgress?.phase ?? t("lost.searching")}
                    </span>
                    <div className="flex items-center gap-3">
                      <span className="font-semibold text-[#0086e6]">
                        {(lostPartProgress?.percent ?? 0).toFixed(1)}%
                      </span>
                      <button
                        type="button"
                        onClick={onCancelTask}
                        className="text-[#d63649] hover:underline font-medium cursor-pointer"
                      >
                        {t("app.cancel")}
                      </button>
                    </div>
                  </div>
                  <div className="h-2 w-full bg-[#dceaf7] rounded-full overflow-hidden">
                    <div
                      className="h-full bg-gradient-to-r from-[#0096ee] to-[#0ea882] transition-[width] duration-150"
                      style={{
                        width: `${Math.min(100, lostPartProgress?.percent ?? 2)}%`,
                      }}
                    />
                  </div>
                </div>
              )}

              {lostPartitions && !searchingPartitions && (
                <div className="space-y-3">
                  <div className="text-[13px] font-semibold text-[#102336]">
                    {t("lost.foundTitle", { count: lostPartitions.length })}
                  </div>
                  {lostPartitions.length === 0 ? (
                    <div className="rounded-2xl border border-[#dce7f3] bg-[#fafdff] p-5 text-[13px] text-[#526a82]">
                      {t("lost.noneFound")}
                    </div>
                  ) : (
                    <div className="grid grid-cols-1 md:grid-cols-2 gap-3.5">
                      {lostPartitions.map((lp, idx) => (
                        <div
                          key={`${lp.offset_bytes}-${lp.fs_type}-${idx}`}
                          className="rounded-2xl border border-[#f4d2a8] bg-[#fffcf7] p-4 flex items-center justify-between gap-3"
                        >
                          <div className="flex items-center gap-3.5 min-w-0">
                            <LostPartitionIllustration className="w-12 h-12 shrink-0" />
                            <div className="min-w-0 space-y-0.5">
                              <div className="font-semibold text-[#102336] flex items-center gap-2 flex-wrap">
                                <span>
                                  {t("lost.partitionLabel", {
                                    fs: lp.fs_type,
                                    size: formatBytes(lp.length_bytes),
                                  })}
                                </span>
                              </div>
                              <div className="flex flex-wrap gap-1.5 text-[11px]">
                                {lp.via_backup_boot && (
                                  <span className="px-2 py-0.5 rounded-full bg-[#fff1dc] text-[#b85a00] font-medium">
                                    {t("lost.viaBackupBoot")}
                                  </span>
                                )}
                                {!lp.is_listed_in_table && (
                                  <span className="px-2 py-0.5 rounded-full bg-[#e8f8f3] text-[#0a7a5e] font-medium">
                                    {t("lost.badgeLost")}
                                  </span>
                                )}
                              </div>
                              <div className="text-[11px] font-mono-tech text-[#6d849c] tabular-nums">
                                {t("lost.offsetLabel", {
                                  offset: lp.offset_bytes.toLocaleString(locale),
                                })}
                              </div>
                            </div>
                          </div>

                          <button
                            type="button"
                            onClick={() => {
                              if (selectedVolume) {
                                onStartScan(selectedVolume, "quick", {
                                  partitionOverride: {
                                    offset: lp.offset_bytes,
                                    length: lp.length_bytes,
                                  },
                                });
                              }
                            }}
                            className="shrink-0 px-3.5 py-2 rounded-xl bg-[#0086e6] hover:bg-[#006ec4] text-white text-[12px] font-semibold cursor-pointer"
                          >
                            {t("lost.scanBtn")}
                          </button>
                        </div>
                      ))}
                    </div>
                  )}
                </div>
              )}
            </>
          )}

          {/* ============ SECTION 4: BYTE-TO-BYTE DISK BACKUP ============ */}
          {activeSection === "backup" && (
            <>
              <div>
                <h1 className="text-[21px] font-semibold text-[#102336] tracking-[-0.015em]">
                  {t("backup.title")}
                </h1>
                <p className="mt-1 text-[13px] text-[#526a82]">
                  {t("backup.subtitle")}
                </p>
              </div>

              <div className="space-y-3">
                <div className="text-[12.5px] font-medium text-[#6d849c]">
                  {t("backup.selectMedia", { count: volumes.length })}
                </div>
                <div className="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-3.5">
                  {volumes.map((vol) => renderDriveCard(vol))}
                </div>
              </div>

              <div className="rounded-2xl bg-[#f6faff] border border-[#dce7f3] p-5 flex flex-wrap items-center justify-between gap-4">
                <div className="flex items-start gap-3 max-w-xl">
                  <ShieldCheck className="w-5 h-5 text-[#0ea882] shrink-0 mt-0.5" />
                  <div className="text-[12.5px] text-[#526a82]">
                    {t("backup.safetyNote")}
                  </div>
                </div>

                <div className="flex items-center gap-2">
                  {selectedVolume?.requires_admin && !isAdmin && (
                    <button
                      type="button"
                      onClick={onRelaunchAdmin}
                      className="px-4 py-2.5 rounded-xl bg-[#f5820d] hover:bg-[#da6f04] text-white text-[12.5px] font-semibold cursor-pointer"
                    >
                      {t("app.runAsAdmin")}
                    </button>
                  )}
                  <button
                    type="button"
                    disabled={!canScan || busy}
                    onClick={() => {
                      if (selectedVolume) onStartBackup(selectedVolume);
                    }}
                    className="btn-brand-primary px-5 py-2.5 rounded-xl text-white font-semibold text-[13px] flex items-center gap-2 cursor-pointer disabled:cursor-not-allowed"
                  >
                    <Copy className="w-4 h-4" />
                    <span>{t("backup.startBtn")}</span>
                  </button>
                </div>
              </div>

              {backingUp && (
                <div className="p-5 rounded-2xl bg-[#f4faff] border border-[#cde3f8] space-y-2.5">
                  <div className="flex items-center justify-between text-[13px] tabular-nums">
                    <span className="font-medium text-[#102336]">
                      {t("backup.copying")}{" "}
                      {backupProgress
                        ? `${formatBytes(backupProgress.bytes_copied)} / ${formatBytes(backupProgress.total_bytes)}`
                        : ""}
                    </span>
                    <div className="flex items-center gap-3">
                      <span className="font-semibold text-[#0086e6]">
                        {(backupProgress?.percent ?? 0).toFixed(1)}%
                      </span>
                      <button
                        type="button"
                        onClick={onCancelTask}
                        className="text-[#d63649] hover:underline font-medium cursor-pointer"
                      >
                        {t("app.cancel")}
                      </button>
                    </div>
                  </div>
                  <div className="h-2 w-full bg-[#dceaf7] rounded-full overflow-hidden">
                    <div
                      className="h-full bg-gradient-to-r from-[#0096ee] to-[#0ea882]"
                      style={{
                        width: `${Math.min(100, backupProgress?.percent ?? 2)}%`,
                      }}
                    />
                  </div>
                  {backupProgress && backupProgress.bad_sectors > 0 && (
                    <div className="text-[12px] text-[#da6f04]">
                      {t("backup.badSectorsSkipped", {
                        count: backupProgress.bad_sectors,
                      })}
                    </div>
                  )}
                </div>
              )}

              {backupReport && !backingUp && (
                <div className="p-4 rounded-2xl bg-[#e8f8f3] border border-[#b6e6d7] text-[13px] text-[#0a6b52]">
                  {t("backup.completed", {
                    size: formatBytes(backupReport.bytes_copied),
                  })}{" "}
                  <span className="font-mono-tech select-text font-medium">
                    {backupReport.output_path}
                  </span>{" "}
                  {backupReport.bad_sectors > 0
                    ? t("backup.completedBad", {
                        count: backupReport.bad_sectors,
                      })
                    : t("backup.completedClean")}
                  .
                </div>
              )}
            </>
          )}

          {error && (
            <div className="rounded-xl bg-[#fef0f1] border border-[#f5c0c6] px-4 py-3 text-[13px] text-[#9e1c2b]">
              {error}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
