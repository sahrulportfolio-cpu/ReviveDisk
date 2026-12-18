import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import {
  AlertTriangle,
  CheckCircle2,
  FolderOpen,
  HardDrive,
  RefreshCw,
  ShieldAlert,
  ShieldCheck,
  Sparkles,
  Usb,
} from "lucide-react";
import type {
  PreviewSidecarStatus,
  WinPeBuildReport,
  WinPeEnvironment,
  WinPeProgress,
} from "../types";
import { formatBytes } from "../utils/format";

interface WinPePanelProps {
  isAdmin: boolean;
  onRelaunchAdmin: () => void;
  onOpenFolder: (path: string) => void;
}

export function WinPePanel({
  isAdmin,
  onRelaunchAdmin,
  onOpenFolder,
}: WinPePanelProps) {
  const [env, setEnv] = useState<WinPeEnvironment | null>(null);
  const [sidecars, setSidecars] = useState<PreviewSidecarStatus | null>(null);
  const [loading, setLoading] = useState(false);
  const [mode, setMode] = useState<"usb" | "folder">("usb");
  const [selectedDisk, setSelectedDisk] = useState<number | null>(null);
  const [customWinre, setCustomWinre] = useState<string>("");
  const [confirmErase, setConfirmErase] = useState(false);
  const [building, setBuilding] = useState(false);
  const [progress, setProgress] = useState<WinPeProgress | null>(null);
  const [report, setReport] = useState<WinPeBuildReport | null>(null);
  const [error, setError] = useState<string | null>(null);

  async function refreshEnv() {
    setLoading(true);
    setError(null);
    try {
      const [e, sc] = await Promise.all([
        invoke<WinPeEnvironment>("inspect_winpe_env"),
        invoke<PreviewSidecarStatus>("get_preview_sidecars"),
      ]);
      setEnv(e);
      setSidecars(sc);
      if (e.usb_disks.length > 0 && selectedDisk === null) {
        setSelectedDisk(e.usb_disks[0].disk_number);
      } else if (
        selectedDisk !== null &&
        !e.usb_disks.some((d) => d.disk_number === selectedDisk)
      ) {
        setSelectedDisk(e.usb_disks[0]?.disk_number ?? null);
      }
    } catch (err) {
      setError(String(err));
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => {
    refreshEnv();
    const unlistenPromise = listen<WinPeProgress>("winpe-progress", (ev) => {
      setProgress(ev.payload);
    });
    return () => {
      unlistenPromise.then((u) => u());
    };
  }, []);

  async function handlePickCustomWim() {
    const picked = await open({
      multiple: false,
      title: "Pilih file Winre.wim / boot.wim",
      filters: [{ name: "Windows Image (WIM)", extensions: ["wim"] }],
    });
    if (typeof picked === "string") {
      setCustomWinre(picked);
    }
  }

  async function handleBuild() {
    setError(null);
    setReport(null);
    setProgress(null);

    let stagingDir: string | null = null;
    if (mode === "folder") {
      const picked = await open({
        directory: true,
        multiple: false,
        title: "Pilih folder tujuan export WinPE (boot.wim)",
      });
      if (typeof picked !== "string") return;
      stagingDir = picked;
    }

    setBuilding(true);
    try {
      const res = await invoke<WinPeBuildReport>("build_winpe_media", {
        usbDiskNumber: mode === "usb" ? selectedDisk : null,
        stagingDir,
        customWinrePath: customWinre.trim() ? customWinre.trim() : null,
      });
      setReport(res);
    } catch (err) {
      setError(String(err));
    } finally {
      setBuilding(false);
    }
  }

  const canBuild =
    isAdmin &&
    !building &&
    (env?.winre_wim_path !== null || customWinre.trim().length > 0) &&
    (mode === "folder" || (selectedDisk !== null && confirmErase));

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h1 className="text-[21px] font-semibold text-[#102336] tracking-[-0.015em]">
            WinPE Bootable USB (Crashed PC Recovery)
          </h1>
          <p className="mt-1 text-[13px] text-[#526a82] max-w-3xl">
            Buat flashdisk bootable Windows PE ringan menggunakan{" "}
            <code className="font-mono-tech text-[12px]">Winre.wim</code> bawaan
            Windows + <code className="font-mono-tech text-[12px]">DISM</code>{" "}
            untuk menyelamatkan data dari PC yang BSOD atau gagal boot—tanpa
            unduhan ISO 600 MB.
          </p>
        </div>
        <button
          type="button"
          onClick={refreshEnv}
          disabled={loading || building}
          className="px-3.5 py-2 rounded-xl border border-[#cfe0f0] bg-white hover:bg-[#f2f8fe] text-[#395169] text-[12.5px] font-medium flex items-center gap-1.5 cursor-pointer disabled:opacity-50"
        >
          <RefreshCw
            className={`w-3.5 h-3.5 ${loading ? "animate-spin" : ""}`}
          />
          <span>Muat Ulang USB</span>
        </button>
      </div>

      {/* Admin requirement banner */}
      {!isAdmin && (
        <div className="rounded-2xl border border-[#f5c88c] bg-[#fff7ec] p-4 flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-start gap-2.5 text-[12.5px] text-[#8a4300]">
            <ShieldAlert className="w-5 h-5 text-[#f5820d] shrink-0 mt-0.5" />
            <div>
              <div className="font-semibold">Hak Administrator Diperlukan</div>
              <div className="mt-0.5">
                DISM &amp; bcdboot membutuhkan hak Administrator untuk membaca
                Winre.wim dan menulis bootloader ke flashdisk USB.
              </div>
            </div>
          </div>
          <button
            type="button"
            onClick={onRelaunchAdmin}
            className="px-4 py-2 rounded-xl bg-[#f5820d] hover:bg-[#da6f04] text-white text-[12.5px] font-semibold cursor-pointer"
          >
            Jalankan sebagai Admin
          </button>
        </div>
      )}

      {/* Host Environment Summary */}
      <div className="grid grid-cols-1 md:grid-cols-3 gap-3.5 text-[12.5px]">
        <div className="rounded-2xl border border-[#dce7f3] bg-[#fafdff] p-4">
          <div className="text-[11px] font-medium text-[#6d849c]">
            Sumber Windows PE (Winre.wim)
          </div>
          <div className="mt-1 font-semibold text-[#102336] break-all">
            {env?.winre_wim_path ? (
              <span className="text-[#0a7a5e] flex items-center gap-1.5">
                <CheckCircle2 className="w-4 h-4 shrink-0" />
                <span className="font-mono-tech text-[11.5px]">
                  {env.winre_wim_path}
                </span>
              </span>
            ) : (
              <span className="text-[#b85a00]">
                Tidak terdeteksi otomatis (pilih manual / jalankan Admin)
              </span>
            )}
          </div>
        </div>

        <div className="rounded-2xl border border-[#dce7f3] bg-[#fafdff] p-4">
          <div className="text-[11px] font-medium text-[#6d849c]">
            Tool Sistem Windows
          </div>
          <div className="mt-1 font-semibold text-[#102336] flex items-center gap-3">
            <span
              className={
                env?.dism_available ? "text-[#0a7a5e]" : "text-[#c02638]"
              }
            >
              DISM: {env?.dism_available ? "Siap" : "Tidak ada"}
            </span>
            <span
              className={
                env?.bcdboot_available ? "text-[#0a7a5e]" : "text-[#c02638]"
              }
            >
              bcdboot: {env?.bcdboot_available ? "Siap" : "Tidak ada"}
            </span>
          </div>
        </div>

        <div className="rounded-2xl border border-[#dce7f3] bg-[#fafdff] p-4">
          <div className="text-[11px] font-medium text-[#6d849c]">
            Hybrid Preview Sidecars (Opsional)
          </div>
          <div className="mt-1 text-[12px] space-y-0.5">
            <div className="flex items-center justify-between">
              <span className="text-[#526a82]">FFmpeg (Video berat):</span>
              <span
                className={`font-semibold ${sidecars?.ffmpeg_path ? "text-[#0a7a5e]" : "text-[#7d94ab]"}`}
              >
                {sidecars?.ffmpeg_path ? "Aktif" : "Belum dipasang"}
              </span>
            </div>
            <div className="flex items-center justify-between">
              <span className="text-[#526a82]">LibreOffice (Office PDF):</span>
              <span
                className={`font-semibold ${sidecars?.libreoffice_path ? "text-[#0a7a5e]" : "text-[#7d94ab]"}`}
              >
                {sidecars?.libreoffice_path ? "Aktif" : "Native XML Aktif"}
              </span>
            </div>
          </div>
        </div>
      </div>

      {/* Mode Selection */}
      <div className="rounded-2xl border border-[#dce7f3] bg-white p-5 space-y-4">
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
          <button
            type="button"
            onClick={() => setMode("usb")}
            className={`p-4 rounded-xl border text-left transition-colors cursor-pointer ${
              mode === "usb"
                ? "border-[#0086e6] bg-[#eef7ff]"
                : "border-[#dce7f3] bg-[#fafdff] hover:bg-[#f2f8fe]"
            }`}
          >
            <div className="flex items-center gap-2 font-semibold text-[13.5px] text-[#102336]">
              <Usb className="w-4 h-4 text-[#0086e6]" />
              <span>Tulis Langsung ke Flashdisk USB</span>
            </div>
            <div className="mt-1 text-[12px] text-[#526a82]">
              Format USB removable ke FAT32, suntikkan ReviveDisk, dan pasang
              bootloader UEFI + BIOS otomatis.
            </div>
          </button>

          <button
            type="button"
            onClick={() => setMode("folder")}
            className={`p-4 rounded-xl border text-left transition-colors cursor-pointer ${
              mode === "folder"
                ? "border-[#0086e6] bg-[#eef7ff]"
                : "border-[#dce7f3] bg-[#fafdff] hover:bg-[#f2f8fe]"
            }`}
          >
            <div className="flex items-center gap-2 font-semibold text-[13.5px] text-[#102336]">
              <FolderOpen className="w-4 h-4 text-[#0ea882]" />
              <span>Export Folder Staging WinPE (Non-Destruktif)</span>
            </div>
            <div className="mt-1 text-[12px] text-[#526a82]">
              Hasilkan <code className="font-mono-tech">sources\boot.wim</code>{" "}
              siap pakai tanpa memformat USB apa pun.
            </div>
          </button>
        </div>

        {/* Custom Winre.wim override */}
        <div className="flex flex-wrap items-center gap-2 pt-1">
          <input
            type="text"
            value={customWinre}
            onChange={(e) => setCustomWinre(e.target.value)}
            placeholder="Opsional: path Winre.wim / boot.wim kustom (kosongkan untuk pakai bawaan Windows)"
            className="flex-1 min-w-[260px] px-3 py-2 rounded-xl border border-[#cfe0f0] text-[12.5px] font-mono-tech focus:outline-none focus:border-[#0086e6]"
          />
          <button
            type="button"
            onClick={handlePickCustomWim}
            className="px-3.5 py-2 rounded-xl border border-[#cfe0f0] bg-[#f6fbff] hover:bg-[#e8f4fe] text-[#0070d2] text-[12.5px] font-medium cursor-pointer"
          >
            Pilih .wim
          </button>
        </div>

        {/* USB Target List */}
        {mode === "usb" && (
          <div className="space-y-3 pt-2 border-t border-[#e8f0f8]">
            <div className="flex items-center justify-between">
              <div className="text-[13px] font-semibold text-[#102336]">
                Pilih Flashdisk USB Removable (Drive Internal Diblokir Keras)
              </div>
              <span className="inline-flex items-center gap-1 text-[11.5px] text-[#0a7a5e] font-medium">
                <ShieldCheck className="w-3.5 h-3.5" />
                Anti-Format Disk Sistem Aktif
              </span>
            </div>

            {!env || env.usb_disks.length === 0 ? (
              <div className="rounded-xl border border-dashed border-[#c7d9ec] bg-[#fafdff] p-5 text-[12.5px] text-[#526a82]">
                Belum ada flashdisk USB yang terdeteksi. Colokkan flashdisk USB
                minimal 2 GB lalu klik <b>Muat Ulang USB</b> — atau gunakan mode{" "}
                <b>Export Folder Staging WinPE</b>.
              </div>
            ) : (
              <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
                {env.usb_disks.map((d) => {
                  const selected = selectedDisk === d.disk_number;
                  return (
                    <button
                      key={d.disk_number}
                      type="button"
                      onClick={() => {
                        setSelectedDisk(d.disk_number);
                        setConfirmErase(false);
                      }}
                      className={`p-3.5 rounded-xl border text-left flex items-center gap-3 cursor-pointer transition-colors ${
                        selected
                          ? "border-[#0086e6] bg-[#eef7ff]"
                          : "border-[#dce7f3] bg-white hover:bg-[#f6fbff]"
                      }`}
                    >
                      <HardDrive className="w-7 h-7 text-[#0086e6] shrink-0" />
                      <div className="min-w-0 flex-1">
                        <div className="font-semibold text-[13px] text-[#102336] truncate">
                          Disk #{d.disk_number} — {d.friendly_name}
                        </div>
                        <div className="text-[11.5px] text-[#526a82] tabular-nums">
                          {formatBytes(d.size_bytes)} · Bus: {d.bus_type}
                          {d.drive_letters.length > 0
                            ? ` · Huruf: ${d.drive_letters.join(", ")}`
                            : ""}
                        </div>
                      </div>
                    </button>
                  );
                })}
              </div>
            )}

            {selectedDisk !== null && (
              <label className="flex items-start gap-2.5 p-3.5 rounded-xl bg-[#fff5f6] border border-[#f5c2c7] text-[12.5px] text-[#9b1c2c] cursor-pointer">
                <input
                  type="checkbox"
                  checked={confirmErase}
                  onChange={(e) => setConfirmErase(e.target.checked)}
                  className="mt-0.5 accent-[#d63649]"
                />
                <span>
                  <b>Konfirmasi Wajib:</b> Saya paham seluruh isi di{" "}
                  <b>USB Disk #{selectedDisk}</b> akan dihapus dan diformat ke
                  FAT32 untuk membuat media bootable ReviveDisk WinPE.
                </span>
              </label>
            )}
          </div>
        )}

        {/* Action Button */}
        <div className="pt-2 flex flex-wrap items-center justify-between gap-3">
          <div className="text-[12px] text-[#6d849c] flex items-center gap-1.5">
            <Sparkles className="w-3.5 h-3.5 text-[#0086e6]" />
            <span>
              Saat PC gagal boot dari USB ini, ReviveDisk otomatis terbuka penuh
              di lingkungan WinPE.
            </span>
          </div>
          <button
            type="button"
            disabled={!canBuild}
            onClick={handleBuild}
            className="btn-brand-primary px-5 py-2.5 rounded-xl text-white font-semibold text-[13px] flex items-center gap-2 cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed"
          >
            <Usb className="w-4 h-4" />
            <span>
              {building
                ? "Sedang Membangun WinPE..."
                : mode === "usb"
                  ? "Buat Bootable USB Sekarang"
                  : "Export Folder WinPE Sekarang"}
            </span>
          </button>
        </div>
      </div>

      {/* Live Progress */}
      {building && progress && (
        <div className="rounded-2xl border border-[#b8dcfa] bg-[#f4faff] p-4 space-y-2">
          <div className="flex items-center justify-between text-[12.5px] font-semibold text-[#102336]">
            <span>
              Langkah {progress.step}/{progress.total_steps}: {progress.message}
            </span>
            <span className="tabular-nums text-[#0070d2]">
              {Math.round(progress.percent)}%
            </span>
          </div>
          <div className="h-2 w-full bg-[#dceaf7] rounded-full overflow-hidden">
            <div
              className="h-full bg-gradient-to-r from-[#0096ee] to-[#0ea882] transition-[width] duration-200"
              style={{ width: `${Math.min(100, progress.percent)}%` }}
            />
          </div>
        </div>
      )}

      {/* Error */}
      {error && (
        <div className="rounded-2xl border border-[#f5c2c7] bg-[#fff5f6] p-4 flex items-start gap-2.5 text-[12.5px] text-[#9b1c2c]">
          <AlertTriangle className="w-5 h-5 shrink-0 mt-0.5" />
          <div className="break-words">{error}</div>
        </div>
      )}

      {/* Success Report */}
      {report && (
        <div className="rounded-2xl border border-[#bde6d6] bg-[#eefaf5] p-5 space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="flex items-center gap-2 text-[14px] font-semibold text-[#0a6b52]">
              <CheckCircle2 className="w-5 h-5 text-[#0ea882]" />
              <span>{report.summary}</span>
            </div>
            <button
              type="button"
              onClick={() => onOpenFolder(report.output_location)}
              className="px-3.5 py-2 rounded-xl bg-[#0086e6] hover:bg-[#006ec4] text-white text-[12px] font-semibold flex items-center gap-1.5 cursor-pointer"
            >
              <FolderOpen className="w-4 h-4" />
              <span>Buka Lokasi</span>
            </button>
          </div>
          <ul className="text-[12px] text-[#1a5d4a] list-disc pl-5 space-y-1">
            {report.steps_log.map((line, i) => (
              <li key={i}>{line}</li>
            ))}
          </ul>
        </div>
      )}
    </div>
  );
}
