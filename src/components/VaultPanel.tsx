import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import {
  CheckCircle2,
  Download,
  FolderOpen,
  FolderPlus,
  Pause,
  Play,
  RefreshCw,
  ShieldCheck,
  Trash2,
  X,
} from "lucide-react";
import { useI18n } from "../i18n";
import type { VaultRestoreResult, VaultStatus } from "../types";
import { formatBytes, formatUnixTime } from "../utils/format";

interface VaultPanelProps {
  onOpenFolder: (path: string) => void;
}

export function VaultPanel({ onOpenFolder }: VaultPanelProps) {
  const { t, locale } = useI18n();
  const [status, setStatus] = useState<VaultStatus | null>(null);
  const [syncing, setSyncing] = useState(false);
  const [deletedOnly, setDeletedOnly] = useState(false);
  const [restoredInfo, setRestoredInfo] = useState<VaultRestoreResult | null>(
    null
  );
  const [error, setError] = useState<string | null>(null);

  const loadStatus = useCallback(async () => {
    try {
      const st = await invoke<VaultStatus>("vault_get_status");
      setStatus(st);
    } catch (err) {
      setError(String(err));
    }
  }, []);

  useEffect(() => {
    loadStatus();
  }, [loadStatus]);

  async function handleToggleEnabled() {
    if (!status) return;
    setError(null);
    setSyncing(true);
    try {
      const next = await invoke<VaultStatus>("vault_update_config", {
        enabled: !status.config.enabled,
        protectedFolders: null,
        maxVaultBytes: null,
        maxFileBytes: null,
      });
      setStatus(next);
    } catch (err) {
      setError(String(err));
    } finally {
      setSyncing(false);
    }
  }

  async function handleAddFolder() {
    const picked = await open({
      directory: true,
      multiple: false,
      title: t("vault.addFolder"),
    });
    if (typeof picked !== "string") return;
    setError(null);
    setSyncing(true);
    try {
      const next = await invoke<VaultStatus>("vault_add_folder", {
        folder: picked,
      });
      setStatus(next);
    } catch (err) {
      setError(String(err));
    } finally {
      setSyncing(false);
    }
  }

  async function handleRemoveFolder(folder: string) {
    setError(null);
    try {
      const next = await invoke<VaultStatus>("vault_remove_folder", { folder });
      setStatus(next);
    } catch (err) {
      setError(String(err));
    }
  }

  async function handleSyncNow() {
    setError(null);
    setSyncing(true);
    try {
      const next = await invoke<VaultStatus>("vault_sync_now");
      setStatus(next);
    } catch (err) {
      setError(String(err));
    } finally {
      setSyncing(false);
    }
  }

  async function handleRestore(entryId: number) {
    const dest = await open({
      directory: true,
      multiple: false,
      title: t("dialog.pickRecoveryDir"),
    });
    if (typeof dest !== "string") return;
    setError(null);
    setRestoredInfo(null);
    try {
      const res = await invoke<VaultRestoreResult>("vault_restore_entry", {
        entryId,
        destinationDir: dest,
      });
      setRestoredInfo(res);
    } catch (err) {
      setError(String(err));
    }
  }

  async function handlePurge(entryId: number) {
    try {
      const next = await invoke<VaultStatus>("vault_purge_entry", { entryId });
      setStatus(next);
    } catch (err) {
      setError(String(err));
    }
  }

  async function handleClearVault() {
    try {
      const next = await invoke<VaultStatus>("vault_clear");
      setStatus(next);
    } catch (err) {
      setError(String(err));
    }
  }

  const visibleEntries = (status?.entries ?? []).filter((e) =>
    deletedOnly ? e.is_deleted_on_disk : true
  );

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-start justify-between gap-4">
        <div>
          <h1 className="text-[21px] font-semibold text-[#102336] tracking-[-0.015em]">
            {t("vault.title")}
          </h1>
          <p className="mt-1 text-[13px] text-[#526a82] max-w-3xl">
            {t("vault.subtitle")}
          </p>
        </div>

        <div className="flex items-center gap-2 shrink-0">
          <button
            type="button"
            disabled={syncing || !status}
            onClick={handleSyncNow}
            className="px-3.5 py-2 rounded-xl border border-[#c4d8ec] bg-white hover:bg-[#edf6ff] text-[#0070d2] text-[12.5px] font-semibold flex items-center gap-1.5 cursor-pointer disabled:opacity-50"
          >
            <RefreshCw
              className={`w-3.5 h-3.5 ${syncing ? "animate-spin" : ""}`}
            />
            <span>{syncing ? t("vault.syncing") : t("vault.syncNow")}</span>
          </button>

          {status && (
            <button
              type="button"
              disabled={syncing}
              onClick={handleToggleEnabled}
              className={`px-4 py-2 rounded-xl text-[12.5px] font-semibold flex items-center gap-1.5 cursor-pointer transition-colors ${
                status.config.enabled
                  ? "bg-[#fff6eb] border border-[#f5c88c] text-[#b85a00] hover:bg-[#ffecd4]"
                  : "btn-brand-primary text-white"
              }`}
            >
              {status.config.enabled ? (
                <>
                  <Pause className="w-3.5 h-3.5" />
                  <span>{t("vault.toggleOff")}</span>
                </>
              ) : (
                <>
                  <Play className="w-3.5 h-3.5 fill-current" />
                  <span>{t("vault.toggleOn")}</span>
                </>
              )}
            </button>
          )}
        </div>
      </div>

      {/* Top Metrics */}
      {status && (
        <div className="grid grid-cols-1 sm:grid-cols-4 gap-3.5 tabular-nums">
          <div
            className={`rounded-2xl border p-4 ${
              status.config.enabled
                ? "bg-[#eefaf5] border-[#b7e7d8]"
                : "bg-[#fafdff] border-[#dce7f3]"
            }`}
          >
            <div className="flex items-center gap-1.5 text-[12px] font-semibold text-[#0a7a5e]">
              <ShieldCheck className="w-4 h-4" />
              <span>
                {status.config.enabled
                  ? t("vault.statusActive")
                  : t("vault.statusPaused")}
              </span>
            </div>
            <div className="mt-1.5 text-[11.5px] text-[#526a82] truncate">
              {status.config.vault_dir}
            </div>
          </div>

          <div className="rounded-2xl border border-[#dce7f3] bg-[#fafdff] p-4">
            <div className="text-[11.5px] text-[#6d849c]">
              {t("vault.statTotal")}
            </div>
            <div className="mt-1 text-[20px] font-bold text-[#102336]">
              {status.total_entries.toLocaleString(locale)}
            </div>
          </div>

          <div className="rounded-2xl border border-[#c7e2fb] bg-[#f4faff] p-4">
            <div className="text-[11.5px] text-[#0070d2]">
              {t("vault.statDeleted")}
            </div>
            <div className="mt-1 text-[20px] font-bold text-[#0070d2]">
              {status.deleted_entries.toLocaleString(locale)}
            </div>
          </div>

          <div className="rounded-2xl border border-[#dce7f3] bg-[#fafdff] p-4">
            <div className="text-[11.5px] text-[#6d849c]">
              {t("vault.statUsed")}
            </div>
            <div className="mt-1 text-[20px] font-bold text-[#102336]">
              {formatBytes(status.vault_used_bytes)}
            </div>
          </div>
        </div>
      )}

      {/* Protected Folders */}
      {status && (
        <div className="rounded-2xl border border-[#dce7f3] bg-white p-4 space-y-3">
          <div className="flex items-center justify-between gap-3">
            <span className="text-[13px] font-semibold text-[#102336]">
              {t("vault.protectedFolders", {
                count: status.config.protected_folders.length,
              })}
            </span>
            <button
              type="button"
              onClick={handleAddFolder}
              className="px-3 py-1.5 rounded-xl border border-[#0086e6] bg-[#eaf5ff] hover:bg-[#daeeff] text-[#0070d2] text-[12px] font-semibold flex items-center gap-1.5 cursor-pointer"
            >
              <FolderPlus className="w-3.5 h-3.5" />
              <span>{t("vault.addFolder")}</span>
            </button>
          </div>

          {status.config.protected_folders.length === 0 ? (
            <p className="text-[12.5px] text-[#526a82]">
              {t("vault.noFolders")}
            </p>
          ) : (
            <div className="flex flex-wrap gap-2">
              {status.config.protected_folders.map((folder) => (
                <span
                  key={folder}
                  className="inline-flex items-center gap-2 px-3 py-1.5 rounded-xl bg-[#f2f8fe] border border-[#d6e6f6] text-[12px] font-mono-tech text-[#102336]"
                >
                  <span>{folder}</span>
                  <button
                    type="button"
                    onClick={() => handleRemoveFolder(folder)}
                    className="text-[#6d849c] hover:text-[#c22b3d] cursor-pointer"
                  >
                    <X className="w-3.5 h-3.5" />
                  </button>
                </span>
              ))}
            </div>
          )}
        </div>
      )}

      {restoredInfo && (
        <div className="rounded-xl bg-[#eefaf5] border border-[#b7e7d8] px-4 py-3 flex flex-wrap items-center justify-between gap-3 text-[12.5px] text-[#0a6b52]">
          <div className="flex items-center gap-2 min-w-0">
            <CheckCircle2 className="w-4 h-4 text-[#0ea882] shrink-0" />
            <span className="truncate font-medium">
              {t("vault.restoredMsg", { path: restoredInfo.output_path })}
            </span>
          </div>
          <button
            type="button"
            onClick={() => {
              const norm = restoredInfo.output_path.replace(/\//g, "\\");
              const idx = norm.lastIndexOf("\\");
              onOpenFolder(idx > 0 ? norm.slice(0, idx) : norm);
            }}
            className="px-3 py-1 rounded-lg bg-[#0086e6] text-white text-[12px] font-semibold flex items-center gap-1 cursor-pointer shrink-0"
          >
            <FolderOpen className="w-3.5 h-3.5" />
            <span>{t("app.openFolderShort")}</span>
          </button>
        </div>
      )}

      {error && (
        <div className="rounded-xl bg-[#fef0f1] border border-[#f5c0c6] px-4 py-3 text-[13px] text-[#9e1c2b]">
          {error}
        </div>
      )}

      {/* Vault Entries Table */}
      <div className="rounded-2xl border border-[#dce7f3] bg-white overflow-hidden">
        <div className="px-4 py-2.5 border-b border-[#e4edf6] bg-[#f8fbff] flex items-center justify-between gap-3 text-[12.5px]">
          <label className="flex items-center gap-2 text-[#102336] font-medium cursor-pointer">
            <input
              type="checkbox"
              checked={deletedOnly}
              onChange={(e) => setDeletedOnly(e.target.checked)}
              className="accent-[#0086e6]"
            />
            <span>{t("vault.filterDeletedOnly")}</span>
          </label>

          {status && status.total_entries > 0 && (
            <button
              type="button"
              onClick={handleClearVault}
              className="text-[12px] text-[#c22b3d] hover:underline font-medium cursor-pointer"
            >
              {t("vault.clearBtn")}
            </button>
          )}
        </div>

        {visibleEntries.length === 0 ? (
          <div className="p-8 text-center text-[13px] text-[#526a82]">
            {t("vault.emptyEntries")}
          </div>
        ) : (
          <div className="divide-y divide-[#edf3f9] max-h-[380px] overflow-y-auto">
            {visibleEntries.map((ent) => (
              <div
                key={ent.id}
                className="px-4 py-2.5 flex items-center justify-between gap-4 hover:bg-[#f7fbff]"
              >
                <div className="min-w-0 flex-1">
                  <div className="flex items-center gap-2">
                    <span className="font-medium text-[13px] text-[#102336] truncate">
                      {ent.file_name}
                    </span>
                    <span
                      className={`px-2 py-0.5 rounded-full text-[10.5px] font-semibold shrink-0 ${
                        ent.is_deleted_on_disk
                          ? "bg-[#fef0f1] text-[#c22b3d]"
                          : "bg-[#e8f8f3] text-[#0a7a5e]"
                      }`}
                    >
                      {ent.is_deleted_on_disk
                        ? t("vault.badgeDeleted")
                        : t("vault.badgeProtected")}
                    </span>
                  </div>
                  <div className="text-[11.5px] text-[#6d849c] truncate font-mono-tech">
                    {ent.original_path} · {formatBytes(ent.size)} ·{" "}
                    {formatUnixTime(ent.backed_up_unix, locale)}
                  </div>
                </div>

                <div className="flex items-center gap-1.5 shrink-0">
                  <button
                    type="button"
                    onClick={() => handleRestore(ent.id)}
                    className="px-3 py-1.5 rounded-lg bg-[#0086e6] hover:bg-[#006ec4] text-white text-[12px] font-semibold flex items-center gap-1.5 cursor-pointer"
                  >
                    <Download className="w-3.5 h-3.5" />
                    <span>{t("vault.restoreBtn")}</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => handlePurge(ent.id)}
                    className="p-1.5 rounded-lg text-[#6d849c] hover:text-[#c22b3d] hover:bg-[#fef0f1] cursor-pointer"
                  >
                    <Trash2 className="w-3.5 h-3.5" />
                  </button>
                </div>
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
