import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open, save } from "@tauri-apps/plugin-dialog";
import { Check, ChevronDown, Settings, Shield } from "lucide-react";
import appIconUrl from "./assets/app-icon.png";
import { DriveOverview } from "./components/DriveOverview";
import { ErrorReportModal } from "./components/ErrorReportModal";
import { FilePreviewModal } from "./components/FilePreviewModal";
import { LanguageFlag } from "./components/LanguageFlag";
import { RecoveryDialog } from "./components/RecoveryDialog";
import { ScanWorkspace } from "./components/ScanWorkspace";
import { SettingsModal } from "./components/SettingsModal";
import { type NavSection, Sidebar } from "./components/Sidebar";
import { LANGUAGES, useI18n } from "./i18n";
import { useSettings } from "./settings";
import {
  type ErrorReportPayload,
  reportAppError,
  setErrorReporterContext,
  subscribeErrorReports,
} from "./utils/errorReporter";
import { evaluateHonestyVerdict, isImpossibleVerdict } from "./utils/honesty";
import { APP_VERSION } from "./version";
import type {
  CrashLogPayload,
  DiskSmartReport,
  ImageProgress,
  ImageReport,
  LoadedSessionPayload,
  LostPartition,
  PreviewPayload,
  RaidConfig,
  RecoveredEntry,
  RecoveryReport,
  ScanMode,
  ScanProgress,
  ScanSummary,
  SystemStatus,
  VolumeInfo,
} from "./types";

function extractRelativeSubfolder(fullWinPath: string): {
  driveLetter: string | null;
  relativeFolder: string | null;
} {
  const norm = fullWinPath.replace(/\//g, "\\").replace(/\\+$/, "");
  if (norm.length >= 2 && norm[1] === ":") {
    const driveLetter = norm.slice(0, 2).toUpperCase();
    const rest = norm.slice(2);
    const rel = rest.length > 0 ? rest.toLowerCase() : "\\";
    return { driveLetter, relativeFolder: rel };
  }
  return { driveLetter: null, relativeFolder: null };
}

export default function App() {
  const { settings } = useSettings();
  const { lang, setLang, t } = useI18n();
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [langMenuOpen, setLangMenuOpen] = useState(false);
  const langMenuRef = useRef<HTMLDivElement | null>(null);

  const [sysStatus, setSysStatus] = useState<SystemStatus>({
    is_admin: false,
    system_drive: "C:",
    desktop_path: null,
    documents_path: null,
  });
  const [volumes, setVolumes] = useState<VolumeInfo[]>([]);
  const [selectedVolumeId, setSelectedVolumeId] = useState<string | null>(null);
  const [activeSection, setActiveSection] = useState<NavSection>("drives");

  const [viewMode, setViewMode] = useState<"overview" | "scan">("overview");
  const [scanning, setScanning] = useState(false);
  const [paused, setPaused] = useState(false);
  const [progress, setProgress] = useState<ScanProgress | null>(null);
  const [summary, setSummary] = useState<ScanSummary | null>(null);
  const [showCompleteNotice, setShowCompleteNotice] = useState(false);
  const [initialFolderFilter, setInitialFolderFilter] = useState<string | null>(
    null
  );
  const [quickTargetLabel, setQuickTargetLabel] = useState<string | null>(null);
  const [scanError, setScanError] = useState<string | null>(null);

  const [selectedIds, setSelectedIds] = useState<Set<number>>(new Set());

  const [savingSession, setSavingSession] = useState(false);
  const [saveStatusMessage, setSaveStatusMessage] = useState<string | null>(
    null
  );

  const [previewEntry, setPreviewEntry] = useState<RecoveredEntry | null>(null);
  const [previewPayload, setPreviewPayload] = useState<PreviewPayload | null>(
    null
  );
  const [previewLoading, setPreviewLoading] = useState(false);
  const [previewError, setPreviewError] = useState<string | null>(null);

  const [recoverOpen, setRecoverOpen] = useState(false);
  const [recovering, setRecovering] = useState(false);
  const [recoveryReport, setRecoveryReport] = useState<RecoveryReport | null>(
    null
  );
  const [recoveryError, setRecoveryError] = useState<string | null>(null);

  const [backingUp, setBackingUp] = useState(false);
  const [backupProgress, setBackupProgress] = useState<ImageProgress | null>(
    null
  );
  const [backupReport, setBackupReport] = useState<ImageReport | null>(null);

  const [searchingPartitions, setSearchingPartitions] = useState(false);
  const [lostPartProgress, setLostPartProgress] = useState<ScanProgress | null>(
    null
  );
  const [lostPartitions, setLostPartitions] = useState<LostPartition[] | null>(
    null
  );

  const [smartReports, setSmartReports] = useState<DiskSmartReport[]>([]);
  const [smartLoading, setSmartLoading] = useState(false);
  const [activeErrorReport, setActiveErrorReport] =
    useState<ErrorReportPayload | null>(null);

  const refreshSmart = useCallback(async () => {
    setSmartLoading(true);
    try {
      const reps = await invoke<DiskSmartReport[]>("list_disk_smart");
      setSmartReports(reps);
    } catch {
      // Non-fatal if S.M.A.R.T. query unavailable
    } finally {
      setSmartLoading(false);
    }
  }, []);

  const refreshVolumes = useCallback(async () => {
    try {
      const [status, vols] = await Promise.all([
        invoke<SystemStatus>("get_system_status"),
        invoke<VolumeInfo[]>("list_volumes"),
      ]);
      setSysStatus(status);
      setErrorReporterContext({
        isAdmin: status.is_admin,
        osInfo: status.os_info ?? "Windows",
        appVersion: APP_VERSION,
      });
      setVolumes(vols);
      setSelectedVolumeId((prev) =>
        prev && vols.some((v) => v.id === prev) ? prev : (vols[0]?.id ?? null)
      );
    } catch (err) {
      setScanError(String(err));
      reportAppError({ feature: "List Volumes", error: err });
    }
  }, []);

  useEffect(() => {
    refreshVolumes();
    if (settings.autoRefreshSmart) {
      refreshSmart();
    }
    // Check if the previous session ended with a Rust backend panic
    invoke<CrashLogPayload | null>("take_last_crash_log")
      .then((crash) => {
        if (crash) {
          reportAppError({
            feature: crash.feature,
            error: crash.message,
            details: `${crash.details}\nTimestamp: ${crash.timestamp_utc}`,
            isCrash: true,
            force: true,
          });
        }
      })
      .catch(() => {
        // Ignore if unavailable
      });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [refreshVolumes, refreshSmart]);

  useEffect(() => {
    const unsub = subscribeErrorReports((report) => {
      setActiveErrorReport((prev) => prev ?? report);
    });

    const onWindowError = (event: ErrorEvent) => {
      reportAppError({
        feature: "Unhandled Window Error",
        error: event.error ?? event.message,
        details: event.filename
          ? `${event.filename}:${event.lineno}:${event.colno}`
          : undefined,
        isCrash: true,
      });
    };

    const onUnhandledRejection = (event: PromiseRejectionEvent) => {
      reportAppError({
        feature: "Unhandled Async Rejection",
        error: event.reason,
        isCrash: true,
      });
    };

    window.addEventListener("error", onWindowError);
    window.addEventListener("unhandledrejection", onUnhandledRejection);
    return () => {
      unsub();
      window.removeEventListener("error", onWindowError);
      window.removeEventListener("unhandledrejection", onUnhandledRejection);
    };
  }, []);

  useEffect(() => {
    if (!langMenuOpen) return;
    function onDocClick(e: MouseEvent) {
      if (
        langMenuRef.current &&
        !langMenuRef.current.contains(e.target as Node)
      ) {
        setLangMenuOpen(false);
      }
    }
    document.addEventListener("mousedown", onDocClick);
    return () => document.removeEventListener("mousedown", onDocClick);
  }, [langMenuOpen]);

  useEffect(() => {
    const unlistenScan = listen<ScanProgress>("scan-progress", (event) => {
      setProgress(event.payload);
    });
    const unlistenImg = listen<ImageProgress>("image-progress", (event) => {
      setBackupProgress(event.payload);
    });
    const unlistenLost = listen<ScanProgress>(
      "lost-partition-progress",
      (event) => {
        setLostPartProgress(event.payload);
      }
    );
    return () => {
      unlistenScan.then((fn) => fn());
      unlistenImg.then((fn) => fn());
      unlistenLost.then((fn) => fn());
    };
  }, []);

  const selectedVolume =
    volumes.find((v) => v.id === selectedVolumeId) ?? null;
  const driveCount = volumes.filter((v) => v.media_type !== "disk_image").length;
  const imageCount = volumes.filter((v) => v.media_type === "disk_image").length;
  const smartWarningCount = smartReports.filter(
    (r) => r.health_level === "critical" || r.health_level === "caution"
  ).length;

  async function handleOpenFolder(path: string) {
    try {
      await invoke("open_folder", { path });
    } catch (err) {
      setRecoveryError(String(err));
    }
  }

  async function handleOpenDiskImage() {
    const picked = await open({
      multiple: false,
      title: t("dialog.pickDiskImage"),
      filters: [
        {
          name: "Disk Images",
          extensions: ["img", "vhd", "raw", "dd", "bin"],
        },
      ],
    });
    if (typeof picked === "string") {
      try {
        setScanError(null);
        const added = await invoke<VolumeInfo>("add_disk_image", {
          path: picked,
        });
        await refreshVolumes();
        setSelectedVolumeId(added.id);
        setActiveSection("images");
        setViewMode("overview");
        setSummary(null);
        setLostPartitions(null);
        setSelectedIds(new Set());
      } catch (err) {
        setScanError(String(err));
        reportAppError({ feature: "Open Disk Image", error: err });
      }
    }
  }

  async function handleRemoveDiskImage(id: string) {
    await invoke("remove_disk_image", { id });
    if (selectedVolumeId === id) {
      setSummary(null);
      setLostPartitions(null);
      setViewMode("overview");
    }
    await refreshVolumes();
  }

  async function handleScanRaid(config: RaidConfig, mode: ScanMode) {
    setScanError(null);
    setSummary(null);
    setShowCompleteNotice(false);
    setInitialFolderFilter(null);
    setQuickTargetLabel(null);
    setSaveStatusMessage(null);
    setSelectedIds(new Set());
    setProgress(null);
    setPaused(false);
    setScanning(true);
    setViewMode("scan");

    try {
      const res = await invoke<LoadedSessionPayload>("scan_raid_array", {
        config,
        mode,
      });
      setVolumes((prev) =>
        prev.some((v) => v.id === res.volume.id) ? prev : [...prev, res.volume]
      );
      setSelectedVolumeId(res.volume.id);
      setSummary(res.summary);
      setShowCompleteNotice(settings.showScanCompleteModal);
    } catch (err) {
      setScanError(String(err));
      reportAppError({
        feature: "RAID Scan",
        error: err,
        details: `RAID level: ${config.level}, mode: ${mode}`,
      });
      setViewMode("overview");
    } finally {
      setScanning(false);
      setPaused(false);
    }
  }

  async function handleStartScan(
    vol: VolumeInfo,
    mode: ScanMode,
    options?: {
      partitionOverride?: { offset: number; length: number };
      initialFolderFilter?: string | null;
      quickTargetLabel?: string | null;
    }
  ) {
    setScanError(null);
    setSummary(null);
    setShowCompleteNotice(false);
    setInitialFolderFilter(options?.initialFolderFilter ?? null);
    setQuickTargetLabel(options?.quickTargetLabel ?? null);
    setSaveStatusMessage(null);
    setSelectedIds(new Set());
    setProgress(null);
    setPaused(false);
    setScanning(true);
    setSelectedVolumeId(vol.id);
    setViewMode("scan");

    try {
      const res = await invoke<ScanSummary>("start_scan", {
        volume: vol,
        mode,
        partitionOffset: options?.partitionOverride?.offset ?? null,
        partitionLength: options?.partitionOverride?.length ?? null,
      });
      setSummary(res);
      setShowCompleteNotice(settings.showScanCompleteModal);
    } catch (err) {
      setScanError(String(err));
      reportAppError({
        feature: `Volume Scan (${mode})`,
        error: err,
        details: `FS: ${vol.file_system}, media: ${vol.media_type}`,
      });
      setViewMode("overview");
    } finally {
      setScanning(false);
      setPaused(false);
    }
  }

  async function handleQuickLocation(
    kind: "recycle_bin" | "desktop" | "documents" | "folder"
  ) {
    setScanError(null);

    if (kind === "recycle_bin") {
      const targetVol =
        selectedVolume ??
        volumes.find((v) => v.is_system_drive) ??
        volumes[0] ??
        null;
      if (!targetVol) {
        setScanError(t("err.noRecycleDrive"));
        return;
      }
      if (targetVol.requires_admin) {
        setSelectedVolumeId(targetVol.id);
        setScanError(
          t("err.recycleNeedsAdmin", { drive: targetVol.display_name })
        );
        return;
      }
      await handleStartScan(targetVol, "quick", {
        initialFolderFilter: "\\$recycle.bin",
        quickTargetLabel: t("drives.loc.recycleBin"),
      });
      return;
    }

    let fullPath: string | null = null;
    let label = "";

    if (kind === "desktop") {
      fullPath = sysStatus.desktop_path;
      label = t("drives.loc.desktop");
    } else if (kind === "documents") {
      fullPath = sysStatus.documents_path;
      label = t("drives.loc.documents");
    } else if (kind === "folder") {
      const picked = await open({
        directory: true,
        multiple: false,
        title: t("dialog.pickFolder"),
      });
      if (typeof picked !== "string") return;
      fullPath = picked;
      label = picked.split(/[\\/]/).filter(Boolean).pop() ?? picked;
    }

    if (!fullPath) {
      setScanError(t("err.folderNotDetected", { label }));
      return;
    }

    const { driveLetter, relativeFolder } = extractRelativeSubfolder(fullPath);
    const matchingVol =
      volumes.find(
        (v) =>
          driveLetter &&
          v.mount_point &&
          v.mount_point.slice(0, 2).toUpperCase() === driveLetter
      ) ??
      volumes.find((v) => v.is_system_drive) ??
      null;

    if (!matchingVol) {
      setScanError(t("err.folderDriveNotFound", { path: fullPath }));
      return;
    }

    if (matchingVol.requires_admin) {
      setSelectedVolumeId(matchingVol.id);
      setScanError(
        t("err.folderNeedsAdmin", {
          path: fullPath,
          drive: matchingVol.display_name,
        })
      );
      return;
    }

    await handleStartScan(matchingVol, "quick", {
      initialFolderFilter: relativeFolder,
      quickTargetLabel: label,
    });
  }

  async function handlePauseScan() {
    await invoke("pause_scan");
    setPaused(true);
  }

  async function handleResumeScan() {
    await invoke("resume_scan");
    setPaused(false);
  }

  async function handleCancelScan() {
    await invoke("cancel_scan");
    setPaused(false);
  }

  async function handleSaveSession() {
    if (!selectedVolume) return;
    const dest = await save({
      title: t("dialog.saveSession"),
      defaultPath: `${selectedVolume.label || "revivedisk"}_session.rdscan`,
      filters: [{ name: "ReviveDisk Scan Session", extensions: ["rdscan"] }],
    });
    if (!dest) return;

    setSavingSession(true);
    setSaveStatusMessage(null);
    try {
      await invoke("save_scan_session", { path: dest });
      setSaveStatusMessage(t("status.sessionSaved"));
    } catch (err) {
      setScanError(String(err));
    } finally {
      setSavingSession(false);
    }
  }

  async function handleLoadSession() {
    const picked = await open({
      multiple: false,
      title: t("dialog.loadSession"),
      filters: [{ name: "ReviveDisk Scan Session", extensions: ["rdscan"] }],
    });
    if (typeof picked !== "string") return;

    setScanError(null);
    setSaveStatusMessage(null);
    try {
      const loaded = await invoke<LoadedSessionPayload>("load_scan_session", {
        path: picked,
      });
      await refreshVolumes();
      setSelectedVolumeId(loaded.volume.id);
      setSummary(loaded.summary);
      setInitialFolderFilter(null);
      setQuickTargetLabel(null);
      setShowCompleteNotice(settings.showScanCompleteModal);
      setSelectedIds(new Set());
      setViewMode("scan");
    } catch (err) {
      setScanError(String(err));
      reportAppError({ feature: "Load Scan Session", error: err });
    }
  }

  async function handleSearchLostPartitions(vol: VolumeInfo) {
    setScanError(null);
    setLostPartitions(null);
    setLostPartProgress(null);
    setSearchingPartitions(true);
    try {
      const found = await invoke<LostPartition[]>("find_lost_partitions", {
        volume: vol,
      });
      setLostPartitions(found);
    } catch (err) {
      setScanError(String(err));
      reportAppError({ feature: "Lost Partition Search", error: err });
    } finally {
      setSearchingPartitions(false);
    }
  }

  async function handleStartBackup(vol: VolumeInfo) {
    const dest = await save({
      title: t("dialog.saveBackup"),
      defaultPath: `${vol.label || "drive"}_backup.img`,
      filters: [{ name: "Raw Disk Image", extensions: ["img"] }],
    });
    if (!dest) return;

    setScanError(null);
    setBackupReport(null);
    setBackupProgress(null);
    setBackingUp(true);
    try {
      const report = await invoke<ImageReport>("backup_volume_image", {
        volume: vol,
        outputPath: dest,
      });
      setBackupReport(report);
    } catch (err) {
      setScanError(String(err));
      reportAppError({ feature: "Byte-to-Byte Disk Backup", error: err });
    } finally {
      setBackingUp(false);
    }
  }

  function handleToggleSelect(id: number) {
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  }

  function handleSelectMany(ids: number[], checked: boolean) {
    setSelectedIds((prev) => {
      const next = new Set(prev);
      for (const id of ids) {
        if (checked) next.add(id);
        else next.delete(id);
      }
      return next;
    });
  }

  async function handlePreview(entry: RecoveredEntry) {
    setPreviewEntry(entry);
    setPreviewPayload(null);
    setPreviewError(null);
    setPreviewLoading(true);
    try {
      const payload = await invoke<PreviewPayload>("preview_entry", {
        entryId: entry.id,
      });
      setPreviewPayload(payload);
    } catch (err) {
      setPreviewError(String(err));
      reportAppError({
        feature: "File Preview",
        error: err,
        details: `Ext: ${entry.extension}, size: ${entry.size}`,
      });
    } finally {
      setPreviewLoading(false);
    }
  }

  async function handleExecuteRecover(
    destinationDir: string,
    preserveStructure: boolean,
    onlyVerified: boolean
  ) {
    setRecovering(true);
    setRecoveryError(null);
    setRecoveryReport(null);
    try {
      const report = await invoke<RecoveryReport>("recover_selected", {
        entryIds: Array.from(selectedIds),
        destinationDir,
        preserveStructure,
        onlyVerified,
      });
      setRecoveryReport(report);
      if (
        settings.autoOpenFolderAfterRecovery &&
        report.recovered_count > 0 &&
        report.destination_dir
      ) {
        handleOpenFolder(report.destination_dir);
      }
    } catch (err) {
      setRecoveryError(String(err));
      reportAppError({
        feature: "Recover Selected Files",
        error: err,
        details: `Selected files: ${selectedIds.size}, onlyVerified: ${onlyVerified}`,
      });
    } finally {
      setRecovering(false);
    }
  }

  const selectedBytes = (summary?.entries ?? []).reduce(
    (sum, e) => (selectedIds.has(e.id) ? sum + e.size : sum),
    0
  );

  const impossibleSelectedCount = (summary?.entries ?? []).reduce(
    (count, e) =>
      selectedIds.has(e.id) && isImpossibleVerdict(evaluateHonestyVerdict(e))
        ? count + 1
        : count,
    0
  );

  return (
    <div className="h-screen w-screen flex flex-col overflow-hidden bg-[#f1f6fc]">
      {/* Airy light-mode brand header harmonized with official ReviveDisk icon */}
      <header className="h-12 shrink-0 bg-[#f1f6fc] px-4 flex items-center justify-between">
        <div className="flex items-center gap-2.5">
          <img
            src={appIconUrl}
            alt="ReviveDisk"
            className="w-7 h-7 rounded-[7px] object-contain shadow-[0_1px_3px_rgba(0,118,218,0.2)]"
          />
          <span className="font-bold text-[14.5px] text-[#102336] tracking-[-0.015em]">
            ReviveDisk
          </span>
          <span className="text-[11px] px-2 py-0.5 rounded-full bg-[#e3f1fe] text-[#0070d2] border border-[#c5e1fa] font-semibold tabular-nums">
            {APP_VERSION}
          </span>
          <span className="text-[11.5px] px-2 py-0.5 rounded-full bg-[#eef5fc] text-[#4c6782] font-medium">
            {t("app.tagline")}
          </span>
        </div>

        <div className="flex items-center gap-2 text-[12px]">
          <span className="inline-flex items-center gap-1.5 px-3 py-1 rounded-full bg-[#e8f8f3] text-[#0a7a5e] border border-[#b7e7d8] font-medium">
            <Shield className="w-3.5 h-3.5 text-[#0ea882]" />
            <span>{t("app.adminBadge")}</span>
          </span>

          {/* Quick Language Switcher with country flags */}
          <div className="relative" ref={langMenuRef}>
            <button
              type="button"
              onClick={() => setLangMenuOpen((v) => !v)}
              title={t("app.language")}
              className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full bg-white hover:bg-[#e8f2fc] text-[#395169] border border-[#d4e2f0] font-medium cursor-pointer transition-colors"
            >
              <LanguageFlag code={lang} className="w-[18px] h-3" />
              <span className="tabular-nums">
                {LANGUAGES.find((l) => l.code === lang)?.shortCode ?? "EN"}
              </span>
              <ChevronDown className="w-3 h-3 text-[#6d849c]" />
            </button>

            {langMenuOpen && (
              <div className="absolute right-0 mt-1.5 w-52 rounded-xl bg-white border border-[#cfe0f2] shadow-[0_12px_32px_rgba(16,35,54,0.14)] py-1.5 z-50">
                {LANGUAGES.map((opt) => {
                  const active = opt.code === lang;
                  return (
                    <button
                      key={opt.code}
                      type="button"
                      onClick={() => {
                        setLang(opt.code);
                        setLangMenuOpen(false);
                      }}
                      className={`w-full px-3 py-1.5 text-left text-[12.5px] flex items-center justify-between gap-2 cursor-pointer transition-colors ${
                        active
                          ? "bg-[#eaf5ff] text-[#0070d2] font-semibold"
                          : "text-[#294057] hover:bg-[#f2f7fc]"
                      }`}
                    >
                      <span className="flex items-center gap-2 min-w-0">
                        <LanguageFlag code={opt.code} className="w-5 h-3.5" />
                        <span className="truncate">{opt.nativeName}</span>
                      </span>
                      {active && <Check className="w-3.5 h-3.5 text-[#0086e6] shrink-0" />}
                    </button>
                  );
                })}
              </div>
            )}
          </div>

          {/* Settings Button */}
          <button
            type="button"
            onClick={() => setSettingsOpen(true)}
            title={t("app.settings")}
            className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full bg-white hover:bg-[#e8f2fc] text-[#395169] border border-[#d4e2f0] font-medium cursor-pointer transition-colors"
          >
            <Settings className="w-3.5 h-3.5 text-[#526a82]" />
            <span className="hidden sm:inline">{t("app.settings")}</span>
          </button>
        </div>
      </header>

      <div className="flex-1 flex min-h-0">
        <Sidebar
          activeSection={activeSection}
          driveCount={driveCount}
          imageCount={imageCount}
          smartWarningCount={smartWarningCount}
          scanning={scanning}
          onSelectSection={(sec) => {
            setActiveSection(sec);
            setScanError(null);
            setViewMode("overview");
            if (sec === "smart") {
              refreshSmart();
            } else if (sec === "images") {
              const firstImg = volumes.find((v) => v.media_type === "disk_image");
              if (firstImg) setSelectedVolumeId(firstImg.id);
            } else if (sec === "drives") {
              const firstDrive = volumes.find(
                (v) => v.media_type !== "disk_image"
              );
              if (firstDrive) setSelectedVolumeId(firstDrive.id);
            }
          }}
          onLoadSession={handleLoadSession}
        />

        {viewMode === "scan" && selectedVolume ? (
          <ScanWorkspace
            volume={selectedVolume}
            scanning={scanning}
            paused={paused}
            progress={progress}
            summary={summary}
            showCompleteNotice={showCompleteNotice}
            initialFolderFilter={initialFolderFilter}
            quickTargetLabel={quickTargetLabel}
            selectedIds={selectedIds}
            savingSession={savingSession}
            saveStatusMessage={saveStatusMessage}
            onDismissCompleteNotice={() => setShowCompleteNotice(false)}
            onToggleSelect={handleToggleSelect}
            onSelectMany={handleSelectMany}
            onPauseScan={handlePauseScan}
            onResumeScan={handleResumeScan}
            onCancelScan={handleCancelScan}
            onSaveSession={handleSaveSession}
            onBackToOverview={() => setViewMode("overview")}
            onPreview={handlePreview}
            onOpenRecover={() => {
              setRecoveryReport(null);
              setRecoveryError(null);
              setRecoverOpen(true);
            }}
          />
        ) : (
          <DriveOverview
            activeSection={activeSection}
            volumes={volumes}
            selectedVolume={selectedVolume}
            isAdmin={sysStatus.is_admin}
            error={scanError}
            backingUp={backingUp}
            backupProgress={backupProgress}
            backupReport={backupReport}
            searchingPartitions={searchingPartitions}
            lostPartProgress={lostPartProgress}
            lostPartitions={lostPartitions}
            smartReports={smartReports}
            smartLoading={smartLoading}
            onRefreshSmart={refreshSmart}
            onJumpToBackup={(driveLetters) => {
              const match = volumes.find(
                (v) =>
                  v.mount_point &&
                  driveLetters.some((l) =>
                    v.mount_point!.toUpperCase().startsWith(l.toUpperCase())
                  )
              );
              if (match) setSelectedVolumeId(match.id);
              setActiveSection("backup");
            }}
            onOpenFolder={handleOpenFolder}
            onSelectVolume={(vol) => {
              setSelectedVolumeId(vol.id);
              setScanError(null);
              setLostPartitions(null);
            }}
            onRefreshVolumes={refreshVolumes}
            onStartScan={handleStartScan}
            onQuickLocation={handleQuickLocation}
            onStartBackup={handleStartBackup}
            onCancelTask={handleCancelScan}
            onSearchLostPartitions={handleSearchLostPartitions}
            onOpenImage={handleOpenDiskImage}
            onRemoveImage={handleRemoveDiskImage}
            onScanRaid={handleScanRaid}
          />
        )}
      </div>

      {previewEntry && (
        <FilePreviewModal
          entry={previewEntry}
          payload={previewPayload}
          loading={previewLoading}
          error={previewError}
          onOpenFolder={handleOpenFolder}
          onClose={() => setPreviewEntry(null)}
        />
      )}

      {recoverOpen && selectedVolume && (
        <RecoveryDialog
          volume={selectedVolume}
          selectedCount={selectedIds.size}
          selectedBytes={selectedBytes}
          impossibleSelectedCount={impossibleSelectedCount}
          recovering={recovering}
          report={recoveryReport}
          error={recoveryError}
          onExecute={handleExecuteRecover}
          onOpenFolder={handleOpenFolder}
          onClose={() => setRecoverOpen(false)}
        />
      )}

      {settingsOpen && (
        <SettingsModal
          isAdmin={sysStatus.is_admin}
          onClose={() => setSettingsOpen(false)}
        />
      )}

      {activeErrorReport && (
        <ErrorReportModal
          report={activeErrorReport}
          onClose={() => setActiveErrorReport(null)}
        />
      )}
    </div>
  );
}
