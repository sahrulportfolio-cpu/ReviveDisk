import type { IntegrityStatus, RecoveredEntry, RecoveryVerdict } from "../types";

const REPAIRABLE_EXTS = new Set([
  "mp4",
  "mov",
  "m4v",
  "3gp",
  "avi",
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

/**
 * Evaluates an honest, evidence-based recoverability verdict matching `recovery-core`.
 * Only marks a file as `impossible_*` when physical/cryptographic evidence proves
 * recovery is genuinely impossible (even by commercial or professional tools).
 */
export function evaluateHonestyVerdict(
  entry: RecoveredEntry,
  overrideIntegrity?: IntegrityStatus,
  overrideNote?: string | null
): RecoveryVerdict {
  if (entry.size === 0) {
    return "impossible_empty";
  }

  const integrity = overrideIntegrity ?? entry.integrity;
  const note = (overrideNote ?? entry.integrity_note ?? "").toLowerCase();

  if (
    note.includes("efs") ||
    note.includes("bitlocker") ||
    note.includes("terenkripsi") ||
    note.includes("encrypted")
  ) {
    return "impossible_encrypted";
  }

  if (integrity === "verified") {
    return "recoverable";
  }

  if (integrity === "zeroed") {
    return "impossible_trim";
  }

  if (integrity === "corrupted") {
    if (entry.total_clusters > 0 && entry.overwritten_clusters >= entry.total_clusters) {
      return "impossible_overwritten";
    }

    const overwrittenHeader =
      note.includes("tertimpa") ||
      note.includes("overwritten") ||
      note.includes("tidak cocok") ||
      note.includes("tidak valid");

    const repairableExt = REPAIRABLE_EXTS.has(entry.extension.toLowerCase());
    const heavilyOverwritten =
      entry.total_clusters > 0 &&
      entry.overwritten_clusters * 100 >= entry.total_clusters * 80;

    if (heavilyOverwritten && overwrittenHeader) {
      return "impossible_overwritten";
    }

    if (repairableExt && !overwrittenHeader) {
      return "repairable";
    }

    if (overwrittenHeader && entry.overwritten_clusters > 0) {
      return "impossible_overwritten";
    }

    return repairableExt ? "repairable" : "impossible_overwritten";
  }

  if (entry.total_clusters > 0 && entry.overwritten_clusters >= entry.total_clusters) {
    return "impossible_overwritten";
  }

  return "uncertain";
}

export function isImpossibleVerdict(verdict: RecoveryVerdict): boolean {
  return (
    verdict === "impossible_trim" ||
    verdict === "impossible_overwritten" ||
    verdict === "impossible_empty" ||
    verdict === "impossible_encrypted"
  );
}

export interface HonestyScanStats {
  totalDeleted: number;
  impossibleCount: number;
  trimCount: number;
  overwrittenCount: number;
  repairableCount: number;
  recoverableCount: number;
}

export function summarizeScanHonesty(entries: RecoveredEntry[]): HonestyScanStats {
  let totalDeleted = 0;
  let impossibleCount = 0;
  let trimCount = 0;
  let overwrittenCount = 0;
  let repairableCount = 0;
  let recoverableCount = 0;

  for (const e of entries) {
    if (e.is_directory || !e.is_deleted) continue;
    totalDeleted += 1;
    const v = evaluateHonestyVerdict(e);
    if (v === "recoverable") recoverableCount += 1;
    else if (v === "repairable") repairableCount += 1;
    else if (v === "impossible_trim") {
      impossibleCount += 1;
      trimCount += 1;
    } else if (v === "impossible_overwritten") {
      impossibleCount += 1;
      overwrittenCount += 1;
    } else if (isImpossibleVerdict(v)) {
      impossibleCount += 1;
    }
  }

  return {
    totalDeleted,
    impossibleCount,
    trimCount,
    overwrittenCount,
    repairableCount,
    recoverableCount,
  };
}
