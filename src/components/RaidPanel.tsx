import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import {
  AlertTriangle,
  ArrowDown,
  ArrowUp,
  CheckCircle2,
  HardDrive,
  Layers,
  Plus,
  ScanSearch,
  Server,
  Trash2,
} from "lucide-react";
import { useI18n } from "../i18n";
import type {
  Raid5ParityLayout,
  RaidConfig,
  RaidLevel,
  RaidMemberSpec,
  RaidProbeResult,
  ScanMode,
  VolumeInfo,
} from "../types";
import { formatBytes } from "../utils/format";

interface RaidPanelProps {
  volumes: VolumeInfo[];
  onScanRaid: (config: RaidConfig, mode: ScanMode) => void;
}

const STRIPE_SIZES = [
  { label: "4 KB", bytes: 4 * 1024 },
  { label: "8 KB", bytes: 8 * 1024 },
  { label: "16 KB", bytes: 16 * 1024 },
  { label: "32 KB", bytes: 32 * 1024 },
  { label: "64 KB", bytes: 64 * 1024 },
  { label: "128 KB", bytes: 128 * 1024 },
  { label: "256 KB", bytes: 256 * 1024 },
  { label: "512 KB", bytes: 512 * 1024 },
  { label: "1 MB", bytes: 1024 * 1024 },
];

export function RaidPanel({ volumes, onScanRaid }: RaidPanelProps) {
  const { t } = useI18n();
  const [level, setLevel] = useState<RaidLevel>("raid5");
  const [stripeSize, setStripeSize] = useState<number>(64 * 1024);
  const [parityLayout, setParityLayout] =
    useState<Raid5ParityLayout>("left_synchronous");
  const [members, setMembers] = useState<RaidMemberSpec[]>([]);
  const [scanMode, setScanMode] = useState<ScanMode>("combined");
  const [probing, setProbing] = useState(false);
  const [probeResult, setProbeResult] = useState<RaidProbeResult | null>(null);
  const [error, setError] = useState<string | null>(null);

  function buildConfig(): RaidConfig {
    return {
      name: `Virtual ${level.toUpperCase()} (${members.length} disks)`,
      level,
      stripe_size: stripeSize,
      parity_layout: parityLayout,
      members,
    };
  }

  async function handleAddImageMember() {
    const picked = await open({
      multiple: true,
      title: t("dialog.pickDiskImage"),
      filters: [
        { name: "Disk Images", extensions: ["img", "vhd", "raw", "dd", "bin"] },
      ],
    });
    if (!picked) return;
    const paths = Array.isArray(picked) ? picked : [picked];
    setMembers((prev) => [
      ...prev,
      ...paths.map((p) => ({ device_path: p, start_offset: 0 })),
    ]);
    setProbeResult(null);
    setError(null);
  }

  function handleAddDrive(vol: VolumeInfo) {
    setMembers((prev) => [
      ...prev,
      { device_path: vol.device_path, start_offset: 0 },
    ]);
    setProbeResult(null);
    setError(null);
  }

  function handleAddMissingSlot() {
    setMembers((prev) => [...prev, { device_path: null, start_offset: 0 }]);
    setProbeResult(null);
    setError(null);
  }

  function moveMember(idx: number, dir: -1 | 1) {
    const target = idx + dir;
    if (target < 0 || target >= members.length) return;
    setMembers((prev) => {
      const next = [...prev];
      [next[idx], next[target]] = [next[target], next[idx]];
      return next;
    });
    setProbeResult(null);
  }

  function removeMember(idx: number) {
    setMembers((prev) => prev.filter((_, i) => i !== idx));
    setProbeResult(null);
  }

  function updateOffset(idx: number, val: string) {
    const num = Math.max(0, Number.parseInt(val, 10) || 0);
    setMembers((prev) =>
      prev.map((m, i) => (i === idx ? { ...m, start_offset: num } : m))
    );
    setProbeResult(null);
  }

  async function handleProbe() {
    setProbing(true);
    setError(null);
    setProbeResult(null);
    try {
      const res = await invoke<RaidProbeResult>("probe_raid", {
        config: buildConfig(),
      });
      setProbeResult(res);
    } catch (err) {
      setError(String(err));
    } finally {
      setProbing(false);
    }
  }

  const minMembers =
    level === "raid6" || level === "raid10" ? 4 : level === "raid5" ? 3 : 2;
  const canRun =
    members.length >= minMembers &&
    (level !== "raid10" || members.length % 2 === 0);

  return (
    <div className="space-y-6">
      <div>
        <h1 className="text-[21px] font-semibold text-[#102336] tracking-[-0.015em]">
          {t("raid.title")}
        </h1>
        <p className="mt-1 text-[13px] text-[#526a82] max-w-3xl">
          {t("raid.subtitle")}
        </p>
      </div>

      {/* RAID Parameters Card */}
      <div className="rounded-2xl border border-[#dce7f3] bg-[#fafdff] p-5 grid grid-cols-1 md:grid-cols-3 gap-4">
        <div className="space-y-1.5">
          <label className="text-[12px] font-semibold text-[#395169]">
            {t("raid.level")}
          </label>
          <div className="grid grid-cols-3 gap-1.5">
            {(
              [
                ["raid0", "RAID 0"],
                ["raid1", "RAID 1"],
                ["raid5", "RAID 5"],
                ["raid6", "RAID 6"],
                ["raid10", "RAID 10"],
                ["jbod", "JBOD"],
              ] as Array<[RaidLevel, string]>
            ).map(([id, label]) => (
              <button
                key={id}
                type="button"
                onClick={() => {
                  setLevel(id);
                  setProbeResult(null);
                }}
                className={`py-1.5 px-2.5 rounded-xl border text-[12.5px] font-medium cursor-pointer transition-colors ${
                  level === id
                    ? "bg-[#e6f3fe] border-[#0086e6] text-[#0070d2] font-semibold"
                    : "bg-white border-[#dce7f3] text-[#395169] hover:bg-[#f2f8fe]"
                }`}
              >
                {label}
              </button>
            ))}
          </div>
        </div>

        <div className="space-y-1.5">
          <label className="text-[12px] font-semibold text-[#395169]">
            {t("raid.stripeSize")}
          </label>
          <select
            value={stripeSize}
            disabled={level === "raid1" || level === "jbod"}
            onChange={(e) => {
              setStripeSize(Number(e.target.value));
              setProbeResult(null);
            }}
            className="w-full px-3 py-2 rounded-xl border border-[#cfe0f0] bg-white text-[13px] text-[#102336] disabled:opacity-50"
          >
            {STRIPE_SIZES.map((s) => (
              <option key={s.bytes} value={s.bytes}>
                {s.label}
              </option>
            ))}
          </select>
        </div>

        <div className="space-y-1.5">
          <label className="text-[12px] font-semibold text-[#395169]">
            {t("raid.parityLayout")}
          </label>
          <select
            value={parityLayout}
            disabled={level !== "raid5" && level !== "raid6"}
            onChange={(e) => {
              setParityLayout(e.target.value as Raid5ParityLayout);
              setProbeResult(null);
            }}
            className="w-full px-3 py-2 rounded-xl border border-[#cfe0f0] bg-white text-[13px] text-[#102336] disabled:opacity-50"
          >
            <option value="left_synchronous">
              Left Synchronous (Linux / Synology / QNAP)
            </option>
            <option value="left_asynchronous">Left Asynchronous</option>
            <option value="right_synchronous">Right Synchronous</option>
            <option value="right_asynchronous">Right Asynchronous</option>
          </select>
        </div>
      </div>

      {/* Member Disks Section */}
      <div className="space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="text-[13px] font-semibold text-[#102336]">
            {t("raid.membersTitle", { count: members.length })}
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              onClick={handleAddImageMember}
              className="px-3 py-1.5 rounded-xl border border-[#0086e6] bg-[#eaf5ff] hover:bg-[#daeeff] text-[#0070d2] text-[12px] font-semibold flex items-center gap-1.5 cursor-pointer"
            >
              <Plus className="w-3.5 h-3.5" />
              <span>{t("raid.addImageBtn")}</span>
            </button>
            {(level === "raid5" ||
              level === "raid6" ||
              level === "raid10" ||
              level === "raid1") && (
              <button
                type="button"
                onClick={handleAddMissingSlot}
                className="px-3 py-1.5 rounded-xl border border-[#f5c88c] bg-[#fff7ec] hover:bg-[#ffedd4] text-[#b85a00] text-[12px] font-semibold flex items-center gap-1.5 cursor-pointer"
              >
                <AlertTriangle className="w-3.5 h-3.5" />
                <span>{t("raid.addMissingBtn")}</span>
              </button>
            )}
          </div>
        </div>

        {/* Quick-add available system drives/images */}
        {volumes.length > 0 && (
          <div className="flex flex-wrap gap-1.5">
            {volumes.map((v) => (
              <button
                key={v.id}
                type="button"
                onClick={() => handleAddDrive(v)}
                className="px-2.5 py-1 rounded-lg border border-[#d6e4f2] bg-white hover:bg-[#eef6fd] text-[#395169] text-[11.5px] flex items-center gap-1.5 cursor-pointer"
              >
                <HardDrive className="w-3 h-3 text-[#0086e6]" />
                <span>
                  + {v.display_name} ({formatBytes(v.total_bytes)})
                </span>
              </button>
            ))}
          </div>
        )}

        {/* Ordered member slots */}
        {members.length > 0 && (
          <div className="space-y-2">
            {members.map((m, idx) => (
              <div
                key={idx}
                className={`rounded-xl border px-4 py-2.5 flex flex-wrap items-center justify-between gap-3 ${
                  m.device_path === null
                    ? "bg-[#fff8ee] border-[#f4cf9c]"
                    : "bg-white border-[#dce7f3]"
                }`}
              >
                <div className="flex items-center gap-3 min-w-0 flex-1">
                  <span className="w-7 h-7 rounded-lg bg-[#eaf4fe] text-[#0070d2] text-[12px] font-bold flex items-center justify-center shrink-0 tabular-nums">
                    #{idx}
                  </span>
                  <div className="min-w-0">
                    <div className="text-[13px] font-medium text-[#102336] truncate font-mono-tech">
                      {m.device_path ?? t("raid.missingSlot")}
                    </div>
                  </div>
                </div>

                <div className="flex items-center gap-2 shrink-0">
                  <label className="flex items-center gap-1.5 text-[11.5px] text-[#526a82]">
                    <span>{t("raid.offsetBytes")}:</span>
                    <input
                      type="number"
                      min={0}
                      step={512}
                      value={m.start_offset}
                      onChange={(e) => updateOffset(idx, e.target.value)}
                      className="w-24 px-2 py-1 rounded-lg border border-[#cfe0f0] text-[12px] font-mono-tech text-[#102336]"
                    />
                  </label>
                  <button
                    type="button"
                    disabled={idx === 0}
                    onClick={() => moveMember(idx, -1)}
                    className="p-1.5 rounded-lg hover:bg-[#eef5fd] text-[#526a82] disabled:opacity-35 cursor-pointer"
                  >
                    <ArrowUp className="w-3.5 h-3.5" />
                  </button>
                  <button
                    type="button"
                    disabled={idx === members.length - 1}
                    onClick={() => moveMember(idx, 1)}
                    className="p-1.5 rounded-lg hover:bg-[#eef5fd] text-[#526a82] disabled:opacity-35 cursor-pointer"
                  >
                    <ArrowDown className="w-3.5 h-3.5" />
                  </button>
                  <button
                    type="button"
                    onClick={() => removeMember(idx)}
                    className="p-1.5 rounded-lg hover:bg-[#fef0f1] text-[#c22b3d] cursor-pointer"
                  >
                    <Trash2 className="w-3.5 h-3.5" />
                  </button>
                </div>
              </div>
            ))}
          </div>
        )}
      </div>

      {/* Action Bar */}
      <div className="rounded-2xl bg-[#f6faff] border border-[#dce7f3] p-4 flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-2">
          <button
            type="button"
            disabled={!canRun || probing}
            onClick={handleProbe}
            className="px-4 py-2 rounded-xl border border-[#c4d8ec] bg-white hover:bg-[#edf6ff] text-[#0070d2] text-[13px] font-semibold flex items-center gap-1.5 cursor-pointer disabled:opacity-50"
          >
            <Server className="w-4 h-4" />
            <span>{probing ? t("raid.probing") : t("raid.probeBtn")}</span>
          </button>

          <select
            value={scanMode}
            onChange={(e) => setScanMode(e.target.value as ScanMode)}
            className="px-3 py-2 rounded-xl border border-[#cfe0f0] bg-white text-[12.5px] text-[#102336]"
          >
            <option value="combined">{t("scanMode.combined")}</option>
            <option value="quick">{t("scanMode.quick")}</option>
            <option value="deep">{t("scanMode.deep")}</option>
          </select>
        </div>

        <button
          type="button"
          disabled={!canRun}
          onClick={() => onScanRaid(buildConfig(), scanMode)}
          className="btn-brand-primary px-5 py-2.5 rounded-xl text-white text-[13px] font-semibold flex items-center gap-2 cursor-pointer disabled:cursor-not-allowed"
        >
          {scanMode === "deep" ? (
            <ScanSearch className="w-4 h-4" />
          ) : (
            <Layers className="w-4 h-4" />
          )}
          <span>{t("raid.scanBtn")}</span>
        </button>
      </div>

      {error && (
        <div className="rounded-xl bg-[#fef0f1] border border-[#f5c0c6] px-4 py-3 text-[13px] text-[#9e1c2b]">
          {error}
        </div>
      )}

      {probeResult && (
        <div
          className={`rounded-2xl border p-4 flex items-start gap-3 ${
            probeResult.valid
              ? "bg-[#eefaf5] border-[#b7e7d8] text-[#0a6b52]"
              : "bg-[#fff8ee] border-[#f6d3a5] text-[#7c4304]"
          }`}
        >
          {probeResult.valid ? (
            <CheckCircle2 className="w-5 h-5 text-[#0ea882] shrink-0 mt-0.5" />
          ) : (
            <AlertTriangle className="w-5 h-5 text-[#f5820d] shrink-0 mt-0.5" />
          )}
          <div className="space-y-1 text-[13px]">
            <div className="flex flex-wrap items-center gap-2 font-semibold">
              <span>{probeResult.detected_fs}</span>
              <span className="text-[12px] font-normal tabular-nums">
                ·{" "}
                {t("raid.virtualSize", {
                  size: formatBytes(probeResult.virtual_size),
                })}
              </span>
              {probeResult.degraded && (
                <span className="px-2 py-0.5 rounded-full bg-[#fff1dc] text-[#b85a00] text-[11px]">
                  {t("raid.degradedBadge")}
                </span>
              )}
            </div>
            <p className="text-[12.5px] opacity-90">{probeResult.notes}</p>
          </div>
        </div>
      )}
    </div>
  );
}
