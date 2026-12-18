import {
  Activity,
  Camera,
  Copy,
  Disc,
  FileCog,
  Film,
  FolderUp,
  HardDrive,
  Radar,
  Server,
  ShieldCheck,
  Usb,
  Vault,
} from "lucide-react";
import { useI18n } from "../i18n";

export type NavSection =
  | "drives"
  | "images"
  | "camera"
  | "video_repair"
  | "doc_repair"
  | "vault"
  | "raid"
  | "smart"
  | "lost_partitions"
  | "backup"
  | "winpe";

interface SidebarProps {
  activeSection: NavSection;
  driveCount: number;
  imageCount: number;
  smartWarningCount: number;
  scanning: boolean;
  onSelectSection: (section: NavSection) => void;
  onLoadSession: () => void;
}

export function Sidebar({
  activeSection,
  driveCount,
  imageCount,
  smartWarningCount,
  scanning,
  onSelectSection,
  onLoadSession,
}: SidebarProps) {
  const { t } = useI18n();
  const navBtn = (
    id: NavSection,
    label: string,
    Icon: typeof HardDrive,
    badge?: number,
    warnDot?: boolean
  ) => {
    const active = activeSection === id;
    return (
      <button
        key={id}
        type="button"
        disabled={scanning}
        onClick={() => onSelectSection(id)}
        className={`relative w-full flex items-center justify-between gap-2.5 px-3.5 py-2 rounded-xl text-[13px] transition-colors cursor-pointer disabled:opacity-50 ${
          active
            ? "bg-[#e2f1fe] text-[#0070d2] font-semibold"
            : "text-[#395169] hover:bg-[#e7f0fa] hover:text-[#102336] font-medium"
        }`}
      >
        {active && (
          <span className="absolute left-0 top-2 bottom-2 w-[3.5px] rounded-r-full bg-[#0086e6]" />
        )}
        <span className="flex items-center gap-2.5 min-w-0">
          <Icon
            className={`w-[16.5px] h-[16.5px] shrink-0 ${
              active ? "text-[#0086e6]" : "text-[#6c849d]"
            }`}
          />
          <span className="truncate">{label}</span>
        </span>
        {warnDot ? (
          <span
            title={t("nav.smartWarnTitle")}
            className="w-2.5 h-2.5 rounded-full bg-[#f5820d] shrink-0"
          />
        ) : badge !== undefined && badge > 0 ? (
          <span
            className={`text-[11px] px-1.5 py-0.5 rounded-full tabular-nums ${
              active
                ? "bg-[#cce6fc] text-[#0064bd]"
                : "bg-[#e3edf7] text-[#5c748c]"
            }`}
          >
            {badge}
          </span>
        ) : null}
      </button>
    );
  };

  return (
    <aside className="w-[232px] shrink-0 bg-[#f1f6fc] flex flex-col h-full px-3 pt-2 pb-3 select-none">
      <div className="flex-1 space-y-4 overflow-y-auto">
        <div className="space-y-0.5">
          <div className="px-3 pb-1 text-[11px] font-medium text-[#7d94ab]">
            {t("nav.group.recovery")}
          </div>
          {navBtn("drives", t("nav.drives"), HardDrive, driveCount)}
          {navBtn("images", t("nav.images"), Disc, imageCount)}
          {navBtn("camera", t("nav.camera"), Camera)}
        </div>

        <div className="space-y-0.5">
          <div className="px-3 pb-1 text-[11px] font-medium text-[#7d94ab]">
            {t("nav.group.repair")}
          </div>
          {navBtn("video_repair", t("nav.videoRepair"), Film)}
          {navBtn("doc_repair", t("nav.docRepair"), FileCog)}
        </div>

        <div className="space-y-0.5">
          <div className="px-3 pb-1 text-[11px] font-medium text-[#7d94ab]">
            {t("nav.group.advanced")}
          </div>
          {navBtn("vault", t("nav.vault"), Vault)}
          {navBtn("raid", t("nav.raid"), Server)}
          {navBtn(
            "smart",
            t("nav.smart"),
            Activity,
            undefined,
            smartWarningCount > 0
          )}
          {navBtn("lost_partitions", t("nav.lostPartitions"), Radar)}
          {navBtn("backup", t("nav.backup"), Copy)}
          {navBtn("winpe", "Bootable USB (WinPE)", Usb)}
        </div>
      </div>

      <div className="pt-3 border-t border-[#dde8f4] space-y-2.5">
        <button
          type="button"
          disabled={scanning}
          onClick={onLoadSession}
          className="w-full py-2 px-3 rounded-xl border border-[#c8dcf0] bg-white hover:bg-[#f6fbff] text-[#102336] font-medium text-[12.5px] flex items-center justify-center gap-2 cursor-pointer disabled:opacity-50 transition-colors shadow-[0_1px_2px_rgba(16,35,54,0.04)]"
        >
          <FolderUp className="w-4 h-4 text-[#0086e6]" />
          <span>{t("nav.loadSession")}</span>
        </button>

        <div className="px-2.5 py-2 rounded-xl bg-[#e8f8f3] border border-[#c2ebde] flex items-center gap-2 text-[11.5px] text-[#0a7a5e]">
          <ShieldCheck className="w-4 h-4 text-[#0ea882] shrink-0" />
          <span className="leading-snug">{t("nav.readOnlyBadge")}</span>
        </div>
      </div>
    </aside>
  );
}
