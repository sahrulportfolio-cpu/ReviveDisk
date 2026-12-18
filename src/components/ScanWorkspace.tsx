import { useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowLeft,
  ArrowUpDown,
  Calendar,
  CalendarClock,
  CheckSquare,
  Download,
  Eye,
  FileText,
  Film,
  Filter,
  FolderArchive,
  FolderTree as FolderTreeIcon,
  Image as ImageIcon,
  Layers,
  Music,
  Pause,
  Play,
  Save,
  Search,
  Sparkles,
  Square,
  StopCircle,
  X,
} from "lucide-react";
import { useI18n } from "../i18n";
import { useSettings } from "../settings";
import type {
  FileCategory,
  RecoveredEntry,
  RecoveryChance,
  ScanProgress,
  ScanSummary,
  VolumeInfo,
} from "../types";
import {
  categoryLabel,
  chanceLabel,
  formatBytes,
  formatUnixDateLong,
  formatUnixTime,
  integrityLabel,
} from "../utils/format";
import { FolderTree, getParentDirPath } from "./FolderTree";
import { ScanCompleteModal } from "./ScanCompleteModal";

interface ScanWorkspaceProps {
  volume: VolumeInfo;
  scanning: boolean;
  paused: boolean;
  progress: ScanProgress | null;
  summary: ScanSummary | null;
  showCompleteNotice: boolean;
  initialFolderFilter: string | null;
  quickTargetLabel: string | null;
  selectedIds: Set<number>;
  savingSession: boolean;
  saveStatusMessage: string | null;
  onDismissCompleteNotice: () => void;
  onToggleSelect: (id: number) => void;
  onSelectMany: (ids: number[], checked: boolean) => void;
  onPauseScan: () => void;
  onResumeScan: () => void;
  onCancelScan: () => void;
  onSaveSession: () => void;
  onBackToOverview: () => void;
  onPreview: (entry: RecoveredEntry) => void;
  onOpenRecover: () => void;
}

type CategoryFilter = FileCategory | "all" | "personal";
type SortOption =
  | "relevance"
  | "modified_desc"
  | "modified_asc"
  | "size_desc"
  | "name_asc";
type DatePreset = "all" | "today" | "7d" | "30d" | "1y" | "custom";

const ROW_HEIGHT = 54;
const OVERSCAN = 12;

const PERSONAL_CATEGORIES = new Set<FileCategory>([
  "pictures",
  "videos",
  "documents",
]);

const CATEGORIES: Array<{
  id: CategoryFilter;
  icon: typeof Layers;
}> = [
  { id: "personal", icon: Sparkles },
  { id: "all", icon: Layers },
  { id: "pictures", icon: ImageIcon },
  { id: "videos", icon: Film },
  { id: "documents", icon: FileText },
  { id: "audio", icon: Music },
  { id: "archives", icon: FolderArchive },
];

const MIN_SIZE_OPTIONS: Array<{ label: string | null; bytes: number }> = [
  { label: null, bytes: 0 },
  { label: "> 10 KB", bytes: 10 * 1024 },
  { label: "> 100 KB", bytes: 100 * 1024 },
  { label: "> 1 MB", bytes: 1024 * 1024 },
  { label: "> 10 MB", bytes: 10 * 1024 * 1024 },
];

function IntegrityOrChanceBadge({ entry }: { entry: RecoveredEntry }) {
  const { t } = useI18n();
  if (entry.integrity === "verified") {
    return (
      <span
        title={entry.integrity_note ?? t("scan.verifiedTooltip")}
        className="inline-flex items-center px-2 py-0.5 rounded-full border text-[11.5px] font-medium bg-[#e8f8f3] text-[#0a7a5e] border-[#b7e7d8]"
      >
        {t("integrity.verified")}
      </span>
    );
  }
  if (entry.integrity === "zeroed" || entry.integrity === "corrupted") {
    return (
      <span
        title={entry.integrity_note ?? t("scan.corruptTooltip")}
        className="inline-flex items-center px-2 py-0.5 rounded-full border text-[11.5px] font-medium bg-[#fef0f1] text-[#c22b3d] border-[#f6c4ca]"
      >
        {integrityLabel(entry.integrity, t)}
      </span>
    );
  }

  const style =
    entry.recovery_chance === "high"
      ? "bg-[#e8f8f3] text-[#0a7a5e] border-[#b7e7d8]"
      : entry.recovery_chance === "medium"
        ? "bg-[#fff6eb] text-[#b85a00] border-[#f7d5aa]"
        : entry.recovery_chance === "low"
          ? "bg-[#fef0f1] text-[#c22b3d] border-[#f6c4ca]"
          : "bg-[#eef4fa] text-[#526a82] border-[#d6e2ee]";

  const title = entry.is_resident
    ? t("scan.residentTooltip")
    : entry.total_clusters > 0
      ? t("scan.clustersTooltip", {
          free: entry.total_clusters - entry.overwritten_clusters,
          total: entry.total_clusters,
        })
      : t("scan.clustersUnknown");

  return (
    <span
      title={title}
      className={`inline-flex items-center px-2 py-0.5 rounded-full border text-[11.5px] font-medium ${style}`}
    >
      {chanceLabel(entry.recovery_chance, t)}
    </span>
  );
}

function isRecycleBinEntry(entry: RecoveredEntry): boolean {
  return entry.full_path.toLowerCase().includes("$recycle.bin");
}

function parseDateInputStart(dateStr: string): number | null {
  if (!dateStr) return null;
  const ms = new Date(`${dateStr}T00:00:00`).getTime();
  return Number.isNaN(ms) ? null : Math.floor(ms / 1000);
}

function parseDateInputEnd(dateStr: string): number | null {
  if (!dateStr) return null;
  const ms = new Date(`${dateStr}T23:59:59`).getTime();
  return Number.isNaN(ms) ? null : Math.floor(ms / 1000);
}

export function ScanWorkspace({
  volume,
  scanning,
  paused,
  progress,
  summary,
  showCompleteNotice,
  initialFolderFilter,
  quickTargetLabel,
  selectedIds,
  savingSession,
  saveStatusMessage,
  onDismissCompleteNotice,
  onToggleSelect,
  onSelectMany,
  onPauseScan,
  onResumeScan,
  onCancelScan,
  onSaveSession,
  onBackToOverview,
  onPreview,
  onOpenRecover,
}: ScanWorkspaceProps) {
  const { settings } = useSettings();
  const { t, locale } = useI18n();
  const [category, setCategory] = useState<CategoryFilter>("all");
  const [deletedOnly, setDeletedOnly] = useState(
    () => settings.defaultDeletedOnly
  );
  const [hideSystemNoise, setHideSystemNoise] = useState(
    () => settings.defaultHideSystemNoise
  );
  const [hideCorrupted, setHideCorrupted] = useState(
    () => settings.defaultHideCorrupted
  );
  const [minSizeBytes, setMinSizeBytes] = useState(0);
  const [chanceFilter, setChanceFilter] = useState<RecoveryChance | "all">(
    "all"
  );
  const [datePreset, setDatePreset] = useState<DatePreset>("all");
  const [dateFrom, setDateFrom] = useState("");
  const [dateTo, setDateTo] = useState("");
  const [showDateBar, setShowDateBar] = useState(false);

  const [sortBy, setSortBy] = useState<SortOption>(
    () => settings.defaultSortBy
  );
  const [query, setQuery] = useState("");
  const [showTree, setShowTree] = useState(
    () => settings.defaultShowFolderTree
  );
  const [selectedFolder, setSelectedFolder] = useState<string | null>(
    initialFolderFilter
  );

  // Sync initial folder filter when launched via a Quick Location card
  useEffect(() => {
    setSelectedFolder(initialFolderFilter);
  }, [initialFolderFilter, summary]);

  // Virtualized scroll state (60fps for 500,000+ rows)
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [viewportHeight, setViewportHeight] = useState(540);

  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const measure = () => setViewportHeight(el.clientHeight || 540);
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [scanning, summary]);

  const entries = summary?.entries ?? [];

  const hiddenCounts = useMemo(() => {
    let noise = 0;
    let corrupt = 0;
    for (const e of entries) {
      if (deletedOnly && !e.is_deleted) continue;
      if (e.is_system_noise) {
        noise++;
        continue;
      }
      if (e.integrity === "zeroed" || e.integrity === "corrupted") {
        corrupt++;
      }
    }
    return { noise, corrupt };
  }, [entries, deletedOnly]);

  // Compute active date bounds
  const dateBounds = useMemo(() => {
    const nowSec = Math.floor(Date.now() / 1000);
    if (datePreset === "today") {
      const d = new Date();
      d.setHours(0, 0, 0, 0);
      return { min: Math.floor(d.getTime() / 1000), max: null };
    }
    if (datePreset === "7d") return { min: nowSec - 7 * 86400, max: null };
    if (datePreset === "30d") return { min: nowSec - 30 * 86400, max: null };
    if (datePreset === "1y") return { min: nowSec - 365 * 86400, max: null };
    if (datePreset === "custom") {
      return {
        min: parseDateInputStart(dateFrom),
        max: parseDateInputEnd(dateTo),
      };
    }
    return { min: null, max: null };
  }, [datePreset, dateFrom, dateTo]);

  const baseEligible = useMemo(() => {
    return entries.filter((e) => {
      if (deletedOnly && !e.is_deleted) return false;
      if (hideSystemNoise && e.is_system_noise) return false;
      if (
        hideCorrupted &&
        (e.integrity === "zeroed" || e.integrity === "corrupted")
      ) {
        return false;
      }
      if (minSizeBytes > 0 && e.size < minSizeBytes) return false;
      if (dateBounds.min !== null || dateBounds.max !== null) {
        const ts = e.modified_unix ?? e.created_unix;
        if (!ts || ts <= 0) return false;
        if (dateBounds.min !== null && ts < dateBounds.min) return false;
        if (dateBounds.max !== null && ts > dateBounds.max) return false;
      }
      return true;
    });
  }, [
    entries,
    deletedOnly,
    hideSystemNoise,
    hideCorrupted,
    minSizeBytes,
    dateBounds,
  ]);

  const categoryCounts = useMemo(() => {
    const counts: Record<CategoryFilter, number> = {
      personal: 0,
      all: 0,
      pictures: 0,
      documents: 0,
      videos: 0,
      audio: 0,
      archives: 0,
      other: 0,
    };
    for (const e of baseEligible) {
      counts.all++;
      if (PERSONAL_CATEGORIES.has(e.category)) {
        counts.personal++;
      }
      counts[e.category] = (counts[e.category] ?? 0) + 1;
    }
    return counts;
  }, [baseEligible]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    const matched = baseEligible.filter((e) => {
      if (category === "personal") {
        if (!PERSONAL_CATEGORIES.has(e.category)) return false;
      } else if (category !== "all" && e.category !== category) {
        return false;
      }
      if (chanceFilter !== "all" && e.recovery_chance !== chanceFilter) {
        return false;
      }
      if (selectedFolder !== null) {
        const parentDir = getParentDirPath(e.full_path).toLowerCase();
        if (selectedFolder === "\\") {
          if (parentDir !== "\\") return false;
        } else if (
          parentDir !== selectedFolder &&
          !parentDir.startsWith(`${selectedFolder}\\`)
        ) {
          return false;
        }
      }
      if (q) {
        return (
          e.name.toLowerCase().includes(q) ||
          e.full_path.toLowerCase().includes(q)
        );
      }
      return true;
    });

    if (sortBy === "relevance") {
      return matched;
    }

    const sorted = [...matched];
    if (sortBy === "modified_desc") {
      sorted.sort(
        (a, b) =>
          (b.modified_unix ?? 0) - (a.modified_unix ?? 0) ||
          b.relevance_score - a.relevance_score
      );
    } else if (sortBy === "modified_asc") {
      sorted.sort((a, b) => {
        const ta = a.modified_unix ?? Number.MAX_SAFE_INTEGER;
        const tb = b.modified_unix ?? Number.MAX_SAFE_INTEGER;
        return ta - tb || b.relevance_score - a.relevance_score;
      });
    } else if (sortBy === "size_desc") {
      sorted.sort(
        (a, b) => b.size - a.size || b.relevance_score - a.relevance_score
      );
    } else if (sortBy === "name_asc") {
      sorted.sort((a, b) => a.name.localeCompare(b.name, locale));
    }
    return sorted;
  }, [baseEligible, category, chanceFilter, selectedFolder, query, sortBy, locale]);

  useEffect(() => {
    if (scrollRef.current) {
      scrollRef.current.scrollTop = 0;
      setScrollTop(0);
    }
  }, [
    category,
    deletedOnly,
    hideSystemNoise,
    hideCorrupted,
    minSizeBytes,
    datePreset,
    dateFrom,
    dateTo,
    chanceFilter,
    selectedFolder,
    query,
    sortBy,
  ]);

  const totalHeight = filtered.length * ROW_HEIGHT;
  const startIndex = Math.max(0, Math.floor(scrollTop / ROW_HEIGHT) - OVERSCAN);
  const endIndex = Math.min(
    filtered.length,
    Math.ceil((scrollTop + viewportHeight) / ROW_HEIGHT) + OVERSCAN
  );
  const visibleEntries = filtered.slice(startIndex, endIndex);
  const topSpacerHeight = startIndex * ROW_HEIGHT;
  const bottomSpacerHeight = Math.max(
    0,
    (filtered.length - endIndex) * ROW_HEIGHT
  );

  const selectAllCap = filtered.slice(0, 5000);
  const allFilteredSelected =
    selectAllCap.length > 0 &&
    selectAllCap.every((e) => selectedIds.has(e.id));

  const selectedStats = useMemo(() => {
    let count = 0;
    let bytes = 0;
    for (const e of entries) {
      if (selectedIds.has(e.id)) {
        count++;
        bytes += e.size;
      }
    }
    return { count, bytes };
  }, [entries, selectedIds]);

  const oldestReachUnix =
    summary?.oldest_verified_unix ?? summary?.oldest_deleted_unix ?? null;
  const hasDateFilterActive = datePreset !== "all";

  return (
    <div className="flex-1 flex flex-col min-w-0 h-full bg-white rounded-tl-2xl border-t border-l border-[#dce7f3] shadow-[-2px_0_12px_rgba(16,35,54,0.03)] overflow-hidden">
      {/* Top workspace header */}
      <div className="px-5 py-3 border-b border-[#e2ecf5] bg-[#f8fbff] flex items-center justify-between gap-4">
        <div className="flex items-center gap-3 min-w-0">
          {!scanning && (
            <button
              type="button"
              onClick={onBackToOverview}
              className="p-1.5 rounded-lg border border-[#cfe0f0] bg-white hover:bg-[#edf6ff] text-[#395169] cursor-pointer transition-colors"
              title={t("scan.backTitle")}
            >
              <ArrowLeft className="w-4 h-4" />
            </button>
          )}
          <div className="min-w-0">
            <div className="flex items-center gap-2">
              <span className="font-semibold text-[#102336] truncate">
                {volume.display_name}
              </span>
              {quickTargetLabel && (
                <span className="px-2 py-0.5 rounded-full bg-[#e6f3fe] text-[#0070d2] text-[11px] font-medium shrink-0">
                  {t("scan.locationBadge", { label: quickTargetLabel })}
                </span>
              )}
            </div>
            <div className="text-[12px] text-[#526a82] tabular-nums">
              {scanning && progress
                ? paused
                  ? t("scan.pausedPhase", { phase: progress.phase })
                  : progress.phase
                : summary
                  ? t("scan.summaryLine", {
                      fs: summary.file_system,
                      deleted: summary.deleted_files.toLocaleString(locale),
                      verified:
                        summary.verified_deleted_files.toLocaleString(locale),
                      secs: (summary.elapsed_ms / 1000).toFixed(2),
                    })
                  : t("scan.preparing")}
            </div>
          </div>
        </div>

        <div className="flex items-center gap-2 shrink-0">
          {scanning ? (
            <>
              {paused ? (
                <button
                  type="button"
                  onClick={onResumeScan}
                  className="px-3.5 py-1.5 rounded-xl border border-[#96cbf7] bg-[#eaf5ff] hover:bg-[#daeeff] text-[#0070d2] text-[12.5px] font-semibold flex items-center gap-1.5 cursor-pointer"
                >
                  <Play className="w-3.5 h-3.5 fill-current" />
                  <span>{t("scan.resume")}</span>
                </button>
              ) : (
                <button
                  type="button"
                  onClick={onPauseScan}
                  className="px-3.5 py-1.5 rounded-xl border border-[#cfe0f0] bg-white hover:bg-[#f0f6fc] text-[#102336] text-[12.5px] font-medium flex items-center gap-1.5 cursor-pointer"
                >
                  <Pause className="w-3.5 h-3.5" />
                  <span>{t("scan.pause")}</span>
                </button>
              )}

              <button
                type="button"
                onClick={onCancelScan}
                className="px-3.5 py-1.5 rounded-xl border border-[#f5c0c6] bg-[#fef0f1] hover:bg-[#fde0e3] text-[#b42333] text-[12.5px] font-medium flex items-center gap-1.5 cursor-pointer"
              >
                <StopCircle className="w-4 h-4" />
                <span>{t("app.cancel")}</span>
              </button>
            </>
          ) : (
            summary && (
              <>
                {oldestReachUnix && (
                  <button
                    type="button"
                    onClick={() => setShowDateBar((v) => !v)}
                    title={t("scan.oldestTitle")}
                    className={`hidden md:inline-flex items-center gap-1.5 px-3 py-1.5 rounded-xl border text-[12px] font-medium cursor-pointer transition-colors tabular-nums ${
                      showDateBar || hasDateFilterActive
                        ? "bg-[#e8f4fe] border-[#93c9f7] text-[#0070d2]"
                        : "bg-white border-[#d6e4f2] text-[#415b75] hover:bg-[#f2f8fe]"
                    }`}
                  >
                    <CalendarClock className="w-3.5 h-3.5 text-[#0086e6]" />
                    <span>
                      {t("scan.oldestBadge", {
                        date: formatUnixDateLong(
                          oldestReachUnix,
                          locale,
                          t("app.notAvailable")
                        ),
                      })}
                    </span>
                  </button>
                )}

                {saveStatusMessage && (
                  <span className="text-[12px] text-[#0a7a5e] font-medium">
                    {saveStatusMessage}
                  </span>
                )}

                <button
                  type="button"
                  onClick={() => setShowTree((v) => !v)}
                  title={t("scan.folderToggleTitle")}
                  className={`px-3 py-1.5 rounded-xl border text-[12.5px] font-medium flex items-center gap-1.5 cursor-pointer transition-colors ${
                    showTree
                      ? "bg-[#eaf5ff] border-[#96cbf7] text-[#0070d2]"
                      : "bg-white border-[#cfe0f0] text-[#395169] hover:bg-[#f0f6fc]"
                  }`}
                >
                  <FolderTreeIcon className="w-3.5 h-3.5" />
                  <span>{t("scan.folderToggle")}</span>
                </button>

                <button
                  type="button"
                  disabled={savingSession}
                  onClick={onSaveSession}
                  title={t("scan.saveSessionTitle")}
                  className="px-3 py-1.5 rounded-xl border border-[#cfe0f0] bg-white hover:bg-[#f0f6fc] text-[#102336] text-[12.5px] font-medium flex items-center gap-1.5 cursor-pointer disabled:opacity-50"
                >
                  <Save className="w-3.5 h-3.5 text-[#0086e6]" />
                  <span>
                    {savingSession
                      ? t("scan.savingSession")
                      : t("scan.saveSession")}
                  </span>
                </button>
              </>
            )
          )}
        </div>
      </div>

      {/* Live progress bar during scan */}
      {scanning && (
        <div className="px-6 py-5 border-b border-[#e2ecf5] bg-[#f4faff] space-y-3">
          <div className="flex items-center justify-between text-[13px] tabular-nums">
            <span className="font-medium text-[#102336]">
              {paused
                ? t("scan.pausedBanner")
                : (progress?.phase ?? t("scan.readingStructure"))}
            </span>
            <span className="font-bold text-[#0086e6]">
              {(progress?.percent ?? 0).toFixed(1)}%
            </span>
          </div>
          <div className="h-2.5 w-full bg-[#dceaf7] rounded-full overflow-hidden">
            <div
              className={`h-full rounded-full transition-[width] duration-150 ${
                paused
                  ? "bg-[#f5820d]"
                  : "bg-gradient-to-r from-[#0098f0] via-[#0086e6] to-[#0ea882]"
              }`}
              style={{ width: `${Math.min(100, progress?.percent ?? 2)}%` }}
            />
          </div>
          {progress && (
            <div className="flex items-center gap-6 text-[12px] text-[#526a82] tabular-nums">
              <span>
                {t("scan.processed")}{" "}
                <strong className="text-[#102336]">
                  {progress.scanned_records.toLocaleString(locale)}
                </strong>{" "}
                / {progress.total_records.toLocaleString(locale)}
              </span>
              <span>
                {t("scan.deletedFound")}{" "}
                <strong className="text-[#0a7a5e]">
                  {progress.found_deleted.toLocaleString(locale)}
                </strong>
              </span>
            </div>
          )}
        </div>
      )}

      {/* Filter & category toolbars */}
      {!scanning && summary && (
        <>
          <div className="px-5 py-2 border-b border-[#e6eff7] bg-white flex flex-wrap items-center gap-1.5">
            {CATEGORIES.map((cat) => {
              const Icon = cat.icon;
              const active = category === cat.id;
              return (
                <button
                  key={cat.id}
                  type="button"
                  title={cat.id === "personal" ? t("scan.personalTitle") : undefined}
                  onClick={() => setCategory(cat.id)}
                  className={`px-3 py-1.5 rounded-xl text-[12.5px] font-medium flex items-center gap-1.5 border cursor-pointer transition-colors ${
                    active
                      ? "bg-[#eaf5ff] border-[#96cbf7] text-[#0070d2]"
                      : "bg-white border-transparent text-[#395169] hover:bg-[#f2f7fc]"
                  }`}
                >
                  <Icon className="w-3.5 h-3.5" />
                  <span>{categoryLabel(cat.id, t)}</span>
                  <span className="text-[11.5px] opacity-75 tabular-nums">
                    {(categoryCounts[cat.id] ?? 0).toLocaleString(locale)}
                  </span>
                </button>
              );
            })}
          </div>

          <div className="px-5 py-2 border-b border-[#e6eff7] bg-[#fafdff] flex flex-wrap items-center justify-between gap-2.5">
            <div className="relative flex-1 min-w-[180px] max-w-xs">
              <Search className="w-3.5 h-3.5 text-[#7d94ab] absolute left-3 top-1/2 -translate-y-1/2" />
              <input
                type="text"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder={t("scan.searchPlaceholder")}
                className="w-full pl-8 pr-3 py-1.5 rounded-xl border border-[#cfe0f0] bg-white text-[12.5px] focus:outline-none focus:border-[#0086e6]"
              />
            </div>

            <div className="flex flex-wrap items-center gap-2.5 text-[12px]">
              <button
                type="button"
                onClick={() => setShowDateBar((v) => !v)}
                className={`px-2.5 py-1.5 rounded-xl border font-medium flex items-center gap-1.5 cursor-pointer transition-colors ${
                  showDateBar || hasDateFilterActive
                    ? "bg-[#eaf5ff] border-[#96cbf7] text-[#0070d2]"
                    : "bg-white border-[#cfe0f0] text-[#395169] hover:bg-[#f0f6fc]"
                }`}
              >
                <Calendar className="w-3.5 h-3.5" />
                <span>
                  {hasDateFilterActive
                    ? t("scan.dateActive")
                    : t("scan.dateFilter")}
                </span>
              </button>

              <label
                className="flex items-center gap-1.5 text-[#102336] cursor-pointer"
                title={t("scan.hideCorruptedTitle")}
              >
                <input
                  type="checkbox"
                  checked={hideCorrupted}
                  onChange={(e) => setHideCorrupted(e.target.checked)}
                  className="accent-[#0086e6]"
                />
                <span>
                  {t("scan.hideCorrupted")}
                  {hiddenCounts.corrupt > 0 && (
                    <span className="text-[#c22b3d] tabular-nums ml-1">
                      ({hiddenCounts.corrupt.toLocaleString(locale)})
                    </span>
                  )}
                </span>
              </label>

              <label
                className="flex items-center gap-1.5 text-[#102336] cursor-pointer"
                title={t("scan.hideSystemTitle")}
              >
                <input
                  type="checkbox"
                  checked={hideSystemNoise}
                  onChange={(e) => setHideSystemNoise(e.target.checked)}
                  className="accent-[#0086e6]"
                />
                <span>
                  {t("scan.hideSystem")}
                  {hiddenCounts.noise > 0 && (
                    <span className="text-[#6d849c] tabular-nums ml-1">
                      ({hiddenCounts.noise.toLocaleString(locale)})
                    </span>
                  )}
                </span>
              </label>

              <label className="flex items-center gap-1.5 text-[#102336] cursor-pointer">
                <input
                  type="checkbox"
                  checked={deletedOnly}
                  onChange={(e) => setDeletedOnly(e.target.checked)}
                  className="accent-[#0086e6]"
                />
                <span>{t("scan.deletedOnly")}</span>
              </label>

              <div className="inline-flex items-center gap-1">
                <Filter className="w-3.5 h-3.5 text-[#7d94ab]" />
                <select
                  value={minSizeBytes}
                  onChange={(e) => setMinSizeBytes(Number(e.target.value))}
                  title={t("scan.minSizeTitle")}
                  className="px-2 py-1 rounded-xl border border-[#cfe0f0] bg-white text-[#102336] text-[12px] focus:outline-none focus:border-[#0086e6]"
                >
                  {MIN_SIZE_OPTIONS.map((opt) => (
                    <option key={opt.bytes} value={opt.bytes}>
                      {opt.label ?? t("scan.minSizeAll")}
                    </option>
                  ))}
                </select>
              </div>

              <select
                value={chanceFilter}
                onChange={(e) =>
                  setChanceFilter(e.target.value as RecoveryChance | "all")
                }
                title={t("scan.chanceTitle")}
                className="px-2 py-1 rounded-xl border border-[#cfe0f0] bg-white text-[#102336] text-[12px] focus:outline-none focus:border-[#0086e6]"
              >
                <option value="all">{t("scan.chanceAll")}</option>
                <option value="high">{t("scan.chanceHigh")}</option>
                <option value="medium">{t("scan.chanceMedium")}</option>
                <option value="low">{t("scan.chanceLow")}</option>
              </select>

              <div className="inline-flex items-center gap-1">
                <ArrowUpDown className="w-3.5 h-3.5 text-[#7d94ab]" />
                <select
                  value={sortBy}
                  onChange={(e) => setSortBy(e.target.value as SortOption)}
                  title={t("scan.sortTitle")}
                  className="px-2 py-1 rounded-xl border border-[#cfe0f0] bg-white text-[#102336] text-[12px] focus:outline-none focus:border-[#0086e6]"
                >
                  <option value="relevance">{t("scan.sortRelevance")}</option>
                  <option value="modified_desc">{t("scan.sortNewest")}</option>
                  <option value="modified_asc">{t("scan.sortOldest")}</option>
                  <option value="size_desc">{t("scan.sortLargest")}</option>
                  <option value="name_asc">{t("scan.sortName")}</option>
                </select>
              </div>
            </div>
          </div>

          {/* Expandable Date Filter Strip */}
          {showDateBar && (
            <div className="px-5 py-2.5 border-b border-[#d9e9f8] bg-[#f2f9ff] flex flex-wrap items-center justify-between gap-3 text-[12px]">
              <div className="flex flex-wrap items-center gap-1.5">
                <span className="font-semibold text-[#0070d2] mr-1">
                  {t("scan.dateRangeLabel")}
                </span>
                {(
                  [
                    ["all", t("scan.datePreset.all")],
                    ["today", t("scan.datePreset.today")],
                    ["7d", t("scan.datePreset.7d")],
                    ["30d", t("scan.datePreset.30d")],
                    ["1y", t("scan.datePreset.1y")],
                    ["custom", t("scan.datePreset.custom")],
                  ] as Array<[DatePreset, string]>
                ).map(([id, label]) => (
                  <button
                    key={id}
                    type="button"
                    onClick={() => setDatePreset(id)}
                    className={`px-2.5 py-1 rounded-lg font-medium cursor-pointer transition-colors ${
                      datePreset === id
                        ? "bg-[#0086e6] text-white"
                        : "bg-white border border-[#cfe0f0] text-[#395169] hover:bg-[#e6f3fe]"
                    }`}
                  >
                    {label}
                  </button>
                ))}

                {datePreset === "custom" && (
                  <div className="flex items-center gap-2 ml-2">
                    <input
                      type="date"
                      value={dateFrom}
                      onChange={(e) => setDateFrom(e.target.value)}
                      className="px-2 py-1 rounded-lg border border-[#c4daf0] bg-white text-[#102336] text-[12px] focus:outline-none focus:border-[#0086e6]"
                    />
                    <span className="text-[#6d849c]">{t("scan.dateTo")}</span>
                    <input
                      type="date"
                      value={dateTo}
                      onChange={(e) => setDateTo(e.target.value)}
                      className="px-2 py-1 rounded-lg border border-[#c4daf0] bg-white text-[#102336] text-[12px] focus:outline-none focus:border-[#0086e6]"
                    />
                  </div>
                )}
              </div>

              <div className="flex items-center gap-2">
                {hasDateFilterActive && (
                  <button
                    type="button"
                    onClick={() => {
                      setDatePreset("all");
                      setDateFrom("");
                      setDateTo("");
                    }}
                    className="text-[#0070d2] hover:underline font-medium cursor-pointer"
                  >
                    {t("scan.resetDate")}
                  </button>
                )}
                <button
                  type="button"
                  onClick={() => setShowDateBar(false)}
                  className="p-1 rounded text-[#6d849c] hover:text-[#102336] cursor-pointer"
                >
                  <X className="w-3.5 h-3.5" />
                </button>
              </div>
            </div>
          )}

          {/* Split body: FolderTree + Virtualized Table */}
          <div className="flex-1 flex min-h-0">
            {showTree && (
              <FolderTree
                entries={baseEligible}
                selectedFolder={selectedFolder}
                onSelectFolder={setSelectedFolder}
              />
            )}

            <div
              ref={scrollRef}
              onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
              className="flex-1 overflow-auto min-w-0"
            >
              {filtered.length === 0 ? (
                <div className="py-16 px-6 text-center text-[#526a82] space-y-2.5">
                  <div className="font-semibold text-[#102336]">
                    {t("scan.emptyTitle")}
                  </div>
                  <p className="text-[12.5px] max-w-md mx-auto">
                    {selectedFolder !== null
                      ? t("scan.emptyFolder", { folder: selectedFolder })
                      : hideCorrupted && hiddenCounts.corrupt > 0
                        ? t("scan.emptyCorrupt", {
                            count: hiddenCounts.corrupt.toLocaleString(locale),
                          })
                        : hideSystemNoise && hiddenCounts.noise > 0
                          ? t("scan.emptyNoise", {
                              count: hiddenCounts.noise.toLocaleString(locale),
                            })
                          : t("scan.emptyGeneric")}
                  </p>
                  <div className="pt-1 flex flex-wrap items-center justify-center gap-2">
                    {selectedFolder !== null && (
                      <button
                        type="button"
                        onClick={() => setSelectedFolder(null)}
                        className="px-3 py-1.5 rounded-xl border border-[#cfe0f0] bg-white hover:bg-[#edf6ff] text-[#0070d2] text-[12.5px] font-medium cursor-pointer"
                      >
                        {t("scan.btnAllFolders")}
                      </button>
                    )}
                    {hasDateFilterActive && (
                      <button
                        type="button"
                        onClick={() => {
                          setDatePreset("all");
                          setDateFrom("");
                          setDateTo("");
                        }}
                        className="px-3 py-1.5 rounded-xl border border-[#cfe0f0] bg-white hover:bg-[#edf6ff] text-[#0070d2] text-[12.5px] font-medium cursor-pointer"
                      >
                        {t("scan.btnResetDate")}
                      </button>
                    )}
                    {category !== "all" && (
                      <button
                        type="button"
                        onClick={() => setCategory("all")}
                        className="px-3 py-1.5 rounded-xl border border-[#cfe0f0] bg-white hover:bg-[#edf6ff] text-[#102336] text-[12.5px] font-medium cursor-pointer"
                      >
                        {t("scan.btnAllCategories")}
                      </button>
                    )}
                    {hideCorrupted && hiddenCounts.corrupt > 0 && (
                      <button
                        type="button"
                        onClick={() => setHideCorrupted(false)}
                        className="px-3 py-1.5 rounded-xl border border-[#cfe0f0] bg-white hover:bg-[#edf6ff] text-[#102336] text-[12.5px] font-medium cursor-pointer"
                      >
                        {t("scan.btnShowCorrupt")}
                      </button>
                    )}
                    {hideSystemNoise && hiddenCounts.noise > 0 && (
                      <button
                        type="button"
                        onClick={() => setHideSystemNoise(false)}
                        className="px-3 py-1.5 rounded-xl border border-[#cfe0f0] bg-white hover:bg-[#edf6ff] text-[#102336] text-[12.5px] font-medium cursor-pointer"
                      >
                        {t("scan.btnShowSystem")}
                      </button>
                    )}
                  </div>
                </div>
              ) : (
                <table className="w-full border-collapse text-left text-[13px] table-fixed">
                  <thead className="sticky top-0 z-10 bg-[#f5f9fd] border-b border-[#dce7f3] text-[12px] text-[#526a82]">
                    <tr>
                      <th className="w-10 py-2.5 pl-4 pr-2 font-medium">
                        <button
                          type="button"
                          onClick={() =>
                            onSelectMany(
                              selectAllCap.map((e) => e.id),
                              !allFilteredSelected
                            )
                          }
                          title={t("scan.selectAllTitle")}
                          className="text-[#526a82] hover:text-[#0086e6] cursor-pointer flex items-center"
                        >
                          {allFilteredSelected ? (
                            <CheckSquare className="w-4 h-4 text-[#0086e6]" />
                          ) : (
                            <Square className="w-4 h-4" />
                          )}
                        </button>
                      </th>
                      <th className="py-2.5 px-2 font-medium">
                        {t("scan.colName")}
                      </th>
                      <th className="w-20 py-2.5 px-2 font-medium">
                        {t("scan.colStatus")}
                      </th>
                      <th className="w-28 py-2.5 px-2 font-medium">
                        {t("scan.colIntegrity")}
                      </th>
                      <th className="w-24 py-2.5 px-2 font-medium text-right">
                        {t("scan.colSize")}
                      </th>
                      <th className="w-36 py-2.5 px-2 font-medium">
                        {t("scan.colModified")}
                      </th>
                      <th className="w-14 py-2.5 pr-4 pl-2 font-medium text-right">
                        {t("scan.colView")}
                      </th>
                    </tr>
                  </thead>
                  <tbody
                    className="divide-y divide-[#edf3f9]"
                    style={{ height: totalHeight }}
                  >
                    {topSpacerHeight > 0 && (
                      <tr style={{ height: topSpacerHeight }}>
                        <td colSpan={7} className="p-0 border-0" />
                      </tr>
                    )}

                    {visibleEntries.map((entry) => {
                      const checked = selectedIds.has(entry.id);
                      const fromRecycle = isRecycleBinEntry(entry);
                      const isCarved = entry.source_method.includes("Deep");
                      return (
                        <tr
                          key={entry.id}
                          style={{ height: ROW_HEIGHT }}
                          className={`hover:bg-[#f4faff] transition-colors ${
                            checked ? "bg-[#eaf5ff]" : ""
                          }`}
                        >
                          <td className="pl-4 pr-2 align-middle">
                            <input
                              type="checkbox"
                              checked={checked}
                              onChange={() => onToggleSelect(entry.id)}
                              className="w-3.5 h-3.5 accent-[#0086e6] cursor-pointer"
                            />
                          </td>
                          <td className="px-2 align-middle overflow-hidden">
                            <div className="flex items-center gap-1.5 min-w-0">
                              <span className="font-medium text-[#102336] truncate">
                                {entry.name}
                              </span>
                              {fromRecycle && (
                                <span
                                  title={t("scan.badgeRecycleTitle")}
                                  className="shrink-0 px-1.5 py-0.5 rounded-full bg-[#e6f3fe] text-[#0070d2] text-[10.5px] font-medium"
                                >
                                  {t("drives.loc.recycleBin")}
                                </span>
                              )}
                              {isCarved && (
                                <span
                                  title={t("scan.badgeDeepTitle")}
                                  className="shrink-0 px-1.5 py-0.5 rounded-full bg-[#fff4e5] text-[#b85a00] text-[10.5px] font-medium"
                                >
                                  {t("scanMode.deep")}
                                </span>
                              )}
                              {entry.is_system_noise && (
                                <span className="shrink-0 px-1.5 py-0.5 rounded-full bg-[#eef3f8] text-[#6d849c] text-[10.5px]">
                                  {t("scan.badgeSystem")}
                                </span>
                              )}
                            </div>
                            <div
                              className="text-[11.5px] text-[#6d849c] truncate"
                              title={entry.full_path}
                            >
                              {entry.full_path}
                            </div>
                          </td>
                          <td className="px-2 align-middle">
                            <span
                              className={`text-[11.5px] font-medium ${
                                entry.is_deleted
                                  ? "text-[#c22b3d]"
                                  : "text-[#526a82]"
                              }`}
                            >
                              {entry.is_deleted
                                ? t("scan.statusDeleted")
                                : t("scan.statusActive")}
                            </span>
                          </td>
                          <td className="px-2 align-middle">
                            <IntegrityOrChanceBadge entry={entry} />
                          </td>
                          <td className="px-2 align-middle text-right tabular-nums text-[#395169]">
                            {formatBytes(entry.size)}
                          </td>
                          <td className="px-2 align-middle tabular-nums text-[12px] text-[#526a82] truncate">
                            {formatUnixTime(entry.modified_unix, locale)}
                          </td>
                          <td className="pr-4 pl-2 align-middle text-right">
                            <button
                              type="button"
                              onClick={() => onPreview(entry)}
                              title={t("scan.previewTitle")}
                              className="p-1.5 rounded-lg text-[#526a82] hover:text-[#0086e6] hover:bg-[#e2f1fe] cursor-pointer transition-colors"
                            >
                              <Eye className="w-4 h-4" />
                            </button>
                          </td>
                        </tr>
                      );
                    })}

                    {bottomSpacerHeight > 0 && (
                      <tr style={{ height: bottomSpacerHeight }}>
                        <td colSpan={7} className="p-0 border-0" />
                      </tr>
                    )}
                  </tbody>
                </table>
              )}
            </div>
          </div>

          {/* Sticky bottom recovery bar */}
          <div className="px-6 py-3.5 border-t border-[#e2ecf5] bg-[#fafdff] flex items-center justify-between gap-4">
            <div className="text-[13px] text-[#395169] tabular-nums">
              {selectedStats.count > 0 ? (
                <span>
                  <strong className="text-[#102336]">
                    {t("scan.selectedCount", { count: selectedStats.count })}
                  </strong>{" "}
                  {t("scan.selectedSuffix", {
                    size: formatBytes(selectedStats.bytes),
                  })}
                </span>
              ) : (
                <span>
                  {t("scan.showingPrefix")}{" "}
                  <strong className="text-[#102336]">
                    {filtered.length.toLocaleString(locale)}
                  </strong>{" "}
                  {t("scan.showingSuffix")}
                </span>
              )}
            </div>

            <button
              type="button"
              disabled={selectedStats.count === 0}
              onClick={onOpenRecover}
              className="btn-brand-primary px-5 py-2.5 rounded-xl text-white font-semibold text-[13px] flex items-center gap-2 cursor-pointer disabled:cursor-not-allowed"
            >
              <Download className="w-4 h-4" />
              <span>
                {selectedStats.count > 0
                  ? t("scan.recoverBtn", { count: selectedStats.count })
                  : t("scan.recoverBtnEmpty")}
              </span>
            </button>
          </div>
        </>
      )}

      {/* Post-scan notification modal spotlighting oldest discovered file date */}
      {!scanning && summary && showCompleteNotice && (
        <ScanCompleteModal
          volume={volume}
          summary={summary}
          onBrowseAll={onDismissCompleteNotice}
          onOpenDateFilter={() => {
            onDismissCompleteNotice();
            setShowDateBar(true);
            setDatePreset("custom");
          }}
        />
      )}
    </div>
  );
}
