import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
import {
  AlertTriangle,
  Ban,
  Binary,
  CheckCircle2,
  Eye,
  FolderOpen,
  ShieldAlert,
  ShieldCheck,
  Wrench,
  X,
} from "lucide-react";
import { useI18n } from "../i18n";
import type { PreviewPayload, RecoveredEntry, RepairReport } from "../types";
import { reportAppError } from "../utils/errorReporter";
import { formatBytes, integrityLabel } from "../utils/format";
import { evaluateHonestyVerdict, isImpossibleVerdict } from "../utils/honesty";

interface FilePreviewModalProps {
  entry: RecoveredEntry;
  payload: PreviewPayload | null;
  loading: boolean;
  error: string | null;
  onOpenFolder?: (path: string) => void;
  onClose: () => void;
}

const REPAIRABLE_VIDEO_EXTS = new Set(["mp4", "mov", "m4v", "3gp", "avi"]);
const REPAIRABLE_DOC_EXTS = new Set([
  "pdf",
  "docx",
  "xlsx",
  "pptx",
  "zip",
  "odt",
  "ods",
  "odp",
  "epub",
  "jpg",
  "jpeg",
  "png",
  "json",
  "xml",
  "txt",
  "csv",
  "wav",
  "mp3",
  "flac",
]);

function base64ToBlobUrl(base64: string, mime: string): string {
  const binary = atob(base64);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) {
    bytes[i] = binary.charCodeAt(i);
  }
  const blob = new Blob([bytes], { type: mime });
  return URL.createObjectURL(blob);
}

export function FilePreviewModal({
  entry,
  payload,
  loading,
  error,
  onOpenFolder,
  onClose,
}: FilePreviewModalProps) {
  const { t } = useI18n();
  const [tab, setTab] = useState<"content" | "hex">("content");
  const [mediaUrl, setMediaUrl] = useState<string | null>(null);
  const [repairing, setRepairing] = useState(false);
  const [repairReport, setRepairReport] = useState<RepairReport | null>(null);
  const [repairError, setRepairError] = useState<string | null>(null);

  const extLower = entry.extension.toLowerCase();
  const isRepairableVideo = REPAIRABLE_VIDEO_EXTS.has(extLower);
  const isRepairableDoc = REPAIRABLE_DOC_EXTS.has(extLower);
  const canRepair = isRepairableVideo || isRepairableDoc;

  async function handleExtractAndRepair() {
    setRepairError(null);
    setRepairReport(null);

    let refVideo: string | null = null;
    if (isRepairableVideo && extLower !== "avi") {
      const pickedRef = await open({
        multiple: false,
        title: t("preview.pickRefTitle"),
        filters: [
          {
            name: t("preview.refFilterName"),
            extensions: ["mp4", "mov", "m4v", "3gp"],
          },
        ],
      });
      if (typeof pickedRef === "string") {
        refVideo = pickedRef;
      }
    }

    const dot = entry.name.lastIndexOf(".");
    const suggested =
      dot > 0
        ? `${entry.name.slice(0, dot)}_repaired${entry.name.slice(dot)}`
        : `${entry.name}_repaired`;

    const dest = await save({
      title: t("preview.saveRepairedTitle"),
      defaultPath: suggested,
      filters: extLower
        ? [{ name: `${extLower.toUpperCase()} File`, extensions: [extLower] }]
        : undefined,
    });
    if (!dest) return;

    setRepairing(true);
    try {
      const rep = await invoke<RepairReport>("repair_scan_entry", {
        entryId: entry.id,
        outputPath: dest,
        referencePath: refVideo,
      });
      setRepairReport(rep);
    } catch (err) {
      setRepairError(String(err));
      reportAppError({
        feature: "Extract & Repair Preview",
        error: err,
        details: `File: ${entry.name} (${entry.extension}, ${entry.size} bytes)`,
      });
    } finally {
      setRepairing(false);
    }
  }

  useEffect(() => {
    if (
      payload &&
      payload.base64_data &&
      payload.mime &&
      (payload.kind === "pdf" ||
        payload.kind === "video" ||
        payload.kind === "audio")
    ) {
      const url = base64ToBlobUrl(payload.base64_data, payload.mime);
      setMediaUrl(url);
      return () => {
        URL.revokeObjectURL(url);
      };
    }
    setMediaUrl(null);
  }, [payload]);

  const hasVisual =
    payload &&
    (payload.kind === "image" ||
      payload.kind === "pdf" ||
      payload.kind === "video" ||
      payload.kind === "audio" ||
      payload.kind === "text");

  const effectiveIntegrity = payload?.integrity ?? entry.integrity;
  const effectiveNote = payload?.integrity_note ?? entry.integrity_note;
  const verdict = evaluateHonestyVerdict(entry, effectiveIntegrity, effectiveNote);
  const verdictImpossible = isImpossibleVerdict(verdict);

  const impossibleReason =
    verdict === "impossible_trim"
      ? t("honesty.reasonTrim")
      : verdict === "impossible_overwritten"
        ? t("honesty.reasonOverwritten")
        : verdict === "impossible_empty"
          ? t("honesty.reasonEmpty")
          : t("honesty.reasonEncrypted");

  return (
    <div
      className="fixed inset-0 z-50 bg-[#102336]/40 backdrop-blur-[2px] flex items-center justify-center p-6"
      onClick={onClose}
    >
      <div
        className="bg-white border border-[#cfe0f2] rounded-2xl shadow-[0_20px_50px_rgba(16,35,54,0.18)] w-full max-w-4xl max-h-[88vh] flex flex-col overflow-hidden"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="px-5 py-3.5 border-b border-[#e2ecf5] flex items-center justify-between gap-4 bg-[#f7fbff]">
          <div className="min-w-0">
            <h3 className="font-semibold text-[#14202b] truncate">
              {entry.name}
            </h3>
            <div className="text-[12px] text-[#4c5f72] truncate tabular-nums">
              {entry.full_path} — {formatBytes(entry.size)} ({entry.source_method})
            </div>
          </div>

          <div className="flex items-center gap-2 shrink-0">
            {payload && (
              <div className="flex rounded-md border border-[#c8d4e0] overflow-hidden bg-white text-[12px]">
                <button
                  type="button"
                  onClick={() => setTab("content")}
                  className={`px-2.5 py-1 flex items-center gap-1.5 cursor-pointer ${
                    tab === "content"
                      ? "bg-[#0086e6] text-white"
                      : "text-[#395169] hover:bg-[#eef6fd]"
                  }`}
                >
                  <Eye className="w-3.5 h-3.5" />
                  <span>{t("preview.tabPreview")}</span>
                </button>
                <button
                  type="button"
                  onClick={() => setTab("hex")}
                  className={`px-2.5 py-1 flex items-center gap-1.5 cursor-pointer ${
                    tab === "hex"
                      ? "bg-[#0086e6] text-white"
                      : "text-[#395169] hover:bg-[#eef6fd]"
                  }`}
                >
                  <Binary className="w-3.5 h-3.5" />
                  <span>{t("preview.tabHex")}</span>
                </button>
              </div>
            )}
            <button
              type="button"
              onClick={onClose}
              className="p-1.5 rounded text-[#4c5f72] hover:text-[#14202b] hover:bg-[#e1e9f0] cursor-pointer"
            >
              <X className="w-4 h-4" />
            </button>
          </div>
        </div>

        <div className="flex-1 overflow-auto p-5 bg-[#f3f5f7] space-y-3">
          {!loading && !error && payload && (
            <>
              {effectiveIntegrity === "verified" && (
                <div className="bg-[#effaf5] border border-[#b5e3cf] rounded-md px-3.5 py-2.5 flex items-center gap-2 text-[12.5px] text-[#0d5439]">
                  <CheckCircle2 className="w-4 h-4 text-[#147d55] shrink-0" />
                  <span>
                    <strong>
                      {t("preview.verifiedTitle", {
                        label: integrityLabel(effectiveIntegrity, t),
                      })}
                    </strong>{" "}
                    {effectiveNote ?? t("preview.verifiedDefault")}
                  </span>
                </div>
              )}
              {verdictImpossible && (
                <div className="bg-[#fff4f5] border border-[#ebaeb4] rounded-xl px-4 py-3.5 space-y-2 text-[12.5px] text-[#7a1922]">
                  <div className="flex items-start gap-2.5">
                    <div className="w-7 h-7 rounded-lg bg-[#d63649] text-white flex items-center justify-center shrink-0 mt-0.5">
                      <Ban className="w-4 h-4" />
                    </div>
                    <div className="space-y-1 min-w-0">
                      <div className="font-bold text-[13.5px] text-[#8f1824]">
                        {t("honesty.impossibleTitle")}
                      </div>
                      <p className="font-semibold text-[#6e151e] leading-snug">
                        {t("honesty.impossibleStatement")}
                      </p>
                      <p className="text-[#7c2a32] leading-relaxed">
                        {impossibleReason}
                      </p>
                      {effectiveNote && (
                        <p className="text-[11.5px] text-[#96424a] font-mono-tech pt-0.5">
                          {effectiveNote}
                        </p>
                      )}
                    </div>
                  </div>
                  <div className="flex items-center gap-2 rounded-lg bg-white/80 border border-[#f2d0d4] px-3 py-1.5 text-[11.5px] text-[#35516b]">
                    <ShieldCheck className="w-3.5 h-3.5 text-[#0ea882] shrink-0" />
                    <span>{t("honesty.vaultTip")}</span>
                  </div>
                </div>
              )}

              {!verdictImpossible &&
                (effectiveIntegrity === "zeroed" ||
                  effectiveIntegrity === "corrupted") && (
                  <div className="bg-[#fff8ee] border border-[#f5cfa0] rounded-xl px-4 py-3 flex flex-wrap items-center justify-between gap-3 text-[12.5px] text-[#7c4304]">
                    <div className="flex items-start gap-2 min-w-0 flex-1">
                      {effectiveIntegrity === "zeroed" ? (
                        <AlertTriangle className="w-4 h-4 text-[#d97706] shrink-0 mt-0.5" />
                      ) : (
                        <ShieldAlert className="w-4 h-4 text-[#d97706] shrink-0 mt-0.5" />
                      )}
                      <div className="space-y-0.5">
                        <div className="font-semibold text-[#78350f]">
                          {verdict === "repairable"
                            ? t("honesty.repairableTitle")
                            : t("preview.unrecoverableTitle", {
                                label: integrityLabel(effectiveIntegrity, t),
                              })}
                        </div>
                        <p className="text-[#854d0e]">
                          {verdict === "repairable"
                            ? t("honesty.repairableDesc")
                            : (effectiveNote ?? t("preview.unrecoverableDefault"))}
                        </p>
                        {verdict === "repairable" && effectiveNote && (
                          <p className="text-[11.5px] text-[#9a6320]">
                            {effectiveNote}
                          </p>
                        )}
                      </div>
                    </div>

                    {effectiveIntegrity === "corrupted" && canRepair && (
                      <button
                        type="button"
                        disabled={repairing}
                        onClick={handleExtractAndRepair}
                        className="shrink-0 px-3 py-1.5 rounded-lg bg-[#0086e6] hover:bg-[#006ec4] text-white text-[12px] font-semibold inline-flex items-center gap-1.5 cursor-pointer disabled:opacity-60"
                      >
                        <Wrench
                          className={`w-3.5 h-3.5 ${repairing ? "animate-spin" : ""}`}
                        />
                        <span>
                          {repairing
                            ? t("preview.repairing")
                            : t("preview.extractRepairBtn")}
                        </span>
                      </button>
                    )}
                  </div>
                )}

              {repairError && (
                <div className="bg-[#fdf2f2] border border-[#ebb8b5] rounded-md px-3.5 py-2.5 text-[12.5px] text-[#8a2119]">
                  {t("preview.repairFailed", { error: repairError })}
                </div>
              )}

              {repairReport && (
                <div
                  className={`rounded-md border px-3.5 py-3 text-[12.5px] space-y-1.5 ${
                    repairReport.success
                      ? "bg-[#effaf5] border-[#b5e3cf] text-[#0d5439]"
                      : "bg-[#fff7ec] border-[#f8d4a6] text-[#7c4304]"
                  }`}
                >
                  <div className="flex items-center justify-between gap-3">
                    <span className="font-semibold">{repairReport.summary}</span>
                    {repairReport.output_bytes > 0 && onOpenFolder && (
                      <button
                        type="button"
                        onClick={() => {
                          const norm = repairReport.output_path.replace(/\//g, "\\");
                          const idx = norm.lastIndexOf("\\");
                          onOpenFolder(idx > 0 ? norm.slice(0, idx) : norm);
                        }}
                        className="shrink-0 px-2.5 py-1 rounded bg-[#0086e6] text-white text-[11.5px] font-semibold inline-flex items-center gap-1 cursor-pointer"
                      >
                        <FolderOpen className="w-3.5 h-3.5" />
                        <span>{t("app.openFolderShort")}</span>
                      </button>
                    )}
                  </div>
                  {repairReport.actions_taken.length > 0 && (
                    <ul className="list-disc pl-4 text-[12px] space-y-0.5">
                      {repairReport.actions_taken.map((a, i) => (
                        <li key={i}>{a}</li>
                      ))}
                    </ul>
                  )}
                </div>
              )}
            </>
          )}

          {loading && (
            <div className="py-12 text-center text-[#4c5f72]">
              {t("preview.loading")}
            </div>
          )}

          {error && (
            <div className="bg-[#fdf2f2] border border-[#ebb8b5] rounded-md p-4 text-[13px] text-[#8a2119]">
              {t("preview.loadFailed", { error })}
            </div>
          )}

          {!loading && !error && payload && (
            <>
              {tab === "hex" || !hasVisual ? (
                <div className="space-y-3">
                  {tab === "content" && payload.kind === "empty" && (
                    <div className="bg-white border border-[#d4dde6] rounded-md p-6 text-center text-[#4c5f72]">
                      {t("preview.emptyFile")}
                    </div>
                  )}
                  {tab === "content" && payload.kind === "hex" && (
                    <div className="text-[12.5px] text-[#4c5f72]">
                      {payload.truncated
                        ? t("preview.hexTruncated", {
                            size: formatBytes(payload.total_size),
                          })
                        : t("preview.hexDefault")}
                    </div>
                  )}
                  {payload.hex_dump && (
                    <pre className="bg-[#14202b] text-[#e6edf5] p-4 rounded-md overflow-x-auto font-mono-tech text-[12px] leading-relaxed select-text">
                      {payload.hex_dump}
                    </pre>
                  )}
                </div>
              ) : payload.kind === "image" &&
                payload.base64_data &&
                payload.mime ? (
                <div className="flex flex-col items-center justify-center bg-white border border-[#d4dde6] rounded-md p-4">
                  <img
                    src={`data:${payload.mime};base64,${payload.base64_data}`}
                    alt={entry.name}
                    className="max-h-[60vh] max-w-full object-contain rounded"
                  />
                </div>
              ) : payload.kind === "pdf" && mediaUrl ? (
                <div className="bg-white border border-[#d4dde6] rounded-md overflow-hidden">
                  <iframe
                    src={mediaUrl}
                    title={entry.name}
                    className="w-full h-[64vh] border-0"
                  />
                </div>
              ) : payload.kind === "video" && mediaUrl ? (
                <div className="flex flex-col items-center justify-center bg-[#14202b] border border-[#243444] rounded-md p-3">
                  <video
                    src={mediaUrl}
                    controls
                    playsInline
                    className="max-h-[60vh] max-w-full rounded"
                  />
                </div>
              ) : payload.kind === "audio" && mediaUrl ? (
                <div className="bg-white border border-[#d4dde6] rounded-md p-8 flex flex-col items-center gap-3">
                  <div className="text-[13px] font-medium text-[#14202b]">
                    {t("preview.audioTitle")}
                  </div>
                  <audio src={mediaUrl} controls className="w-full max-w-md" />
                </div>
              ) : payload.kind === "text" && payload.text_content !== null ? (
                <div className="space-y-2">
                  {payload.truncated && (
                    <div className="text-[12px] text-[#4c5f72]">
                      {t("preview.textTruncated", {
                        shown: formatBytes(payload.previewed_bytes),
                        total: formatBytes(payload.total_size),
                      })}
                    </div>
                  )}
                  <pre className="bg-white border border-[#d4dde6] rounded-md p-4 overflow-auto max-h-[58vh] font-mono-tech text-[12.5px] text-[#14202b] whitespace-pre-wrap break-words select-text">
                    {payload.text_content}
                  </pre>
                </div>
              ) : null}
            </>
          )}
        </div>
      </div>
    </div>
  );
}
