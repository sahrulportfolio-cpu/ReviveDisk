import { invoke } from "@tauri-apps/api/core";
import { APP_VERSION } from "../version";

export const GITHUB_REPO_URL = "https://github.com/sahrulportfolio-cpu/ReviveDisk";
export const GITHUB_ISSUE_LABELS = "bug,crash-report";

export interface ErrorReportPayload {
  id: string;
  fingerprint: string;
  feature: string;
  message: string;
  details: string;
  timestamp: string;
  appVersion: string;
  osInfo: string;
  isAdmin: boolean;
  isCrash?: boolean;
}

type ErrorListener = (report: ErrorReportPayload) => void;

const listeners = new Set<ErrorListener>();
const mutedFingerprints = new Set<string>();
let currentContext = {
  isAdmin: false,
  osInfo: "Windows (x86_64)",
  appVersion: APP_VERSION,
};

export function setErrorReporterContext(ctx: {
  isAdmin?: boolean;
  osInfo?: string;
  appVersion?: string;
}) {
  currentContext = {
    ...currentContext,
    ...ctx,
  };
}

/**
 * Masks personal Windows usernames and sensitive local paths before showing or sending logs.
 */
export function sanitizeLogText(raw: string): string {
  if (!raw) return "";
  let out = raw;
  // Mask C:\Users\<name>\ or C:/Users/<name>/
  out = out.replace(/([A-Za-z]:\\Users\\)([^\\\r\n]+)/gi, "$1<USER>");
  out = out.replace(/([A-Za-z]:\/Users\/)([^/\r\n]+)/gi, "$1<USER>");
  // Mask OneDrive personal folder names if present
  out = out.replace(/(OneDrive\s*-\s*)([^\\\r\n/]+)/gi, "$1<ORG>");
  return out.trim();
}

/**
 * Filters out expected user actions or intentional safety blocks that are NOT bugs.
 */
export function isIgnorableUserError(rawMessage: string): boolean {
  const m = rawMessage.toLowerCase();
  return (
    m.includes("dibatalkan oleh pengguna") ||
    m.includes("cancelled by user") ||
    m.includes("canceled by user") ||
    m.includes("scan cancelled") ||
    m.includes("pemindaian dibatalkan") ||
    m.includes("tidak boleh sama dengan drive sumber") ||
    m.includes("same drive as source") ||
    m.includes("destination cannot be on the same drive")
  );
}

export function muteErrorFingerprint(fingerprint: string) {
  mutedFingerprints.add(fingerprint);
}

export function subscribeErrorReports(listener: ErrorListener): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function reportAppError(input: {
  feature: string;
  error: unknown;
  details?: string;
  isCrash?: boolean;
  force?: boolean;
}) {
  const rawMessage =
    input.error instanceof Error
      ? input.error.message
      : typeof input.error === "string"
        ? input.error
        : String(input.error ?? "Unknown error");

  if (!input.force && isIgnorableUserError(rawMessage)) {
    return;
  }

  const stack =
    input.error instanceof Error && input.error.stack
      ? input.error.stack
      : "";

  const cleanMessage = sanitizeLogText(rawMessage).slice(0, 800);
  const cleanDetails = sanitizeLogText(
    [input.details ?? "", stack].filter(Boolean).join("\n\n")
  ).slice(0, 3500);

  const fingerprint = `${input.feature}::${cleanMessage.slice(0, 140)}`;
  if (!input.force && mutedFingerprints.has(fingerprint)) {
    return;
  }

  const payload: ErrorReportPayload = {
    id: `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
    fingerprint,
    feature: input.feature,
    message: cleanMessage || "Unexpected error",
    details: cleanDetails,
    timestamp: new Date().toISOString(),
    appVersion: currentContext.appVersion || APP_VERSION,
    osInfo: currentContext.osInfo,
    isAdmin: currentContext.isAdmin,
    isCrash: input.isCrash,
  };

  for (const listener of listeners) {
    listener(payload);
  }
}

export function buildPlainReportText(report: ErrorReportPayload): string {
  const lines = [
    `## Ringkasan Error / Crash`,
    `- **Fitur:** ${report.feature}`,
    `- **Versi ReviveDisk:** ${report.appVersion}`,
    `- **OS:** ${report.osInfo}`,
    `- **Administrator (UAC):** ${report.isAdmin ? "Yes" : "No"}`,
    `- **Waktu (UTC):** ${report.timestamp}`,
    ``,
    `## Pesan Error`,
    "```",
    report.message,
    "```",
  ];

  if (report.details) {
    lines.push(
      ``,
      `## Detail Teknis / Stack Trace`,
      "```",
      report.details.slice(0, 2600),
      "```"
    );
  }

  lines.push(
    ``,
    `## Langkah Reproduksi (Opsional)`,
    `1. `,
    `2. `,
    ``,
    `_Log otomatis disanitasi oleh ReviveDisk (nama akun Windows & path pribadi disamarkan)._`
  );

  return lines.join("\n");
}

export function buildGitHubIssueUrl(report: ErrorReportPayload): string {
  const prefix = report.isCrash ? "[Crash]" : "[Bug]";
  const shortMsg = report.message.replace(/\s+/g, " ").slice(0, 72);
  const title = `${prefix} ${report.feature}: ${shortMsg}`;
  const body = buildPlainReportText(report);

  const params = new URLSearchParams({
    labels: GITHUB_ISSUE_LABELS,
    title,
    body,
  });

  // Keep URL safely under Windows/browser limits (~6000 chars)
  const full = `${GITHUB_REPO_URL}/issues/new?${params.toString()}`;
  if (full.length <= 6000) {
    return full;
  }

  const trimmedReport: ErrorReportPayload = {
    ...report,
    details: report.details.slice(0, 900) + "\n...(truncated)",
  };
  const trimmedParams = new URLSearchParams({
    labels: GITHUB_ISSUE_LABELS,
    title,
    body: buildPlainReportText(trimmedReport),
  });
  return `${GITHUB_REPO_URL}/issues/new?${trimmedParams.toString()}`;
}

export async function openGitHubIssueReport(
  report: ErrorReportPayload
): Promise<void> {
  const url = buildGitHubIssueUrl(report);
  try {
    await invoke("open_external_url", { url });
  } catch {
    window.open(url, "_blank", "noopener,noreferrer");
  }
}
