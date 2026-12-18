import { useState } from "react";
import {
  Activity,
  AlertTriangle,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Clock,
  Copy,
  Cpu,
  HardDrive,
  RefreshCw,
  ShieldAlert,
  Thermometer,
} from "lucide-react";
import { formatTemperature, useI18n } from "../i18n";
import { useSettings } from "../settings";
import type { DiskSmartReport } from "../types";
import { formatBytes, mediaLabel } from "../utils/format";

interface SmartHealthPanelProps {
  reports: DiskSmartReport[];
  loading: boolean;
  isAdmin: boolean;
  onRefresh: () => void;
  onRelaunchAdmin: () => void;
  onJumpToBackup: (driveLetters: string[]) => void;
}

export function SmartHealthPanel({
  reports,
  loading,
  isAdmin,
  onRefresh,
  onRelaunchAdmin,
  onJumpToBackup,
}: SmartHealthPanelProps) {
  const { settings } = useSettings();
  const { t, locale } = useI18n();
  const [expandedDisk, setExpandedDisk] = useState<number | null>(null);

  function healthStyle(level: DiskSmartReport["health_level"]) {
    switch (level) {
      case "healthy":
        return {
          badge: "bg-[#e8f8f3] text-[#0a7a5e] border-[#b7e7d8]",
          bar: "from-[#0ea882] to-[#0096ee]",
          ring: "text-[#0ea882]",
          label: t("smart.status.healthy"),
        };
      case "caution":
        return {
          badge: "bg-[#fff6eb] text-[#b85a00] border-[#f8d4a6]",
          bar: "from-[#f5820d] to-[#f8b042]",
          ring: "text-[#f5820d]",
          label: t("smart.status.caution"),
        };
      case "critical":
        return {
          badge: "bg-[#fef0f1] text-[#a31d2d] border-[#f5c0c6]",
          bar: "from-[#d63649] to-[#f5820d]",
          ring: "text-[#d63649]",
          label: t("smart.status.critical"),
        };
      default:
        return {
          badge: "bg-[#eef4fa] text-[#526a82] border-[#d3e1ef]",
          bar: "from-[#7d94ab] to-[#9fb3c7]",
          ring: "text-[#6d849c]",
          label: t("smart.status.unknown"),
        };
    }
  }

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-4">
        <div>
          <div className="flex items-center gap-2.5">
            <h1 className="text-[21px] font-semibold text-[#102336] tracking-[-0.015em]">
              {t("smart.title")}
            </h1>
            <button
              type="button"
              disabled={loading}
              onClick={onRefresh}
              title={t("smart.refreshTitle")}
              className="p-1.5 rounded-lg text-[#6d849c] hover:text-[#0086e6] hover:bg-[#eaf5ff] transition-colors cursor-pointer disabled:opacity-50"
            >
              <RefreshCw
                className={`w-4 h-4 ${loading ? "animate-spin text-[#0086e6]" : ""}`}
              />
            </button>
          </div>
          <p className="mt-1 text-[13px] text-[#526a82]">
            {t("smart.subtitle")}
          </p>
        </div>
      </div>

      {!isAdmin && (
        <div className="rounded-xl bg-[#fff7ec] border border-[#f8d4a6] px-4 py-3 flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-2.5 text-[12.5px] text-[#7c4304]">
            <ShieldAlert className="w-4 h-4 text-[#f5820d] shrink-0" />
            <span>{t("smart.adminBanner")}</span>
          </div>
          <button
            type="button"
            onClick={onRelaunchAdmin}
            className="px-3.5 py-1.5 rounded-lg bg-[#f5820d] hover:bg-[#da6f04] text-white text-[12px] font-semibold cursor-pointer"
          >
            {t("app.runAsAdmin")}
          </button>
        </div>
      )}

      {loading && reports.length === 0 ? (
        <div className="rounded-2xl border border-[#dce7f3] bg-[#fafdff] p-10 text-center text-[13px] text-[#526a82]">
          {t("smart.loading")}
        </div>
      ) : reports.length === 0 ? (
        <div className="rounded-2xl border border-dashed border-[#c8dcf0] p-8 text-center text-[13px] text-[#526a82]">
          {t("smart.empty")}
        </div>
      ) : (
        <div className="space-y-4">
          {reports.map((disk) => {
            const st = healthStyle(disk.health_level);
            const isOpen = expandedDisk === disk.physical_disk_index;
            const totalBadSectors =
              (disk.reallocated_sectors ?? 0) +
              (disk.pending_sectors ?? 0) +
              (disk.uncorrectable_errors ?? 0) +
              (disk.media_errors ?? 0);

            return (
              <div
                key={disk.physical_disk_index}
                className="rounded-2xl border border-[#dce7f3] bg-white shadow-[0_2px_8px_rgba(16,35,54,0.04)] overflow-hidden"
              >
                <div className="p-5 space-y-4">
                  {/* Top Row: Model + Score + Badge */}
                  <div className="flex flex-wrap items-start justify-between gap-4">
                    <div className="flex items-start gap-3.5 min-w-0">
                      <div className="w-11 h-11 rounded-xl bg-[#eaf4fe] border border-[#cde3f8] flex items-center justify-center shrink-0">
                        <HardDrive className="w-5 h-5 text-[#0086e6]" />
                      </div>
                      <div className="min-w-0">
                        <div className="flex flex-wrap items-center gap-2">
                          <h2 className="font-semibold text-[15px] text-[#102336] truncate">
                            {disk.model}
                          </h2>
                          {disk.drive_letters.map((l) => (
                            <span
                              key={l}
                              className="px-2 py-0.5 rounded-md bg-[#eef4fa] text-[#102336] text-[11.5px] font-semibold font-mono-tech"
                            >
                              {l}
                            </span>
                          ))}
                          <span className="px-2 py-0.5 rounded-md bg-[#f1f6fc] text-[#526a82] text-[11px] font-medium">
                            {disk.bus_type} · {mediaLabel(disk.media_type, t)}
                          </span>
                        </div>
                        <div className="mt-1 flex flex-wrap items-center gap-3 text-[12px] text-[#6d849c] tabular-nums">
                          <span>Disk #{disk.physical_disk_index}</span>
                          {disk.total_bytes > 0 && (
                            <span>
                              {t("smart.capacity", {
                                size: formatBytes(disk.total_bytes),
                              })}
                            </span>
                          )}
                          {disk.firmware_revision && (
                            <span>FW: {disk.firmware_revision}</span>
                          )}
                          {disk.serial_number && (
                            <span className="font-mono-tech text-[11px]">
                              S/N: {disk.serial_number}
                            </span>
                          )}
                          <span>
                            {t("smart.source", { src: disk.protocol_source })}
                          </span>
                        </div>
                      </div>
                    </div>

                    <div className="flex items-center gap-3 shrink-0">
                      <div className="text-right tabular-nums">
                        <div className={`text-[20px] font-bold leading-none ${st.ring}`}>
                          {disk.health_level === "unknown"
                            ? "—"
                            : `${disk.health_score}%`}
                        </div>
                        <div className="text-[11px] text-[#6d849c] mt-0.5">
                          {t("smart.healthScore")}
                        </div>
                      </div>
                      <span
                        className={`inline-flex items-center gap-1.5 px-3 py-1 rounded-full border text-[12px] font-semibold ${st.badge}`}
                      >
                        {disk.health_level === "healthy" ? (
                          <CheckCircle2 className="w-3.5 h-3.5" />
                        ) : disk.health_level === "unknown" ? (
                          <Activity className="w-3.5 h-3.5" />
                        ) : (
                          <AlertTriangle className="w-3.5 h-3.5" />
                        )}
                        <span>{st.label}</span>
                      </span>
                    </div>
                  </div>

                  {/* Health bar */}
                  {disk.health_level !== "unknown" && (
                    <div className="h-1.5 w-full bg-[#e8f0f8] rounded-full overflow-hidden">
                      <div
                        className={`h-full rounded-full bg-gradient-to-r ${st.bar}`}
                        style={{ width: `${Math.max(4, disk.health_score)}%` }}
                      />
                    </div>
                  )}

                  {/* Key Telemetry Cards */}
                  <div className="grid grid-cols-2 sm:grid-cols-4 gap-3 tabular-nums">
                    <div className="rounded-xl bg-[#f7fbff] border border-[#e3edf7] px-3.5 py-2.5">
                      <div className="flex items-center gap-1.5 text-[11.5px] text-[#6d849c]">
                        <Thermometer className="w-3.5 h-3.5 text-[#0086e6]" />
                        <span>{t("smart.temp")}</span>
                      </div>
                      <div className="mt-1 text-[16px] font-semibold text-[#102336]">
                        {formatTemperature(
                          disk.temperature_celsius,
                          settings.temperatureUnit
                        ) ?? t("app.notAvailable")}
                      </div>
                    </div>

                    <div className="rounded-xl bg-[#f7fbff] border border-[#e3edf7] px-3.5 py-2.5">
                      <div className="flex items-center gap-1.5 text-[11.5px] text-[#6d849c]">
                        <Cpu className="w-3.5 h-3.5 text-[#0ea882]" />
                        <span>{t("smart.wear")}</span>
                      </div>
                      <div className="mt-1 text-[16px] font-semibold text-[#102336]">
                        {disk.wear_level_percent !== null
                          ? t("smart.wearUsed", { pct: disk.wear_level_percent })
                          : disk.available_spare_percent !== null
                            ? t("smart.spare", {
                                pct: disk.available_spare_percent,
                              })
                            : "—"}
                      </div>
                    </div>

                    <div className="rounded-xl bg-[#f7fbff] border border-[#e3edf7] px-3.5 py-2.5">
                      <div className="flex items-center gap-1.5 text-[11.5px] text-[#6d849c]">
                        <Clock className="w-3.5 h-3.5 text-[#0086e6]" />
                        <span>{t("smart.powerOnHours")}</span>
                      </div>
                      <div className="mt-1 text-[16px] font-semibold text-[#102336]">
                        {disk.power_on_hours !== null
                          ? `${disk.power_on_hours.toLocaleString(locale)} ${t("app.hoursShort")}`
                          : "—"}
                      </div>
                    </div>

                    <div className="rounded-xl bg-[#f7fbff] border border-[#e3edf7] px-3.5 py-2.5">
                      <div className="flex items-center gap-1.5 text-[11.5px] text-[#6d849c]">
                        <AlertTriangle
                          className={`w-3.5 h-3.5 ${
                            totalBadSectors > 0 ? "text-[#d63649]" : "text-[#0ea882]"
                          }`}
                        />
                        <span>{t("smart.badSectors")}</span>
                      </div>
                      <div
                        className={`mt-1 text-[16px] font-semibold ${
                          totalBadSectors > 0 ? "text-[#c02638]" : "text-[#102336]"
                        }`}
                      >
                        {disk.reallocated_sectors !== null ||
                        disk.pending_sectors !== null ||
                        disk.media_errors !== null
                          ? totalBadSectors.toLocaleString(locale)
                          : "—"}
                      </div>
                    </div>
                  </div>

                  {/* Warnings & Emergency Backup CTA */}
                  {disk.warnings.length > 0 && (
                    <div
                      className={`rounded-xl border px-4 py-3 flex flex-wrap items-center justify-between gap-3 ${
                        disk.recommend_backup
                          ? "bg-[#fef0f1] border-[#f5c0c6] text-[#8e1b29]"
                          : "bg-[#fff7ec] border-[#f8d4a6] text-[#7c4304]"
                      }`}
                    >
                      <ul className="text-[12.5px] space-y-1 list-disc pl-4">
                        {disk.warnings.map((w, idx) => (
                          <li key={idx}>{w}</li>
                        ))}
                      </ul>
                      {disk.recommend_backup && (
                        <button
                          type="button"
                          onClick={() => onJumpToBackup(disk.drive_letters)}
                          className="shrink-0 px-3.5 py-2 rounded-xl bg-[#d63649] hover:bg-[#b82839] text-white text-[12px] font-semibold flex items-center gap-1.5 cursor-pointer"
                        >
                          <Copy className="w-3.5 h-3.5" />
                          <span>{t("smart.backupNow")}</span>
                        </button>
                      )}
                    </div>
                  )}

                  {/* Expandable Raw S.M.A.R.T. Attribute Table */}
                  {disk.attributes.length > 0 && (
                    <div>
                      <button
                        type="button"
                        onClick={() =>
                          setExpandedDisk(isOpen ? null : disk.physical_disk_index)
                        }
                        className="text-[12.5px] font-medium text-[#0070d2] hover:text-[#0058a8] inline-flex items-center gap-1 cursor-pointer"
                      >
                        {isOpen ? (
                          <ChevronUp className="w-4 h-4" />
                        ) : (
                          <ChevronDown className="w-4 h-4" />
                        )}
                        <span>
                          {isOpen
                            ? t("smart.hideAttrs", {
                                count: disk.attributes.length,
                              })
                            : t("smart.showAttrs", {
                                count: disk.attributes.length,
                              })}
                        </span>
                      </button>

                      {isOpen && (
                        <div className="mt-3 rounded-xl border border-[#e0eaf4] overflow-hidden">
                          <table className="w-full text-[12px] text-left">
                            <thead className="bg-[#f4f8fd] text-[#526a82] border-b border-[#e0eaf4]">
                              <tr>
                                <th className="py-2 px-3 font-medium">
                                  {t("smart.colId")}
                                </th>
                                <th className="py-2 px-3 font-medium">
                                  {t("smart.colAttr")}
                                </th>
                                <th className="py-2 px-3 font-medium text-right">
                                  {t("smart.colCurrent")}
                                </th>
                                <th className="py-2 px-3 font-medium text-right">
                                  {t("smart.colWorst")}
                                </th>
                                <th className="py-2 px-3 font-medium text-right">
                                  {t("smart.colValue")}
                                </th>
                                <th className="py-2 px-3 font-medium text-center">
                                  {t("smart.colStatus")}
                                </th>
                              </tr>
                            </thead>
                            <tbody className="divide-y divide-[#edf3f9] tabular-nums">
                              {disk.attributes.map((a, idx) => (
                                <tr
                                  key={`${a.id}-${idx}`}
                                  className="hover:bg-[#fafdff]"
                                >
                                  <td className="py-1.5 px-3 font-mono-tech text-[#6d849c]">
                                    0x{a.id.toString(16).toUpperCase().padStart(2, "0")}
                                  </td>
                                  <td className="py-1.5 px-3 font-medium text-[#102336]">
                                    {a.name}
                                  </td>
                                  <td className="py-1.5 px-3 text-right text-[#526a82]">
                                    {a.current}
                                  </td>
                                  <td className="py-1.5 px-3 text-right text-[#526a82]">
                                    {a.worst}
                                  </td>
                                  <td className="py-1.5 px-3 text-right font-medium text-[#102336]">
                                    {a.display_value}
                                  </td>
                                  <td className="py-1.5 px-3 text-center">
                                    <span
                                      className={`inline-block px-2 py-0.5 rounded-full text-[11px] font-semibold ${
                                        a.status === "critical"
                                          ? "bg-[#fef0f1] text-[#b42333]"
                                          : a.status === "warning"
                                            ? "bg-[#fff6eb] text-[#b85a00]"
                                            : "bg-[#e8f8f3] text-[#0a7a5e]"
                                      }`}
                                    >
                                      {a.status === "critical"
                                        ? t("smart.attrCritical")
                                        : a.status === "warning"
                                          ? t("smart.attrWarning")
                                          : t("smart.attrNormal")}
                                    </span>
                                  </td>
                                </tr>
                              ))}
                            </tbody>
                          </table>
                        </div>
                      )}
                    </div>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
