import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useI18n } from "./i18n";
import { IconButton } from "./ui/IconButton";
import { Menu } from "./ui/Menu";

export type FileState =
  | "same"
  | "same-filtered"
  | "modified"
  | "new"
  | "missing"
  | "error";

export interface EntryInfo {
  size: number;
  mtime_ms: number;
  mode: number;
  is_symlink: boolean;
  link_target: string | null;
}

export interface FolderNode {
  id: number;
  parent: number | null;
  name: string;
  path: string;
  is_dir: boolean;
  entries: (EntryInfo | null)[];
  states: FileState[];
  children: number[];
  error: string | null;
}

export interface FolderCounts {
  files: number;
  dirs: number;
  same: number;
  modified: number;
  new: number;
  missing: number;
  errors: number;
}

export interface FolderSummary {
  roots: string[];
  root: number;
  children: FolderNode[];
  counts: FolderCounts;
  node_count: number;
  elapsed_ms: number;
  total_ms: number;
  readonly: boolean;
}

interface Row {
  node: FolderNode;
  depth: number;
}

const ROW_HEIGHT = 22;
const OVERSCAN = 10;
const AUTO_COMPARE_LIMIT = 40;

function formatSize(size: number): string {
  if (size < 1024) return `${size} B`;
  if (size < 1024 * 1024) return `${(size / 1024).toFixed(1)} KB`;
  if (size < 1024 * 1024 * 1024) return `${(size / 1024 / 1024).toFixed(1)} MB`;
  return `${(size / 1024 / 1024 / 1024).toFixed(1)} GB`;
}

export interface FolderDisplay {
  isoDates: boolean;
  showPermissions: boolean;
}

export const defaultFolderDisplay: FolderDisplay = {
  isoDates: false,
  showPermissions: false,
};

function pad2(value: number): string {
  return String(value).padStart(2, "0");
}

export function formatMtime(ms: number, iso: boolean): string {
  if (!ms) return "";
  const date = new Date(ms);
  if (Number.isNaN(date.getTime())) return "";
  if (!iso) return date.toLocaleString();
  return `${date.getFullYear()}-${pad2(date.getMonth() + 1)}-${pad2(
    date.getDate(),
  )} ${pad2(date.getHours())}:${pad2(date.getMinutes())}:${pad2(
    date.getSeconds(),
  )}`;
}

export function formatMode(mode: number, isDir: boolean, isLink: boolean): string {
  if (!mode) return "—";
  const bits = ["r", "w", "x"];
  let out = isLink ? "l" : isDir ? "d" : "-";
  for (let shift = 6; shift >= 0; shift -= 3) {
    for (let bit = 0; bit < 3; bit += 1) {
      out += mode & (1 << (shift + 2 - bit)) ? bits[bit] : "-";
    }
  }
  return out;
}

interface FolderViewProps {
  summary: FolderSummary;
  onOpenPaths(paths: string[]): void;
  onNotice(message: string | null): void;
  onRefresh(): void | Promise<void>;
  display: FolderDisplay;
}

type RowState = "same" | "modified" | "new" | "missing" | "error";

function rowState(node: FolderNode): RowState {
  if (node.states.includes("error")) return "error";
  if (node.states.includes("modified")) return "modified";
  if (node.states.includes("new")) return "new";
  if (node.states.includes("missing")) return "missing";
  return "same";
}

export function FolderView({
  summary,
  onOpenPaths,
  onNotice,
  onRefresh,
  display,
}: FolderViewProps) {
  const { t, tp } = useI18n();
  const [expanded, setExpanded] = useState<Set<number>>(() => new Set());
  const [selected, setSelected] = useState<number | null>(null);
  const [selectedSide, setSelectedSide] = useState<number | null>(null);
  const [visibleStates, setVisibleStates] = useState<Set<RowState>>(
    () => new Set<RowState>(["same", "modified", "new", "missing"]),
  );
  const [loading, setLoading] = useState<number | null>(null);
  const [version, setVersion] = useState(0);
  const [marked, setMarked] = useState<Map<number, FolderNode>>(() => new Map());
  const [flat, setFlat] = useState(false);
  const [flatNodes, setFlatNodes] = useState<FolderNode[] | null>(null);
  const [flatLoading, setFlatLoading] = useState(false);
  const [pendingDelete, setPendingDelete] = useState<{
    node: FolderNode;
    side: number;
  } | null>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [viewport, setViewport] = useState(600);
  const [busy, setBusy] = useState(false);
  const cache = useRef(new Map<number, FolderNode[]>());
  const scrollRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    cache.current = new Map();
    setExpanded(new Set());
    setSelected(null);
    setSelectedSide(null);
    setMarked(new Map());
    setFlat(false);
    setFlatNodes(null);
    setVersion((value) => value + 1);
  }, [summary]);

  useEffect(() => {
    const element = scrollRef.current;
    if (!element) return;
    const observer = new ResizeObserver(() => setViewport(element.clientHeight));
    observer.observe(element);
    setViewport(element.clientHeight);
    return () => observer.disconnect();
  }, []);

  const rows = useMemo<Row[]>(() => {
    if (flat && flatNodes) {
      return flatNodes
        .filter((node) => visibleStates.has(rowState(node)))
        .map((node) => ({ node, depth: 0 }));
    }
    const out: Row[] = [];
    const walk = (nodes: FolderNode[], depth: number) => {
      for (const node of nodes) {
        if (!node.is_dir && !visibleStates.has(rowState(node))) continue;
        out.push({ node, depth });
        if (node.is_dir && expanded.has(node.id)) {
          const children = cache.current.get(node.id);
          if (children) walk(children, depth + 1);
        }
      }
    };
    walk(summary.children, 0);
    return out;
  }, [summary, expanded, version, visibleStates, flat, flatNodes]);

  async function toggleFlat() {
    if (flat) {
      setFlat(false);
      return;
    }
    if (!flatNodes) {
      setFlatLoading(true);
      try {
        setFlatNodes(await invoke<FolderNode[]>("folder_flat"));
      } catch (error) {
        onNotice(String(error));
        return;
      } finally {
        setFlatLoading(false);
      }
    }
    setFlat(true);
  }

  async function toggle(node: FolderNode) {
    if (!node.is_dir) return;
    if (expanded.has(node.id)) {
      setExpanded((previous) => {
        const next = new Set(previous);
        next.delete(node.id);
        return next;
      });
      return;
    }
    if (!cache.current.has(node.id)) {
      setLoading(node.id);
      try {
        const children = await invoke<FolderNode[]>("folder_children", {
          parent: node.id,
        });
        cache.current.set(node.id, children);
      } catch (error) {
        onNotice(String(error));
        return;
      } finally {
        setLoading(null);
      }
    }
    setExpanded((previous) => new Set(previous).add(node.id));
  }

  async function activate(node: FolderNode) {
    if (node.is_dir) {
      await toggle(node);
      return;
    }
    const sides = node.entries
      .map((entry, index) => (entry ? index : -1))
      .filter((index) => index >= 0);
    if (sides.length < 2) {
      onNotice(`${node.name} exists on only one side`);
      return;
    }
    try {
      const paths = await Promise.all(
        sides.map((side) =>
          invoke<string>("folder_path", { nodeId: node.id, side }),
        ),
      );
      onOpenPaths(paths);
    } catch (error) {
      onNotice(String(error));
    }
  }

  const start = Math.max(0, Math.floor(scrollTop / ROW_HEIGHT) - OVERSCAN);
  const end = Math.min(
    rows.length,
    Math.ceil((scrollTop + viewport) / ROW_HEIGHT) + OVERSCAN,
  );
  const sides = summary.roots.length;
  const selectedNode =
    rows.find((row) => row.node.id === selected)?.node ?? null;
  const presentSides = selectedNode
    ? selectedNode.entries
        .map((entry, index) => (entry ? index : -1))
        .filter((index) => index >= 0)
    : [];

  async function copySelected(fromSide: number, toSide: number) {
    if (!selectedNode || busy) return;
    if (!selectedNode.entries[fromSide]) {
      onNotice(`${selectedNode.name} is not present on that side`);
      return;
    }
    setBusy(true);
    try {
      await invoke("folder_copy", {
        nodeId: selectedNode.id,
        fromSide,
        toSide,
      });
      onNotice(`Copied ${selectedNode.name}`);
      await onRefresh();
    } catch (error) {
      onNotice(String(error));
    } finally {
      setBusy(false);
    }
  }

  function requestDelete() {
    if (!selectedNode || busy) return;
    const side =
      selectedSide !== null && selectedNode.entries[selectedSide]
        ? selectedSide
        : presentSides[0];
    if (side === undefined) return;
    setPendingDelete({ node: selectedNode, side });
  }

  async function deleteSelected() {
    if (!pendingDelete || busy) return;
    const { node, side } = pendingDelete;
    setPendingDelete(null);
    setBusy(true);
    try {
      await invoke("folder_delete", { nodeId: node.id, side });
      onNotice(`Moved ${node.name} to the trash`);
      await onRefresh();
    } catch (error) {
      onNotice(String(error));
    } finally {
      setBusy(false);
    }
  }

  function toggleMark(node: FolderNode) {
    if (node.is_dir) return;
    setMarked((previous) => {
      const next = new Map(previous);
      if (next.has(node.id)) next.delete(node.id);
      else next.set(node.id, node);
      return next;
    });
  }

  async function compareMarked() {
    const targets = [...marked.values()];
    if (!targets.length) return;
    setBusy(true);
    let opened = 0;
    try {
      for (const node of targets) {
        const nodeSides = node.entries
          .map((entry, index) => (entry ? index : -1))
          .filter((index) => index >= 0);
        if (nodeSides.length < 2) {
          onNotice(t("{name} exists on only one side", { name: node.name }));
          continue;
        }
        const paths = await Promise.all(
          nodeSides.map((side) =>
            invoke<string>("folder_path", { nodeId: node.id, side }),
          ),
        );
        onOpenPaths(paths);
        opened += 1;
        await new Promise((resolve) => setTimeout(resolve, 120));
      }
      if (opened > 0)
        onNotice(
          t("Opened {count} comparison(s) for marked files", { count: opened }),
        );
      setMarked(new Map());
    } catch (error) {
      onNotice(
        t("Operation failed: {message}", { message: String(error) }),
      );
    } finally {
      setBusy(false);
    }
  }

  async function compareAllDifferent() {
    if (busy) return;
    setBusy(true);
    try {
      const nodes = await invoke<FolderNode[]>("folder_flat");
      const targets = nodes.filter(
        (node) =>
          !node.is_dir &&
          node.states.includes("modified") &&
          node.entries.filter(Boolean).length >= 2,
      );
      if (!targets.length) {
        onNotice(t("No differing files to compare"));
        return;
      }
      if (targets.length > AUTO_COMPARE_LIMIT) {
        onNotice(
          t(
            "{count} differing files is too many to open at once (limit {limit})",
            { count: targets.length, limit: AUTO_COMPARE_LIMIT },
          ),
        );
        return;
      }
      let opened = 0;
      for (const node of targets) {
        const nodeSides = node.entries
          .map((entry, index) => (entry ? index : -1))
          .filter((index) => index >= 0);
        const paths = await Promise.all(
          nodeSides.map((side) =>
            invoke<string>("folder_path", { nodeId: node.id, side }),
          ),
        );
        onOpenPaths(paths);
        opened += 1;
        await new Promise((resolve) => setTimeout(resolve, 120));
      }
      onNotice(
        t("Opened {count} differing file comparison(s)", { count: opened }),
      );
    } catch (error) {
      onNotice(
        t("Operation failed: {message}", { message: String(error) }),
      );
    } finally {
      setBusy(false);
    }
  }

  function toggleState(state: RowState) {
    setVisibleStates((previous) => {
      const next = new Set(previous);
      if (next.has(state)) next.delete(state);
      else next.add(state);
      return next;
    });
  }

  return (
    <div className="folder">
      <div className="folder-actions">
        <IconButton
          icon="arrow-left"
          size="sm"
          label={t("← Copy")}
          title={t("← Copy")}
          disabled={!selectedNode || busy || sides !== 2 || !selectedNode.entries[1]}
          onClick={() => void copySelected(1, 0)}
        />
        <IconButton
          icon="arrow-right"
          size="sm"
          label={t("Copy →")}
          title={t("Copy →")}
          disabled={!selectedNode || busy || sides !== 2 || !selectedNode.entries[0]}
          onClick={() => void copySelected(0, 1)}
        />
        <IconButton
          icon="trash"
          size="sm"
          label={t("Delete")}
          title={t("Delete")}
          disabled={!selectedNode || busy}
          onClick={requestDelete}
        />
        <span className="actionbar-sep" />
        <button
          type="button"
          className="text-button"
          disabled={marked.size === 0 || busy}
          onClick={() => void compareMarked()}
        >
          {t("Compare marked ({count})", { count: marked.size })}
        </button>
        <button
          type="button"
          className="btn-primary"
          disabled={busy || summary.counts.modified === 0}
          onClick={() => void compareAllDifferent()}
        >
          {t("Compare differing ({count})", { count: summary.counts.modified })}
        </button>
        <Menu
          icon="more"
          className="icon-menu"
          title={t("More actions")}
          align="left"
          width={200}
          items={[
            {
              id: "clear",
              label: t("Clear marks"),
              disabled: marked.size === 0,
            },
            {
              id: "flat",
              label: flat ? t("Tree") : t("Flatten"),
              disabled: flatLoading,
            },
          ]}
          onSelect={(id) => {
            if (id === "clear") setMarked(new Map());
            if (id === "flat") void toggleFlat();
          }}
        />
        <span className="actionbar-spacer" />
        <span className="folder-filter-label">{t("Show")}</span>
        {(["same", "modified", "new", "missing"] as RowState[]).map((state) => (
          <button
            type="button"
            key={state}
            className={`state-toggle${visibleStates.has(state) ? " active" : ""}`}
            onClick={() => toggleState(state)}
          >
            {t(state)}
          </button>
        ))}
        {selectedNode && (
          <span className="folder-selection" title={selectedNode.path}>
            {selectedNode.name}
          </span>
        )}
      </div>
      <div className="folder-head">
        {summary.roots.map((root, index) => (
          <div className="folder-root" key={root + index} title={root}>
            {root}
          </div>
        ))}
      </div>
      <div className="folder-head folder-column-head">
        {summary.roots.map((root, index) => (
          <div className="folder-columns" key={`cols-${root}-${index}`}>
            <span className="folder-column-name">{t("Name")}</span>
            <span className="folder-size">{t("Size")}</span>
            {display.showPermissions && (
              <span className="folder-perm">{t("Permissions")}</span>
            )}
            <span className="folder-mtime">{t("Modified")}</span>
          </div>
        ))}
      </div>
      <div
        className="folder-scroll"
        ref={scrollRef}
        onScroll={(event) => setScrollTop(event.currentTarget.scrollTop)}
      >
        <div
          className="folder-rows"
          style={{ height: rows.length * ROW_HEIGHT }}
        >
          {rows.slice(start, end).map((row, offset) => {
            const { node, depth } = row;
            const isSelected = selected === node.id;
            return (
              <div
                className={`folder-row${isSelected ? " selected" : ""}`}
                key={node.id}
                style={{ top: (start + offset) * ROW_HEIGHT }}
                onClick={() => {
                  setSelected(node.id);
                  setSelectedSide(null);
                }}
                onDoubleClick={() => void activate(node)}
              >
                {Array.from({ length: sides }, (_, side) => {
                  const entry = node.entries[side] ?? null;
                  const state = node.states[side] ?? "missing";
                  return (
                    <div
                      className={`folder-cell state-${state}`}
                      key={side}
                      style={{ paddingLeft: 6 + depth * 14 }}
                      onClick={(event) => {
                        event.stopPropagation();
                        setSelected(node.id);
                        setSelectedSide(side);
                      }}
                      title={
                        entry
                          ? `${node.path}${node.is_dir ? "/" : ""}\n${formatSize(
                              entry.size,
                            )}\n${formatMode(
                              entry.mode,
                              node.is_dir,
                              entry.is_symlink,
                            )}\n${formatMtime(entry.mtime_ms, display.isoDates)}`
                          : `${node.path} (${t("missing here")})`
                      }
                    >
                      {side === 0 ? (
                        node.is_dir ? (
                          <span className="folder-mark" />
                        ) : (
                          <button
                            type="button"
                            className={`folder-mark${marked.has(node.id) ? " on" : ""}`}
                            title={t("Mark this file for comparison")}
                            onClick={(event) => {
                              event.stopPropagation();
                              toggleMark(node);
                            }}
                          >
                            {marked.has(node.id) ? "☑" : "☐"}
                          </button>
                        )
                      ) : null}
                      {entry ? (
                        <>
                          {node.is_dir ? (
                            <span
                              className="folder-caret"
                              onClick={(event) => {
                                event.stopPropagation();
                                void toggle(node);
                              }}
                            >
                              {loading === node.id
                                ? "…"
                                : expanded.has(node.id)
                                  ? "▾"
                                  : "▸"}
                            </span>
                          ) : (
                            <span className="folder-caret" />
                          )}
                          <span className="folder-name" title={node.path}>
                            {flat ? node.path : node.name}
                          </span>
                          {!node.is_dir && (
                            <span className="folder-size">
                              {formatSize(entry.size)}
                            </span>
                          )}
                          {display.showPermissions && (
                            <span className="folder-perm">
                              {formatMode(
                                entry.mode,
                                node.is_dir,
                                entry.is_symlink,
                              )}
                            </span>
                          )}
                          {!node.is_dir && (
                            <span className="folder-mtime">
                              {formatMtime(entry.mtime_ms, display.isoDates)}
                            </span>
                          )}
                        </>
                      ) : null}
                    </div>
                  );
                })}
              </div>
            );
          })}
        </div>
      </div>
      <div className="folder-status">
        <span>
          {t(
            "{files} files · {modified} modified · {new} new · {missing} missing",
            {
              files: summary.counts.files,
              modified: summary.counts.modified,
              new: summary.counts.new,
              missing: summary.counts.missing,
            },
          )}
          {summary.counts.errors
            ? ` · ${t("{count} errors", { count: summary.counts.errors })}`
            : ""}
        </span>
        <span className="folder-timing">
          {tp("{count} entry", "{count} entries", summary.node_count)} ·{" "}
          {summary.elapsed_ms} ms
        </span>
      </div>
      {pendingDelete && (
        <div className="modal-backdrop">
          <div className="close-prompt" role="dialog" aria-modal="true">
            <h3>{t("Delete file")}</h3>
            <p>
              {t("Move {name} to the trash?", { name: pendingDelete.node.name })}
            </p>
            <div className="close-actions">
              <button onClick={() => setPendingDelete(null)}>{t("Cancel")}</button>
              <button className="danger" onClick={() => void deleteSelected()}>
                {t("Move to trash")}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
