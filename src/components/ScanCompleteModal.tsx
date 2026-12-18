import {
  Ban,
  CalendarClock,
  CheckCircle2,
  Clock,
  FileSearch,
  Sparkles,
  X,
} from "lucide-react";
import { useI18n } from "../i18n";
import type { ScanSummary, VolumeInfo } from "../types";
import { formatRelativeAge, formatUnixDateLong } from "../utils/format";
import { summarizeScanHonesty } from "../utils/honesty";

interface ScanCompleteModalProps {
  volume: VolumeInfo;
  summary: ScanSummary;
  onBrowseAll: () => void;
  onOpenDateFilter: () => void;
}

export function ScanCompleteModal({
  volume,
  summary,
  onBrowseAll,
  onOpenDateFilter,
}: ScanCompleteModalProps) {
  const { t, locale } = useI18n();
  // Prefer oldest intact/verified deleted file date; fallback to any deleted file date
  const primaryOldest =
    summary.oldest_verified_unix ?? summary.oldest_deleted_unix;
  const hasDateInfo = primaryOldest !== null && primaryOldest > 0;
  const relativeAge = hasDateInfo ? formatRelativeAge(primaryOldest, t) : "";
  const honesty = summarizeScanHonesty(summary.entries);
  const allDeletedImpossible =
    honesty.totalDeleted > 0 && honesty.impossibleCount === honesty.totalDeleted;

  return (
    <div
      className="fixed inset-0 z-50 bg-[#102336]/40 backdrop-blur-[2px] flex items-center justify-center p-6"
      onClick={onBrowseAll}
    >
      <div
        className="bg-white border border-[#cfe0f2] rounded-2xl shadow-[0_20px_50px_rgba(16,35,54,0.18)] w-full max-w-lg overflow-hidden"
        onClick={(e) => e.stopPropagation()}
      >
        {/* Top soft azure header */}
        <div className="px-6 pt-5 pb-4 bg-gradient-to-br from-[#eef7ff] via-[#f6fbff] to-[#e9f8f3] border-b border-[#dde9f5] flex items-start justify-between gap-4">
          <div className="flex items-start gap-3">
            <div className="w-10 h-10 rounded-xl bg-[#0ea882] text-white flex items-center justify-center shadow-sm shrink-0">
              <CheckCircle2 className="w-5 h-5" />
            </div>
            <div>
              <h2 className="text-[17px] font-semibold text-[#102336]">
                {t("complete.title")}
              </h2>
              <p className="text-[12.5px] text-[#526a82] mt-0.5">
                {volume.display_name} · {summary.file_system} (
                {(summary.elapsed_ms / 1000).toFixed(2)} {t("app.secondsLong")})
              </p>
            </div>
          </div>
          <button
            type="button"
            onClick={onBrowseAll}
            className="p-1.5 rounded-lg text-[#6d849c] hover:text-[#102336] hover:bg-white/70 cursor-pointer"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        <div className="p-6 space-y-5">
          {/* Hero Date Reach Highlight Card */}
          <div className="rounded-xl border border-[#c7e2fb] bg-[#f4faff] p-4 space-y-2">
            <div className="flex items-center gap-2 text-[12px] font-semibold text-[#0070d2]">
              <CalendarClock className="w-4 h-4 text-[#0086e6]" />
              <span>{t("complete.dateReachTitle")}</span>
            </div>

            {hasDateInfo ? (
              <>
                <div className="flex flex-wrap items-baseline gap-2.5">
                  <span className="text-[22px] font-bold text-[#102336] tracking-[-0.02em] tabular-nums">
                    {formatUnixDateLong(primaryOldest, locale, t("app.notAvailable"))}
                  </span>
                  {relativeAge && (
                    <span className="px-2 py-0.5 rounded-full bg-[#dff1fe] text-[#0068c2] text-[11.5px] font-semibold">
                      {relativeAge}
                    </span>
                  )}
                </div>

                <p className="text-[12.5px] text-[#456078] leading-relaxed">
                  {t("complete.oldestDesc")}
                  {summary.oldest_deleted_name ? (
                    <>
                      {" "}
                      ({t("complete.example")}{" "}
                      <span className="font-medium text-[#102336]">
                        {summary.oldest_deleted_name}
                      </span>
                      )
                    </>
                  ) : null}
                  .
                </p>

                {summary.newest_deleted_unix &&
                  summary.newest_deleted_unix > primaryOldest && (
                    <div className="pt-1 flex items-center gap-1.5 text-[11.5px] text-[#526a82] tabular-nums">
                      <Clock className="w-3.5 h-3.5 text-[#0ea882]" />
                      <span>
                        {t("complete.fullRange")}{" "}
                        <strong className="text-[#102336]">
                          {formatUnixDateLong(primaryOldest, locale, t("app.notAvailable"))}
                        </strong>{" "}
                        {t("complete.rangeTo")}{" "}
                        <strong className="text-[#102336]">
                          {formatUnixDateLong(
                            summary.newest_deleted_unix,
                            locale,
                            t("app.notAvailable")
                          )}
                        </strong>
                      </span>
                    </div>
                  )}
              </>
            ) : (
              <p className="text-[12.5px] text-[#526a82] leading-relaxed">
                {t("complete.noDateInfo")}
              </p>
            )}
          </div>

          {/* 3 Compact Summary Metrics */}
          <div className="grid grid-cols-3 gap-3">
            <div className="rounded-xl border border-[#e2ecf5] bg-[#fafdff] p-3 text-center">
              <div className="text-[11.5px] text-[#6d849c]">
                {t("complete.totalDeleted")}
              </div>
              <div className="mt-1 text-[17px] font-bold text-[#102336] tabular-nums">
                {summary.deleted_files.toLocaleString(locale)}
              </div>
            </div>

            <div className="rounded-xl border border-[#c6ecdf] bg-[#f0fbf7] p-3 text-center">
              <div className="text-[11.5px] text-[#0a7a5e]">
                {t("complete.verifiedIntact")}
              </div>
              <div className="mt-1 text-[17px] font-bold text-[#0a7a5e] tabular-nums">
                {summary.verified_deleted_files.toLocaleString(locale)}
              </div>
            </div>

            <div className="rounded-xl border border-[#e2ecf5] bg-[#fafdff] p-3 text-center">
              <div className="text-[11.5px] text-[#6d849c]">
                {t("complete.activeFiles")}
              </div>
              <div className="mt-1 text-[17px] font-bold text-[#526a82] tabular-nums">
                {summary.active_files.toLocaleString(locale)}
              </div>
            </div>
          </div>

          {allDeletedImpossible && (
            <div className="rounded-xl border border-[#ebaeb4] bg-[#fff4f5] p-3.5 flex items-start gap-2.5 text-[12px] text-[#7a1922]">
              <Ban className="w-4 h-4 text-[#d63649] shrink-0 mt-0.5" />
              <div className="space-y-0.5">
                <div className="font-semibold text-[#8f1824]">
                  {t("honesty.scanSummaryAllImpossibleTitle")}
                </div>
                <p className="leading-relaxed">
                  {t("honesty.scanSummaryAllImpossibleDesc", {
                    count: honesty.impossibleCount.toLocaleString(locale),
                  })}
                </p>
              </div>
            </div>
          )}

          {!allDeletedImpossible && honesty.impossibleCount > 0 && (
            <div className="rounded-xl border border-[#f3d1d5] bg-[#fff8f8] px-3.5 py-2.5 flex items-start gap-2 text-[12px] text-[#8a212b]">
              <Ban className="w-3.5 h-3.5 text-[#d63649] shrink-0 mt-0.5" />
              <span className="leading-relaxed">
                {t("honesty.scanSummarySomeImpossible", {
                  count: honesty.impossibleCount.toLocaleString(locale),
                  total: honesty.totalDeleted.toLocaleString(locale),
                })}
              </span>
            </div>
          )}
        </div>

        {/* Modal Footer */}
        <div className="px-6 py-4 bg-[#f7fbff] border-t border-[#e2ecf5] flex items-center justify-end gap-2.5">
          {hasDateInfo && (
            <button
              type="button"
              onClick={onOpenDateFilter}
              className="px-4 py-2 rounded-xl border border-[#c4d8ec] bg-white hover:bg-[#edf6ff] text-[#0070d2] text-[13px] font-medium flex items-center gap-1.5 cursor-pointer transition-colors"
            >
              <CalendarClock className="w-4 h-4" />
              <span>{t("complete.filterDateBtn")}</span>
            </button>
          )}
          <button
            type="button"
            onClick={onBrowseAll}
            className="btn-brand-primary px-5 py-2 rounded-xl text-white text-[13px] font-semibold flex items-center gap-1.5 cursor-pointer"
          >
            {summary.verified_deleted_files > 0 ? (
              <Sparkles className="w-4 h-4" />
            ) : (
              <FileSearch className="w-4 h-4" />
            )}
            <span>{t("complete.viewResultsBtn")}</span>
          </button>
        </div>
      </div>
    </div>
  );
}
