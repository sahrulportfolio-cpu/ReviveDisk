import { useMemo, useState } from "react";
import { ChevronDown, ChevronRight, Folder, FolderOpen, Layers } from "lucide-react";
import { useI18n } from "../i18n";
import type { RecoveredEntry } from "../types";

export interface FolderNode {
  path: string; // normalized lowercase key, e.g. "\users\budi\pictures"
  label: string;
  count: number;
  children: FolderNode[];
}

/** Extracts normalized parent directory path (without trailing slash) from an entry's full_path. */
export function getParentDirPath(fullPath: string): string {
  // Handle restored Recycle Bin format: "\$Recycle.Bin\name.mp4 (Asli: D:\Video\name.mp4)"
  const clean = fullPath.split(" (Asli:")[0].replace(/\//g, "\\");
  const lastSlash = clean.lastIndexOf("\\");
  if (lastSlash <= 0) return "\\";
  return clean.slice(0, lastSlash);
}

interface BuildNode {
  path: string;
  label: string;
  count: number;
  children: Map<string, BuildNode>;
}

function buildFolderTree(
  entries: RecoveredEntry[],
  rootLabel: string,
  locale: string
): FolderNode[] {
  const root: BuildNode = {
    path: "",
    label: "",
    count: 0,
    children: new Map(),
  };

  for (const e of entries) {
    const dir = getParentDirPath(e.full_path);
    const segments = dir
      .split("\\")
      .filter((s) => s.length > 0);

    if (segments.length === 0) {
      const rootKey = "\\";
      let node = root.children.get(rootKey);
      if (!node) {
        node = {
          path: "\\",
          label: rootLabel,
          count: 0,
          children: new Map(),
        };
        root.children.set(rootKey, node);
      }
      node.count++;
      continue;
    }

    let cur = root;
    let accPath = "";
    for (const seg of segments) {
      accPath = `${accPath}\\${seg}`;
      const key = seg.toLowerCase();
      let child = cur.children.get(key);
      if (!child) {
        child = {
          path: accPath.toLowerCase(),
          label: seg,
          count: 0,
          children: new Map(),
        };
        cur.children.set(key, child);
      }
      child.count++;
      cur = child;
    }
  }

  function finalize(node: BuildNode): FolderNode[] {
    const list: FolderNode[] = [];
    for (const child of node.children.values()) {
      list.push({
        path: child.path,
        label: child.label,
        count: child.count,
        children: finalize(child),
      });
    }
    list.sort((a, b) => b.count - a.count || a.label.localeCompare(b.label, locale));
    return list;
  }

  return finalize(root);
}

interface FolderTreeProps {
  entries: RecoveredEntry[];
  selectedFolder: string | null;
  onSelectFolder: (folderPath: string | null) => void;
}

export function FolderTree({
  entries,
  selectedFolder,
  onSelectFolder,
}: FolderTreeProps) {
  const { t, locale } = useI18n();
  const [expanded, setExpanded] = useState<Set<string>>(() => new Set());
  const rootLabel = t("tree.rootPartition");
  const tree = useMemo(
    () => buildFolderTree(entries, rootLabel, locale),
    [entries, rootLabel, locale]
  );

  function toggleExpand(path: string) {
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });
  }

  function renderNode(node: FolderNode, depth: number) {
    const hasKids = node.children.length > 0;
    const isOpen = expanded.has(node.path);
    const isSelected = selectedFolder === node.path;

    return (
      <div key={node.path}>
        <div
          className={`flex items-center gap-1 pr-2 py-1 rounded-lg text-[12.5px] cursor-pointer select-none ${
            isSelected
              ? "bg-[#e6f3fe] text-[#0070d2] font-medium"
              : "text-[#294057] hover:bg-[#edf5fc]"
          }`}
          style={{ paddingLeft: `${8 + depth * 14}px` }}
          onClick={() => onSelectFolder(node.path)}
        >
          {hasKids ? (
            <button
              type="button"
              onClick={(e) => {
                e.stopPropagation();
                toggleExpand(node.path);
              }}
              className="p-0.5 rounded hover:bg-[#dce4ec] text-[#5c7084] cursor-pointer"
            >
              {isOpen ? (
                <ChevronDown className="w-3.5 h-3.5" />
              ) : (
                <ChevronRight className="w-3.5 h-3.5" />
              )}
            </button>
          ) : (
            <span className="w-4 shrink-0" />
          )}

          {isOpen || isSelected ? (
            <FolderOpen className="w-3.5 h-3.5 shrink-0 text-[#0086e6]" />
          ) : (
            <Folder className="w-3.5 h-3.5 shrink-0 text-[#7a93ad]" />
          )}

          <span className="truncate flex-1" title={node.label}>
            {node.label}
          </span>
          <span className="text-[11px] text-[#6b7f93] tabular-nums shrink-0">
            {node.count.toLocaleString(locale)}
          </span>
        </div>

        {hasKids && isOpen && (
          <div>{node.children.map((c) => renderNode(c, depth + 1))}</div>
        )}
      </div>
    );
  }

  return (
    <div className="w-[244px] shrink-0 border-r border-[#e2ecf5] bg-[#f8fbff] flex flex-col h-full">
      <div className="px-3 py-2 border-b border-[#e6eff7] text-[12px] font-semibold text-[#395169]">
        {t("tree.title")}
      </div>
      <div className="flex-1 overflow-y-auto p-1.5 space-y-0.5">
        <button
          type="button"
          onClick={() => onSelectFolder(null)}
          className={`w-full flex items-center gap-1.5 px-2 py-1.5 rounded-lg text-[12.5px] cursor-pointer ${
            selectedFolder === null
              ? "bg-[#e6f3fe] text-[#0070d2] font-medium"
              : "text-[#294057] hover:bg-[#edf5fc]"
          }`}
        >
          <Layers className="w-3.5 h-3.5 shrink-0" />
          <span className="truncate flex-1 text-left">{t("tree.allFolders")}</span>
          <span className="text-[11px] text-[#6b7f93] tabular-nums shrink-0">
            {entries.length.toLocaleString(locale)}
          </span>
        </button>

        {tree.map((node) => renderNode(node, 0))}
      </div>
    </div>
  );
}
