import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
import {
  AlertTriangle,
  CheckCircle2,
  FileText,
  FileWarning,
  Film,
  FolderOpen,
  ShieldCheck,
  Sparkles,
  Wrench,
  X,
} from "lucide-react";
import { useI18n } from "../i18n";
import type { RepairReport } from "../types";
import { reportAppError } from "../utils/errorReporter";
import { formatBytes } from "../utils/format";

interface RepairWorkbenchProps {
  mode: "video" | "document";
  onOpenFolder: (path: string) => void;
}

function getFileName(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).pop() ?? path;
}

function getParentDir(path: string): string {
  const norm = path.replace(/\//g, "\\");
  const idx = norm.lastIndexOf("\\");
  return idx > 0 ? norm.slice(0, idx) : norm;
}

function suggestOutputName(inputPath: string): string {
  const fname = getFileName(inputPath);
  const dot = fname.lastIndexOf(".");
  if (dot > 0) {
    return `${fname.slice(0, dot)}_repaired${fname.slice(dot)}`;
  }
  return `${fname}_repaired`;
}

export function RepairWorkbench({ mode, onOpenFolder }: RepairWorkbenchProps) {
  const { t, locale } = useI18n();
  const [inputPath, setInputPath] = useState<string | null>(null);
  const [referencePath, setReferencePath] = useState<string | null>(null);
  const [running, setRunning] = useState(false);
  const [report, setReport] = useState<RepairReport | null>(null);
  const [error, setError] = useState<string | null>(null);

  const isVideo = mode === "video";
  const inputExt = inputPath
    ? (inputPath.split(".").pop() ?? "").toLowerCase()
    : "";
  const isAudioInput =
    inputExt === "wav" || inputExt === "mp3" || inputExt === "flac";
  const showRefCard = isVideo && !isAudioInput && inputExt !== "avi";

  useEffect(() => {
    setInputPath(null);
    setReferencePath(null);
    setReport(null);
    setError(null);
  }, [mode]);

  async function pickCorruptFile() {
    const picked = await open({
      multiple: false,
      title: isVideo
        ? t("repair.video.pickTitle")
        : t("repair.doc.pickTitle"),
      filters: isVideo
        ? [
            {
              name: "Video & Audio Files",
              extensions: ["mp4", "mov", "m4v", "3gp", "avi", "wav", "mp3", "flac"],
            },
          ]
        : [
            {
              name: t("repair.doc.filterName"),
              extensions: [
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
              ],
            },
          ],
    });
    if (typeof picked === "string") {
      setInputPath(picked);
      setReport(null);
      setError(null);
    }
  }

  async function pickReferenceVideo() {
    const picked = await open({
      multiple: false,
      title: t("preview.pickRefTitle"),
      filters: [
        {
          name: t("preview.refFilterName"),
          extensions: ["mp4", "mov", "m4v", "3gp"],
        },
      ],
    });
    if (typeof picked === "string") {
      setReferencePath(picked);
      setError(null);
    }
  }

  async function handleRunRepair() {
    if (!inputPath) return;
    const suggested = suggestOutputName(inputPath);
    const ext = suggested.includes(".")
      ? suggested.slice(suggested.lastIndexOf(".") + 1)
      : isVideo
        ? "mp4"
        : "pdf";

    const dest = await save({
      title: isVideo
        ? t("repair.video.saveTitle")
        : t("repair.doc.saveTitle"),
      defaultPath: suggested,
      filters: [{ name: `${ext.toUpperCase()} File`, extensions: [ext] }],
    });
    if (!dest) return;

    setRunning(true);
    setError(null);
    setReport(null);
    try {
      const extLower = ext.toLowerCase();
      const isAudioFile =
        extLower === "wav" || extLower === "mp3" || extLower === "flac";
      const res = isAudioFile
        ? await invoke<RepairReport>("repair_audio", {
            inputPath,
            outputPath: dest,
          })
        : isVideo
          ? await invoke<RepairReport>("repair_video", {
              inputPath,
              referencePath: referencePath ?? null,
              outputPath: dest,
            })
          : await invoke<RepairReport>("repair_document", {
              inputPath,
              outputPath: dest,
            });
      setReport(res);
    } catch (err) {
      setError(String(err));
      reportAppError({
        feature: isVideo ? "Video/Audio Repair" : "Document/Photo Repair",
        error: err,
        details: `Format: ${ext.toUpperCase()}`,
      });
    } finally {
      setRunning(false);
    }
  }

  return (
    <div className="space-y-6">
      <div>
        <h1 className="text-[21px] font-semibold text-[#102336] tracking-[-0.015em]">
          {isVideo ? t("repair.video.title") : t("repair.doc.title")}
        </h1>
        <p className="mt-1 text-[13px] text-[#526a82] max-w-3xl">
          {isVideo ? t("repair.video.subtitle") : t("repair.doc.subtitle")}
        </p>
      </div>

      {/* Format support chips */}
      <div className="flex flex-wrap gap-2">
        {(isVideo
          ? [
              "MP4 (H.264/H.265 + AAC)",
              "MOV QuickTime",
              "M4V / 3GP",
              "AVI (idx1)",
              "WAV / MP3 / FLAC",
            ]
          : [
              "PDF (xref rebuild)",
              "DOCX / XLSX / PPTX",
              "ZIP / EPUB / ODT",
              "JPEG (EOI fix)",
              "PNG (CRC + IEND)",
              "JSON / XML / CSV",
            ]
        ).map((tag) => (
          <span
            key={tag}
            className="px-2.5 py-1 rounded-full bg-[#eef5fd] border border-[#d6e7f8] text-[#0068c2] text-[11.5px] font-medium"
          >
            {tag}
          </span>
        ))}
      </div>

      {/* Input Selection Cards */}
      <div className={`grid grid-cols-1 ${showRefCard ? "lg:grid-cols-2" : ""} gap-4`}>
        {/* Card 1: Corrupted source file */}
        <div className="rounded-2xl border border-[#dce7f3] bg-[#fafdff] p-5 flex flex-col justify-between gap-4">
          <div className="space-y-2">
            <div className="flex items-center gap-2 text-[13.5px] font-semibold text-[#102336]">
              {isVideo ? (
                <Film className="w-4 h-4 text-[#0086e6]" />
              ) : (
                <FileWarning className="w-4 h-4 text-[#f5820d]" />
              )}
              <span>
                {isVideo ? t("repair.video.step1") : t("repair.doc.step1")}
              </span>
            </div>
            <p className="text-[12px] text-[#6d849c]">
              {isVideo
                ? t("repair.video.step1Desc")
                : t("repair.doc.step1Desc")}
            </p>
          </div>

          {inputPath ? (
            <div className="rounded-xl bg-white border border-[#cde3f8] px-3.5 py-2.5 flex items-center justify-between gap-3">
              <div className="min-w-0">
                <div className="font-semibold text-[13px] text-[#102336] truncate">
                  {getFileName(inputPath)}
                </div>
                <div className="text-[11px] font-mono-tech text-[#6d849c] truncate">
                  {inputPath}
                </div>
              </div>
              <button
                type="button"
                onClick={pickCorruptFile}
                className="shrink-0 px-3 py-1.5 rounded-lg bg-[#eef5fd] hover:bg-[#dfeeff] text-[#0070d2] text-[12px] font-medium cursor-pointer"
              >
                {t("app.change")}
              </button>
            </div>
          ) : (
            <button
              type="button"
              onClick={pickCorruptFile}
              className="w-full py-5 rounded-xl border-2 border-dashed border-[#bfd8f0] hover:border-[#0086e6] hover:bg-[#f2f9ff] text-[#0070d2] font-semibold text-[13px] flex items-center justify-center gap-2 cursor-pointer transition-colors"
            >
              {isVideo ? <Film className="w-4 h-4" /> : <FileText className="w-4 h-4" />}
              <span>
                {isVideo ? t("repair.video.pickBtn") : t("repair.doc.pickBtn")}
              </span>
            </button>
          )}
        </div>

        {/* Card 2 (MP4/MOV Video only): Optional Healthy Reference Video */}
        {showRefCard && (
          <div className="rounded-2xl border border-[#dce7f3] bg-[#fafdff] p-5 flex flex-col justify-between gap-4">
            <div className="space-y-2">
              <div className="flex items-center gap-2 text-[13.5px] font-semibold text-[#102336]">
                <Sparkles className="w-4 h-4 text-[#0ea882]" />
                <span>{t("repair.video.step2")}</span>
              </div>
              <p className="text-[12px] text-[#6d849c]">
                {t("repair.video.step2Desc")}
              </p>
            </div>

            {referencePath ? (
              <div className="rounded-xl bg-white border border-[#b7e7d8] px-3.5 py-2.5 flex items-center justify-between gap-3">
                <div className="min-w-0">
                  <div className="font-semibold text-[13px] text-[#0a6b52] truncate">
                    {getFileName(referencePath)}
                  </div>
                  <div className="text-[11px] font-mono-tech text-[#526a82] truncate">
                    {referencePath}
                  </div>
                </div>
                <button
                  type="button"
                  onClick={() => setReferencePath(null)}
                  title={t("repair.video.removeRefTitle")}
                  className="p-1.5 rounded-lg text-[#6d849c] hover:text-[#102336] hover:bg-[#eef4fa] cursor-pointer"
                >
                  <X className="w-4 h-4" />
                </button>
              </div>
            ) : (
              <button
                type="button"
                onClick={pickReferenceVideo}
                className="w-full py-5 rounded-xl border-2 border-dashed border-[#bce4d6] hover:border-[#0ea882] hover:bg-[#effbf7] text-[#0a7a5e] font-semibold text-[13px] flex items-center justify-center gap-2 cursor-pointer transition-colors"
              >
                <Sparkles className="w-4 h-4" />
                <span>{t("repair.video.pickRefBtn")}</span>
              </button>
            )}
          </div>
        )}
      </div>

      {/* Action Bar */}
      <div className="rounded-2xl bg-[#f6faff] border border-[#dce7f3] p-4 flex flex-wrap items-center justify-between gap-4">
        <div className="flex items-center gap-2.5 text-[12.5px] text-[#526a82]">
          <ShieldCheck className="w-5 h-5 text-[#0ea882] shrink-0" />
          <span>{t("repair.safetyNote")}</span>
        </div>

        <button
          type="button"
          disabled={!inputPath || running}
          onClick={handleRunRepair}
          className="btn-brand-primary px-6 py-2.5 rounded-xl text-white font-semibold text-[13.5px] flex items-center gap-2 cursor-pointer disabled:cursor-not-allowed"
        >
          <Wrench className={`w-4 h-4 ${running ? "animate-spin" : ""}`} />
          <span>
            {running
              ? t("repair.running")
              : isVideo
                ? t("repair.video.runBtn")
                : t("repair.doc.runBtn")}
          </span>
        </button>
      </div>

      {error && (
        <div className="rounded-xl bg-[#fef0f1] border border-[#f5c0c6] px-4 py-3 text-[13px] text-[#9e1c2b]">
          {error}
        </div>
      )}

      {/* Detailed Repair Result Card */}
      {report && (
        <div
          className={`rounded-2xl border p-5 space-y-4 ${
            report.success
              ? "bg-[#f3fcf9] border-[#b7e7d8]"
              : "bg-[#fff8ee] border-[#f6d3a5]"
          }`}
        >
          <div className="flex flex-wrap items-start justify-between gap-4">
            <div className="flex items-start gap-3">
              {report.success ? (
                <CheckCircle2 className="w-6 h-6 text-[#0ea882] shrink-0 mt-0.5" />
              ) : (
                <AlertTriangle className="w-6 h-6 text-[#f5820d] shrink-0 mt-0.5" />
              )}
              <div>
                <div className="font-semibold text-[15px] text-[#102336]">
                  {report.success
                    ? t("repair.resultSuccess", { format: report.format })
                    : t("repair.resultPartial", { format: report.format })}
                </div>
                <p className="mt-0.5 text-[13px] text-[#395169]">
                  {report.summary}
                </p>
              </div>
            </div>

            {report.output_bytes > 0 && (
              <button
                type="button"
                onClick={() => onOpenFolder(getParentDir(report.output_path))}
                className="shrink-0 px-3.5 py-2 rounded-xl bg-[#0086e6] hover:bg-[#006ec4] text-white text-[12.5px] font-semibold flex items-center gap-1.5 cursor-pointer"
              >
                <FolderOpen className="w-4 h-4" />
                <span>{t("app.openFolder")}</span>
              </button>
            )}
          </div>

          {/* Metrics Row */}
          <div className="grid grid-cols-2 sm:grid-cols-4 gap-3 text-[12.5px] tabular-nums">
            <div className="rounded-xl bg-white border border-[#dce7f3] px-3.5 py-2.5">
              <div className="text-[11px] text-[#6d849c]">
                {t("repair.metricSize")}
              </div>
              <div className="mt-0.5 font-semibold text-[#102336]">
                {formatBytes(report.input_bytes)} → {formatBytes(report.output_bytes)}
              </div>
            </div>

            {report.details.video_frames_recovered !== null && (
              <div className="rounded-xl bg-white border border-[#dce7f3] px-3.5 py-2.5">
                <div className="text-[11px] text-[#6d849c]">
                  {t("repair.metricFrames")}
                </div>
                <div className="mt-0.5 font-semibold text-[#102336]">
                  {t("repair.metricFramesVal", {
                    frames:
                      report.details.video_frames_recovered.toLocaleString(locale),
                  })}
                  {report.details.keyframes_recovered !== null
                    ? ` (${report.details.keyframes_recovered} IDR)`
                    : ""}
                </div>
              </div>
            )}

            {report.details.audio_frames_recovered !== null && (
              <div className="rounded-xl bg-white border border-[#dce7f3] px-3.5 py-2.5">
                <div className="text-[11px] text-[#6d849c]">Audio Frames</div>
                <div className="mt-0.5 font-semibold text-[#102336]">
                  {report.details.audio_frames_recovered.toLocaleString(locale)}
                </div>
              </div>
            )}

            {report.details.codec_detected && (
              <div className="rounded-xl bg-white border border-[#dce7f3] px-3.5 py-2.5">
                <div className="text-[11px] text-[#6d849c]">
                  {t("repair.metricCodec")}
                </div>
                <div className="mt-0.5 font-semibold text-[#102336]">
                  {report.details.codec_detected}
                  {report.details.estimated_duration_secs !== null
                    ? ` · ${report.details.estimated_duration_secs.toFixed(1)} ${t("app.secondsShort")}`
                    : ""}
                </div>
              </div>
            )}

            {report.details.objects_recovered !== null && (
              <div className="rounded-xl bg-white border border-[#dce7f3] px-3.5 py-2.5">
                <div className="text-[11px] text-[#6d849c]">
                  {t("repair.metricObjects")}
                </div>
                <div className="mt-0.5 font-semibold text-[#102336]">
                  {t("repair.metricObjectsVal", {
                    count:
                      report.details.objects_recovered.toLocaleString(locale),
                  })}
                </div>
              </div>
            )}

            {report.output_sha256 && (
              <div className="rounded-xl bg-white border border-[#dce7f3] px-3.5 py-2.5 col-span-2 sm:col-span-4">
                <div className="text-[11px] text-[#6d849c]">
                  {t("repair.metricLocation")}
                </div>
                <div className="mt-0.5 font-mono-tech text-[11.5px] text-[#102336] break-all select-text">
                  {report.output_path}
                </div>
                <div className="mt-0.5 font-mono-tech text-[11px] text-[#526a82] break-all select-text">
                  SHA-256: {report.output_sha256}
                </div>
              </div>
            )}
          </div>

          {/* Actions Taken */}
          {report.actions_taken.length > 0 && (
            <div className="rounded-xl bg-white border border-[#dce7f3] p-4 space-y-1.5">
              <div className="text-[12px] font-semibold text-[#102336]">
                {t("repair.actionsTitle")}
              </div>
              <ul className="text-[12.5px] text-[#395169] list-disc pl-5 space-y-1">
                {report.actions_taken.map((a, idx) => (
                  <li key={idx}>{a}</li>
                ))}
              </ul>
            </div>
          )}

          {/* Warnings */}
          {report.warnings.length > 0 && (
            <div className="rounded-xl bg-[#fff7ec] border border-[#f8d4a6] p-3.5 space-y-1">
              <div className="text-[12px] font-semibold text-[#8c4b00]">
                {t("repair.warningsTitle")}
              </div>
              <ul className="text-[12.5px] text-[#7c4304] list-disc pl-5 space-y-0.5">
                {report.warnings.map((w, idx) => (
                  <li key={idx}>{w}</li>
                ))}
              </ul>
            </div>
          )}

          {/* Recovered Subfiles (Office/ZIP) */}
          {report.details.subfiles_recovered.length > 0 && (
            <div className="rounded-xl bg-white border border-[#dce7f3] p-4 space-y-2">
              <div className="text-[12px] font-semibold text-[#102336]">
                {t("repair.subfilesTitle", {
                  count: report.details.subfiles_recovered.length,
                })}
              </div>
              <div className="flex flex-wrap gap-1.5 max-h-32 overflow-y-auto">
                {report.details.subfiles_recovered.map((sf, idx) => (
                  <span
                    key={`${sf}-${idx}`}
                    className="px-2 py-0.5 rounded bg-[#f1f6fc] text-[#395169] font-mono-tech text-[11px]"
                  >
                    {sf}
                  </span>
                ))}
              </div>
            </div>
          )}

          {/* Extracted text preview */}
          {report.details.extracted_text_preview && (
            <div className="rounded-xl bg-white border border-[#dce7f3] p-4 space-y-1.5">
              <div className="text-[12px] font-semibold text-[#102336]">
                {t("repair.textPreviewTitle")}
              </div>
              <pre className="text-[12px] font-mono-tech text-[#1e3347] whitespace-pre-wrap break-words max-h-40 overflow-y-auto bg-[#f7fbff] rounded-lg p-3 border border-[#e3edf7] select-text">
                {report.details.extracted_text_preview}
              </pre>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
