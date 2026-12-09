import { useEffect, useMemo, useRef, useState, useSyncExternalStore, type CSSProperties } from "react";
import { invoke } from "@tauri-apps/api/core";
import { zh } from "./i18n/zh";
import { useI18n } from "./i18n";
import { IconButton } from "./ui/IconButton";
import { Menu } from "./ui/Menu";
import { Modal } from "./ui/Modal";
import { canWriteFolderEntry } from "./folderWrites";
import { createFolderPages, displayEntry, entryVisual, fileSides, folderMarkSide, folderRows, folderRowState, folderStates, marksForScan, missingFolderPage, opensDirectory, type FolderPage, type FolderState } from "./folderEntry";
import { Icon } from "./ui/Icon";

export type FileState =
  | "same"
  | "same-filtered"
  | "modified"
  | "new"
  | "missing"
  | "error"
  | "type-conflict";

export interface EntryInfo {
  size: number;
  mtime_ms: number;
  mode: number;
  is_symlink: boolean;
  link_target: string | null;
  kind: "file" | "directory" | "symlink" | "other";
}

export interface FolderNode {
  id: number;
  parent: number | null;
  name: string;
  path: string;
  side_paths?: (string | null)[];
  is_dir: boolean;
  entries: (EntryInfo | null)[];
  states: FileState[];
  tree_states?: number;
  children: number[];
  error: string | null;
}

export interface FolderCounts {
  files: number;
  dirs: number;
  same: number;
  modified: number;
  comparable_modified: number;
  new: number;
  missing: number;
  errors: number;
  type_conflicts: number;
}

export interface FolderSummary {
  sessionId: number;
  scanRevision: number;
  roots: string[];
  archive_sides: number[];
  root: number;
  children: FolderNode[];
  child_count: number;
  counts: FolderCounts;
  state_counts?: Record<RowState, number>;
  flat_state_counts?: Record<RowState, number>;
  node_count: number;
  elapsed_ms: number;
  total_ms: number;
  readonly: boolean;
  temporary_roots: boolean;
  problems: string[];
  action_error: string | null;
}


const ROW_HEIGHT = 36;
const OVERSCAN = 10;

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
  onOpenPaths(paths: string[], source: FolderSummary): Promise<boolean>;
  onNotice(message: string | null): void;
  onUpdate(summary: FolderSummary): void;
  display: FolderDisplay;
}

type RowState = FolderState;

export function folderRef(summary: FolderSummary) {
  return { sessionId: summary.sessionId, scanRevision: summary.scanRevision };
}

export async function openFolderBatch(
  summary: FolderSummary,
  marked: number[] | null,
  current: () => boolean,
  open: FolderViewProps["onOpenPaths"],
  notice: FolderViewProps["onNotice"],
  t: ReturnType<typeof useI18n>["t"],
  opened?: number[],
) {
  const batch = await invoke<{ total: number; limit: number; comparisons: [number, string[]][] }>(
    "folder_comparison_batch", { ...folderRef(summary), marked },
  );
  if (!current()) return;
  if (batch.total > batch.limit) {
    notice(t("{count} differing files is too many to open at once (limit {limit})", { count: batch.total, limit: batch.limit }));
    return;
  }
  for (const [id, paths] of batch.comparisons) {
    if (!await open(paths, summary)) return;
    opened?.push(id);
  }
  notice(batch.total
    ? t("Opened {count} differing file comparison(s)", { count: batch.total })
    : t("No differing files to compare"));
}

const STATE_ICON: Record<FileState, string> = {
  same: "=", "same-filtered": "≈", modified: "±", new: "+", missing: "−", error: "!", "type-conflict": "≠",
};

function rootName(path: string) {
  return path.split(/[\\/]/).filter(Boolean).pop() ?? path;
}

export function FolderView({ summary, onOpenPaths, onNotice, onUpdate, display }: FolderViewProps) {
  const { t, tp } = useI18n();
  const [expanded, setExpanded] = useState<Set<number>>(() => new Set());
  const [selected, setSelected] = useState<number | null>(null);
  const [selectedSide, setSelectedSide] = useState<number | null>(null);
  const [query, setQuery] = useState(() => createFolderPages(summary, new Set(folderStates)));
  const currentQuery = useRef(query);
  const visibleStates = query.visible;
  const [loading, setLoading] = useState<number | null>(null);
  const [version, setVersion] = useState(0);
  const marks = marksForScan(summary);
  const marked = useSyncExternalStore(marks.subscribe, marks.snapshot);
  const [flat, setFlat] = useState(false);
  const [pendingAction, setPendingAction] = useState<{
    node: FolderNode; side: number; destination?: number; source: string; target: string | null; overwrite: boolean; confirmationId: number;
  } | null>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [viewport, setViewport] = useState(600);
  const [scrollbarWidth, setScrollbarWidth] = useState(0);
  const [busy, setBusy] = useState(false);
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const mounted = useRef(true);
  const flatKey = -1;
  const flatLoading = loading === flatKey;

  useEffect(() => {
    mounted.current = true;
    const element = scrollRef.current;
    if (!element) return;
    const measure = () => {
      setViewport(element.clientHeight);
      setScrollbarWidth(element.offsetWidth - element.clientWidth);
    };
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    measure();
    return () => { mounted.current = false; observer.disconnect(); };
  }, []);

  const root = flat ? flatKey : summary.root;
  const rows = useMemo(() => folderRows(query.pages, root, flat, summary.roots.length,
    expanded, visibleStates), [query, root, flat, summary.roots.length, expanded, visibleStates, version]);
  const needsPage = missingFolderPage(query, root, flat, expanded, rows);

  useEffect(() => {
    if (needsPage !== undefined && loading === null && !busy) void loadPage(needsPage, 0);
  }, [query, needsPage, loading, busy]);

  async function loadPage(parent: number, offset: number): Promise<boolean> {
    if (currentQuery.current !== query || query.inFlight !== null || !query.mask) return false;
    query.inFlight = parent;
    setLoading(parent);
    const isCurrent = () => mounted.current && currentQuery.current === query;
    try {
      const page = await invoke<FolderPage>(parent === flatKey ? "folder_flat" : "folder_children", {
        ...folderRef(summary), parent, offset, stateMask: query.mask,
      });
      if (!isCurrent()) return false;
      const previous = offset ? query.pages.get(parent)?.rows ?? [] : [];
      query.pages.set(parent, { ...page, rows: [...previous, ...page.rows] });
      query.initialErrors.delete(parent);
      setVersion((value) => value + 1);
      return true;
    } catch (error) {
      if (isCurrent()) {
        if (offset === 0) query.initialErrors.add(parent);
        onNotice(String(error));
      }
      return false;
    } finally {
      query.inFlight = null;
      if (isCurrent()) setLoading(null);
    }
  }

  function resetScroll() {
    setScrollTop(0);
    if (scrollRef.current) scrollRef.current.scrollTop = 0;
  }

  function toggleFlat() {
    if (busy || pendingAction) return;
    setFlat((current) => !current);
    resetScroll();
  }

  async function toggle(node: FolderNode) {
    if (!node.is_dir || currentQuery.current !== query) return;
    if (!expanded.has(node.id) && !query.pages.has(node.id) && !(await loadPage(node.id, 0))) return;
    setExpanded((previous) => {
      const next = new Set(previous);
      if (next.has(node.id)) next.delete(node.id);
      else next.add(node.id);
      return next;
    });
  }

  function pathsFor(node: FolderNode, sides: number[]) {
    return Promise.all(sides.map((side) => invoke<string>("folder_path", {
      ...folderRef(summary), nodeId: node.id, side,
    })));
  }

  async function activate(node: FolderNode, side: number | null) {
    if (busy || currentQuery.current !== query) return;
    if (opensDirectory(node, side)) {
      if (flat) onNotice(t("Switch to tree view to expand a folder."));
      else await toggle(node);
      return;
    }
    const sides = fileSides(node);
    if (sides.length < 2) {
      onNotice(t("{name} needs two regular files to compare", { name: displayEntry(node, side).name }));
      return;
    }
    try {
      const paths = await pathsFor(node, sides);
      if (mounted.current && currentQuery.current === query) await onOpenPaths(paths, summary);
    } catch (error) {
      if (mounted.current && currentQuery.current === query) onNotice(String(error));
    }
  }

  const start = Math.max(0, Math.floor(scrollTop / ROW_HEIGHT) - OVERSCAN);
  const end = Math.min(rows.length, Math.ceil((scrollTop + viewport) / ROW_HEIGHT) + OVERSCAN);
  const renderedRows = rows.slice(start, end);
  const tabRow = renderedRows.find(row => row.node && row.node.id === selected)
    ?? renderedRows.find(row => row.node);
  const sides = summary.roots.length;
  const filterCounts = flat ? summary.flat_state_counts ?? summary.state_counts : summary.state_counts;
  const selectedNode = rows.find((row) => row.node?.id === selected)?.node ?? null;
  const selectedEntry = selectedNode && displayEntry(selectedNode, selectedSide);

  function writeError(error: unknown) {
    const message = String(error);
    return Object.prototype.hasOwnProperty.call(zh, message) ? t(message) : message;
  }

  async function requestAction(side: number, destination?: number) {
    if (!selectedNode || busy || currentQuery.current !== query || summary.readonly || !canWriteFolderEntry(selectedNode, side, destination)) return;
    setBusy(true);
    try {
      const preview = await invoke<{ source: string; target: string | null; overwrite: boolean; confirmationId: number }>("folder_preview", {
        ...folderRef(summary), nodeId: selectedNode.id, side, destination,
      });
      if (mounted.current) setPendingAction({ ...preview, node: selectedNode, side, destination });
    } catch (error) {
      if (mounted.current) onNotice(writeError(error));
    } finally {
      setBusy(false);
    }
  }

  function requestDelete() {
    if (selectedSide !== null) void requestAction(selectedSide);
  }

  async function confirmAction() {
    if (!pendingAction || busy) return;
    const { node, side, destination, overwrite, confirmationId } = pendingAction;
    setPendingAction(null);
    setBusy(true);
    try {
      const next = await invoke<FolderSummary>(destination === undefined ? "folder_delete" : "folder_copy", {
        ...folderRef(summary), nodeId: node.id, side, fromSide: side, toSide: destination, overwrite, confirmationId,
      });
      onUpdate(next);
      if (mounted.current) onNotice(next.action_error ? writeError(next.action_error) : (destination === undefined
        ? t("Moved {name} to the trash", { name: displayEntry(node, side).name })
        : t("Copied {name}", { name: displayEntry(node, side).name })));
    } catch (error) {
      if (mounted.current) onNotice(writeError(error));
    } finally {
      setBusy(false);
    }
  }

  function toggleMark(node: FolderNode) {
    if (folderMarkSide(node) < 0) return;
    marks.toggle(node.id);
  }

  async function compareBatch(selection: number[] | null) {
    if (busy || currentQuery.current !== query) return;
    setBusy(true);
    const opened: number[] = [];
    try {
      await openFolderBatch(summary, selection, () => mounted.current && currentQuery.current === query,
        onOpenPaths, onNotice, t, opened);
    } catch (error) {
      onNotice(String(error));
    } finally {
      if (selection) marks.remove(opened);
      setBusy(false);
    }
  }

  function toggleState(state: RowState) {
    const next = new Set(currentQuery.current.visible);
    if (next.has(state)) next.delete(state);
    else next.add(state);
    applyStates(next);
  }

  function applyStates(next: Set<RowState>) {
    if (busy || pendingAction) return;
    const replacement = createFolderPages(summary, next);
    if (replacement.mask === currentQuery.current.mask) return;
    currentQuery.current = replacement;
    setQuery(replacement);
    setLoading(null);
    resetScroll();
  }

  return (
    <div className="folder" data-sides={sides} style={{
      "--folder-row-height": ROW_HEIGHT + "px",
      "--folder-scrollbar-width": scrollbarWidth + "px",
    } as CSSProperties}>
      <div className="folder-actions">
        <IconButton
          icon="arrow-left"
          size="sm"
          label={t("← Copy")}
          title={t("← Copy")}
          disabled={summary.readonly || busy || sides !== 2 || !canWriteFolderEntry(selectedNode, 1, 0)}
          onClick={() => void requestAction(1, 0)}
        />
        <IconButton
          icon="arrow-right"
          size="sm"
          label={t("Copy →")}
          title={t("Copy →")}
          disabled={summary.readonly || busy || sides !== 2 || !canWriteFolderEntry(selectedNode, 0, 1)}
          onClick={() => void requestAction(0, 1)}
        />
        <IconButton
          icon="trash"
          size="sm"
          label={t("Delete")}
          title={t("Delete")}
          disabled={summary.readonly || busy || !canWriteFolderEntry(selectedNode, selectedSide)}
          onClick={requestDelete}
        />
        <span className="actionbar-sep" />
        <button
          type="button"
          className="text-button"
          disabled={marked.size === 0 || busy}
          onClick={() => void compareBatch([...marked.keys()])}
        >
          {t("Compare marked ({count})", { count: marked.size })}
        </button>
        <button
          type="button"
          className="btn-primary"
          disabled={busy || summary.counts.comparable_modified === 0}
          onClick={() => void compareBatch(null)}
        >
          {t("Compare differing ({count})", { count: summary.counts.comparable_modified })}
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
            if (id === "clear") marks.clear();
            if (id === "flat") void toggleFlat();
          }}
        />
        <span className="actionbar-spacer" />
        <div className="folder-filters" aria-label={t("Show")}>
        {folderStates
          .filter((state) => state !== "error" && state !== "type-conflict" || summary.counts.errors > 0 || summary.counts.type_conflicts > 0)
          .map((state) => (
          <button
            type="button"
            key={state}
            disabled={busy || pendingAction !== null}
            className={`state-toggle filter-${state}${visibleStates.has(state) ? " active" : ""}`}
            aria-pressed={visibleStates.has(state)}
            onClick={() => toggleState(state)}
          >
            <span className="filter-symbol" aria-hidden="true">{STATE_ICON[state]}</span>
            {t(state === "type-conflict" ? "Type conflict" : state)}<span className="filter-count">{
              filterCounts?.[state] ?? (state === "type-conflict" ? summary.counts.type_conflicts
                : state === "error" ? summary.counts.errors : summary.counts[state])
            }</span>
          </button>
        ))}
        </div>
        {selectedEntry && (
          <span className="folder-selection" title={selectedEntry.path}>
            {selectedEntry.name}
          </span>
        )}
      </div>
      {summary.problems.length > 0 && (
        <div className="scan-notice" role="status">
          <strong>{t("Incomplete scan — file operations are disabled")}</strong>
          <span title={summary.problems.join("\n")}>{summary.problems[0]}</span>
        </div>
      )}
      <div className="folder-head">
        {summary.roots.map((root, index) => (
          <div className="folder-root" key={root + index} title={root}>
            <span className="folder-root-icon" role="img" aria-label={t(summary.archive_sides.includes(index) ? "Archive" : "Folder")}>
              <Icon name={summary.archive_sides.includes(index) ? "archive" : "folder"} size={20} />
            </span>
            <div className="folder-root-copy">
              <div className="folder-root-title"><span className="folder-side-label">{t(index === 0 ? "Left" : index === sides - 1 ? "Right" : "Middle")}</span>
                <strong>{rootName(root)}</strong></div>
              <span className="folder-root-path">{root}</span>
            </div>
          </div>
        ))}
      </div>
      <div className="folder-head folder-column-head">
        {summary.roots.map((root, index) => (
          <div className="folder-columns" key={`cols-${root}-${index}`}>
            <span className="folder-column-name">{t("Name")}<span className="folder-name-mode">{t(flat ? "Flatten" : "Tree")}</span></span>
            <span className="folder-column-state">{t("Status")}</span>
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
        {rows.length === 0 && query.initialErrors.has(root) && <div className="folder-empty">
          <button className="workspace-tool" disabled={loading !== null} onClick={() => void loadPage(root, 0)}>{t("Retry")}</button>
        </div>}
        {rows.length === 0 && !query.initialErrors.has(root) && needsPage !== undefined && <div className="folder-empty" role="status">
          <span>{t("Loading…")}</span>
        </div>}
        {rows.length === 0 && !query.initialErrors.has(root) && needsPage === undefined && <div className="folder-empty">
          <Icon name="folder" size={32} />
          <strong>{t("No entries to display")}</strong>
          <span>{t("Choose another status filter to see more entries.")}</span>
          <button className="workspace-tool" onClick={() => applyStates(new Set(folderStates))}>{t("Show all entries")}</button>
        </div>}
        <div
          className="folder-rows"
          style={{ height: rows.length * ROW_HEIGHT }}
        >
          {renderedRows.map((row, offset) => {
            const { node, depth } = row;
            if (!node) return (
              <div className="folder-row folder-more" key={"more-" + row.parent}
                style={{ top: (start + offset) * ROW_HEIGHT, paddingLeft: 12 + depth * 18 }}>
                <button type="button" disabled={loading !== null} onClick={() => void loadPage(row.parent, row.offset)}>
                  {t("Load more rows")}
                </button>
              </div>
            );
            const isSelected = selected === node.id;
            const overallState = folderRowState(node.states, sides);
            const markSide = folderMarkSide(node);
            return (
              <div
                className={`folder-row${node.is_dir ? " folder-directory-row" : ""}${isSelected ? " selected" : ""}`}
                key={node.id}
                data-node-id={node.id}
                data-row-state={overallState}
                aria-label={`${node.name}, ${t(overallState)}`}
                tabIndex={row === tabRow ? 0 : -1}
                style={{ top: (start + offset) * ROW_HEIGHT }}
                onClick={() => {
                  if (busy) return;
                  setSelected(node.id);
                  const firstPresent = node.entries.findIndex((entry) => entry !== null);
                  setSelectedSide(firstPresent < 0 ? null : firstPresent);
                }}
                onKeyDown={(event) => {
                  if (event.key === "Enter" && event.target === event.currentTarget) void activate(node, isSelected ? selectedSide : null);
                }}
              >
                {Array.from({ length: sides }, (_, side) => {
                  const entry = node.entries[side] ?? null;
                  const state = node.states[side] ?? "missing";
                  const kind = entry?.kind ?? (node.is_dir ? "directory" : "file");
                  const { name, path } = displayEntry(node, side);
                  const visual = entryVisual(name, kind, !flat && expanded.has(node.id));
                  const indent = flat ? 0 : Math.min(depth, 10) * 18;
                  const stateLabel = t(state === "error" ? "error" : !entry ? "missing here" : state === "type-conflict" ? "Type conflict" : state);
                  return (
                    <div
                      className={`folder-cell state-${state}${selectedSide === side && isSelected ? " active-side" : ""}`}
                      key={side}
                      data-kind={entry?.kind ?? "missing"}
                      onDoubleClick={() => void activate(node, side)}
                      onClick={(event) => {
                        event.stopPropagation();
                        if (busy) return;
                        setSelected(node.id);
                        setSelectedSide(side);
                      }}
                      title={
                        entry
                          ? `${path}${entry.kind === "directory" ? "/" : ""}\n${t(entry.kind === "directory" ? "Folder" : entry.kind === "symlink" ? "Symbolic link" : "File")} · ${t(state)}\n${formatSize(
                              entry.size,
                            )}\n${formatMode(
                              entry.mode,
                              entry.kind === "directory",
                              entry.is_symlink,
                            )}\n${formatMtime(entry.mtime_ms, display.isoDates)}`
                          : node.error ?? `${node.path} (${t("missing here")})`
                      }
                    >
                      <span className="folder-mark-slot">
                      {side === markSide ? (
                          <button
                            type="button"
                            className={`folder-mark${marked.has(node.id) ? " on" : ""}`}
                            title={t("Mark this file for comparison")}
                            aria-label={t("Mark this file for comparison")}
                            aria-pressed={marked.has(node.id)}
                            onDoubleClick={event => event.stopPropagation()}
                            onClick={(event) => {
                              event.stopPropagation();
                              if (event.detail <= 1) toggleMark(node);
                            }}
                          >
                            {marked.has(node.id) && <Icon name="check" size={12} />}
                          </button>
                      ) : null}
                      </span>
                      <div className="folder-item" style={{ paddingInlineStart: indent }}>
                        {indent > 0 && <span className="folder-guides" style={{ width: indent }} aria-hidden="true" />}
                          {entry?.kind === "directory" && !flat ? (
                            <button
                              type="button"
                              className="folder-caret"
                              aria-expanded={expanded.has(node.id)}
                              aria-label={t(expanded.has(node.id) ? "Collapse {name}" : "Expand {name}", { name })}
                              onDoubleClick={event => event.stopPropagation()}
                              onClick={(event) => {
                                event.stopPropagation();
                                if (event.detail <= 1) void toggle(node);
                              }}
                            >
                              {loading === node.id
                                ? "…"
                                : <Icon name={expanded.has(node.id) ? "chevron-down" : "chevron-right"} size={14} />}
                            </button>
                          ) : (
                            <span className="folder-caret" />
                          )}
                          <span className={`folder-entry-icon kind-${visual.tone}`} aria-hidden="true"><Icon name={visual.icon} size={19} /></span>
                          <span className="folder-item-copy">
                            <span className="folder-name" title={path}>{name}</span>
                            {flat && path.includes("/") && <span className="folder-relative-path">{path}</span>}
                          </span>
                          {(kind === "directory" || kind === "symlink" || overallState === "type-conflict") && entry
                            && <span className="folder-kind-label">{t(kind === "directory" ? "Folder" : kind === "symlink" ? "Link" : "File")}</span>}
                      </div>
                      <span className="folder-state-badge" title={stateLabel} aria-label={stateLabel}>
                        <span className="folder-state-symbol" aria-hidden="true">{STATE_ICON[state]}</span>
                        <span className="folder-state-text">{stateLabel}</span>
                      </span>
                      <span className="folder-size">{entry && entry.kind !== "directory" ? formatSize(entry.size) : "—"}</span>
                          {display.showPermissions && (
                            <span className="folder-perm">
                              {entry ? formatMode(
                                entry.mode,
                                entry.kind === "directory",
                                entry.is_symlink,
                              ) : "—"}
                            </span>
                          )}
                      <span className="folder-mtime">{entry ? formatMtime(entry.mtime_ms, display.isoDates) : "—"}</span>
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
              modified: filterCounts?.modified ?? summary.counts.modified,
              new: filterCounts?.new ?? summary.counts.new,
              missing: filterCounts?.missing ?? summary.counts.missing,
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
      {pendingAction && (
        <Modal title={pendingAction.target ? t("Copy entry") : t("Move to trash")} onClose={() => setPendingAction(null)}>
          <p>{pendingAction.target
            ? t(pendingAction.overwrite ? "Replace the entry at this destination?" : "Copy to this destination?")
            : t("Move this path to the trash?")}</p>
          <p className="operation-path">{pendingAction.source}</p>
          {pendingAction.target && <p className="operation-path">→ {pendingAction.target}</p>}
          <div className="close-actions">
            <button autoFocus onClick={() => setPendingAction(null)}>{t("Cancel")}</button>
            <button className={pendingAction.overwrite || !pendingAction.target ? "danger" : "btn-primary"} onClick={() => void confirmAction()}>
              {pendingAction.target ? t("Copy") : t("Move to trash")}
            </button>
          </div>
        </Modal>
      )}
    </div>
  );
}
