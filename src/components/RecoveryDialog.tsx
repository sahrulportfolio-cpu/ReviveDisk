import { useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import {
  AlertTriangle,
  Ban,
  CheckCircle2,
  ExternalLink,
  FolderOpen,
  ShieldCheck,
  X,
  XCircle,
} from "lucide-react";
import { useI18n } from "../i18n";
import { useSettings } from "../settings";
import type { RecoveryReport, VolumeInfo } from "../types";
import { formatBytes } from "../utils/format";

interface RecoveryDialogProps {
  volume: VolumeInfo;
  selectedCount: number;
  selectedBytes: number;
  impossibleSelectedCount?: number;
  recovering: boolean;
  report: RecoveryReport | null;
  error: string | null;
  onExecute: (
    destinationDir: string,
    preserveStructure: boolean,
    onlyVerified: boolean
  ) => void;
  onOpenFolder: (path: string) => void;
  onClose: () => void;
}

export function RecoveryDialog({
  volume,
  selectedCount,
  selectedBytes,
  impossibleSelectedCount = 0,
  recovering,
  report,
  error,
  onExecute,
  onOpenFolder,
  onClose,
}: RecoveryDialogProps) {
  const { settings } = useSettings();
  const { t } = useI18n();
  const [destination, setDestination] = useState(
    () => settings.defaultRecoveryDir
  );
  const [preserveStructure, setPreserveStructure] = useState(
    () => settings.defaultPreserveStructure
  );
  const [onlyVerified, setOnlyVerified] = useState(
    () => settings.defaultOnlyVerified
  );

  const sourceLetter =
    volume.media_type !== "disk_image" && volume.mount_point
      ? volume.mount_point.slice(0, 2).toUpperCase()
      : null;

  const destLetter =
    destination.length >= 2 && destination[1] === ":"
      ? destination.slice(0, 2).toUpperCase()
      : null;

  const isSameDrive = Boolean(
    sourceLetter && destLetter && sourceLetter === destLetter
  );

  async function pickFolder() {
    const selected = await open({
      directory: true,
      multiple: false,
      title: t("dialog.pickRecoveryDir"),
    });
    if (typeof selected === "string") {
      setDestination(selected);
    }
  }

  return (
    <div
      className="fixed inset-0 z-50 bg-[#102336]/40 backdrop-blur-[2px] flex items-center justify-center p-6"
      onClick={recovering ? undefined : onClose}
    >
      <div
        className="bg-white border border-[#cfe0f2] rounded-2xl shadow-[0_20px_50px_rgba(16,35,54,0.18)] w-full max-w-xl overflow-hidden flex flex-col max-h-[85vh]"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="px-5 py-3.5 border-b border-[#e2ecf5] flex items-center justify-between bg-[#f7fbff]">
          <h3 className="font-semibold text-[#14202b]">
            {report ? t("recover.titleResult") : t("recover.title")}
          </h3>
          {!recovering && (
            <button
              type="button"
              onClick={onClose}
              className="p-1 rounded text-[#4c5f72] hover:text-[#14202b] hover:bg-[#e1e9f0] cursor-pointer"
            >
              <X className="w-4 h-4" />
            </button>
          )}
        </div>

        <div className="p-5 overflow-y-auto space-y-4">
          {!report ? (
            <>
              <div className="bg-[#f3f5f7] border border-[#d4dde6] rounded-md px-4 py-3 flex items-center justify-between text-[13px]">
                <span className="text-[#4c5f72]">
                  {t("recover.filesToRecover")}
                </span>
                <span className="font-semibold text-[#14202b] tabular-nums">
                  {t("recover.filesCount", {
                    count: selectedCount,
                    size: formatBytes(selectedBytes),
                  })}
                </span>
              </div>

              {impossibleSelectedCount > 0 && (
                <div className="rounded-xl border border-[#ebaeb4] bg-[#fff4f5] px-3.5 py-3 flex items-start gap-2.5 text-[12px] text-[#7a1922]">
                  <Ban className="w-4 h-4 text-[#d63649] shrink-0 mt-0.5" />
                  <div className="space-y-0.5">
                    <div className="font-semibold text-[#8f1824]">
                      {t("honesty.recoverWarningTitle", {
                        count: impossibleSelectedCount,
                      })}
                    </div>
                    <p className="leading-relaxed">
                      {t("honesty.recoverWarningDesc")}
                    </p>
                  </div>
                </div>
              )}

              <div className="space-y-1.5">
                <label className="block text-[13px] font-medium text-[#14202b]">
                  {t("recover.destLabel")}
                </label>
                <div className="flex gap-2">
                  <input
                    type="text"
                    value={destination}
                    onChange={(e) => setDestination(e.target.value)}
                    placeholder={t("recover.destPlaceholder")}
                    className="flex-1 px-3 py-2 rounded-md border border-[#c2ceda] text-[13px] font-mono-tech focus:outline-none focus:border-[#0f5cc0]"
                  />
                  <button
                    type="button"
                    onClick={pickFolder}
                    className="px-3.5 py-2 rounded-md border border-[#b9c7d6] bg-[#f7f9fb] hover:bg-[#e9eff5] text-[#14202b] text-[13px] font-medium flex items-center gap-1.5 cursor-pointer"
                  >
                    <FolderOpen className="w-4 h-4 text-[#0f5cc0]" />
                    <span>{t("app.browse")}</span>
                  </button>
                </div>
                {sourceLetter && (
                  <p className="text-[12px] text-[#4c5f72]">
                    {t("recover.sameDriveHint")}{" "}
                    <span className="font-mono-tech font-semibold">
                      {sourceLetter}\
                    </span>{" "}
                    {t("recover.sameDriveHintSuffix")}
                  </p>
                )}
              </div>

              <div className="space-y-2.5 pt-1">
                <label className="flex items-center gap-2.5 text-[13px] text-[#14202b] cursor-pointer">
                  <input
                    type="checkbox"
                    checked={preserveStructure}
                    onChange={(e) => setPreserveStructure(e.target.checked)}
                    className="rounded border-[#9eb0c2] accent-[#0f5cc0]"
                  />
                  <span>{t("recover.preserveStructure")}</span>
                </label>

                <label className="flex items-start gap-2.5 text-[13px] text-[#14202b] cursor-pointer p-3 rounded-md bg-[#f4f8fc] border border-[#cde0f5]">
                  <input
                    type="checkbox"
                    checked={onlyVerified}
                    onChange={(e) => setOnlyVerified(e.target.checked)}
                    className="rounded border-[#9eb0c2] accent-[#0f5cc0] mt-0.5"
                  />
                  <div className="space-y-0.5">
                    <div className="font-medium flex items-center gap-1.5">
                      <ShieldCheck className="w-4 h-4 text-[#147d55]" />
                      <span>{t("recover.onlyVerifiedTitle")}</span>
                    </div>
                    <p className="text-[12px] text-[#4c5f72]">
                      {t("recover.onlyVerifiedDesc")}
                    </p>
                  </div>
                </label>
              </div>

              {isSameDrive && (
                <div className="bg-[#fdf2f2] border border-[#ebb8b5] rounded-md p-3.5 flex items-start gap-2.5 text-[12.5px] text-[#8a2119]">
                  <AlertTriangle className="w-4 h-4 shrink-0 mt-0.5" />
                  <span>
                    {t("recover.sameDriveWarn", { drive: sourceLetter ?? "" })}
                  </span>
                </div>
              )}

              {error && (
                <div className="bg-[#fdf2f2] border border-[#ebb8b5] rounded-md p-3.5 text-[12.5px] text-[#8a2119]">
                  {error}
                </div>
              )}
            </>
          ) : (
            <div className="space-y-4">
              <div
                className={
                  report.recovered_count === 0 &&
                  (report.skipped_corrupt_count > 0 || report.failed_count > 0)
                    ? "bg-[#fff8ee] border border-[#f5d3a1] rounded-md p-4 flex items-start gap-3"
                    : "bg-[#effaf5] border border-[#b5e3cf] rounded-md p-4 flex items-start gap-3"
                }
              >
                {report.recovered_count === 0 &&
                (report.skipped_corrupt_count > 0 || report.failed_count > 0) ? (
                  <AlertTriangle className="w-5 h-5 text-[#c86d06] shrink-0 mt-0.5" />
                ) : (
                  <CheckCircle2 className="w-5 h-5 text-[#147d55] shrink-0 mt-0.5" />
                )}
                <div className="space-y-0.5 text-[13px]">
                  <div
                    className={
                      report.recovered_count === 0 &&
                      (report.skipped_corrupt_count > 0 ||
                        report.failed_count > 0)
                        ? "font-semibold text-[#8c4a03]"
                        : "font-semibold text-[#0d5439]"
                    }
                  >
                    {t("recover.summarySuccess", {
                      count: report.recovered_count,
                      size: formatBytes(report.total_bytes),
                    })}
                    {report.skipped_corrupt_count > 0
                      ? t("recover.summarySkipped", {
                          count: report.skipped_corrupt_count,
                        })
                      : ""}
                    {report.failed_count > 0
                      ? t("recover.summaryFailed", {
                          count: report.failed_count,
                        })
                      : ""}
                  </div>
                  <div
                    className={
                      report.recovered_count === 0 &&
                      (report.skipped_corrupt_count > 0 ||
                        report.failed_count > 0)
                        ? "text-[12px] text-[#a96008] font-mono-tech break-all select-text"
                        : "text-[12px] text-[#147d55] font-mono-tech break-all select-text"
                    }
                  >
                    {report.destination_dir}
                  </div>
                </div>
              </div>

              <div className="border border-[#d4dde6] rounded-md divide-y divide-[#e5ecf2] max-h-64 overflow-y-auto">
                {report.files.map((f) => (
                  <div
                    key={`${f.entry_id}-${f.output_path || f.name}`}
                    className="px-3.5 py-2.5 text-[12.5px] flex items-start gap-2.5"
                  >
                    {f.success ? (
                      <CheckCircle2 className="w-4 h-4 text-[#147d55] shrink-0 mt-0.5" />
                    ) : f.skipped_corrupt ? (
                      <AlertTriangle className="w-4 h-4 text-[#a96008] shrink-0 mt-0.5" />
                    ) : (
                      <XCircle className="w-4 h-4 text-[#c0352b] shrink-0 mt-0.5" />
                    )}
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center justify-between gap-2">
                        <span className="font-medium text-[#14202b] truncate">
                          {f.name}
                        </span>
                        <span className="text-[#4c5f72] tabular-nums shrink-0">
                          {f.success
                            ? formatBytes(f.bytes_written)
                            : t("recover.skippedLabel")}
                        </span>
                      </div>
                      {f.success ? (
                        <div className="text-[11px] font-mono-tech text-[#5c7084] truncate select-text">
                          SHA-256: {f.sha256.slice(0, 24)}…
                        </div>
                      ) : (
                        <div className="text-[11.5px] text-[#a96008]">
                          {f.error}
                        </div>
                      )}
                    </div>
                  </div>
                ))}
              </div>
            </div>
          )}
        </div>

        <div className="px-5 py-3.5 border-t border-[#d4dde6] bg-[#f7f9fb] flex items-center justify-end gap-2.5">
          {!report ? (
            <>
              <button
                type="button"
                disabled={recovering}
                onClick={onClose}
                className="px-4 py-2 rounded-md border border-[#c2ceda] bg-white hover:bg-[#edf2f7] text-[#14202b] text-[13px] font-medium cursor-pointer disabled:opacity-50"
              >
                {t("app.cancel")}
              </button>
              <button
                type="button"
                disabled={recovering || !destination.trim() || isSameDrive}
                onClick={() =>
                  onExecute(destination.trim(), preserveStructure, onlyVerified)
                }
                className="btn-brand-primary px-5 py-2 rounded-xl text-white text-[13px] font-semibold cursor-pointer disabled:cursor-not-allowed"
              >
                {recovering ? t("recover.recovering") : t("recover.startBtn")}
              </button>
            </>
          ) : (
            <>
              {report.skipped_corrupt_count > 0 && !recovering && (
                <button
                  type="button"
                  onClick={() => {
                    setOnlyVerified(false);
                    onExecute(destination.trim(), preserveStructure, false);
                  }}
                  className="px-4 py-2 rounded-xl border border-[#f2c98c] bg-[#fff8ee] hover:bg-[#ffefd6] text-[#9b5204] text-[13px] font-medium flex items-center gap-1.5 cursor-pointer"
                >
                  <AlertTriangle className="w-4 h-4 text-[#d47508]" />
                  <span>
                    {t("recover.forceRecover", {
                      count: report.skipped_corrupt_count,
                    })}
                  </span>
                </button>
              )}
              {report.recovered_count > 0 && (
                <button
                  type="button"
                  onClick={() => onOpenFolder(report.destination_dir)}
                  className="px-4 py-2 rounded-xl border border-[#c4d8ec] bg-white hover:bg-[#edf6ff] text-[#0070d2] text-[13px] font-medium flex items-center gap-1.5 cursor-pointer"
                >
                  <ExternalLink className="w-4 h-4 text-[#0086e6]" />
                  <span>{t("app.openFolder")}</span>
                </button>
              )}
              <button
                type="button"
                onClick={onClose}
                className="btn-brand-primary px-5 py-2 rounded-xl text-white text-[13px] font-semibold cursor-pointer"
              >
                {t("app.done")}
              </button>
            </>
          )}
        </div>
      </div>
    </div>
  );
}
