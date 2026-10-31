import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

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
}

interface Row {
  node: FolderNode;
  depth: number;
}

const ROW_HEIGHT = 22;
const OVERSCAN = 10;

function formatSize(size: number): string {
  if (size < 1024) return `${size} B`;
  if (size < 1024 * 1024) return `${(size / 1024).toFixed(1)} KB`;
  if (size < 1024 * 1024 * 1024) return `${(size / 1024 / 1024).toFixed(1)} MB`;
  return `${(size / 1024 / 1024 / 1024).toFixed(1)} GB`;
}

function formatMtime(ms: number): string {
  if (!ms) return "";
  const date = new Date(ms);
  return Number.isNaN(date.getTime()) ? "" : date.toLocaleString();
}

interface FolderViewProps {
  summary: FolderSummary;
  onOpenPair(left: string, right: string): void;
  onNotice(message: string | null): void;
}

export function FolderView({ summary, onOpenPair, onNotice }: FolderViewProps) {
  const [expanded, setExpanded] = useState<Set<number>>(() => new Set());
  const [selected, setSelected] = useState<number | null>(null);
  const [loading, setLoading] = useState<number | null>(null);
  const [version, setVersion] = useState(0);
  const [scrollTop, setScrollTop] = useState(0);
  const [viewport, setViewport] = useState(600);
  const cache = useRef(new Map<number, FolderNode[]>());
  const scrollRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    cache.current = new Map();
    setExpanded(new Set());
    setSelected(null);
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
    const out: Row[] = [];
    const walk = (nodes: FolderNode[], depth: number) => {
      for (const node of nodes) {
        out.push({ node, depth });
        if (node.is_dir && expanded.has(node.id)) {
          const children = cache.current.get(node.id);
          if (children) walk(children, depth + 1);
        }
      }
    };
    walk(summary.children, 0);
    return out;
  }, [summary, expanded, version]);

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
        sides
          .slice(0, 2)
          .map((side) =>
            invoke<string>("folder_path", { nodeId: node.id, side }),
          ),
      );
      onOpenPair(paths[0], paths[1]);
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

  return (
    <div className="folder">
      <div className="folder-head">
        {summary.roots.map((root, index) => (
          <div className="folder-root" key={root + index} title={root}>
            {root}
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
                onClick={() => setSelected(node.id)}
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
                      title={
                        entry
                          ? `${node.path}${node.is_dir ? "/" : ""}\n${formatSize(
                              entry.size,
                            )}\n${formatMtime(entry.mtime_ms)}`
                          : `${node.path} (missing here)`
                      }
                    >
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
                          <span className="folder-name">{node.name}</span>
                          {!node.is_dir && (
                            <span className="folder-size">
                              {formatSize(entry.size)}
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
          {summary.counts.files} files · {summary.counts.modified} modified ·{" "}
          {summary.counts.new} new · {summary.counts.missing} missing
          {summary.counts.errors ? ` · ${summary.counts.errors} errors` : ""}
        </span>
        <span className="folder-timing">
          {summary.node_count} entries · {summary.elapsed_ms} ms
        </span>
      </div>
    </div>
  );
}
