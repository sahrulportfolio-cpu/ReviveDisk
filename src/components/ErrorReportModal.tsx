import { useState } from "react";
import {
  Bug,
  Check,
  ChevronDown,
  ChevronUp,
  Copy,
  ExternalLink,
  ShieldCheck,
  X,
} from "lucide-react";
import { useI18n } from "../i18n";
import {
  buildPlainReportText,
  type ErrorReportPayload,
  muteErrorFingerprint,
  openGitHubIssueReport,
} from "../utils/errorReporter";

interface ErrorReportModalProps {
  report: ErrorReportPayload;
  onClose: () => void;
}

export function ErrorReportModal({ report, onClose }: ErrorReportModalProps) {
  const { t } = useI18n();
  const [showDetails, setShowDetails] = useState(false);
  const [copied, setCopied] = useState(false);
  const [dontShowAgain, setDontShowAgain] = useState(false);
  const [opening, setOpening] = useState(false);

  function handleDismiss() {
    if (dontShowAgain) {
      muteErrorFingerprint(report.fingerprint);
    }
    onClose();
  }

  async function handleCopy() {
    const text = buildPlainReportText(report);
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      setTimeout(() => setCopied(false), 2000);
    } catch {
      // Fallback textarea copy
      const ta = document.createElement("textarea");
      ta.value = text;
      document.body.appendChild(ta);
      ta.select();
      document.execCommand("copy");
      document.body.removeChild(ta);
      setCopied(true);
      setTimeout(() => setCopied(false), 2000);
    }
  }

  async function handleSendGitHub() {
    setOpening(true);
    try {
      await openGitHubIssueReport(report);
    } finally {
      setOpening(false);
      handleDismiss();
    }
  }

  return (
    <div
      className="fixed inset-0 z-[70] bg-[#102336]/50 backdrop-blur-[2px] flex items-center justify-center p-5"
      onClick={handleDismiss}
    >
      <div
        className="bg-white border border-[#f0c7cb] rounded-2xl shadow-[0_24px_60px_rgba(16,35,54,0.24)] w-full max-w-lg overflow-hidden"
        onClick={(e) => e.stopPropagation()}
      >
        {/* Header */}
        <div className="px-5 py-4 bg-gradient-to-r from-[#fff5f6] to-[#fff9f2] border-b border-[#f3d6d9] flex items-start justify-between gap-3">
          <div className="flex items-start gap-3 min-w-0">
            <div className="w-10 h-10 rounded-xl bg-[#d63649] text-white flex items-center justify-center shadow-sm shrink-0">
              <Bug className="w-5 h-5" />
            </div>
            <div className="min-w-0">
              <h3 className="text-[15.5px] font-semibold text-[#102336]">
                {report.isCrash
                  ? t("errorReport.crashTitle")
                  : t("errorReport.title")}
              </h3>
              <p className="text-[12.5px] text-[#526a82] mt-0.5 leading-snug">
                {t("errorReport.subtitle")}
              </p>
            </div>
          </div>
          <button
            type="button"
            onClick={handleDismiss}
            className="p-1.5 rounded-lg text-[#6d849c] hover:text-[#102336] hover:bg-white/70 cursor-pointer shrink-0"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        {/* Body */}
        <div className="p-5 space-y-3.5">
          <div className="rounded-xl border border-[#f2cfd3] bg-[#fff8f8] px-3.5 py-3 space-y-1.5">
            <div className="flex items-center justify-between gap-2 text-[11.5px] text-[#8f2431] font-semibold">
              <span>
                {t("errorReport.featureLabel")}: {report.feature}
              </span>
              <span className="font-mono-tech text-[11px] opacity-80">
                {report.appVersion}
              </span>
            </div>
            <p className="text-[12.5px] font-mono-tech text-[#5c1620] break-words whitespace-pre-wrap max-h-28 overflow-auto">
              {report.message}
            </p>
          </div>

          {/* Expandable technical log */}
          <div className="rounded-xl border border-[#dce7f3] bg-[#f8fbff] overflow-hidden">
            <button
              type="button"
              onClick={() => setShowDetails((v) => !v)}
              className="w-full px-3.5 py-2 flex items-center justify-between text-[12px] font-medium text-[#395169] hover:bg-[#eef5fc] cursor-pointer"
            >
              <span>{t("errorReport.viewLog")}</span>
              {showDetails ? (
                <ChevronUp className="w-4 h-4 text-[#6d849c]" />
              ) : (
                <ChevronDown className="w-4 h-4 text-[#6d849c]" />
              )}
            </button>
            {showDetails && (
              <pre className="px-3.5 py-2.5 text-[11px] font-mono-tech text-[#33495e] bg-[#f2f7fc] border-t border-[#dce7f3] max-h-44 overflow-auto whitespace-pre-wrap break-all">
                {buildPlainReportText(report)}
              </pre>
            )}
          </div>

          {/* Privacy guarantee note */}
          <div className="flex items-start gap-2 rounded-lg bg-[#effaf5] border border-[#c3ead9] px-3 py-2 text-[11.5px] text-[#0d5439]">
            <ShieldCheck className="w-4 h-4 text-[#0ea882] shrink-0 mt-0.5" />
            <span>{t("errorReport.privacyNote")}</span>
          </div>

          <label className="flex items-center gap-2 text-[12px] text-[#526a82] cursor-pointer select-none">
            <input
              type="checkbox"
              checked={dontShowAgain}
              onChange={(e) => setDontShowAgain(e.target.checked)}
              className="rounded border-[#9eb0c2] accent-[#0086e6]"
            />
            <span>{t("errorReport.dontShowAgain")}</span>
          </label>
        </div>

        {/* Footer actions */}
        <div className="px-5 py-3.5 bg-[#f7fbff] border-t border-[#e2ecf5] flex flex-wrap items-center justify-between gap-2">
          <button
            type="button"
            onClick={handleCopy}
            className="px-3 py-2 rounded-lg border border-[#c8d8e8] bg-white hover:bg-[#eef6fd] text-[#2b4257] text-[12.5px] font-medium flex items-center gap-1.5 cursor-pointer"
          >
            {copied ? (
              <Check className="w-3.5 h-3.5 text-[#0ea882]" />
            ) : (
              <Copy className="w-3.5 h-3.5 text-[#526a82]" />
            )}
            <span>
              {copied ? t("errorReport.copied") : t("errorReport.copyLog")}
            </span>
          </button>

          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={handleDismiss}
              className="px-3.5 py-2 rounded-lg border border-[#cfdce8] bg-white hover:bg-[#f0f5fa] text-[#456078] text-[12.5px] font-medium cursor-pointer"
            >
              {t("app.close")}
            </button>
            <button
              type="button"
              onClick={handleSendGitHub}
              disabled={opening}
              className="px-4 py-2 rounded-lg bg-gradient-to-r from-[#0094ed] to-[#0077dc] hover:from-[#0086dc] hover:to-[#006ac7] text-white text-[12.5px] font-semibold shadow-sm flex items-center gap-1.5 cursor-pointer disabled:opacity-60"
            >
              <ExternalLink className="w-3.5 h-3.5" />
              <span>{t("errorReport.sendGitHub")}</span>
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
