import type { FileCategory, MediaType, RecoveryChance } from "../types";
import type { TranslationKey } from "../i18n";

type TranslateFn = (
  key: TranslationKey,
  vars?: Record<string, string | number>
) => string;

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let val = bytes;
  let idx = 0;
  while (val >= 1024 && idx < units.length - 1) {
    val /= 1024;
    idx++;
  }
  return idx === 0
    ? `${Math.round(val)} B`
    : `${val.toFixed(val >= 100 ? 0 : 1)} ${units[idx]}`;
}

export function formatUnixTime(
  unix: number | null,
  locale = "en-US"
): string {
  if (!unix || unix <= 0) return "—";
  const d = new Date(unix * 1000);
  if (Number.isNaN(d.getTime())) return "—";
  return d.toLocaleString(locale, {
    year: "numeric",
    month: "short",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
  });
}

export function formatUnixDateLong(
  unix: number | null,
  locale = "en-US",
  fallback = "Not available"
): string {
  if (!unix || unix <= 0) return fallback;
  const d = new Date(unix * 1000);
  if (Number.isNaN(d.getTime())) return fallback;
  return d.toLocaleDateString(locale, {
    day: "numeric",
    month: "long",
    year: "numeric",
  });
}

export function formatRelativeAge(
  unix: number | null,
  t: TranslateFn
): string {
  if (!unix || unix <= 0) return "";
  const nowSec = Math.floor(Date.now() / 1000);
  const diffDays = Math.max(0, Math.floor((nowSec - unix) / 86400));
  if (diffDays === 0) return t("time.today");
  if (diffDays === 1) return t("time.yesterday");
  if (diffDays < 30) return t("time.daysAgo", { count: diffDays });
  const months = Math.floor(diffDays / 30);
  if (months < 12) return t("time.monthsAgo", { count: months });
  const years = Math.floor(diffDays / 365);
  const remMonths = Math.floor((diffDays % 365) / 30);
  return remMonths > 0
    ? t("time.yearsMonthsAgo", { years, months: remMonths })
    : t("time.yearsAgo", { count: years });
}

export function mediaLabel(m: MediaType, t: TranslateFn): string {
  switch (m) {
    case "ssd":
      return t("media.ssd");
    case "hdd":
      return t("media.hdd");
    case "removable":
      return t("media.removable");
    case "disk_image":
      return t("media.diskImage");
    default:
      return t("media.local");
  }
}

export function categoryLabel(
  c: FileCategory | "all" | "personal",
  t: TranslateFn
): string {
  switch (c) {
    case "all":
      return t("cat.all");
    case "personal":
      return t("cat.personal");
    case "pictures":
      return t("cat.pictures");
    case "documents":
      return t("cat.documents");
    case "videos":
      return t("cat.videos");
    case "audio":
      return t("cat.audio");
    case "archives":
      return t("cat.archives");
    case "other":
      return t("cat.other");
  }
}

export function chanceLabel(c: RecoveryChance, t: TranslateFn): string {
  switch (c) {
    case "high":
      return t("chance.high");
    case "medium":
      return t("chance.medium");
    case "low":
      return t("chance.low");
    default:
      return t("chance.unknown");
  }
}

export function integrityLabel(
  s: "verified" | "zeroed" | "corrupted" | "unchecked",
  t: TranslateFn
): string {
  switch (s) {
    case "verified":
      return t("integrity.verified");
    case "zeroed":
      return t("integrity.zeroed");
    case "corrupted":
      return t("integrity.corrupted");
    default:
      return t("integrity.unchecked");
  }
}
