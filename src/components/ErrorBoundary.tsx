import React from "react";
import { Bug, ExternalLink, RefreshCw } from "lucide-react";
import {
  type ErrorReportPayload,
  openGitHubIssueReport,
  sanitizeLogText,
} from "../utils/errorReporter";
import { APP_VERSION } from "../version";

interface ErrorBoundaryState {
  hasError: boolean;
  report: ErrorReportPayload | null;
}

export class ErrorBoundary extends React.Component<
  { children: React.ReactNode },
  ErrorBoundaryState
> {
  constructor(props: { children: React.ReactNode }) {
    super(props);
    this.state = { hasError: false, report: null };
  }

  static getDerivedStateFromError(error: Error): ErrorBoundaryState {
    const cleanMessage = sanitizeLogText(error?.message || String(error));
    const cleanDetails = sanitizeLogText(error?.stack || "");
    return {
      hasError: true,
      report: {
        id: `boundary-${Date.now()}`,
        fingerprint: `UI::${cleanMessage.slice(0, 120)}`,
        feature: "UI Render Crash",
        message: cleanMessage,
        details: cleanDetails,
        timestamp: new Date().toISOString(),
        appVersion: APP_VERSION,
        osInfo: "Windows",
        isAdmin: false,
        isCrash: true,
      },
    };
  }

  componentDidCatch(error: Error, info: React.ErrorInfo) {
    if (info?.componentStack && this.state.report) {
      this.setState({
        report: {
          ...this.state.report,
          details: sanitizeLogText(
            `${error?.stack ?? ""}\n\nComponent Stack:${info.componentStack}`
          ).slice(0, 3500),
        },
      });
    }
  }

  render() {
    if (!this.state.hasError || !this.state.report) {
      return this.props.children;
    }

    const report = this.state.report;

    return (
      <div className="min-h-screen bg-[#f1f6fc] flex items-center justify-center p-6">
        <div className="bg-white border border-[#f0c7cb] rounded-2xl shadow-lg max-w-lg w-full p-6 space-y-4">
          <div className="flex items-start gap-3">
            <div className="w-10 h-10 rounded-xl bg-[#d63649] text-white flex items-center justify-center shrink-0">
              <Bug className="w-5 h-5" />
            </div>
            <div>
              <h2 className="text-[16px] font-semibold text-[#102336]">
                ReviveDisk encountered an unexpected UI error
              </h2>
              <p className="text-[12.5px] text-[#526a82] mt-0.5">
                Your drives were not modified (strict read-only). You can send
                this sanitized crash log directly to GitHub so we can fix it.
              </p>
            </div>
          </div>

          <pre className="rounded-xl bg-[#fff8f8] border border-[#f2cfd3] p-3 text-[11.5px] font-mono-tech text-[#5c1620] max-h-40 overflow-auto whitespace-pre-wrap break-words">
            {report.message}
          </pre>

          <div className="flex items-center justify-end gap-2 pt-1">
            <button
              type="button"
              onClick={() => window.location.reload()}
              className="px-3.5 py-2 rounded-lg border border-[#c8d8e8] bg-white hover:bg-[#eef6fd] text-[#2b4257] text-[12.5px] font-medium flex items-center gap-1.5 cursor-pointer"
            >
              <RefreshCw className="w-3.5 h-3.5" />
              <span>Reload App</span>
            </button>
            <button
              type="button"
              onClick={() => openGitHubIssueReport(report)}
              className="px-4 py-2 rounded-lg bg-[#0086e6] hover:bg-[#0073c7] text-white text-[12.5px] font-semibold flex items-center gap-1.5 cursor-pointer"
            >
              <ExternalLink className="w-3.5 h-3.5" />
              <span>Report to GitHub</span>
            </button>
          </div>
        </div>
      </div>
    );
  }
}
