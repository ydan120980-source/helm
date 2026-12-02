import { memo, useMemo, useState, type ReactNode } from "react";
import { IconFolder, IconFolderOpen } from "@tabler/icons-react";
import { Marquee } from "./marquee";
import { FileMark, FileStatus, TreeChevron } from "./side-list";
import { EmptyState } from "./surfaces";

export type FileTreeStatus = "add" | "edit" | "delete" | "rename" | "unmerged" | "untracked";

export interface FileTreeEntry {
  path: string;
  status?: FileTreeStatus;
  added?: number;
  removed?: number;
  staged?: boolean;
  group?: string;
}

export interface FileTreeNode {
  kind: "dir" | "file";
  key: string;
  label: string;
  fullPath: string;
  children: FileTreeNode[];
  entry?: FileTreeEntry;
}

interface RawDir {
  name: string;
  fullPath: string;
  dirs: Map<string, RawDir>;
  files: { name: string; entry: FileTreeEntry }[];
}

function createDir(name: string, fullPath: string): RawDir {
  return { name, fullPath, dirs: new Map(), files: [] };
}

function finalizeNode(dir: RawDir, prefix = ""): FileTreeNode {
  const dirChildren = [...dir.dirs.values()]
    .sort((a, b) => a.name.localeCompare(b.name))
    .map(child => finalizeNode(child, prefix));

  const fileChildren: FileTreeNode[] = dir.files
    .sort((a, b) => a.name.localeCompare(b.name))
    .map(({ name, entry }) => ({
      kind: "file",
      key: `${prefix}file:${entry.path}:${entry.staged ? "1" : "0"}`,
      label: name,
      fullPath: entry.path,
      children: [],
      entry,
    }));

  const children = [...dirChildren, ...fileChildren];
  // Compact single-child folder chains (git-ui / Rebased style), e.g., ui/src/pages/projects
  if (children.length === 1 && children[0].kind === "dir" && dir.name !== "") {
    const only = children[0];
    return {
      kind: "dir",
      key: only.key,
      label: `${dir.name}/${only.label}`,
      fullPath: only.fullPath,
      children: only.children,
    };
  }
  return {
    kind: "dir",
    key: `${prefix}dir:${dir.fullPath}`,
    label: dir.name,
    fullPath: dir.fullPath,
    children,
  };
}

export function buildFileTree(entries: FileTreeEntry[], keyPrefix = ""): FileTreeNode[] {
  const root = createDir("", "");
  for (const entry of entries) {
    const parts = entry.path.replaceAll("\\", "/").split("/").filter(Boolean);
    if (!parts.length) continue;
    let cursor = root;
    for (let i = 0; i < parts.length - 1; i++) {
      const segment = parts[i];
      const nextPath = cursor.fullPath ? `${cursor.fullPath}/${segment}` : segment;
      let next = cursor.dirs.get(segment);
      if (!next) {
        next = createDir(segment, nextPath);
        cursor.dirs.set(segment, next);
      }
      cursor = next;
    }
    cursor.files.push({ name: parts[parts.length - 1], entry });
  }
  const topDirs = [...root.dirs.values()]
    .sort((a, b) => a.name.localeCompare(b.name))
    .map(d => finalizeNode(d, keyPrefix));
  const topFiles: FileTreeNode[] = root.files
    .sort((a, b) => a.name.localeCompare(b.name))
    .map(({ name, entry }) => ({
      kind: "file",
      key: `${keyPrefix}file:${entry.path}:${entry.staged ? "1" : "0"}`,
      label: name,
      fullPath: entry.path,
      children: [],
      entry,
    }));
  return [...topDirs, ...topFiles];
}

function mapStatusKind(status?: FileTreeStatus): "add" | "delete" | "edit" | null {
  if (!status) return null;
  if (status === "add" || status === "untracked") return "add";
  if (status === "delete") return "delete";
  return "edit";
}

function TreeBranchRows({
  nodes,
  depth,
  collapsed,
  selectedPath,
  selectedStaged,
  onToggleDir,
  onSelect,
  renderActions,
}: {
  nodes: FileTreeNode[];
  depth: number;
  collapsed: Set<string>;
  selectedPath?: string | null;
  selectedStaged?: boolean;
  onToggleDir: (key: string) => void;
  onSelect: (entry: FileTreeEntry) => void;
  renderActions?: (entry: FileTreeEntry) => ReactNode;
}) {
  return (
    <>
      {nodes.map(node => {
        if (node.kind === "dir") {
          const isOpen = !collapsed.has(node.key);
          const Icon = isOpen ? IconFolderOpen : IconFolder;
          return (
            <div key={node.key} role="treeitem" aria-expanded={isOpen}>
              <button
                type="button"
                className="pj-file-row pj-file-dir"
                style={{ paddingLeft: `${8 + depth * 12}px` }}
                onClick={() => onToggleDir(node.key)}
                title={node.fullPath}
              >
                <TreeChevron open={isOpen} />
                <Icon size={14} className="shrink-0 text-muted-foreground" aria-hidden="true" />
                <Marquee text={node.label} className="min-w-0 flex-1" />
              </button>
              {isOpen ? (
                <div role="group">
                  <TreeBranchRows
                    nodes={node.children}
                    depth={depth + 1}
                    collapsed={collapsed}
                    selectedPath={selectedPath}
                    selectedStaged={selectedStaged}
                    onToggleDir={onToggleDir}
                    onSelect={onSelect}
                    renderActions={renderActions}
                  />
                </div>
              ) : null}
            </div>
          );
        }

        const entry = node.entry!;
        const isSelected = selectedPath === entry.path && (selectedStaged === undefined || Boolean(entry.staged) === selectedStaged);
        const statusKind = mapStatusKind(entry.status);
        const added = entry.added ?? 0;
        const removed = entry.removed ?? 0;

        const rowButton = (
          <button
            key={renderActions ? undefined : node.key}
            type="button"
            role="treeitem"
            aria-selected={isSelected}
            data-selected={!renderActions && isSelected ? "true" : undefined}
            data-file-tree-row={entry.path}
            className={"pj-file-row" + (renderActions ? " min-w-0 flex-1" : "")}
            style={{ paddingLeft: `${8 + depth * 12}px` }}
            onClick={() => onSelect(entry)}
            title={entry.path}
          >
            {statusKind ? <FileStatus kind={statusKind} /> : null}
            <FileMark path={entry.path} size={14} />
            <span className="min-w-0 flex-1 truncate">{node.label}</span>
            {entry.status === "unmerged" ? (
              <span className="pj-pill pj-pill-error">冲突</span>
            ) : added || removed ? (
              <span className="flex shrink-0 items-center gap-1 font-mono text-micro tabular-nums">
                {added ? <span className="ff-count-add">{"+" + added}</span> : null}
                {removed ? <span className="ff-count-del">{"−" + removed}</span> : null}
              </span>
            ) : null}
          </button>
        );
        if (!renderActions) return rowButton;
        return (
          <div key={node.key} className="pj-file-row-wrap" data-selected={isSelected ? "true" : undefined}>
            {rowButton}
            <span className="shrink-0">{renderActions(entry)}</span>
          </div>
        );
      })}
    </>
  );
}

export const FileTree = memo(function FileTree({
  entries,
  selectedPath,
  selectedStaged,
  onSelect,
  renderActions,
  keyPrefix = "",
  ariaLabel = "文件变更树",
  emptyMessage = "没有变更文件。",
}: {
  entries: FileTreeEntry[];
  selectedPath?: string | null;
  selectedStaged?: boolean;
  onSelect: (entry: FileTreeEntry) => void;
  renderActions?: (entry: FileTreeEntry) => ReactNode;
  keyPrefix?: string;
  ariaLabel?: string;
  emptyMessage?: string;
}) {
  const [collapsed, setCollapsed] = useState<Set<string>>(() => new Set());
  const nodes = useMemo(() => buildFileTree(entries, keyPrefix), [entries, keyPrefix]);

  const toggleDir = (key: string) => {
    setCollapsed(prev => {
      const next = new Set(prev);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });
  };

  if (!entries.length) {
    return <EmptyState message={emptyMessage} />;
  }

  return (
    <div className="pj-file-tree" role="tree" aria-label={ariaLabel}>
      <TreeBranchRows
        nodes={nodes}
        depth={0}
        collapsed={collapsed}
        selectedPath={selectedPath}
        selectedStaged={selectedStaged}
        onToggleDir={toggleDir}
        onSelect={onSelect}
        renderActions={renderActions}
      />
    </div>
  );
});
