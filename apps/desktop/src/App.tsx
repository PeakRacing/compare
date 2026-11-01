import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open, save } from "@tauri-apps/plugin-dialog";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import { EditorState, type Text } from "@codemirror/state";
import { EditorView, keymap } from "@codemirror/view";
import {
  openSearchPanel,
  search,
  searchKeymap,
} from "@codemirror/search";
import {
  defaultKeymap,
  history,
  historyKeymap,
} from "@codemirror/commands";
import {
  defaultFolderDisplay,
  FolderView,
  type FolderDisplay,
  type FolderSummary,
} from "./FolderView";
import { VcView, type VcEntry, type VcStatus } from "./VcView";
import { ImagePairView, type ImageInfo } from "./ImageView";
import { PatchDialog } from "./PatchDialog";
import { HelpDialog } from "./HelpDialog";
import {
  HomeComposer,
  slotFamily,
  type PickMode,
  type SlotKind,
  type SlotValue,
} from "./HomeComposer";
import { useI18n } from "./i18n";
import { Icon } from "./ui/Icon";
import { IconButton } from "./ui/IconButton";
import { Menu } from "./ui/Menu";
import { Popover } from "./ui/Popover";

type ScanOptions = {
  ignore_case: boolean;
  ignore_symlinks: boolean;
  shallow: boolean;
  time_resolution_ms: number;
  max_entries: number;
  excludes: string[];
};

type LaunchComparison = {
  paths: string[];
  labels: string[];
  output: string | null;
  autoMerge: boolean;
  autoCompare: boolean;
};

type LaunchSpec = {
  comparisons: LaunchComparison[];
  blank: boolean;
  comparisonFile: string | null;
};

type SavedComparison = {
  kind: string;
  paths: string[];
};

const defaultFolderOptions: ScanOptions = {
  ignore_case: false,
  ignore_symlinks: false,
  shallow: false,
  time_resolution_ms: 100,
  max_entries: 200_000,
  excludes: [],
};

function loadCompareOptions(): { ignoreBlank: boolean; textFilters: string } {
  try {
    const stored = window.localStorage.getItem("ccmp.compareOptions");
    if (stored) {
      const parsed = JSON.parse(stored) as {
        ignoreBlank?: boolean;
        textFilters?: string;
      };
      return {
        ignoreBlank: parsed.ignoreBlank === true,
        textFilters: typeof parsed.textFilters === "string" ? parsed.textFilters : "",
      };
    }
  } catch {
    // Ignore malformed stored preferences.
  }
  return { ignoreBlank: false, textFilters: "" };
}

function loadFolderOptions(): ScanOptions {
  try {
    const stored = window.localStorage.getItem("ccmp.folderOptions");
    if (stored) {
      return { ...defaultFolderOptions, ...(JSON.parse(stored) as Partial<ScanOptions>) };
    }
  } catch {
    // Ignore malformed stored preferences.
  }
  return defaultFolderOptions;
}

function loadFolderDisplay(): FolderDisplay {
  try {
    const stored = window.localStorage.getItem("ccmp.folderDisplay");
    if (stored) {
      return {
        ...defaultFolderDisplay,
        ...(JSON.parse(stored) as Partial<FolderDisplay>),
      };
    }
  } catch {
    // Ignore malformed stored preferences.
  }
  return defaultFolderDisplay;
}

function parseFilterList(text: string): string[] {
  return text
    .split(",")
    .map((item) => item.trim())
    .filter(Boolean);
}

import {
  computeInlineMarks,
  defaultViewOptions,
  editableCompartment,
  editorPhrases,
  highlightCompartment,
  highlightExtension,
  languageCompartment,
  loadLanguageFor,
  paneExtensions,
  phrasesCompartment,
  themeCompartment,
  themeExtension,
  setCharMarks,
  setAlignSpacers,
  setFindMarks,
  setHighlights,
  viewOptionExtensions,
  viewOptionsCompartment,
  type AlignSpacer,
  type CharMark,
  type ChangeKind,
  type Chunk,
  type DiffResult,
  type DocMeta,
  type DocView,
  type Edit,
  type EditResult,
  type Highlight,
  type MergeChunk,
  type PairView,
  type ResolvedTheme,
  type SyncPoint,
  type TripleDiff,
  type TripleView,
  type ViewOptions,
} from "./diff";

type PaneSide = "left" | "right" | "local" | "merged" | "remote";

type FindHit = { side: PaneSide; from: number; to: number };
type Mode = "pair" | "triple" | "folder" | "vc" | "image";

type AskPrompt = {
  title: string;
  body: string;
  confirmLabel: string;
  onConfirm: () => void;
};

type ConsoleEntry = {
  at: number;
  level: "info" | "error";
  message: string;
};

type TabSnapshot = {
  id: number;
  title: string;
  mode: Mode;
  pair: PairView | null;
  triple: TripleView | null;
  folder: FolderSummary | null;
  vc: VcStatus | null;
  images: ImagePair | null;
  paneLabels: Partial<Record<PaneSide, string>>;
  syncPoints: SyncPoint[];
  consoleEntries: ConsoleEntry[];
  consoleOpen: boolean;
  leftPath: string | null;
  rightPath: string | null;
  localPath: string | null;
  mergedPath: string | null;
  remotePath: string | null;
  cursors: Partial<Record<PaneSide, Cursor>>;
  activeChange: number;
  activeSide: PaneSide;
  elapsed: number | null;
};

type RecentEntry = {
  kind: "pair" | "triple" | "folder" | "vc" | "image";
  paths: string[];
  at: number;
};

const RECENT_KEY = "ccmp.recent";
const RECENT_LIMIT = 10;
const SYNC_ANCHOR = 0.5;
const CONSOLE_LIMIT = 200;

function recentKey(entry: RecentEntry): string {
  return `${entry.kind}:${entry.paths.join("|")}`;
}

function pathName(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).pop() ?? path;
}

function recentLabel(entry: RecentEntry): string {
  const names = entry.paths.map(pathName).join(" vs ");
  return `${names} · ${entry.kind}`;
}

type LineSpan = { from: [number, number]; to: [number, number] };

function chunkSpan(chunk: Chunk | MergeChunk, side: PaneSide): [number, number] {
  if ("base_start" in chunk) {
    return side === "left"
      ? [chunk.base_start, chunk.base_end]
      : [chunk.target_start, chunk.target_end];
  }
  if (side === "local") return [chunk.local_start, chunk.local_end];
  if (side === "remote") return [chunk.remote_start, chunk.remote_end];
  return [chunk.merged_start, chunk.merged_end];
}

/** A vertical gap that keeps the panes aligned when one side has more lines. */
type AlignGap = { line: number; lines: number; kind: ChangeKind };

/**
 * For every changed chunk, the pane with fewer lines gets a gap so that the
 * chunk occupies the same vertical space in every pane. This is what makes
 * the two (or three) editors line up like Meld/VS Code instead of drifting.
 */
function alignGapsFor(
  chunks: Array<Chunk | MergeChunk>,
  sides: PaneSide[],
  side: PaneSide,
): AlignGap[] {
  const gaps: AlignGap[] = [];
  for (const chunk of chunks) {
    if (chunk.kind === "equal") continue;
    let longest = 0;
    for (const other of sides) {
      const [start, end] = chunkSpan(chunk, other);
      longest = Math.max(longest, end - start);
    }
    const [start, end] = chunkSpan(chunk, side);
    const missing = longest - (end - start);
    if (missing > 0) gaps.push({ line: start, lines: missing, kind: chunk.kind });
  }
  return gaps;
}

/** A fractional band in the pane overview strip. */
type OverviewMark = { from: number; to: number; kind: string };

/** Build the change bands for one pane, as fractions of its line count. */
function overviewMarks(
  chunks: Array<Chunk | MergeChunk>,
  side: PaneSide,
  lineCount: number,
): OverviewMark[] {
  if (lineCount <= 0) return [];
  const marks: OverviewMark[] = [];
  for (const chunk of chunks) {
    if (chunk.kind === "equal") continue;
    const [start, end] = chunkSpan(chunk, side);
    const from = Math.max(0, Math.min(1, start / lineCount));
    const to = Math.max(0, Math.min(1, end / lineCount));
    if (to - from < 0.0015) {
      // Keep one-line changes visible in short files.
      marks.push({ from, to: Math.min(1, from + 0.0015), kind: chunk.kind });
    } else {
      marks.push({ from, to, kind: chunk.kind });
    }
  }
  return marks;
}

/** Map a 1-based line through diff chunks, preserving position within a change. */
function mapLineThroughSpans(line: number, spans: LineSpan[]): number {
  const index = line - 1;
  for (const span of spans) {
    const [fromStart, fromEnd] = span.from;
    const [toStart, toEnd] = span.to;
    if (index < fromStart || index >= fromEnd) continue;
    const fromLength = fromEnd - fromStart;
    const toLength = toEnd - toStart;
    if (fromLength <= 0 || toLength <= 0) return Math.max(1, toStart + 1);
    const offset = Math.floor(((index - fromStart) / fromLength) * toLength);
    return toStart + Math.min(toLength - 1, Math.max(0, offset)) + 1;
  }
  // Past the final chunk: preserve the equal-gap offset from the nearest boundary.
  const last = spans[spans.length - 1];
  if (last) {
    return Math.max(1, line + (last.to[1] - last.from[1]));
  }
  return line;
}

function loadRecent(): RecentEntry[] {
  try {
    const stored = window.localStorage.getItem(RECENT_KEY);
    if (!stored) return [];
    const parsed = JSON.parse(stored) as RecentEntry[];
    return Array.isArray(parsed) ? parsed.slice(0, RECENT_LIMIT) : [];
  } catch {
    return [];
  }
}
type ImagePair = { left: ImageInfo; right: ImageInfo; elapsed_ms: number };

function isImagePath(path: string): boolean {
  return /\.(png|jpe?g|gif|webp|bmp|tiff?|ico)$/i.test(path);
}

type VcCompare = {
  kind: string;
  pair: PairView | null;
  triple: TripleView | null;
};

const PAIR_SIDES: PaneSide[] = ["left", "right"];
const TRIPLE_SIDES: PaneSide[] = ["local", "merged", "remote"];

function lineStartPos(doc: Text, line: number): number {
  return line >= doc.lines ? doc.length : doc.line(line + 1).from;
}

function lineRangeText(doc: Text, start: number, end: number): string {
  return doc.sliceString(lineStartPos(doc, start), lineStartPos(doc, end));
}

function pairHighlights(chunks: Chunk[], side: "left" | "right"): Highlight[] {
  const out: Highlight[] = [];
  for (const chunk of chunks) {
    if (chunk.kind === "equal") continue;
    if (side === "left") {
      if (chunk.kind === "insert") continue;
      if (chunk.base_start < chunk.base_end) {
        out.push({
          kind: chunk.kind,
          start: chunk.base_start,
          end: chunk.base_end,
        });
      }
    } else {
      if (chunk.kind === "delete") continue;
      if (chunk.target_start < chunk.target_end) {
        out.push({
          kind: chunk.kind,
          start: chunk.target_start,
          end: chunk.target_end,
        });
      }
    }
  }
  return out;
}

function mapLine(chunks: Chunk[], line: number, from: "base" | "target"): number {
  let delta = 0;
  for (const chunk of chunks) {
    const fromStart = from === "base" ? chunk.base_start : chunk.target_start;
    const fromEnd = from === "base" ? chunk.base_end : chunk.target_end;
    const toStart = from === "base" ? chunk.target_start : chunk.base_start;
    const toEnd = from === "base" ? chunk.target_end : chunk.base_end;
    if (line < fromStart) break;
    if (line < fromEnd) return toStart;
    delta += toEnd - toStart - (fromEnd - fromStart);
  }
  return line + delta;
}

function tripleHighlights(
  chunks: MergeChunk[],
  side: "local" | "merged" | "remote",
): Highlight[] {
  const out: Highlight[] = [];
  for (const chunk of chunks) {
    if (chunk.kind === "equal") continue;
    const [start, end] =
      side === "local"
        ? [chunk.local_start, chunk.local_end]
        : side === "merged"
          ? [chunk.merged_start, chunk.merged_end]
          : [chunk.remote_start, chunk.remote_end];
    if (start < end) out.push({ kind: chunk.kind, start, end });
  }
  return out;
}

function patchDoc(
  doc: DocView,
  docId: number,
  patch: Partial<DocView>,
): DocView {
  return doc.docId === docId ? { ...doc, ...patch } : doc;
}

interface Resync {
  docId: number;
  token: number;
  text: string;
}

interface Cursor {
  line: number;
  column: number;
}

interface PaneProps {
  doc: DocView | null;
  highlights: Highlight[];
  charMarks: CharMark[];
  overview: OverviewMark[];
  alignGaps: AlignGap[];
  side: PaneSide;
  resync: Resync | null;
  viewOptions: ViewOptions;
  theme: ResolvedTheme;
  onReady(view: EditorView | null): void;
  onEdits(docId: number, edits: Edit[]): void;
  onFocus(side: PaneSide): void;
  onCursor(side: PaneSide, line: number, column: number): void;
}

function DiffPane({
  doc,
  highlights,
  charMarks,
  overview,
  alignGaps,
  side,
  resync,
  viewOptions,
  theme,
  onReady,
  onEdits,
  onFocus,
  onCursor,
}: PaneProps) {
  const { t, locale } = useI18n();
  const hostRef = useRef<HTMLDivElement>(null);
  const viewRef = useRef<EditorView | null>(null);
  const suppressEdits = useRef(false);
  const onEditsRef = useRef(onEdits);
  const onReadyRef = useRef(onReady);
  const onFocusRef = useRef(onFocus);
  const onCursorRef = useRef(onCursor);
  const viewOptionsRef = useRef(viewOptions);
  onEditsRef.current = onEdits;
  onReadyRef.current = onReady;
  onFocusRef.current = onFocus;
  onCursorRef.current = onCursor;
  viewOptionsRef.current = viewOptions;

  useEffect(() => {
    if (!hostRef.current || !doc) return;
    const view = new EditorView({
      state: EditorState.create({
        doc: doc.text,
        extensions: [
          ...paneExtensions(
            doc.readonly,
            viewOptionsRef.current,
            locale,
            theme,
          ),
          history(),
          search({ top: true }),
          keymap.of([...searchKeymap, ...defaultKeymap, ...historyKeymap]),
          EditorView.domEventHandlers({
            focus: () => {
              onFocusRef.current(side);
              return false;
            },
          }),
          EditorView.updateListener.of((update) => {
            if (update.selectionSet) {
              const head = update.state.selection.main.head;
              const line = update.state.doc.lineAt(head);
              onCursorRef.current(side, line.number, head - line.from + 1);
            }
            if (!update.docChanged || suppressEdits.current) return;
            const edits: Edit[] = [];
            update.changes.iterChanges((fromA, toA, _fromB, _toB, inserted) => {
              edits.push({ from: fromA, to: toA, insert: inserted.toString() });
            });
            if (edits.length > 0) onEditsRef.current(doc.docId, edits);
          }),
        ],
      }),
      parent: hostRef.current,
    });
    viewRef.current = view;
    onReadyRef.current(view);
    return () => {
      onReadyRef.current(null);
      view.destroy();
      viewRef.current = null;
    };
    // Recreate when the underlying document changes, not on every metadata
    // update (line count, dirty flag, version).
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [doc?.docId, side]);

  useEffect(() => {
    const view = viewRef.current;
    if (!view || !doc) return;
    let cancelled = false;
    void loadLanguageFor(doc.path).then((support) => {
      if (cancelled || !support || viewRef.current !== view) return;
      view.dispatch({ effects: languageCompartment.reconfigure(support) });
    });
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [doc?.path, doc?.docId]);

  useEffect(() => {
    const view = viewRef.current;
    if (!view || !doc) return;
    view.dispatch({
      effects: phrasesCompartment.reconfigure(editorPhrases(locale)),
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [locale, doc?.docId]);

  useEffect(() => {
    const view = viewRef.current;
    if (!view || !doc) return;
    view.dispatch({
      effects: editableCompartment.reconfigure(
        EditorView.editable.of(!doc.readonly),
      ),
    });
  }, [doc?.readonly]);

  useEffect(() => {
    viewRef.current?.dispatch({
      effects: viewOptionsCompartment.reconfigure(
        viewOptionExtensions(viewOptions),
      ),
    });
  }, [viewOptions]);

  useEffect(() => {
    viewRef.current?.dispatch({
      effects: [
        themeCompartment.reconfigure(themeExtension(theme)),
        highlightCompartment.reconfigure(highlightExtension(theme)),
      ],
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [theme, doc?.docId]);

  useEffect(() => {
    viewRef.current?.dispatch({ effects: setHighlights.of(highlights) });
  }, [highlights]);

  useEffect(() => {
    viewRef.current?.dispatch({ effects: setCharMarks.of(charMarks) });
  }, [charMarks]);

  useEffect(() => {
    const view = viewRef.current;
    if (!view || !doc) return;
    if (viewOptions.wrap) {
      view.dispatch({ effects: setAlignSpacers.of([]) });
      return;
    }
    // Wait a frame so the font-size/view-options reconfiguration has been
    // written to the DOM, then measure a real line instead of the cached
    // height (defaultLineHeight can lag one reconfigure behind).
    let frame = requestAnimationFrame(() => {
      frame = requestAnimationFrame(() => {
        const current = viewRef.current;
        if (!current || current.state.doc.length === 0) return;
        const probe = current.contentDOM.querySelector(".cm-line");
        const measured = probe
          ? probe.getBoundingClientRect().height
          : current.defaultLineHeight;
        const lineHeight =
          measured > 0 ? measured : Math.round(viewOptions.fontSize * 1.45);
        const spacers: AlignSpacer[] = alignGaps.map((gap) => ({
          line: gap.line,
          height: gap.lines * lineHeight,
          kind: gap.kind,
        }));
        current.dispatch({ effects: setAlignSpacers.of(spacers) });
      });
    });
    return () => cancelAnimationFrame(frame);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [alignGaps, viewOptions.wrap, viewOptions.fontSize, doc?.docId]);

  useEffect(() => {
    if (!resync || !doc || resync.docId !== doc.docId) return;
    const view = viewRef.current;
    if (!view) return;
    suppressEdits.current = true;
    view.dispatch({
      changes: { from: 0, to: view.state.doc.length, insert: resync.text },
    });
    suppressEdits.current = false;
  }, [resync, doc]);

  function jumpToFraction(fraction: number) {
    const view = viewRef.current;
    if (!view) return;
    const clamped = Math.max(0, Math.min(1, fraction));
    const lineCount = view.state.doc.lines;
    const line = view.state.doc.line(
      Math.min(lineCount, Math.max(1, Math.round(clamped * lineCount) + 1)),
    );
    view.dispatch({
      selection: { anchor: line.from },
      effects: EditorView.scrollIntoView(line.from, { y: "center" }),
    });
    view.focus();
    onFocusRef.current(side);
  }

  return (
    <div className="pane-body">
      <div className="pane-editor" ref={hostRef} />
      {overview.length > 0 && (
        <div
          className="pane-overview"
          title={t("Change overview — click to jump")}
          onMouseDown={(event) => {
            const rect = event.currentTarget.getBoundingClientRect();
            if (rect.height <= 0) return;
            jumpToFraction((event.clientY - rect.top) / rect.height);
          }}
        >
          {overview.map((mark, index) => (
            <span
              key={index}
              className={`ov-${mark.kind}`}
              style={{
                top: `${mark.from * 100}%`,
                height: `${Math.max(0.2, (mark.to - mark.from) * 100)}%`,
              }}
            />
          ))}
        </div>
      )}
    </div>
  );
}

interface PreferencesProps {
  view: ViewOptions;
  onView(patch: Partial<ViewOptions>): void;
  ignoreBlank: boolean;
  onIgnoreBlank(value: boolean): void;
  textFilters: string;
  onTextFilters(value: string): void;
  folders: ScanOptions;
  onFolders(patch: Partial<ScanOptions>): void;
  folderDisplay: FolderDisplay;
  onFolderDisplay(patch: Partial<FolderDisplay>): void;
  onReset(): void;
  onClose(): void;
}

function PreferencesDialog({
  view,
  onView,
  ignoreBlank,
  onIgnoreBlank,
  textFilters,
  onTextFilters,
  folders,
  onFolders,
  folderDisplay,
  onFolderDisplay,
  onReset,
  onClose,
}: PreferencesProps) {
  const { t, localePref, setLocalePref } = useI18n();
  useEffect(() => {
    const handler = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, [onClose]);

  const [filtersDraft, setFiltersDraft] = useState(textFilters);
  const [excludesDraft, setExcludesDraft] = useState(folders.excludes.join(", "));

  useEffect(() => {
    setFiltersDraft(textFilters);
  }, [textFilters]);

  useEffect(() => {
    setExcludesDraft(folders.excludes.join(", "));
  }, [folders.excludes]);

  function commitFilters() {
    onTextFilters(parseFilterList(filtersDraft).join(", "));
  }

  function commitExcludes() {
    onFolders({ excludes: parseFilterList(excludesDraft) });
  }

  return (
    <div
      className="modal-backdrop"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <div
        className="prefs-dialog"
        role="dialog"
        aria-label={t("Preferences")}
        onKeyDown={(event) => {
          if (event.key !== "Tab") return;
          const root = event.currentTarget;
          const focusables = Array.from(
            root.querySelectorAll<HTMLElement>(
              'input:not([type="hidden"]), select, button',
            ),
          ).filter((element) => !element.hasAttribute("disabled"));
          if (focusables.length === 0) return;
          const index = focusables.indexOf(
            document.activeElement as HTMLElement,
          );
          if (event.shiftKey && index <= 0) {
            event.preventDefault();
            focusables[focusables.length - 1].focus();
          } else if (!event.shiftKey && index === focusables.length - 1) {
            event.preventDefault();
            focusables[0].focus();
          }
        }}
      >
        <header className="patch-head">
          <strong>{t("Preferences")}</strong>
          <button onClick={onClose}>{t("Close")}</button>
        </header>
        <div className="prefs-body">
          <section>
            <h4>{t("Language")}</h4>
            <label className="prefs-row">
              <span>{t("Interface language")}</span>
              <select
                value={localePref}
                onChange={(event) =>
                  setLocalePref(event.target.value as "system" | "en" | "zh-CN")
                }
              >
                <option value="system">{t("Follow system")}</option>
                <option value="en">English</option>
                <option value="zh-CN">简体中文</option>
              </select>
            </label>
          </section>
          <section>
            <h4>{t("Appearance")}</h4>
            <label className="prefs-row">
              {t("Theme")}
              <select
                value={view.theme}
                onChange={(event) =>
                  onView({ theme: event.target.value as ViewOptions["theme"] })
                }
              >
                <option value="system">{t("Follow system")}</option>
                <option value="light">{t("Light")}</option>
                <option value="dark">{t("Dark")}</option>
              </select>
            </label>
          </section>
          <section>
            <h4>{t("Editor")}</h4>
            <label className="prefs-row">
              <input
                type="checkbox"
                checked={view.wrap}
                onChange={(event) => onView({ wrap: event.target.checked })}
              />
              {t("Wrap long lines")}
            </label>
            <label className="prefs-row">
              <input
                type="checkbox"
                checked={view.lineNumbers}
                onChange={(event) =>
                  onView({ lineNumbers: event.target.checked })
                }
              />
              {t("Show line numbers")}
            </label>
            <label className="prefs-row">
              <input
                type="checkbox"
                checked={view.activeLine}
                onChange={(event) => onView({ activeLine: event.target.checked })}
              />
              {t("Highlight the current line")}
            </label>
            <label className="prefs-row">
              <input
                type="checkbox"
                checked={view.whitespace}
                onChange={(event) => onView({ whitespace: event.target.checked })}
              />
              {t("Show whitespace")}
            </label>
            <label className="prefs-row">
              <span>{t("Font size")}</span>
              <input
                type="range"
                min={10}
                max={28}
                value={view.fontSize}
                onChange={(event) =>
                  onView({ fontSize: Number(event.target.value) })
                }
              />
              <span className="prefs-value">{view.fontSize}px</span>
            </label>
            <label className="prefs-row">
              <span>{t("Tab width")}</span>
              <select
                value={view.tabSize}
                onChange={(event) =>
                  onView({ tabSize: Number(event.target.value) })
                }
              >
                {[2, 4, 8].map((size) => (
                  <option key={size} value={size}>
                    {size}
                  </option>
                ))}
              </select>
            </label>
          </section>
          <section>
            <h4>{t("Comparison")}</h4>
            <label className="prefs-row">
              <input
                type="checkbox"
                checked={ignoreBlank}
                onChange={(event) => onIgnoreBlank(event.target.checked)}
              />
              {t("Ignore blank lines")}
            </label>
            <label className="prefs-row prefs-stack">
              <span>{t("Text filters (regular expressions, comma separated)")}</span>
              <input
                type="text"
                value={filtersDraft}
                placeholder={t('e.g. \\d+, ^\\s*#')}
                onChange={(event) => setFiltersDraft(event.target.value)}
                onBlur={commitFilters}
                onKeyDown={(event) => {
                  if (event.key === "Enter") commitFilters();
                }}
              />
            </label>
          </section>
          <section>
            <h4>{t("Folders")}</h4>
            <label className="prefs-row">
              <input
                type="checkbox"
                checked={folders.ignore_case}
                onChange={(event) =>
                  onFolders({ ignore_case: event.target.checked })
                }
              />
              {t("Ignore file name case")}
            </label>
            <label className="prefs-row">
              <input
                type="checkbox"
                checked={folders.ignore_symlinks}
                onChange={(event) =>
                  onFolders({ ignore_symlinks: event.target.checked })
                }
              />
              {t("Ignore symbolic links")}
            </label>
            <label className="prefs-row">
              <input
                type="checkbox"
                checked={folders.shallow}
                onChange={(event) => onFolders({ shallow: event.target.checked })}
              />
              {t("Compare top-level entries only")}
            </label>
            <label className="prefs-row">
              <input
                type="checkbox"
                checked={folderDisplay.showPermissions}
                onChange={(event) =>
                  onFolderDisplay({ showPermissions: event.target.checked })
                }
              />
              {t("Show permissions column")}
            </label>
            <label className="prefs-row">
              <input
                type="checkbox"
                checked={folderDisplay.isoDates}
                onChange={(event) =>
                  onFolderDisplay({ isoDates: event.target.checked })
                }
              />
              {t("Use ISO date format")}
            </label>
            <label className="prefs-row prefs-stack">
              <span>{t("Excluded paths (shell globs, comma separated)")}</span>
              <input
                type="text"
                value={excludesDraft}
                placeholder={t("e.g. *.log, build, .git")}
                onChange={(event) => setExcludesDraft(event.target.value)}
                onBlur={commitExcludes}
                onKeyDown={(event) => {
                  if (event.key === "Enter") commitExcludes();
                }}
              />
            </label>
            <p className="prefs-hint">
              {t("Folder settings apply on the next refresh or scan.")}
            </p>
          </section>
        </div>
        <footer className="prefs-foot">
          <button onClick={onReset}>{t("Reset to defaults")}</button>
          <span className="prefs-spacer" />
          <button onClick={onClose}>{t("Done")}</button>
        </footer>
      </div>
    </div>
  );
}

export default function App() {
  const { t, tp } = useI18n();
  const [mode, setMode] = useState<Mode>("pair");
  const [leftPath, setLeftPath] = useState<string | null>(null);
  const [rightPath, setRightPath] = useState<string | null>(null);
  const [localPath, setLocalPath] = useState<string | null>(null);
  const [mergedPath, setMergedPath] = useState<string | null>(null);
  const [remotePath, setRemotePath] = useState<string | null>(null);
  const [pair, setPair] = useState<PairView | null>(null);
  const [inlineMarks, setInlineMarks] = useState<Record<number, CharMark[]>>({});
  const [triple, setTriple] = useState<TripleView | null>(null);
  const [consoleEntries, setConsoleEntries] = useState<ConsoleEntry[]>([]);
  const [consoleOpen, setConsoleOpen] = useState(false);
  const [folder, setFolder] = useState<FolderSummary | null>(null);
  const [folderBusy, setFolderBusy] = useState(false);
  const [vc, setVc] = useState<VcStatus | null>(null);
  const [vcBusy, setVcBusy] = useState(false);
  const [vcMessage, setVcMessage] = useState("");
  const [images, setImages] = useState<ImagePair | null>(null);
  const [dropActive, setDropActive] = useState(false);
  const [viewOptions, setViewOptions] = useState<ViewOptions>(() => {
    try {
      const stored = window.localStorage.getItem("ccmp.viewOptions");
      if (stored) {
        return { ...defaultViewOptions, ...JSON.parse(stored) } as ViewOptions;
      }
    } catch {
      // Ignore malformed stored preferences.
    }
    return defaultViewOptions;
  });
  const [systemDark, setSystemDark] = useState(() =>
    typeof window.matchMedia === "function"
      ? window.matchMedia("(prefers-color-scheme: dark)").matches
      : false,
  );
  const resolvedTheme: ResolvedTheme =
    viewOptions.theme === "system"
      ? systemDark
        ? "dark"
        : "light"
      : viewOptions.theme;
  const [paneLabels, setPaneLabels] = useState<
    Partial<Record<PaneSide, string>>
  >({});
  const paneLabelsRef = useRef<Partial<Record<PaneSide, string>>>({});
  const [folderOptions, setFolderOptions] = useState<ScanOptions>(() =>
    loadFolderOptions(),
  );
  const [folderDisplay, setFolderDisplay] = useState<FolderDisplay>(() =>
    loadFolderDisplay(),
  );
  const [filterText, setFilterText] = useState("");
  const folderOptionsRef = useRef(folderOptions);
  const [busy, setBusy] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [ignoreBlank, setIgnoreBlank] = useState(
    () => loadCompareOptions().ignoreBlank,
  );
  const [textFilterText, setTextFilterText] = useState(
    () => loadCompareOptions().textFilters,
  );
  const [prefsOpen, setPrefsOpen] = useState(false);
  const [helpOpen, setHelpOpen] = useState(false);
  const [composeSlots, setComposeSlots] = useState<(SlotValue | null)[]>([
    null,
    null,
    null,
  ]);
  const [composeError, setComposeError] = useState<string | null>(null);
  const [composeDragSlot, setComposeDragSlot] = useState<number | null>(null);
  const [composeBusy, setComposeBusy] = useState(false);
  const composeSlotsRef = useRef<(SlotValue | null)[]>([null, null, null]);
  composeSlotsRef.current = composeSlots;
  const homeVisible = !pair && !triple && (mode === "pair" || mode === "triple");
  const homeVisibleRef = useRef(homeVisible);
  homeVisibleRef.current = homeVisible;
  const [folderOptionsOpen, setFolderOptionsOpen] = useState(false);
  const [closePromptDocs, setClosePromptDocs] = useState<DocView[]>([]);
  const [askPrompt, setAskPrompt] = useState<AskPrompt | null>(null);
  const [inactiveTabs, setInactiveTabs] = useState<TabSnapshot[]>([]);
  const currentTabId = useRef(1);
  const nextTabId = useRef(2);
  const launchHandled = useRef(false);
  const forceClose = useRef(false);
  const [syncPoints, setSyncPoints] = useState<SyncPoint[]>([]);
  const [patch, setPatch] = useState<string | null>(null);
  const [patchReverse, setPatchReverse] = useState(false);
  const [patchBusy, setPatchBusy] = useState(false);
  const [recent, setRecent] = useState<RecentEntry[]>(() => loadRecent());
  const textFiltersRef = useRef<string[]>([]);
  const syncPointsRef = useRef<SyncPoint[]>([]);
  const consoleEntriesRef = useRef<ConsoleEntry[]>([]);
  const consoleOpenRef = useRef(false);
  consoleEntriesRef.current = consoleEntries;
  consoleOpenRef.current = consoleOpen;
  const [elapsed, setElapsed] = useState<number | null>(null);
  const [resync, setResync] = useState<Resync | null>(null);
  const [activeChange, setActiveChange] = useState(-1);
  const [activeSide, setActiveSide] = useState<PaneSide>("left");
  const [cursors, setCursors] = useState<Partial<Record<PaneSide, Cursor>>>({});
  const [gotoValue, setGotoValue] = useState<string | null>(null);
  const [findOpen, setFindOpen] = useState(false);
  const [findQuery, setFindQuery] = useState("");
  const [findCase, setFindCase] = useState(false);
  const [findRegex, setFindRegex] = useState(false);
  const [findIndex, setFindIndex] = useState(0);
  const [findMatches, setFindMatches] = useState<FindHit[]>([]);
  const [findVersion, setFindVersion] = useState(0);
  const views = useRef<Partial<Record<PaneSide, EditorView | null>>>({});
  const [viewsVersion, setViewsVersion] = useState(0);
  const syncEcho = useRef(new Map<EditorView, number>());
  const ignoreBlankRef = useRef(false);
  const pairRef = useRef<PairView | null>(null);
  const tripleRef = useRef<TripleView | null>(null);
  const versions = useRef(new Map<number, number>());
  const queues = useRef(new Map<number, Promise<void>>());
  const diffTimer = useRef<number | null>(null);
  const diffSeq = useRef(0);
  const resyncToken = useRef(0);
  const saveAllRef = useRef<() => void>(() => {});
  const autoMergeRef = useRef<() => void>(() => {});
  const swapRef = useRef<() => void>(() => {});
  const pushRef = useRef<(from: "left" | "right") => void>(() => {});
  const deleteRef = useRef<() => void>(() => {});
  const changeActions = useRef({ next: () => {}, previous: () => {} });
  const findActions = useRef({
    open: () => {},
    next: () => {},
    previous: () => {},
    close: () => {},
  });
  const findMatchesRef = useRef<FindHit[]>([]);
  const findIndexRef = useRef(0);
  const findOpenRef = useRef(false);
  findOpenRef.current = findOpen;

  swapRef.current = () => void swapFiles();
  pushRef.current = (from) => void pushFile(from);
  deleteRef.current = () => void deleteActiveFile();

  useEffect(() => {
    try {
      window.localStorage.setItem("ccmp.viewOptions", JSON.stringify(viewOptions));
    } catch {
      // Persistence is best-effort.
    }
  }, [viewOptions]);

  useEffect(() => {
    const query = window.matchMedia("(prefers-color-scheme: dark)");
    const update = () => setSystemDark(query.matches);
    update();
    query.addEventListener("change", update);
    return () => query.removeEventListener("change", update);
  }, []);

  useEffect(() => {
    document.documentElement.dataset.theme = resolvedTheme;
  }, [resolvedTheme]);

  useEffect(() => {
    try {
      window.localStorage.setItem(
        "ccmp.compareOptions",
        JSON.stringify({ ignoreBlank, textFilters: textFilterText }),
      );
    } catch {
      // Persistence is best-effort.
    }
  }, [ignoreBlank, textFilterText]);

  useEffect(() => {
    try {
      window.localStorage.setItem(
        "ccmp.folderOptions",
        JSON.stringify(folderOptions),
      );
    } catch {
      // Persistence is best-effort.
    }
  }, [folderOptions]);

  useEffect(() => {
    try {
      window.localStorage.setItem(
        "ccmp.folderDisplay",
        JSON.stringify(folderDisplay),
      );
    } catch {
      // Persistence is best-effort.
    }
  }, [folderDisplay]);

  useEffect(() => {
    ignoreBlankRef.current = ignoreBlank;
  }, [ignoreBlank]);

  useEffect(() => {
    textFiltersRef.current = parseFilterList(textFilterText);
  }, [textFilterText]);

  function applyIgnoreBlank(value: boolean) {
    setIgnoreBlank(value);
    ignoreBlankRef.current = value;
    scheduleDiff();
  }

  function applyTextFilterText(value: string) {
    setTextFilterText(value);
    textFiltersRef.current = parseFilterList(value);
    scheduleDiff();
  }

  function resetPreferences() {
    setViewOptions(defaultViewOptions);
    setIgnoreBlank(false);
    ignoreBlankRef.current = false;
    setTextFilterText("");
    textFiltersRef.current = [];
    setFolderOptions(defaultFolderOptions);
    folderOptionsRef.current = defaultFolderOptions;
    setFolderDisplay(defaultFolderDisplay);
    scheduleDiff();
  }

  useEffect(() => {
    if (!pair) {
      setInlineMarks((prev) => (Object.keys(prev).length === 0 ? prev : {}));
      return;
    }
    setInlineMarks(computeInlineMarks(pair));
    // Character marks follow chunk boundaries; plain text edits shift existing
    // decorations through CodeMirror's change mapping until the next diff lands.
  }, [pair?.left.docId, pair?.right.docId, pair?.chunks]);

  useEffect(() => {
    if (!findOpen || findQuery.length === 0) {
      setFindMatches((prev) => (prev.length === 0 ? prev : []));
      setFindIndex((prev) => (prev === 0 ? prev : 0));
      return;
    }
    let pattern: RegExp;
    try {
      const source = findRegex
        ? findQuery
        : findQuery.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
      pattern = new RegExp(source, findCase ? "gu" : "giu");
    } catch {
      setFindMatches([]);
      return;
    }
    const hits: FindHit[] = [];
    for (const side of visibleSides()) {
      const view = views.current[side];
      if (!view) continue;
      const text = view.state.doc.toString();
      pattern.lastIndex = 0;
      let match: RegExpExecArray | null;
      while ((match = pattern.exec(text)) !== null) {
        if (match[0].length === 0) {
          pattern.lastIndex += 1;
          continue;
        }
        hits.push({ side, from: match.index, to: match.index + match[0].length });
        if (hits.length >= 5000) break;
      }
      if (hits.length >= 5000) break;
    }
    setFindMatches(hits);
    setFindIndex((prev) =>
      hits.length === 0 ? 0 : Math.min(prev, hits.length - 1),
    );
  }, [findOpen, findQuery, findCase, findRegex, findVersion, pair, triple, mode]);

  useEffect(() => {
    findMatchesRef.current = findMatches;
    findIndexRef.current = findIndex;
    const current = findMatches[findIndex];
    for (const side of visibleSides()) {
      const view = views.current[side];
      if (!view) continue;
      const marks = findMatches
        .filter((hit) => hit.side === side)
        .map((hit) => ({
          from: hit.from,
          to: hit.to,
          current:
            current !== undefined &&
            hit.side === current.side &&
            hit.from === current.from,
        }));
      view.dispatch({ effects: setFindMarks.of(marks) });
    }
  }, [findMatches, findIndex, pair, triple, mode]);

  function updateViewOptions(patch: Partial<ViewOptions>) {
    setViewOptions((prev) => ({ ...prev, ...patch }));
  }

  const pairChanges = pair
    ? pair.chunks.filter((chunk) => chunk.kind !== "equal")
    : [];
  const tripleChanges = triple
    ? triple.chunks.filter((chunk) => chunk.kind !== "equal")
    : [];
  const changes: (Chunk | MergeChunk)[] =
    mode === "triple" ? tripleChanges : pairChanges;
  const conflictCount = tripleChanges.filter(
    (chunk) => chunk.kind === "conflict",
  ).length;

  useEffect(() => {
    pairRef.current = pair;
  }, [pair]);

  useEffect(() => {
    tripleRef.current = triple;
  }, [triple]);

  useEffect(() => {
    paneLabelsRef.current = paneLabels;
  }, [paneLabels]);

  useEffect(() => {
    let dispose: (() => void) | undefined;
    let mounted = true;
    void (async () => {
      try {
        const win = getCurrentWindow();
        const unlisten = await win.onCloseRequested((event) => {
          if (forceClose.current) return;
          const dirty = docsList().filter((doc) => doc.dirty && !doc.readonly);
          if (dirty.length === 0) return;
          event.preventDefault();
          setClosePromptDocs(dirty);
        });
        if (mounted) dispose = unlisten;
        else unlisten();
      } catch {
        // Window APIs are unavailable in a plain browser preview.
      }
    })();
    return () => {
      mounted = false;
      dispose?.();
    };
  }, []);

  function discardAndClose() {
    forceClose.current = true;
    setClosePromptDocs([]);
    void getCurrentWindow()
      .destroy()
      .catch((err) => fail(err));
  }

  function docsList(): DocView[] {
    const t = tripleRef.current;
    if (t) return [t.local, t.merged, t.remote];
    const p = pairRef.current;
    if (p) return [p.left, p.right];
    return [];
  }

  function baseName(path: string | null | undefined): string {
    if (!path) return "untitled";
    return path.split(/[\\/]/).filter(Boolean).pop() ?? path;
  }

  function currentTitle(): string {
    if (mode === "triple" && triple) {
      return `${baseName(triple.local.path)} ⇄ ${baseName(triple.remote.path)}`;
    }
    if (mode === "pair" && pair) {
      return `${baseName(pair.left.path)} ↔ ${baseName(pair.right.path)}`;
    }
    if (mode === "folder" && folder) {
      return folder.roots.map((root) => baseName(root)).join(" ⇄ ");
    }
    if (mode === "vc" && vc) return `${baseName(vc.root)} (${vc.vcs})`;
    if (mode === "image" && images) {
      return `${baseName(images.left.path)} ↔ ${baseName(images.right.path)}`;
    }
    return t("New comparison");
  }

  function captureSnapshot(): TabSnapshot | null {
    // Launch can open several comparisons before React re-renders this effect's
    // closure, so read the live views from refs instead of state.
    const activePair = pairRef.current;
    const activeTriple = tripleRef.current;
    if (
      !activePair &&
      !activeTriple &&
      !folder &&
      !vc &&
      !images
    ) {
      return null;
    }
    const title = activePair
      ? `${baseName(activePair.left.path)} ↔ ${baseName(activePair.right.path)}`
      : activeTriple
        ? `${baseName(activeTriple.local.path)} ⇄ ${baseName(activeTriple.remote.path)}`
        : currentTitle();
    return {
      id: currentTabId.current,
      title,
      mode: activePair ? "pair" : activeTriple ? "triple" : mode,
      pair: activePair,
      triple: activeTriple,
      folder,
      vc,
      images,
      paneLabels: paneLabelsRef.current,
      syncPoints: syncPointsRef.current,
      consoleEntries: consoleEntriesRef.current,
      consoleOpen: consoleOpenRef.current,
      leftPath: activePair?.left.path ?? leftPath,
      rightPath: activePair?.right.path ?? rightPath,
      localPath: activeTriple?.local.path ?? localPath,
      mergedPath: activeTriple?.merged.path ?? mergedPath,
      remotePath: activeTriple?.remote.path ?? remotePath,
      cursors,
      activeChange,
      activeSide,
      elapsed,
    };
  }

  function snapshotDocs(snapshot: TabSnapshot): DocView[] {
    const docs: DocView[] = [];
    if (snapshot.pair) docs.push(snapshot.pair.left, snapshot.pair.right);
    if (snapshot.triple) {
      docs.push(snapshot.triple.local, snapshot.triple.merged, snapshot.triple.remote);
    }
    return docs;
  }

  function snapshotDocIds(snapshot: TabSnapshot): number[] {
    return snapshotDocs(snapshot).map((doc) => doc.docId);
  }

  function askConfirm(
    title: string,
    body: string,
    confirmLabel: string,
    onConfirm: () => void,
  ) {
    setAskPrompt({ title, body, confirmLabel, onConfirm });
  }

  function fail(err: unknown) {
    setError(t("Operation failed: {message}", { message: String(err) }));
  }

  function dirtyDocs(docs: DocView[]): DocView[] {
    return docs.filter((doc) => doc.dirty && !doc.readonly);
  }

  function docsInUse(excluding: TabSnapshot | null = null): Set<number> {
    const ids = new Set<number>();
    if (pair) ids.add(pair.left.docId), ids.add(pair.right.docId);
    if (triple) {
      ids.add(triple.local.docId);
      ids.add(triple.merged.docId);
      ids.add(triple.remote.docId);
    }
    for (const tab of inactiveTabs) {
      if (tab.id === excluding?.id) continue;
      for (const docId of snapshotDocIds(tab)) ids.add(docId);
    }
    return ids;
  }

  async function refreshDocView(doc: DocView): Promise<DocView> {
    await waitForDoc(doc.docId);
    const [meta, text] = await Promise.all([
      invoke<DocMeta>("doc_meta", { docId: doc.docId }),
      invoke<string>("doc_text", { docId: doc.docId }),
    ]);
    return { ...doc, ...meta, text };
  }

  async function hydrateSnapshot(snapshot: TabSnapshot): Promise<TabSnapshot> {
    const pair = snapshot.pair
      ? {
          ...snapshot.pair,
          left: await refreshDocView(snapshot.pair.left),
          right: await refreshDocView(snapshot.pair.right),
        }
      : null;
    const triple = snapshot.triple
      ? {
          ...snapshot.triple,
          local: await refreshDocView(snapshot.triple.local),
          merged: await refreshDocView(snapshot.triple.merged),
          remote: await refreshDocView(snapshot.triple.remote),
        }
      : null;
    return { ...snapshot, pair, triple };
  }

  async function stashCurrent() {
    const snapshot = captureSnapshot();
    if (!snapshot) return;
    const hydrated = await hydrateSnapshot(snapshot);
    setInactiveTabs((prev) => [
      ...prev.filter((tab) => tab.id !== hydrated.id),
      hydrated,
    ]);
    currentTabId.current = nextTabId.current;
    nextTabId.current += 1;
  }

  function restoreSnapshot(snapshot: TabSnapshot) {
    setMode(snapshot.mode);
    setPair(snapshot.pair);
    setTriple(snapshot.triple);
    setFolder(snapshot.folder);
    setVc(snapshot.vc);
    setImages(snapshot.images);
    setPaneLabels(snapshot.paneLabels);
    updateSyncPoints(snapshot.syncPoints);
    consoleEntriesRef.current = snapshot.consoleEntries;
    consoleOpenRef.current = snapshot.consoleOpen;
    setConsoleEntries(snapshot.consoleEntries);
    setConsoleOpen(snapshot.consoleOpen);
    setLeftPath(snapshot.leftPath);
    setRightPath(snapshot.rightPath);
    setLocalPath(snapshot.localPath);
    setMergedPath(snapshot.mergedPath);
    setRemotePath(snapshot.remotePath);
    setCursors(snapshot.cursors);
    setActiveChange(snapshot.activeChange);
    setActiveSide(snapshot.activeSide);
    setElapsed(snapshot.elapsed);
    setError(null);
    setNotice(null);
    setPatch(null);
    setResync(null);
    setGotoValue(null);
    setPrefsOpen(false);
    setInlineMarks({});
    pairRef.current = snapshot.pair;
    tripleRef.current = snapshot.triple;
    versions.current = new Map(
      (snapshot.pair
        ? [snapshot.pair.left, snapshot.pair.right]
        : snapshot.triple
          ? [
              snapshot.triple.local,
              snapshot.triple.merged,
              snapshot.triple.remote,
            ]
          : []
      ).map((doc) => [doc.docId, doc.version]),
    );
    queues.current.clear();
    views.current = {};
    syncEcho.current.clear();
    currentTabId.current = snapshot.id;
    if (snapshot.mode === "folder" && snapshot.folder) {
      // The folder store is global; rescan so lazy child lookups point at the
      // restored tab's roots rather than the previously active scan.
      void scanFolders(snapshot.folder.roots, folderOptionsRef.current, false);
    }
  }

  async function switchTab(snapshot: TabSnapshot) {
    const current = captureSnapshot();
    const hydrated = current ? await hydrateSnapshot(current) : null;
    setInactiveTabs((prev) => {
      const kept = prev.filter(
        (tab) => tab.id !== snapshot.id && tab.id !== hydrated?.id,
      );
      return hydrated ? [...kept, hydrated] : kept;
    });
    restoreSnapshot(snapshot);
  }

  function clearView() {
    setPair(null);
    setTriple(null);
    setFolder(null);
    setVc(null);
    setImages(null);
    setMode("pair");
    clearCompose();
    setLeftPath(null);
    setRightPath(null);
    setLocalPath(null);
    setMergedPath(null);
    setRemotePath(null);
    setPaneLabels({});
    updateSyncPoints([]);
    consoleEntriesRef.current = [];
    consoleOpenRef.current = false;
    setConsoleEntries([]);
    setConsoleOpen(false);
    setCursors({});
    setActiveChange(-1);
    setActiveSide("left");
    setElapsed(null);
    setError(null);
    setNotice(null);
    setPatch(null);
    setInlineMarks({});
    setGotoValue(null);
    pairRef.current = null;
    tripleRef.current = null;
    versions.current.clear();
    queues.current.clear();
    views.current = {};
    syncEcho.current.clear();
  }

  function closeTab(snapshot: TabSnapshot) {
    const dirty = dirtyDocs(snapshotDocs(snapshot));
    if (dirty.length > 0) {
      const names = dirty.map((doc) => doc.name).join(", ");
      askConfirm(
        t("Unsaved changes"),
        t("Discard unsaved changes in {names}?", { names }),
        t("Discard and close tab"),
        () => performCloseTab(snapshot),
      );
      return;
    }
    performCloseTab(snapshot);
  }

  function performCloseTab(snapshot: TabSnapshot) {
    const used = docsInUse(snapshot);
    for (const docId of snapshotDocIds(snapshot)) {
      if (!used.has(docId)) void invoke("close_doc", { docId }).catch(() => {});
    }
    setInactiveTabs((prev) => prev.filter((tab) => tab.id !== snapshot.id));
  }

  function closeCurrentTab() {
    const activeDocs = [
      ...(pair ? [pair.left, pair.right] : []),
      ...(triple ? [triple.local, triple.merged, triple.remote] : []),
    ];
    const dirty = dirtyDocs(activeDocs);
    if (dirty.length > 0) {
      const names = dirty.map((doc) => doc.name).join(", ");
      askConfirm(
        t("Unsaved changes"),
        t("Discard unsaved changes in {names}?", { names }),
        t("Discard and close tab"),
        () => performCloseCurrentTab(activeDocs),
      );
      return;
    }
    performCloseCurrentTab(activeDocs);
  }

  function performCloseCurrentTab(activeDocs: DocView[]) {
    const ids = activeDocs.map((doc) => doc.docId);
    const used = new Set<number>();
    for (const tab of inactiveTabs) {
      for (const docId of snapshotDocIds(tab)) used.add(docId);
    }
    for (const docId of ids) {
      if (!used.has(docId)) void invoke("close_doc", { docId }).catch(() => {});
    }
    const next = inactiveTabs[inactiveTabs.length - 1];
    clearView();
    if (next) {
      setInactiveTabs((prev) => prev.filter((tab) => tab.id !== next.id));
      restoreSnapshot(next);
    } else {
      currentTabId.current = nextTabId.current;
      nextTabId.current += 1;
    }
  }

  async function newComparison() {
    await stashCurrent();
    clearView();
    currentTabId.current = nextTabId.current;
    nextTabId.current += 1;
  }

  async function backToFiles() {
    const tab = [...inactiveTabs]
      .reverse()
      .find(
        (item) =>
          item.mode === "pair" || item.mode === "triple" || item.mode === "image",
      );
    if (tab) {
      await switchTab(tab);
      return;
    }
    if (pair || triple || images) {
      setMode("pair");
      return;
    }
    await stashCurrent();
    clearView();
    currentTabId.current = nextTabId.current;
    nextTabId.current += 1;
  }

  function updateDoc(docId: number, patch: Partial<DocView>) {
    setPair((prev) =>
      prev
        ? {
            ...prev,
            left: patchDoc(prev.left, docId, patch),
            right: patchDoc(prev.right, docId, patch),
          }
        : prev,
    );
    setTriple((prev) =>
      prev
        ? {
            ...prev,
            local: patchDoc(prev.local, docId, patch),
            merged: patchDoc(prev.merged, docId, patch),
            remote: patchDoc(prev.remote, docId, patch),
          }
        : prev,
    );
  }

  function findDoc(docId: number): DocView | null {
    return docsList().find((doc) => doc.docId === docId) ?? null;
  }

  async function pick(target: PaneSide) {
    const selected = await open({ multiple: false, directory: false });
    if (typeof selected !== "string") return;
    if (target === "left") setLeftPath(selected);
    else if (target === "right") setRightPath(selected);
    else if (target === "local") setLocalPath(selected);
    else if (target === "merged") setMergedPath(selected);
    else setRemotePath(selected);
  }

  function closeDocs() {
    for (const doc of docsList()) {
      void invoke("close_doc", { docId: doc.docId }).catch(() => {});
    }
  }

  function rememberRecent(kind: RecentEntry["kind"], paths: string[]) {
    if (paths.length < 2 && kind !== "vc") return;
    const entry: RecentEntry = { kind, paths, at: Date.now() };
    setRecent((previous) => {
      const next = [
        entry,
        ...previous.filter((item) => recentKey(item) !== recentKey(entry)),
      ].slice(0, RECENT_LIMIT);
      try {
        window.localStorage.setItem(RECENT_KEY, JSON.stringify(next));
      } catch {
        // Storage is best-effort.
      }
      return next;
    });
  }

  function openRecent(key: string) {
    if (key === "__clear__") {
      setRecent([]);
      try {
        window.localStorage.removeItem(RECENT_KEY);
      } catch {
        // Ignore storage failures.
      }
      return;
    }
    const entry = recent.find((item) => recentKey(item) === key);
    if (!entry) return;
    if (entry.kind === "folder") {
      void scanFolders(entry.paths, folderOptionsRef.current);
    } else if (entry.kind === "vc") {
      void openVc(entry.paths[0]);
    } else if (entry.kind === "image") {
      void openImages(entry.paths[0], entry.paths[1]);
    } else if (entry.kind === "triple") {
      setLocalPath(entry.paths[0]);
      setMergedPath(entry.paths[1]);
      setRemotePath(entry.paths[2]);
      void openTriple(entry.paths[0], entry.paths[1], entry.paths[2]);
    } else {
      setLeftPath(entry.paths[0]);
      setRightPath(entry.paths[1]);
      void openPaths(entry.paths[0], entry.paths[1]);
    }
  }

  function adoptPair(result: PairView) {
    versions.current = new Map([
      [result.left.docId, result.left.version],
      [result.right.docId, result.right.version],
    ]);
    queues.current.clear();
    setResync(null);
    setTriple(null);
    setPair(result);
    setMode("pair");
  }

  function adoptTriple(result: TripleView) {
    versions.current = new Map([
      [result.local.docId, result.local.version],
      [result.merged.docId, result.merged.version],
      [result.remote.docId, result.remote.version],
    ]);
    queues.current.clear();
    setResync(null);
    setPair(null);
    setTriple(result);
    setMode("triple");
  }

  async function openImages(left: string, right: string) {
    await stashCurrent();
    setBusy(true);
    setError(null);
    setNotice(null);
    setPaneLabels({});
    try {
      const result = await invoke<ImagePair>("open_images", { left, right });
      setPair(null);
      setTriple(null);
      setImages(result);
      setLeftPath(left);
      setRightPath(right);
      setLocalPath("");
      setMergedPath("");
      setRemotePath("");
      setMode("image");
      setElapsed(result.elapsed_ms);
      rememberRecent("image", [left, right]);
    } catch (err) {
      fail(err);
      setImages(null);
    } finally {
      setBusy(false);
    }
  }

  async function openPaths(
    left: string,
    right: string,
    readonly = false,
    newTab = true,
  ) {
    if (isImagePath(left) && isImagePath(right)) {
      return openImages(left, right);
    }
    if (newTab) await stashCurrent();
    else closeDocs();
    setBusy(true);
    setError(null);
    setNotice(null);
    setPaneLabels({});
    setImages(null);
    updateSyncPoints([]);
    try {
      const started = performance.now();
      const result = await invoke<PairView>("open_pair", {
        left,
        right,
        ignoreBlankLines: ignoreBlankRef.current,
        textFilters: textFiltersRef.current,
        syncPoints: [],
      });
      adoptPair(result);
      setLeftPath(result.left.path);
      setRightPath(result.right.path);
      setLocalPath("");
      setMergedPath("");
      setRemotePath("");
      if (readonly) {
        await Promise.all([
          invoke("set_doc_readonly", { docId: result.left.docId, readonly: true }),
          invoke("set_doc_readonly", { docId: result.right.docId, readonly: true }),
        ]);
        setPair((current) =>
          current
            ? {
                ...current,
                left: { ...current.left, readonly: true },
                right: { ...current.right, readonly: true },
              }
            : current,
        );
      }
      setElapsed(performance.now() - started);
      rememberRecent("pair", [left, right]);
    } catch (err) {
      fail(err);
      setPair(null);
    } finally {
      setBusy(false);
    }
  }

  async function openTriple(
    local: string,
    merged: string,
    remote: string,
    readonly = false,
    newTab = true,
  ): Promise<TripleView | null> {
    if (newTab) await stashCurrent();
    else closeDocs();
    setBusy(true);
    setError(null);
    setNotice(null);
    setPaneLabels({});
    setImages(null);
    try {
      const started = performance.now();
      const result = await invoke<TripleView>("open_triple", {
        local,
        merged,
        remote,
      });
      adoptTriple(result);
      setLocalPath(result.local.path);
      setMergedPath(result.merged.path);
      setRemotePath(result.remote.path);
      setLeftPath("");
      setRightPath("");
      if (readonly) {
        await Promise.all([
          invoke("set_doc_readonly", { docId: result.local.docId, readonly: true }),
          invoke("set_doc_readonly", { docId: result.merged.docId, readonly: true }),
          invoke("set_doc_readonly", { docId: result.remote.docId, readonly: true }),
        ]);
        setTriple((current) =>
          current
            ? {
                ...current,
                local: { ...current.local, readonly: true },
                merged: { ...current.merged, readonly: true },
                remote: { ...current.remote, readonly: true },
              }
            : current,
        );
      }
      setElapsed(performance.now() - started);
      rememberRecent("triple", [local, merged, remote]);
      return result;
    } catch (err) {
      fail(err);
      setTriple(null);
      return null;
    } finally {
      setBusy(false);
    }
  }

  async function openFolders(count: 2 | 3 = 2) {
    const paths: string[] = [];
    for (let index = 0; index < count; index += 1) {
      const picked = await open({ directory: true, multiple: false });
      if (typeof picked !== "string") return;
      paths.push(picked);
    }
    setFolderBusy(true);
    setError(null);
    setNotice(null);
    await scanFolders(paths, folderOptionsRef.current);
  }

  async function refreshFolders() {
    setFolderBusy(true);
    setError(null);
    try {
      const summary = await invoke<FolderSummary>("folder_refresh");
      setFolder(summary);
    } catch (err) {
      fail(err);
    } finally {
      setFolderBusy(false);
    }
  }

  async function scanFolders(
    paths: string[],
    options: ScanOptions,
    newTab = true,
  ) {
    if (newTab) await stashCurrent();
    setFolderBusy(true);
    setError(null);
    setNotice(null);
    try {
      const summary = await invoke<FolderSummary>("folder_open", {
        paths,
        options,
      });
      setPair(null);
      setTriple(null);
      setImages(null);
      setFolder(summary);
      setMode("folder");
      rememberRecent("folder", paths);
    } catch (err) {
      fail(err);
    } finally {
      setFolderBusy(false);
    }
  }

  function updateFolderOptions(patch: Partial<ScanOptions>) {
    const next = { ...folderOptionsRef.current, ...patch };
    folderOptionsRef.current = next;
    setFolderOptions(next);
    if (folder && !folderBusy) void scanFolders(folder.roots, next, false);
  }

  function applyFolderFilters() {
    const excludes = filterText
      .split(",")
      .map((item) => item.trim())
      .filter(Boolean);
    updateFolderOptions({ excludes });
  }

  function openFolderPaths(paths: string[]) {
    const readonly = folder?.readonly ?? false;
    if (paths.length >= 3) {
      setLocalPath(paths[0]);
      setMergedPath(paths[1]);
      setRemotePath(paths[2]);
      void openTriple(paths[0], paths[1], paths[2], readonly);
      return;
    }
    if (paths.length === 2) {
      setLeftPath(paths[0]);
      setRightPath(paths[1]);
      void openPaths(paths[0], paths[1], readonly);
    }
  }

  async function openVc(target?: string) {
    let path = target;
    if (!path) {
      const picked = await open({ directory: true, multiple: false });
      if (typeof picked !== "string") return;
      path = picked;
    }
    setVcBusy(true);
    setError(null);
    setNotice(null);
    await stashCurrent();
    try {
      const status = await invoke<VcStatus>("vc_status", { path });
      setVc(status);
      setVcMessage("");
      setImages(null);
      setMode("vc");
      rememberRecent("vc", [status.root]);
    } catch (err) {
      fail(err);
    } finally {
      setVcBusy(false);
    }
  }

  function composeFamily(): ReturnType<typeof slotFamily> | null {
    const first = composeSlotsRef.current.find(
      (slot): slot is SlotValue => slot !== null,
    );
    return first ? slotFamily(first.kind) : null;
  }

  async function classifyComposePaths(paths: string[]): Promise<SlotValue[]> {
    const classified = await invoke<{ path: string; kind: string }[]>("path_kinds", {
      paths,
    });
    return classified.map((entry) => ({
      path: entry.path,
      name: baseName(entry.path),
      kind: entry.kind as SlotKind,
    }));
  }

  function familyLabel(family: ReturnType<typeof slotFamily>): string {
    if (family === "tree") return t("Folder or archive");
    if (family === "image") return t("Image");
    if (family === "comparison") return t("Comparison file");
    return t("File");
  }

  async function assignComposePaths(start: number | null, paths: string[]) {
    if (paths.length === 0) return;
    setComposeError(null);
    if (paths.length > 3) {
      setComposeError(t("Pick at most three items"));
      return;
    }
    let incoming: SlotValue[];
    try {
      incoming = await classifyComposePaths(paths);
    } catch (err) {
      setComposeError(String(err));
      return;
    }
    if (incoming.some((slot) => slot.kind === "comparison")) {
      if (incoming.length !== 1) {
        setComposeError(t("A comparison file cannot be mixed with other items"));
        return;
      }
      const notes: string[] = [];
      await applySavedComparison(incoming[0].path, notes);
      setNotice(notes.join(" · ") || null);
      clearCompose();
      return;
    }
    if (incoming.some((slot) => slot.kind === "missing")) {
      const missing = incoming.find((slot) => slot.kind === "missing");
      setComposeError(t("File not found: {path}", { path: missing?.path ?? "" }));
      return;
    }
    const incomingFamily = slotFamily(incoming[0].kind);
    if (incoming.some((slot) => slotFamily(slot.kind) !== incomingFamily)) {
      setComposeError(t("Pick items of the same kind"));
      return;
    }
    if (incomingFamily === "image" && incoming.length > 2) {
      setComposeError(t("Image comparisons need exactly two images"));
      return;
    }
    const current = composeSlotsRef.current;
    const currentFamily = composeFamily();
    const target = start ?? current.findIndex((slot) => slot === null);
    if (target < 0) {
      setComposeError(t("All three slots are full; remove one first"));
      return;
    }
    const overwritten = new Set<number>();
    for (let offset = 0; offset < incoming.length; offset += 1) {
      overwritten.add(target + offset);
    }
    if (
      currentFamily &&
      currentFamily !== incomingFamily &&
      current.some((slot, index) => slot !== null && !overwritten.has(index))
    ) {
      setComposeError(
        t("The selected type is {kind}; the other slots must match", {
          kind: familyLabel(currentFamily),
        }),
      );
      return;
    }
    if (incomingFamily === "image" && target === 2) {
      setComposeError(t("Image comparisons use two slots"));
      return;
    }
    if (target + incoming.length > 3) {
      setComposeError(t("Not enough empty slots for these items"));
      return;
    }
    const seen = new Set<string>();
    current.forEach((slot, index) => {
      if (slot && !overwritten.has(index)) seen.add(slot.path.toLowerCase());
    });
    for (const slot of incoming) {
      const key = slot.path.toLowerCase();
      if (seen.has(key)) {
        setComposeError(t("That item is already in another slot"));
        return;
      }
      seen.add(key);
    }
    const next = [...current];
    incoming.forEach((slot, offset) => {
      next[target + offset] = slot;
    });
    if (next.filter(Boolean).length > 2 && incomingFamily === "image") {
      setComposeError(t("Image comparisons use two slots"));
      return;
    }
    setComposeSlots(next);
    setComposeError(null);
  }

  function clearCompose() {
    setComposeSlots([null, null, null]);
    setComposeError(null);
    setComposeDragSlot(null);
  }

  function removeComposeSlot(index: number) {
    setComposeSlots((current) =>
      current.map((slot, slotIndex) => (slotIndex === index ? null : slot)),
    );
    setComposeError(null);
  }

  async function pickComposeSlot(index: number, mode: PickMode) {
    const family = composeFamily();
    if (family === "image" && index === 2) {
      setComposeError(t("Image comparisons use two slots"));
      return;
    }
    const directory = family === "tree" || (family === null && mode === "folder");
    const picked = await open({
      multiple: false,
      directory,
      filters:
        !directory && family === "image"
          ? [
              {
                name: t("Images"),
                extensions: [
                  "png",
                  "jpg",
                  "jpeg",
                  "gif",
                  "webp",
                  "bmp",
                  "tif",
                  "tiff",
                  "ico",
                ],
              },
            ]
          : undefined,
      title: directory ? t("Choose a folder") : t("Choose a file"),
    });
    if (typeof picked === "string") {
      await assignComposePaths(index, [picked]);
    }
  }

  async function openComposed() {
    const slots = composeSlotsRef.current;
    const ordered = slots.filter((slot): slot is SlotValue => slot !== null);
    if (ordered.length < 2) {
      setComposeError(t("Select at least two items"));
      return;
    }
    if (!slots[0]) {
      setComposeError(t("Fill the left slot first"));
      return;
    }
    const family = slotFamily(ordered[0].kind);
    if (ordered.some((slot) => slotFamily(slot.kind) !== family)) {
      setComposeError(t("Pick items of the same kind"));
      return;
    }
    if (family === "image" && ordered.length !== 2) {
      setComposeError(t("Image comparisons need exactly two images"));
      return;
    }
    const paths = ordered.map((slot) => slot.path);
    setComposeBusy(true);
    setComposeError(null);
    try {
      if (family === "tree") {
        await scanFolders(paths, folderOptionsRef.current);
      } else if (family === "image") {
        await openImages(paths[0], paths[1]);
      } else if (paths.length === 3) {
        await openTriple(paths[0], paths[1], paths[2]);
      } else {
        await openPaths(paths[0], paths[1]);
      }
    } finally {
      setComposeBusy(false);
    }
  }

  async function startComposePick(kind: "file" | "folder" | "image") {
    await newComparison();
    const picked = await open({
      multiple: kind !== "image",
      directory: kind === "folder",
      filters:
        kind === "image"
          ? [
              {
                name: t("Images"),
                extensions: [
                  "png",
                  "jpg",
                  "jpeg",
                  "gif",
                  "webp",
                  "bmp",
                  "tif",
                  "tiff",
                  "ico",
                ],
              },
            ]
          : undefined,
      title:
        kind === "folder"
          ? t("Choose folders")
          : kind === "image"
            ? t("Choose images")
            : t("Choose files"),
    });
    if (typeof picked === "string") {
      await assignComposePaths(0, [picked]);
    } else if (Array.isArray(picked)) {
      await assignComposePaths(0, picked);
    }
  }

  const composeDropRef = useRef<(index: number | null, paths: string[]) => void>(
    () => {},
  );
  composeDropRef.current = (index, paths) => {
    void assignComposePaths(index, paths);
  };

  async function refreshVc() {
    if (!vc) return;
    setVcBusy(true);
    setError(null);
    try {
      const status = await invoke<VcStatus>("vc_status", { path: vc.root });
      setVc(status);
    } catch (err) {
      fail(err);
    } finally {
      setVcBusy(false);
    }
  }

  async function vcCompare(entry: VcEntry) {
    if (!vc) return;
    setVcBusy(true);
    setError(null);
    setNotice(null);
    await stashCurrent();
    try {
      const result = await invoke<VcCompare>("vc_compare", {
        root: vc.root,
        path: entry.path,
        conflicted: entry.state === "conflict",
        untracked: entry.state === "new" || entry.state === "unversioned",
      });
      if (result.kind === "triple" && result.triple) {
        setPaneLabels({
          local: `${entry.path} (local)`,
          merged: entry.path,
          remote: `${entry.path} (remote)`,
        });
        adoptTriple(result.triple);
        setElapsed(result.triple.elapsed_ms);
      } else if (result.pair) {
        const emptySide =
          entry.state === "new" || entry.state === "unversioned";
        setPaneLabels({
          left: emptySide ? `${entry.path} (empty)` : `${entry.path} (HEAD)`,
          right:
            entry.state === "missing"
              ? `${entry.path} (missing)`
              : entry.path,
        });
        adoptPair(result.pair);
        setElapsed(result.pair.elapsed_ms);
      }
    } catch (err) {
      fail(err);
    } finally {
      setVcBusy(false);
    }
  }

  async function vcAction(
    action: "add" | "unstage" | "discard" | "remove",
    entry: VcEntry,
  ) {
    if (!vc) return;
    setVcBusy(true);
    setError(null);
    try {
      await invoke("vc_action", {
        root: vc.root,
        action,
        paths: [entry.path],
      });
      const status = await invoke<VcStatus>("vc_status", { path: vc.root });
      setVc(status);
    } catch (err) {
      fail(err);
    } finally {
      setVcBusy(false);
    }
  }

  async function vcCommit() {
    if (!vc) return;
    setVcBusy(true);
    setError(null);
    try {
      await invoke("vc_commit", { root: vc.root, message: vcMessage });
      setVcMessage("");
      const status = await invoke<VcStatus>("vc_status", { path: vc.root });
      setVc(status);
      setNotice(t("Committed."));
    } catch (err) {
      fail(err);
    } finally {
      setVcBusy(false);
    }
  }

  function updateSyncPoints(next: SyncPoint[]) {
    syncPointsRef.current = next;
    setSyncPoints(next);
  }

  function addSyncPoint() {
    const current = pairRef.current;
    if (!current) return;
    const cursor = cursors[activeSide];
    if (!cursor) {
      setNotice(t("Place the cursor in a pane first."));
      return;
    }
    const line = Math.max(0, cursor.line - 1);
    const clampLine = (value: number, doc: DocView) =>
      Math.max(0, Math.min(value, Math.max(0, doc.lineCount - 1)));
    let base: number;
    let target: number;
    if (activeSide === "left") {
      base = clampLine(line, current.left);
      target = clampLine(mapLine(current.chunks, base, "base"), current.right);
    } else if (activeSide === "right") {
      target = clampLine(line, current.right);
      base = clampLine(mapLine(current.chunks, target, "target"), current.left);
    } else {
      return;
    }
    if (base === 0 || target === 0) {
      setNotice(t("Sync points cannot be placed on the first line."));
      return;
    }
    const next = [
      ...syncPointsRef.current.filter(
        (point) => point.base !== base || point.target !== target,
      ),
      { base, target },
    ].sort((left, right) => left.base - right.base || left.target - right.target);
    updateSyncPoints(next);
    setNotice(
      t("Sync point at {base} ↔ {target}.", {
        base: base + 1,
        target: target + 1,
      }),
    );
    scheduleDiff();
  }

  function clearSyncPoints() {
    updateSyncPoints([]);
    scheduleDiff();
  }

  async function loadPatch(reverse: boolean) {
    const current = pairRef.current;
    if (!current) return;
    setPatchBusy(true);
    try {
      const text = await invoke<string>("format_patch", {
        leftId: current.left.docId,
        rightId: current.right.docId,
        leftLabel: current.left.path,
        rightLabel: current.right.path,
        reverse,
        context: 3,
      });
      setPatch(text);
      setPatchReverse(reverse);
    } catch (error) {
      fail(error);
    } finally {
      setPatchBusy(false);
    }
  }

  function openPatch() {
    void loadPatch(patchReverse);
  }

  function closePatch() {
    setPatch(null);
  }

  async function copyPatch() {
    if (!patch) return;
    try {
      await writeText(patch);
      setNotice(t("Patch copied to the clipboard."));
    } catch (error) {
      fail(error);
    }
  }

  async function savePatch() {
    if (!patch) return;
    const path = await save({
      defaultPath: "changes.patch",
      filters: [{ name: "Patch", extensions: ["patch", "diff"] }],
    });
    if (!path || typeof path !== "string") return;
    try {
      await invoke("write_text_file", { path, contents: patch });
      setNotice(t("Patch saved to {path}", { path }));
    } catch (error) {
      fail(error);
    }
  }

  function scheduleDiff() {
    if (diffTimer.current !== null) window.clearTimeout(diffTimer.current);
    diffTimer.current = window.setTimeout(() => {
      const current = tripleRef.current;
      if (current) {
        const seq = ++diffSeq.current;
        void invoke<TripleDiff>("diff_triple", {
          localId: current.local.docId,
          mergedId: current.merged.docId,
          remoteId: current.remote.docId,
        })
          .then((result) => {
            if (seq !== diffSeq.current) return;
            setTriple((prev) =>
              prev
                ? {
                    ...prev,
                    chunks: result.chunks,
                    elapsed_ms: result.elapsed_ms,
                  }
                : prev,
            );
          })
          .catch((err) => fail(err));
        return;
      }
      const currentPair = pairRef.current;
      if (!currentPair) return;
      const seq = ++diffSeq.current;
      void invoke<DiffResult>("diff_docs", {
        leftId: currentPair.left.docId,
        rightId: currentPair.right.docId,
        ignoreBlankLines: ignoreBlankRef.current,
        textFilters: textFiltersRef.current,
        syncPoints: syncPointsRef.current,
      })
        .then((result) => {
          if (seq !== diffSeq.current) return;
          setPair((prev) =>
            prev
              ? {
                  ...prev,
                  chunks: result.chunks,
                  added: result.added,
                  removed: result.removed,
                  elapsed_ms: result.elapsed_ms,
                }
              : prev,
          );
        })
        .catch((err) => fail(err));
    }, 180);
  }

  function sendEdits(docId: number, edits: Edit[]) {
    const previous = queues.current.get(docId) ?? Promise.resolve();
    const next = previous
      .then(async () => {
        const baseVersion = versions.current.get(docId) ?? 0;
        const result = await invoke<EditResult>("apply_edits", {
          docId,
          baseVersion,
          edits,
        });
        versions.current.set(docId, result.version);
        updateDoc(docId, {
          version: result.version,
          dirty: result.dirty,
          lineCount: result.lineCount,
        });
        if (!result.applied) {
          const text = await invoke<string>("doc_text", { docId });
          updateDoc(docId, { text });
          setResync({ docId, token: ++resyncToken.current, text });
        }
      })
      .catch((err) => fail(err));
    queues.current.set(docId, next);
    void next.then(() => scheduleDiff());
  }

  async function waitForDoc(docId: number) {
    await (queues.current.get(docId) ?? Promise.resolve());
  }

  async function saveDoc(docId: number) {
    await waitForDoc(docId);
    const latest = findDoc(docId);
    if (!latest || latest.readonly) return;
    setSaving(true);
    try {
      const meta = await invoke<DocMeta>("save_doc", { docId });
      updateDoc(docId, meta);
      if (tripleRef.current?.merged.docId === docId) {
        logConsole(
          "info",
          t("Saved {name}", { name: pathName(latest.path) }),
        );
      }
    } catch (err) {
      fail(err);
    } finally {
      setSaving(false);
    }
  }

  async function saveDocAs(docId: number) {
    const latest = findDoc(docId);
    if (!latest) return;
    const target = await save({ defaultPath: latest.path });
    if (typeof target !== "string") return;
    await waitForDoc(docId);
    setSaving(true);
    try {
      const meta = await invoke<DocMeta>("save_doc_as", {
        docId,
        path: target,
      });
      updateDoc(docId, meta);
    } catch (err) {
      fail(err);
    } finally {
      setSaving(false);
    }
  }

  async function saveAll() {
    for (const doc of docsList()) {
      if (doc.dirty) await saveDoc(doc.docId);
    }
  }
  saveAllRef.current = () => void saveAll();

  async function revertDoc(docId: number) {
    const doc = findDoc(docId);
    if (!doc) return;
    if (doc.dirty) {
      askConfirm(
        t("Discard changes"),
        t("Discard unsaved changes in {names}?", { names: doc.name }),
        t("Discard changes"),
        () => void performRevert(docId),
      );
      return;
    }
    await performRevert(docId);
  }

  async function performRevert(docId: number) {
    await waitForDoc(docId);
    try {
      const view = await invoke<DocView>("revert_doc", { docId });
      versions.current.set(docId, view.version);
      updateDoc(docId, view);
      setResync({ docId, token: ++resyncToken.current, text: view.text });
      scheduleDiff();
    } catch (err) {
      fail(err);
    }
  }

  async function toggleReadonly(docId: number, readonly: boolean) {
    try {
      const meta = await invoke<DocMeta>("set_doc_readonly", {
        docId,
        readonly,
      });
      updateDoc(docId, meta);
    } catch (err) {
      fail(err);
    }
  }

  async function compare() {
    if (mode === "triple") {
      if (!localPath || !mergedPath || !remotePath) return;
      await openTriple(localPath, mergedPath, remotePath, false, false);
    } else {
      if (!leftPath || !rightPath) return;
      await openPaths(leftPath, rightPath, false, false);
    }
  }

  function scrollView(side: PaneSide, line: number) {
    const view = views.current[side];
    if (!view) return;
    view.dispatch({
      effects: EditorView.scrollIntoView(lineStartPos(view.state.doc, line), {
        y: "center",
      }),
    });
  }

  function scrollToChange(chunk: Chunk | MergeChunk) {
    if ("merged_start" in chunk) {
      scrollView("local", chunk.local_start);
      scrollView("merged", chunk.merged_start);
      scrollView("remote", chunk.remote_start);
    } else {
      scrollView("left", chunk.base_start);
      scrollView("right", chunk.target_start);
    }
  }

  function goToChange(delta: number) {
    if (!changes.length) return;
    const next =
      activeChange < 0
        ? delta > 0
          ? 0
          : changes.length - 1
        : (activeChange + delta + changes.length) % changes.length;
    setActiveChange(next);
    scrollToChange(changes[next]);
  }

  function changeForAction(): { chunk: Chunk | MergeChunk; index: number } | null {
    if (!changes.length) return null;
    const index = activeChange >= 0 ? activeChange : 0;
    return { chunk: changes[index], index };
  }

  function copyChunk(direction: "leftToRight" | "rightToLeft") {
    const selected = changeForAction();
    if (!selected || "merged_start" in selected.chunk) return;
    applyCopy(selected.chunk, direction);
  }

  function chunkOffsetIndex(offset: number): number {
    if (!changes.length) return -1;
    const base = activeChange >= 0 ? activeChange : 0;
    const index = base + offset;
    return index >= 0 && index < changes.length ? index : -1;
  }

  function copyChunkAt(offset: number, direction: "leftToRight" | "rightToLeft") {
    const index = chunkOffsetIndex(offset);
    if (index < 0) return;
    const chunk = changes[index];
    if ("merged_start" in chunk) return;
    applyCopy(chunk, direction);
  }

  function applyCopy(
    chunk: Chunk,
    direction: "leftToRight" | "rightToLeft",
  ) {
    const source =
      direction === "leftToRight"
        ? views.current.left
        : views.current.right;
    const target =
      direction === "leftToRight"
        ? views.current.right
        : views.current.left;
    if (!source || !target) return;
    const [sourceStart, sourceEnd, targetStart, targetEnd] =
      direction === "leftToRight"
        ? [
            chunk.base_start,
            chunk.base_end,
            chunk.target_start,
            chunk.target_end,
          ]
        : [
            chunk.target_start,
            chunk.target_end,
            chunk.base_start,
            chunk.base_end,
          ];
    let text = lineRangeText(source.state.doc, sourceStart, sourceEnd);
    const doc = target.state.doc;
    const from = lineStartPos(doc, targetStart);
    const to = lineStartPos(doc, targetEnd);
    if (text && !text.endsWith("\n") && to < doc.length) text += "\n";
    target.dispatch({
      changes: { from, to, insert: text },
      selection: { anchor: from + text.length },
      scrollIntoView: true,
    });
    target.focus();
    setActiveChange(-1);
  }

  function useSide(source: "local" | "remote") {
    const selected = changeForAction();
    if (!selected || !("merged_start" in selected.chunk)) return;
    const chunk = selected.chunk;
    const srcView = views.current[source];
    const mergedView = views.current.merged;
    if (!srcView || !mergedView) return;
    const [sourceStart, sourceEnd] =
      source === "local"
        ? [chunk.local_start, chunk.local_end]
        : [chunk.remote_start, chunk.remote_end];
    let text = lineRangeText(srcView.state.doc, sourceStart, sourceEnd);
    const doc = mergedView.state.doc;
    const from = lineStartPos(doc, chunk.merged_start);
    const to = lineStartPos(doc, chunk.merged_end);
    if (text && !text.endsWith("\n") && to < doc.length) text += "\n";
    mergedView.dispatch({
      changes: { from, to, insert: text },
      selection: { anchor: from + text.length },
      scrollIntoView: true,
    });
    mergedView.focus();
    setActiveChange(-1);
  }

  function logConsole(level: "info" | "error", message: string) {
    const next = [
      ...consoleEntriesRef.current.slice(-(CONSOLE_LIMIT - 1)),
      { at: Date.now(), level, message },
    ];
    consoleEntriesRef.current = next;
    consoleOpenRef.current = true;
    setConsoleEntries(next);
    setConsoleOpen(true);
  }

  async function copyConsole() {
    const text = consoleEntriesRef.current
      .map((entry) => {
        const time = new Date(entry.at).toLocaleTimeString();
        return `[${time}] ${entry.message}`;
      })
      .join("\n");
    if (!text) return;
    try {
      await writeText(text);
      setNotice(t("Merge log copied to the clipboard."));
    } catch (err) {
      fail(err);
    }
  }

  async function autoMerge() {
    const current = tripleRef.current;
    if (!current) return;
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const result = await invoke<{
        doc: DocView;
        unresolved: number;
        applied: number;
      }>("auto_merge", {
        localId: current.local.docId,
        mergedId: current.merged.docId,
        remoteId: current.remote.docId,
      });
      const message = result.unresolved
        ? t("Auto-merged {count} chunk(s); {conflicts} conflict(s) remain", {
            count: result.applied,
            conflicts: result.unresolved,
          })
        : t("Auto-merged {count} chunk(s)", { count: result.applied });
      logConsole("info", message);
      applyMergedView(result, message);
    } catch (err) {
      logConsole("error", t("Auto-merge failed: {message}", { message: String(err) }));
      fail(err);
    } finally {
      setBusy(false);
    }
  }

  autoMergeRef.current = () => void autoMerge();

  function applyMergedView(
    result: { doc: DocView; unresolved: number; applied: number },
    message: string,
  ) {
    versions.current.set(result.doc.docId, result.doc.version);
    updateDoc(result.doc.docId, result.doc);
    setResync({
      docId: result.doc.docId,
      token: ++resyncToken.current,
      text: result.doc.text,
    });
    setActiveChange(-1);
    setNotice(message);
    scheduleDiff();
  }

  async function mergeAll(side: "local" | "remote", resolve: boolean) {
    const current = tripleRef.current;
    if (!current) return;
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const result = await invoke<{
        doc: DocView;
        unresolved: number;
        applied: number;
      }>("merge_all", {
        localId: current.local.docId,
        mergedId: current.merged.docId,
        remoteId: current.remote.docId,
        side,
        resolve,
      });
      const sideLabel = t(side);
      const message = result.unresolved
        ? t("{verb} {count} chunk(s) from {side}; {conflicts} conflict(s) remain", {
            verb: resolve ? t("Resolved") : t("Pulled"),
            count: result.applied,
            side: sideLabel,
            conflicts: result.unresolved,
          })
        : t("{verb} {count} chunk(s) from {side}", {
            verb: resolve ? t("Resolved") : t("Pulled"),
            count: result.applied,
            side: sideLabel,
          });
      logConsole("info", message);
      applyMergedView(result, message);
    } catch (err) {
      logConsole("error", t("Merge all failed: {message}", { message: String(err) }));
      fail(err);
    } finally {
      setBusy(false);
    }
  }

  autoMergeRef.current = () => void autoMerge();

  function deleteChange() {
    const selected = changeForAction();
    if (!selected || "merged_start" in selected.chunk) return;
    applyDelete(selected.chunk);
  }

  function deleteChangeAt(offset: number) {
    const index = chunkOffsetIndex(offset);
    if (index < 0) return;
    const chunk = changes[index];
    if ("merged_start" in chunk) return;
    applyDelete(chunk);
  }

  function applyDelete(chunk: Chunk) {
    const view = views.current[activeSide];
    if (!view) return;
    const start = activeSide === "left" ? chunk.base_start : chunk.target_start;
    const end = activeSide === "left" ? chunk.base_end : chunk.target_end;
    if (start === end) return;
    const doc = view.state.doc;
    const from = lineStartPos(doc, start);
    const to = lineStartPos(doc, end);
    view.dispatch({ changes: { from, to, insert: "" }, selection: { anchor: from } });
    view.focus();
    setActiveChange(-1);
  }

  function runChunkAction(action: string) {
    if (action === "copyAbove") copyChunkAt(-1, "leftToRight");
    else if (action === "copyBelow") copyChunkAt(1, "leftToRight");
    else if (action === "copyAboveBack") copyChunkAt(-1, "rightToLeft");
    else if (action === "copyBelowBack") copyChunkAt(1, "rightToLeft");
    else if (action === "deleteAbove") deleteChangeAt(-1);
    else if (action === "deleteBelow") deleteChangeAt(1);
  }

  function activeEditor(): EditorView | null {
    return views.current[activeSide] ?? null;
  }

  function visibleSides(): PaneSide[] {
    if (mode === "pair") return ["left", "right"];
    if (mode === "triple") return ["local", "merged", "remote"];
    return [];
  }

  function docForSide(side: PaneSide): DocView | null {
    const currentPair = pairRef.current;
    const currentTriple = tripleRef.current;
    if (side === "left") return currentPair?.left ?? null;
    if (side === "right") return currentPair?.right ?? null;
    if (side === "local") return currentTriple?.local ?? null;
    if (side === "merged") return currentTriple?.merged ?? null;
    if (side === "remote") return currentTriple?.remote ?? null;
    return null;
  }

  async function swapFiles() {
    const current = pairRef.current;
    if (!current) return;
    const inverted = syncPointsRef.current.map((point) => ({
      base: point.target,
      target: point.base,
    }));
    try {
      const next = await invoke<PairView>("swap_docs", {
        leftId: current.left.docId,
        rightId: current.right.docId,
        ignoreBlankLines: ignoreBlankRef.current,
        textFilters: textFiltersRef.current,
        syncPoints: inverted,
      });
      updateSyncPoints(inverted);
      adoptPair(next);
      setNotice(t("Swapped panes"));
    } catch (err) {
      fail(err);
    }
  }

  async function pushFile(from: "left" | "right") {
    const current = pairRef.current;
    if (!current) return;
    const source = from === "left" ? current.left : current.right;
    const target = from === "left" ? current.right : current.left;
    const targetSide = from === "left" ? "right" : "left";
    const view = views.current[targetSide];
    if (!view) return;
    try {
      const text = await invoke<string>("doc_text", { docId: source.docId });
      view.dispatch({
        changes: { from: 0, to: view.state.doc.length, insert: text },
        selection: { anchor: 0 },
      });
      view.focus();
      setNotice(
        t("Copied {source} over {target}", {
          source: source.name,
          target: target.name,
        }),
      );
    } catch (err) {
      fail(err);
    }
  }

  async function deleteActiveFile() {
    const doc = docForSide(activeSide);
    if (!doc) return;
    askConfirm(
      t("Delete file"),
      t("Move {name} to the trash?", { name: doc.path }),
      t("Move to trash"),
      () => void performDelete(doc),
    );
  }

  async function performDelete(doc: DocView) {
    try {
      await invoke("delete_doc", { docId: doc.docId });
      closeDocs();
      setPair(null);
      setTriple(null);
      setMode("pair");
      setNotice(t("Moved {name} to the trash", { name: doc.name }));
    } catch (err) {
      fail(err);
    }
  }

  async function openActiveFile(reveal: boolean) {
    const doc = docForSide(activeSide);
    if (!doc) return;
    try {
      await invoke("open_path", { path: doc.path, reveal });
    } catch (err) {
      fail(err);
    }
  }

  async function saveComparison() {
    const kind =
      mode === "folder"
        ? "Folder"
        : mode === "triple"
          ? "Merge"
          : mode === "vc"
            ? "Version control"
            : "File";
    const paths =
      mode === "folder"
        ? (folder?.roots ?? [])
        : mode === "vc"
          ? vc
            ? [vc.root]
            : []
          : mode === "triple"
            ? triple
              ? [triple.local.path, triple.merged.path, triple.remote.path]
              : []
            : mode === "image"
              ? images
                ? [images.left.path, images.right.path]
                : []
              : pair
                ? [pair.left.path, pair.right.path]
                : [leftPath, rightPath].filter((path): path is string => Boolean(path));
    if (paths.length === 0 || paths.some((path) => path.length === 0)) {
      setNotice(t("Open a comparison before saving it"));
      return;
    }
    try {
      const target = await save({
        defaultPath: "comparison.meldcmp",
        filters: [{ name: "Meld comparison", extensions: ["meldcmp"] }],
      });
      if (!target) return;
      await invoke("write_comparison_file", { path: target, kind, paths });
      setNotice(t("Comparison saved to {name}", { name: baseName(target) }));
    } catch (error) {
      fail(error);
    }
  }

  async function copyActivePath() {
    const doc = docForSide(activeSide);
    if (!doc) return;
    try {
      await writeText(doc.path);
      setNotice(t("Copied path"));
    } catch {
      setNotice(doc.path);
    }
  }

  function findInActive() {
    const view = activeEditor();
    if (!view) return;
    view.focus();
    openSearchPanel(view);
  }

  function openFindAll() {
    setFindOpen(true);
    setFindVersion((value) => value + 1);
  }

  function closeFind() {
    setFindOpen(false);
    setFindMatches([]);
  }

  function gotoFind(index: number) {
    const hits = findMatchesRef.current;
    if (hits.length === 0) return;
    const next = ((index % hits.length) + hits.length) % hits.length;
    findIndexRef.current = next;
    setFindIndex(next);
    const hit = hits[next];
    const view = views.current[hit.side];
    if (!view) return;
    setActiveSide(hit.side);
    view.dispatch({
      selection: { anchor: hit.from, head: hit.to },
      effects: EditorView.scrollIntoView(hit.from, { y: "center" }),
    });
    view.focus();
  }

  function findNext() {
    gotoFind(findIndexRef.current + 1);
  }

  function findPrevious() {
    gotoFind(findIndexRef.current - 1);
  }

  findActions.current = {
    open: openFindAll,
    next: findNext,
    previous: findPrevious,
    close: closeFind,
  };

  function goToLine() {
    const view = activeEditor();
    if (!view) return;
    const current = view.state.doc.lineAt(view.state.selection.main.head);
    setGotoValue(String(current.number));
  }

  function jumpToLine() {
    const view = activeEditor();
    if (!view || gotoValue === null) return;
    const number = Number.parseInt(gotoValue, 10);
    setGotoValue(null);
    if (!Number.isFinite(number)) return;
    const line = Math.min(Math.max(number, 1), view.state.doc.lines);
    const pos = view.state.doc.line(line).from;
    view.dispatch({
      selection: { anchor: pos },
      effects: EditorView.scrollIntoView(pos, { y: "center" }),
    });
    view.focus();
  }

  changeActions.current = {
    next: () => goToChange(1),
    previous: () => goToChange(-1),
  };

  async function applySavedComparison(path: string, notes: string[]) {
    try {
      const saved = await invoke<SavedComparison>("read_comparison_file", {
        path,
      });
      const files = saved.paths;
      const kind = saved.kind.toLowerCase();
      if (kind === "folder") {
        await scanFolders(files.slice(0, 3), folderOptionsRef.current);
        notes.push(`opened folder comparison ${path}`);
        return;
      }
      if (kind === "version control") {
        await openVc(files[0]);
        notes.push(`opened version control ${path}`);
        return;
      }
      if (kind === "merge" || files.length >= 3) {
        setLocalPath(files[0]);
        setMergedPath(files[1]);
        setRemotePath(files[2]);
        await openTriple(files[0], files[1], files[2]);
      } else if (files.length === 2) {
        if (isImagePath(files[0]) && isImagePath(files[1])) {
          await openImages(files[0], files[1]);
        } else {
          setLeftPath(files[0]);
          setRightPath(files[1]);
          await openPaths(files[0], files[1]);
        }
      } else {
        await openVc(files[0]);
      }
      notes.push(`opened ${kind} comparison ${path}`);
    } catch (error) {
      notes.push(`cannot load ${path}: ${error}`);
    }
  }

  // Command-line comparisons open immediately (Meld-compatible options are
  // parsed by the Rust side; multiple `--diff` groups are queued for tabs).
  async function applyLaunchSpec(spec: LaunchSpec) {
    const notes: string[] = [];
    const singlePath =
      spec.comparisons.length === 1 && spec.comparisons[0].paths.length === 1
        ? spec.comparisons[0].paths[0]
        : null;
    const savedPath =
      spec.comparisonFile ??
      (singlePath && singlePath.toLowerCase().endsWith(".meldcmp")
        ? singlePath
        : null);
    if (savedPath) {
      await applySavedComparison(savedPath, notes);
      // Let the restored comparison render so the next group stashes it as a tab.
      await new Promise((resolve) => setTimeout(resolve, 80));
    }
    for (const group of spec.comparisons) {
      if (
        savedPath &&
        singlePath &&
        group.paths.length === 1 &&
        group.paths[0] === singlePath
      ) {
        continue;
      }
      const files = group.paths;
      if (files.length >= 3) {
        if (group.autoMerge) {
          const triple = await openTriple(files[0], files[1], files[2]);
          if (triple) {
            if (group.labels.length >= 3) {
              setPaneLabels({
                local: group.labels[0],
                merged: group.labels[1],
                remote: group.labels[2],
              });
            }
            const merged = await invoke<{
              doc: DocView;
              unresolved: number;
              applied: number;
            }>("auto_merge", {
              localId: triple.local.docId,
              mergedId: triple.merged.docId,
              remoteId: triple.remote.docId,
            });
            applyMergedView(
              merged,
              merged.unresolved
                ? `Auto-merged ${merged.applied} chunk(s); ${merged.unresolved} conflict(s) remain`
                : `Auto-merged ${merged.applied} chunk(s)`,
            );
            if (group.output) {
              const meta = await invoke<DocMeta>("save_doc_as", {
                docId: merged.doc.docId,
                path: group.output,
              });
              updateDoc(meta.docId, meta);
              notes.push(`merge written to ${group.output}`);
            }
          }
        } else {
          try {
            const summary = await invoke<FolderSummary>("folder_open", {
              paths: [files[0], files[1], files[2]],
              options: folderOptionsRef.current,
            });
            await stashCurrent();
            setError(null);
            setPair(null);
            setTriple(null);
            setImages(null);
            setFolder(summary);
            setMode("folder");
          } catch {
            const triple = await openTriple(files[0], files[1], files[2]);
            if (triple && group.labels.length >= 3) {
              setPaneLabels({
                local: group.labels[0],
                merged: group.labels[1],
                remote: group.labels[2],
              });
            }
          }
        }
      } else if (files.length >= 2) {
        try {
          const summary = await invoke<FolderSummary>("folder_open", {
            paths: [files[0], files[1]],
            options: folderOptionsRef.current,
          });
          await stashCurrent();
          setError(null);
          setPair(null);
          setTriple(null);
          setImages(null);
          setFolder(summary);
          setMode("folder");
        } catch {
          await openPaths(files[0], files[1]);
          if (group.labels.length >= 2) {
            setPaneLabels({
              left: group.labels[0],
              right: group.labels[1],
            });
          }
        }
      } else if (files.length === 1) {
        await openVc(files[0]);
      }
      // Let React commit this comparison and refresh the view refs before
      // the next group stashes it as a background tab.
      await new Promise((resolve) => setTimeout(resolve, 80));
    }
    if (notes.length) setNotice(notes.join("; "));
  }

  useEffect(() => {
    if (launchHandled.current) return;
    launchHandled.current = true;
    void (async () => {
      try {
        const spec = await invoke<LaunchSpec>("launch_spec");
        await applyLaunchSpec(spec);
      } catch {
        // Not running inside the Tauri shell (e.g. a plain browser preview).
      }
    })();
  }, []);

  // A second launch (double-click, CLI, or `--diff`) reuses this window and
  // opens the requested comparisons as extra tabs.
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let disposed = false;
    void listen<LaunchSpec>("launch-spec", (event) => {
      void applyLaunchSpec(event.payload);
    })
      .then((stop) => {
        if (disposed) stop();
        else unlisten = stop;
      })
      .catch(() => {
        // Event API is unavailable outside the Tauri shell.
      });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  // Files or folders dropped on the window open as a new comparison.
  async function openDroppedPaths(paths: string[]) {
    if (paths.length === 0) return;
    if (paths.length > 3) {
      setNotice(t("Drop up to three files or folders to compare"));
      return;
    }
    if (paths.length === 1 && paths[0].toLowerCase().endsWith(".meldcmp")) {
      const notes: string[] = [];
      await applySavedComparison(paths[0], notes);
      setNotice(notes.join(" · ") || null);
      return;
    }
    try {
      const dirs = await invoke<boolean[]>("paths_are_dirs", { paths });
      if (dirs.every(Boolean)) {
        if (paths.length === 1) await openVc(paths[0]);
        else await scanFolders(paths, folderOptionsRef.current);
        return;
      }
      if (dirs.some(Boolean)) {
        setNotice(t("Drop either files or folders, not a mix of both"));
        return;
      }
      if (paths.length === 2) await openPaths(paths[0], paths[1]);
      else if (paths.length === 3) {
        await openTriple(paths[0], paths[1], paths[2]);
      } else {
        await openPaths(paths[0], paths[0]);
      }
    } catch (err) {
      fail(err);
    }
  }

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let disposed = false;
    function slotAt(position: { toLogical(scale: number): { x: number; y: number } }) {
      try {
        const point = position.toLogical(window.devicePixelRatio);
        const target = document.elementFromPoint(point.x, point.y);
        const card = target?.closest("[data-home-slot]");
        if (!card) return null;
        const index = Number(card.getAttribute("data-home-slot"));
        return Number.isInteger(index) ? index : null;
      } catch {
        return null;
      }
    }
    void getCurrentWindow()
      .onDragDropEvent((event) => {
        const payload = event.payload;
        if (payload.type === "enter" || payload.type === "over") {
          if (homeVisibleRef.current) {
            setDropActive(false);
            setComposeDragSlot(slotAt(payload.position));
          } else {
            setDropActive(true);
            setComposeDragSlot(null);
          }
        } else if (payload.type === "drop") {
          const target = homeVisibleRef.current ? slotAt(payload.position) : null;
          setDropActive(false);
          setComposeDragSlot(null);
          if (homeVisibleRef.current) {
            composeDropRef.current(target, payload.paths);
          } else {
            void openDroppedPaths(payload.paths);
          }
        } else {
          setDropActive(false);
          setComposeDragSlot(null);
        }
      })
      .then((stop) => {
        if (disposed) stop();
        else unlisten = stop;
      })
      .catch(() => {
        // Drag and drop is unavailable outside the Tauri shell.
      });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    if (!import.meta.env.DEV) return;
    (
      window as unknown as {
        __ccmpOpen?: Record<string, (...args: never[]) => unknown>;
      }
    ).__ccmpOpen = {
      pair: openPaths as (...args: never[]) => unknown,
      triple: openTriple as (...args: never[]) => unknown,
      folders: scanFolders as (...args: never[]) => unknown,
      vc: openVc as (...args: never[]) => unknown,
      images: openImages as (...args: never[]) => unknown,
      drop: openDroppedPaths as (...args: never[]) => unknown,
    };
    (
      window as unknown as {
        __ccmpCompose?: {
          set(index: number, path: string): Promise<void>;
          drop(index: number | null, paths: string[]): Promise<void>;
          open(): Promise<void>;
          clear(): void;
          slots(): (SlotValue | null)[];
        };
      }
    ).__ccmpCompose = {
      set: (index, path) => assignComposePaths(index, [path]),
      drop: (index, paths) => assignComposePaths(index, paths),
      open: openComposed,
      clear: clearCompose,
      slots: () => composeSlotsRef.current,
    };
  });

  useEffect(() => {
    setActiveChange(-1);
    setCursors({});
  }, [
    pair?.left.docId,
    pair?.right.docId,
    triple?.local.docId,
    triple?.merged.docId,
    triple?.remote.docId,
  ]);

  useEffect(() => {
    setActiveChange((prev) =>
      prev >= changes.length ? (changes.length ? 0 : -1) : prev,
    );
  }, [changes.length]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.defaultPrevented) return;
      const mod = event.ctrlKey || event.metaKey;
      if (event.key === "F1") {
        event.preventDefault();
        setHelpOpen((open) => !open);
      } else if (mod && event.key.toLowerCase() === "s") {
        event.preventDefault();
        saveAllRef.current();
      } else if (event.altKey && event.key === "ArrowDown") {
        event.preventDefault();
        changeActions.current.next();
      } else if (event.altKey && event.key === "ArrowUp") {
        event.preventDefault();
        changeActions.current.previous();
      } else if (mod && !event.altKey && event.key.toLowerCase() === "d") {
        event.preventDefault();
        changeActions.current.next();
      } else if (mod && !event.altKey && event.key.toLowerCase() === "e") {
        event.preventDefault();
        changeActions.current.previous();
      } else if (event.key === "Escape" && findOpenRef.current) {
        event.preventDefault();
        findActions.current.close();
      } else if (mod && event.shiftKey && event.key.toLowerCase() === "f") {
        event.preventDefault();
        findActions.current.open();
      } else if (mod && event.key.toLowerCase() === "f") {
        event.preventDefault();
        findInActive();
      } else if (event.key === "F3") {
        event.preventDefault();
        if (event.shiftKey) findActions.current.previous();
        else findActions.current.next();
      } else if (mod && event.key.toLowerCase() === "i") {
        event.preventDefault();
        goToLine();
      } else if (mod && event.shiftKey && event.key.toLowerCase() === "m") {
        event.preventDefault();
        autoMergeRef.current();
      } else if (event.altKey && event.key === "\\") {
        event.preventDefault();
        swapRef.current();
      } else if (event.altKey && event.key === "ArrowLeft") {
        event.preventDefault();
        pushRef.current("right");
      } else if (event.altKey && event.key === "ArrowRight") {
        event.preventDefault();
        pushRef.current("left");
      } else if (event.altKey && event.key === "Delete") {
        event.preventDefault();
        deleteRef.current();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [activeSide]);

  useEffect(() => {
    const sides = mode === "triple" ? TRIPLE_SIDES : PAIR_SIDES;
    const viewsBySide = new Map<PaneSide, EditorView>();
    for (const side of sides) {
      const view = views.current[side];
      if (view) viewsBySide.set(side, view);
    }
    if (viewsBySide.size < 2) return;
    const spanCache = new Map<string, LineSpan[]>();
    const spansBetween = (
      fromSide: PaneSide,
      toSide: PaneSide,
    ): LineSpan[] | null => {
      const key = `${fromSide}:${toSide}`;
      const cached = spanCache.get(key);
      if (cached) return cached;
      let source: Array<Chunk | MergeChunk> | null = null;
      if (pair) source = pair.chunks;
      else if (triple) source = triple.chunks;
      if (!source) return null;
      const spans = source.map((chunk) => ({
        from: chunkSpan(chunk, fromSide),
        to: chunkSpan(chunk, toSide),
      }));
      spanCache.set(key, spans);
      return spans;
    };
    const applyScroll = (to: EditorView, top: number) => {
      to.scrollDOM.scrollTop = top;
      // Remember the clamped value so the scroll event triggered by this write
      // can be recognised as an echo instead of a user scroll.
      syncEcho.current.set(to, to.scrollDOM.scrollTop);
    };
    const sync = (from: EditorView) => {
      const fromSide = [...viewsBySide.entries()].find(
        ([, view]) => view === from,
      )?.[0];
      if (!fromSide) return;
      const scroller = from.scrollDOM;
      const heights = [...viewsBySide.values()].map(
        (pane) => pane.scrollDOM.scrollHeight,
      );
      const aligned =
        !viewOptions.wrap &&
        heights.every((height) => Math.abs(height - heights[0]) <= 2);
      if (aligned) {
        // Both editors reserve the same vertical space for each chunk (alignment
        // gaps), so an identical scrollTop keeps the corresponding lines level.
        for (const to of viewsBySide.values()) {
          if (to === from) continue;
          applyScroll(to, scroller.scrollTop);
          const maxX = to.scrollDOM.scrollWidth - to.scrollDOM.clientWidth;
          to.scrollDOM.scrollLeft = Math.max(
            0,
            Math.min(maxX, scroller.scrollLeft),
          );
        }
        return;
      }
      const anchorY =
        scroller.scrollTop + scroller.clientHeight * SYNC_ANCHOR;
      const block = from.lineBlockAtHeight(anchorY);
      const line = from.state.doc.lineAt(block.from).number;
      const fraction =
        block.height > 0
          ? Math.min(1, Math.max(0, (anchorY - block.top) / block.height))
          : 0;
      for (const [toSide, to] of viewsBySide) {
        if (to === from) continue;
        const spans = spansBetween(fromSide, toSide);
        if (!spans) continue;
        const targetLine = Math.max(
          1,
          Math.min(to.state.doc.lines, mapLineThroughSpans(line, spans)),
        );
        const targetBlock = to.lineBlockAt(
          to.state.doc.line(targetLine).from,
        );
        const targetY = targetBlock.top + fraction * targetBlock.height;
        const max = to.scrollDOM.scrollHeight - to.scrollDOM.clientHeight;
        applyScroll(
          to,
          Math.max(
            0,
            Math.min(max, targetY - to.scrollDOM.clientHeight * SYNC_ANCHOR),
          ),
        );
        const maxX =
          to.scrollDOM.scrollWidth - to.scrollDOM.clientWidth;
        to.scrollDOM.scrollLeft = Math.max(
          0,
          Math.min(maxX, from.scrollDOM.scrollLeft),
        );
      }
    };
    const listeners = [...viewsBySide.values()].map((view) => {
      const listener = () => {
        const expected = syncEcho.current.get(view);
        if (expected !== undefined) {
          syncEcho.current.delete(view);
          if (Math.abs(expected - view.scrollDOM.scrollTop) <= 1.5) return;
        }
        sync(view);
      };
      view.scrollDOM.addEventListener("scroll", listener, { passive: true });
      return [view, listener] as const;
    });
    return () => {
      for (const [view, listener] of listeners) {
        view.scrollDOM.removeEventListener("scroll", listener);
      }
    };
  }, [pair, triple, mode, viewOptions.wrap, viewsVersion]);

  const leftDoc = pair?.left ?? null;
  const rightDoc = pair?.right ?? null;
  const hasView = Boolean(pair || triple || folder || vc || images);
  const tabTitle = currentTitle();
  const localDoc = triple?.local ?? null;
  const mergedDoc = triple?.merged ?? null;
  const remoteDoc = triple?.remote ?? null;
  const syncHighlights = (side: "base" | "target"): Highlight[] =>
    syncPoints.map((point) => {
      const line = side === "base" ? point.base : point.target;
      return { kind: "sync" as const, start: line, end: line + 1 };
    });
  const leftHighlights = pair
    ? [...pairHighlights(pair.chunks, "left"), ...syncHighlights("base")]
    : [];
  const rightHighlights = pair
    ? [...pairHighlights(pair.chunks, "right"), ...syncHighlights("target")]
    : [];
  const localHighlights = triple
    ? tripleHighlights(triple.chunks, "local")
    : [];
  const mergedHighlights = triple
    ? tripleHighlights(triple.chunks, "merged")
    : [];
  const remoteHighlights = triple
    ? tripleHighlights(triple.chunks, "remote")
    : [];

  function sideLabel(side: PaneSide): string {
    return t(side);
  }

  function paneHeader(
    doc: DocView | null,
    side: PaneSide,
    fallback: string | null,
    label?: string,
  ) {
    return (
      <div className="pane-head">
        <span className="pane-title" title={label ?? doc?.path ?? ""}>
          {label
            ? label
            : doc
              ? doc.name
              : fallback
                ? fallback.split(/[\\/]/).pop()
                : sideLabel(side)}
          {doc?.dirty ? (
            <span className="dirty-dot" title={t("Unsaved changes")} />
          ) : null}
        </span>
        {doc ? (
          <span className="pane-meta">
            {doc.encoding} · {doc.eol.toUpperCase()} ·{" "}
            {tp("{count} line", "{count} lines", doc.lineCount)}
            {doc.readonly ? ` · ${t("read-only")}` : ""}
            {doc.lossy ? ` · ${t("lossy")}` : ""}
          </span>
        ) : null}
        {doc ? (
          <span className="pane-actions">
            <IconButton
              icon="save"
              label={t("Save this file")}
              title={t("Save this file")}
              disabled={!doc.dirty}
              onClick={() => void saveDoc(doc.docId)}
            />
            <IconButton
              icon="file"
              label={t("Save as…")}
              title={t("Save as…")}
              onClick={() => void saveDocAs(doc.docId)}
            />
            <IconButton
              icon="refresh"
              label={t("Reload from disk")}
              title={t("Reload from disk")}
              disabled={!doc.dirty}
              onClick={() => void revertDoc(doc.docId)}
            />
            <IconButton
              icon={doc.readonly ? "lock" : "unlock"}
              label={doc.readonly ? t("Make writable") : t("Lock")}
              title={doc.readonly ? t("Make writable") : t("Lock")}
              onClick={() => void toggleReadonly(doc.docId, !doc.readonly)}
            />
          </span>
        ) : null}
      </div>
    );
  }

  function renderPane(
    side: PaneSide,
    doc: DocView | null,
    fallback: string | null,
    highlights: Highlight[],
    overview: OverviewMark[],
  ) {
    const alignGaps = pair
      ? alignGapsFor(pair.chunks, ["left", "right"], side)
      : triple
        ? alignGapsFor(triple.chunks, ["local", "merged", "remote"], side)
        : [];
    return (
      <section className="pane" key={side}>
        {paneHeader(doc, side, fallback, paneLabels[side])}
        {doc ? (
          <DiffPane
            doc={doc}
            highlights={highlights}
            charMarks={doc ? (inlineMarks[doc.docId] ?? []) : []}
            overview={overview}
            alignGaps={alignGaps}
            side={side}
            resync={resync}
            viewOptions={viewOptions}
            theme={resolvedTheme}
            onEdits={sendEdits}
            onFocus={setActiveSide}
            onCursor={(paneSide, line, column) =>
              setCursors((prev) => ({
                ...prev,
                [paneSide]: { line, column },
              }))
            }
            onReady={(view) => {
              views.current[side] = view;
              setViewsVersion((version) => version + 1);
            }}
          />
        ) : (
          <div className="pane-empty">{t("No file loaded")}</div>
        )}
      </section>
    );
  }

  function sideChip(side: PaneSide, value: string | null, labelText: string) {
    const doc = docForSide(side);
    return (
      <button
        className="side-chip"
        key={side}
        title={value ?? t(labelText)}
        onClick={() => void pick(side)}
      >
        <Icon name="file" size={15} />
        <span className="side-chip-name">
          {value ? value.split(/[\\/]/).pop() : t(labelText)}
        </span>
        {doc?.dirty ? <span className="dirty-dot" /> : null}
      </button>
    );
  }

  return (
    <div className="app">
      <header className="appbar">
        <div className="brand">
          <span className="brand-mark">◧</span>
          <span>CodeComparison</span>
        </div>
        <div className="appbar-group">
          <Menu
            icon="diff"
            label={t("Compare")}
            showChevron
            title={t("New comparison")}
            width={246}
            items={[
              { id: "files", label: t("Compare files…"), icon: "file" },
              { id: "folders", label: t("Compare folders…"), icon: "folder" },
              { id: "vc", label: t("Version control"), icon: "branch" },
              { id: "images", label: t("Compare images…"), icon: "image" },
              "separator",
              { id: "new", label: t("New comparison tab"), icon: "plus" },
            ]}
            onSelect={(id) => {
              if (id === "files") void startComposePick("file");
              else if (id === "folders") void startComposePick("folder");
              else if (id === "vc") void openVc();
              else if (id === "images") void startComposePick("image");
              else if (id === "new") void newComparison();
            }}
          />
          <Menu
            label={t("Recent")}
            showChevron
            title={t("Recent comparisons")}
            width={280}
            items={
              recent.length === 0
                ? [{ id: "empty", label: t("No recent comparisons"), disabled: true }]
                : recent.slice(0, 8).map((entry) => ({
                    id: `recent:${recentKey(entry)}`,
                    label: recentLabel(entry),
                  }))
            }
            onSelect={(id) => {
              if (id.startsWith("recent:")) openRecent(id.slice(7));
            }}
          />
        </div>
        <div className="appbar-spacer" />
        <IconButton
          icon="save"
          label={t("Save comparison…")}
          title={t("Save comparison…")}
          disabled={saving}
          onClick={() => void saveComparison()}
        />
        <IconButton
          icon={
            viewOptions.theme === "system"
              ? "monitor"
              : resolvedTheme === "dark"
                ? "moon"
                : "sun"
          }
          label={t("Theme")}
          title={t("Theme")}
          onClick={() =>
            updateViewOptions({
              theme:
                viewOptions.theme === "system"
                  ? "light"
                  : viewOptions.theme === "light"
                    ? "dark"
                    : "system",
            })
          }
        />
        <IconButton
          icon="settings"
          label={t("Preferences")}
          title={t("Preferences")}
          onClick={() => setPrefsOpen(true)}
        />
        <IconButton
          icon="help"
          label={t("Help (F1)")}
          title={t("Help (F1)")}
          onClick={() => setHelpOpen(true)}
        />
      </header>

      {(hasView || inactiveTabs.length > 0) && (
        <div className="tabstrip">
          {[
            ...inactiveTabs.map((tab) => ({ id: tab.id, title: tab.title, tab })),
            { id: currentTabId.current, title: tabTitle, tab: null },
          ]
            .sort((a, b) => a.id - b.id)
            .map(({ id, title, tab }) =>
              tab ? (
                <div className="tab-item" key={id} title={title}>
                  <button
                    className="tab-label"
                    onClick={() => void switchTab(tab)}
                  >
                    <Icon
                      name={
                        tab.mode === "folder"
                          ? "folder"
                          : tab.mode === "vc"
                            ? "branch"
                            : tab.mode === "image"
                              ? "image"
                              : "file"
                      }
                      size={14}
                    />
                    <span>{title}</span>
                  </button>
                  <button
                    className="tab-close"
                    title={t("Close tab")}
                    onClick={() => closeTab(tab)}
                  >
                    <Icon name="close" size={13} />
                  </button>
                </div>
              ) : (
                <div className="tab-item tab-active" key={id} title={title}>
                  <span className="tab-label">
                    <Icon
                      name={
                        mode === "folder"
                          ? "folder"
                          : mode === "vc"
                            ? "branch"
                            : mode === "image"
                              ? "image"
                              : "file"
                      }
                      size={14}
                    />
                    <span>{title}</span>
                  </span>
                  <button
                    className="tab-close"
                    title={t("Close tab")}
                    onClick={closeCurrentTab}
                  >
                    <Icon name="close" size={13} />
                  </button>
                </div>
              ),
            )}
          <button
            className="tab-new"
            title={t("New comparison tab")}
            onClick={() => void newComparison()}
          >
            <Icon name="plus" size={15} />
          </button>
        </div>
      )}

      {(mode === "pair" || mode === "triple") && (pair || triple) && (
        <>
          <div className="sessionbar">
            <div className="session-chips">
              {mode === "triple" ? (
                <>
                  {sideChip("local", localPath, "Open local…")}
                  {sideChip("merged", mergedPath, "Open merged…")}
                  {sideChip("remote", remotePath, "Open remote…")}
                </>
              ) : (
                <>
                  {sideChip("left", leftPath, "Open left…")}
                  <IconButton
                    icon="swap"
                    size="sm"
                    label={t("Swap sides")}
                    title={t("Swap sides")}
                    disabled={!pair}
                    onClick={() => void swapFiles()}
                  />
                  {sideChip("right", rightPath, "Open right…")}
                </>
              )}
            </div>
            <div className="session-controls">
              <div className="segmented">
                <button
                  className={mode === "pair" ? "active" : ""}
                  onClick={() => setMode("pair")}
                >
                  {t("Two panes")}
                </button>
                <button
                  className={mode === "triple" ? "active" : ""}
                  onClick={() => setMode("triple")}
                >
                  {t("3-way")}
                </button>
              </div>
              <button className="btn-primary" onClick={() => void compare()}>
                {t("Compare")}
              </button>
              <IconButton
                icon="save"
                label={t("Save all")}
                title={t("Save all")}
                disabled={!pair && !triple}
                onClick={() => void saveAll()}
              />
              <span className="session-stats">
                {mode === "triple" && triple
                  ? `${tp("{count} conflict", "{count} conflicts", conflictCount)} · ${triple.chunks.length} · ${triple.elapsed_ms} ms`
                  : pair
                    ? `+${pair.added} −${pair.removed} · ${pair.elapsed_ms} ms`
                    : ""}
              </span>
            </div>
          </div>

          <div className="actionbar">
            <IconButton
              icon="chevron-left"
              size="sm"
              label={t("Previous change")}
              title={t("Previous change")}
              disabled={changes.length === 0}
              onClick={() => goToChange(-1)}
            />
            <IconButton
              icon="chevron-right"
              size="sm"
              label={t("Next change")}
              title={t("Next change")}
              disabled={changes.length === 0}
              onClick={() => goToChange(1)}
            />
            <span className="change-count">
              {activeChange >= 0 ? activeChange + 1 : 0} / {changes.length}
            </span>
            <span className="actionbar-sep" />
            {mode === "triple" ? (
              <>
                <IconButton
                  icon="arrow-left"
                  size="sm"
                  label={t("Use local")}
                  title={t("Use local")}
                  disabled={!triple}
                  onClick={() => useSide("local")}
                />
                <IconButton
                  icon="arrow-right"
                  size="sm"
                  label={t("Use remote")}
                  title={t("Use remote")}
                  disabled={!triple}
                  onClick={() => useSide("remote")}
                />
                <button
                  className="text-button"
                  disabled={!triple}
                  onClick={() => void autoMerge()}
                >
                  {t("Auto-merge")}
                </button>
                <Menu
                  label={t("Merge all")}
                  title={t("Merge all")}
                  width={220}
                  items={[
                    { id: "local", label: t("Use local everywhere") },
                    { id: "remote", label: t("Use remote everywhere") },
                  ]}
                  onSelect={(id) =>
                    void mergeAll(id === "local" ? "local" : "remote", true)
                  }
                />
                <IconButton
                  icon="clipboard"
                  size="sm"
                  label={t("Merge log")}
                  title={t("Merge log")}
                  active={consoleOpen}
                  onClick={() => setConsoleOpen((open) => !open)}
                />
              </>
            ) : (
              <>
                <IconButton
                  icon="arrow-right"
                  size="sm"
                  label={t("Copy →")}
                  title={t("Copy →")}
                  disabled={!pair}
                  onClick={() => copyChunk("leftToRight")}
                />
                <IconButton
                  icon="arrow-left"
                  size="sm"
                  label={t("← Copy")}
                  title={t("← Copy")}
                  disabled={!pair}
                  onClick={() => copyChunk("rightToLeft")}
                />
                <IconButton
                  icon="trash"
                  size="sm"
                  label={t("Delete change")}
                  title={t("Delete change")}
                  disabled={!pair}
                  onClick={deleteChange}
                />
                <Menu
                  icon="more"
                  className="icon-menu"
                  title={t("Change actions")}
                  width={220}
                  items={[
                    { id: "copyAbove", label: t("Copy above") },
                    { id: "copyBelow", label: t("Copy below") },
                    { id: "copyBack", label: t("Copy back") },
                    { id: "deleteAbove", label: t("Delete above") },
                    { id: "deleteBelow", label: t("Delete below") },
                  ]}
                  onSelect={(id) => runChunkAction(id)}
                />
              </>
            )}
            <span className="actionbar-spacer" />
            <Popover
              icon="search"
              title={t("Find in every pane (Ctrl+Shift+F, F3)")}
              open={findOpen}
              onOpenChange={(open) => {
                if (open) openFindAll();
                else closeFind();
              }}
              width={380}
            >
              <div className="find-row">
                <input
                  autoFocus
                  className="find-input"
                  placeholder={t("Find in every pane")}
                  value={findQuery}
                  onChange={(event) => setFindQuery(event.target.value)}
                />
                <span className="find-count">
                  {findMatches.length === 0
                    ? "0 / 0"
                    : `${findIndex + 1} / ${findMatches.length}`}
                </span>
                <IconButton
                  icon="chevron-left"
                  size="sm"
                  label={t("Previous match")}
                  title={t("Previous match")}
                  disabled={findMatches.length === 0}
                  onClick={findPrevious}
                />
                <IconButton
                  icon="chevron-right"
                  size="sm"
                  label={t("Next match")}
                  title={t("Next match")}
                  disabled={findMatches.length === 0}
                  onClick={findNext}
                />
                <IconButton
                  icon="close"
                  size="sm"
                  label={t("Close")}
                  title={t("Close")}
                  onClick={closeFind}
                />
              </div>
              <div className="find-flags">
                <label>
                  <input
                    type="checkbox"
                    checked={findCase}
                    onChange={(event) => setFindCase(event.target.checked)}
                  />
                  {t("Match case")}
                </label>
                <label>
                  <input
                    type="checkbox"
                    checked={findRegex}
                    onChange={(event) => setFindRegex(event.target.checked)}
                  />
                  {t("Regex")}
                </label>
                <span className="find-hint">
                  {t("F3 / Shift+F3 moves between matches")}
                </span>
              </div>
            </Popover>
            <Menu
              icon="sliders"
              className="icon-menu"
              title={t("Display options")}
              width={240}
              items={[
                { id: "wrap", label: t("Wrap long lines"), checked: viewOptions.wrap },
                { id: "lines", label: t("Show line numbers"), checked: viewOptions.lineNumbers },
                { id: "active", label: t("Highlight the current line"), checked: viewOptions.activeLine },
                { id: "space", label: t("Show whitespace"), checked: viewOptions.whitespace },
                "separator",
                { id: "font-minus", label: t("Smaller font"), icon: "font-minus" },
                { id: "font-plus", label: t("Larger font"), icon: "font-plus" },
              ]}
              onSelect={(id) => {
                if (id === "wrap") updateViewOptions({ wrap: !viewOptions.wrap });
                else if (id === "lines")
                  updateViewOptions({ lineNumbers: !viewOptions.lineNumbers });
                else if (id === "active")
                  updateViewOptions({ activeLine: !viewOptions.activeLine });
                else if (id === "space")
                  updateViewOptions({ whitespace: !viewOptions.whitespace });
                else if (id === "font-minus")
                  updateViewOptions({
                    fontSize: Math.max(9, viewOptions.fontSize - 1),
                  });
                else if (id === "font-plus")
                  updateViewOptions({
                    fontSize: Math.min(24, viewOptions.fontSize + 1),
                  });
              }}
            />
            <Menu
              icon="diff"
              className="icon-menu"
              title={t("Compare options")}
              width={260}
              items={[
                {
                  id: "blanks",
                  label: t("Ignore blank lines"),
                  checked: ignoreBlank,
                },
                { id: "filters", label: t("Text filters…") },
                "separator",
                { id: "sync", label: t("Add sync point"), disabled: !pair },
                {
                  id: "clear-sync",
                  label: t("Clear sync points"),
                  disabled: syncPoints.length === 0,
                },
                { id: "patch", label: t("Unified patch"), disabled: !pair },
                "separator",
                { id: "prefs", label: t("Preferences…"), icon: "settings" },
              ]}
              onSelect={(id) => {
                if (id === "blanks") applyIgnoreBlank(!ignoreBlank);
                else if (id === "filters" || id === "prefs") setPrefsOpen(true);
                else if (id === "sync") addSyncPoint();
                else if (id === "clear-sync") clearSyncPoints();
                else if (id === "patch") openPatch();
              }}
            />
            <Menu
              icon="more"
              className="icon-menu"
              title={t("More actions")}
              width={240}
              items={[
                { id: "save", label: t("Save all"), icon: "save" },
                "separator",
                { id: "swap", label: t("Swap sides"), disabled: !pair },
                { id: "push", label: t("Push →"), disabled: !pair },
                { id: "pull", label: t("← Pull"), disabled: !pair },
                "separator",
                { id: "open", label: t("Open") },
                { id: "path", label: t("Copy path") },
                { id: "delete", label: t("Delete file"), danger: true },
                "separator",
                { id: "line", label: t("Go to line…"), icon: "hash" },
                { id: "find", label: t("Find in current pane") },
              ]}
              onSelect={(id) => {
                if (id === "save") void saveAll();
                else if (id === "swap") void swapFiles();
                else if (id === "push") void pushFile("left");
                else if (id === "pull") void pushFile("right");
                else if (id === "open") void openActiveFile(false);
                else if (id === "path") void copyActivePath();
                else if (id === "delete") void deleteActiveFile();
                else if (id === "line") goToLine();
                else if (id === "find") findInActive();
              }}
            />
            {gotoValue !== null && (
              <div className="goto-form">
                <input
                  autoFocus
                  value={gotoValue}
                  onChange={(event) => setGotoValue(event.target.value)}
                  onKeyDown={(event) => {
                    if (event.key === "Enter") jumpToLine();
                    if (event.key === "Escape") setGotoValue(null);
                  }}
                  placeholder={t("Line number")}
                />
                <button onClick={jumpToLine}>{t("Go")}</button>
              </div>
            )}
          </div>
        </>
      )}

      {mode !== "pair" && mode !== "triple" && (
        <>
          <header className="modebar">
            {mode === "vc" ? (
              <>
                <span className="mode-label">
                  <Icon name="branch" size={15} />
                  {t("Version control")}
                </span>
                <button
                  className="btn-primary"
                  disabled={vcBusy}
                  onClick={() => void openVc()}
                >
                  {vcBusy ? t("Loading…") : t("Open repository…")}
                </button>
                <IconButton
                  icon="refresh"
                  label={t("Refresh")}
                  title={t("Refresh")}
                  disabled={!vc || vcBusy}
                  onClick={() => void refreshVc()}
                />
                <div className="modebar-spacer" />
                {vc ? (
                  <span className="root-chip" title={vc.root}>
                    <Icon name="branch" size={14} />
                    {`${vc.root.split(/[\\/]/).filter(Boolean).pop()}${
                      vc.branch ? ` · ${vc.branch}` : ""
                    } · ${vc.vcs}`}
                  </span>
                ) : (
                  <span className="mode-empty">{t("no repository")}</span>
                )}
                <button
                  className="text-button"
                  onClick={() => void backToFiles()}
                >
                  {t("Files")}
                </button>
              </>
            ) : mode === "folder" ? (
              <>
                <span className="mode-label">
                  <Icon name="folder" size={15} />
                  {t("Compare folders.")}
                </span>
                <button
                  className="btn-primary"
                  disabled={folderBusy}
                  onClick={() => void openFolders(2)}
                >
                  {folderBusy ? t("Scanning…") : t("Choose folders…")}
                </button>
                <IconButton
                  icon="refresh"
                  label={t("Refresh")}
                  title={t("Refresh")}
                  disabled={!folder || folderBusy}
                  onClick={() => void refreshFolders()}
                />
                <Popover
                  icon="sliders"
                  className="icon-menu"
                  title={t("Folder options")}
                  open={folderOptionsOpen}
                  onOpenChange={setFolderOptionsOpen}
                  width={320}
                  panelClassName="options-popover"
                >
                  <div className="options-title">{t("Folder options")}</div>
                  <label className="option-row">
                    <input
                      type="checkbox"
                      checked={folderOptions.ignore_case}
                      onChange={(event) =>
                        updateFolderOptions({ ignore_case: event.target.checked })
                      }
                    />
                    {t("Ignore file name case")}
                  </label>
                  <label className="option-row">
                    <input
                      type="checkbox"
                      checked={folderOptions.ignore_symlinks}
                      onChange={(event) =>
                        updateFolderOptions({
                          ignore_symlinks: event.target.checked,
                        })
                      }
                    />
                    {t("Ignore symbolic links")}
                  </label>
                  <label className="option-row">
                    <input
                      type="checkbox"
                      checked={folderOptions.shallow}
                      onChange={(event) =>
                        updateFolderOptions({ shallow: event.target.checked })
                      }
                    />
                    {t("Compare top-level entries only")}
                  </label>
                  <label className="option-field">
                    <span>{t("Filters")}</span>
                    <input
                      className="folder-filter"
                      placeholder={t("filters (*.log, *.tmp)")}
                      value={filterText}
                      onChange={(event) => setFilterText(event.target.value)}
                      onKeyDown={(event) => {
                        if (event.key === "Enter") applyFolderFilters();
                      }}
                      onBlur={applyFolderFilters}
                    />
                  </label>
                  <button
                    className="text-button"
                    disabled={folderBusy}
                    onClick={() => {
                      setFolderOptionsOpen(false);
                      void openFolders(3);
                    }}
                  >
                    {t("Compare three folders")}
                  </button>
                </Popover>
                <div className="modebar-spacer" />
                {folder ? (
                  <span className="root-chip" title={folder.roots.join("\n")}>
                    <Icon name="folder" size={14} />
                    {folder.roots
                      .map((root) => root.split(/[\\/]/).pop())
                      .join("  vs  ")}
                  </span>
                ) : (
                  <span className="mode-empty">{t("no folders")}</span>
                )}
                <button
                  className="text-button"
                  onClick={() => void backToFiles()}
                >
                  {t("Files")}
                </button>
              </>
            ) : (
              <>
                <span className="mode-label">
                  <Icon name="image" size={15} />
                  {t("Compare images.")}
                </span>
                {sideChip("left", leftPath, "Open left…")}
                {sideChip("right", rightPath, "Open right…")}
                <button
                  className="btn-primary"
                  disabled={busy}
                  onClick={() => void compare()}
                >
                  {busy ? t("Comparing…") : t("Compare")}
                </button>
                <div className="modebar-spacer" />
                <button
                  className="text-button"
                  onClick={() => void backToFiles()}
                >
                  {t("Files")}
                </button>
              </>
            )}
          </header>
        </>
      )}

      {notice && (
        <div className="notice" onClick={() => setNotice(null)}>
          {notice}
        </div>
      )}

      {error && (
        <div className="error" onClick={() => setError(null)}>
          {error}
        </div>
      )}

      {mode === "image" ? (
        <main className="image-main">
          {images ? (
            <ImagePairView left={images.left} right={images.right} />
          ) : (
            <div className="welcome">
              <h1>{t("Compare images.")}</h1>
              <p>{t("Choose two image files to view them side by side.")}</p>
            </div>
          )}
        </main>
      ) : mode === "vc" ? (
        <main className="vc-main">
          {vc ? (
            <VcView
              status={vc}
              busy={vcBusy}
              message={vcMessage}
              onMessage={setVcMessage}
              onRefresh={() => void refreshVc()}
              onAction={(action, entry) => void vcAction(action, entry)}
              onCompare={(entry) => void vcCompare(entry)}
              onCommit={() => void vcCommit()}
            />
          ) : (
            <div className="welcome">
              <h1>{t("Version control.")}</h1>
              <p>{t("Open a repository to see modified, new and conflicted files.")}</p>
            </div>
          )}
        </main>
      ) : mode === "folder" ? (
        <main className="folder-main">
          {folder ? (
            <FolderView
              summary={folder}
              onOpenPaths={openFolderPaths}
              onNotice={setNotice}
              onRefresh={refreshFolders}
              display={folderDisplay}
            />
          ) : (
            <div className="welcome">
              <h1>{t("Compare folders.")}</h1>
              <p>{t("Choose two directories to scan and compare recursively.")}</p>
            </div>
          )}
        </main>
      ) : (
        <main
          className={`panes${mode === "triple" ? " triple" : ""}${
            !pair && !triple ? " empty" : ""
          }`}
        >
          {mode === "triple" && triple ? (
            <>
              {renderPane(
                "local",
                localDoc,
                localPath,
                localHighlights,
                triple && localDoc
                  ? overviewMarks(triple.chunks, "local", localDoc.lineCount)
                  : [],
              )}
              {renderPane(
                "merged",
                mergedDoc,
                mergedPath,
                mergedHighlights,
                triple && mergedDoc
                  ? overviewMarks(triple.chunks, "merged", mergedDoc.lineCount)
                  : [],
              )}
              {renderPane(
                "remote",
                remoteDoc,
                remotePath,
                remoteHighlights,
                triple && remoteDoc
                  ? overviewMarks(triple.chunks, "remote", remoteDoc.lineCount)
                  : [],
              )}
            </>
          ) : pair ? (
            <>
              {renderPane(
                "left",
                leftDoc,
                leftPath,
                leftHighlights,
                pair && leftDoc
                  ? overviewMarks(pair.chunks, "left", leftDoc.lineCount)
                  : [],
              )}
              {renderPane(
                "right",
                rightDoc,
                rightPath,
                rightHighlights,
                pair && rightDoc
                  ? overviewMarks(pair.chunks, "right", rightDoc.lineCount)
                  : [],
              )}
            </>
          ) : (
            <HomeComposer
              slots={composeSlots}
              dragSlot={composeDragSlot}
              error={composeError}
              busy={busy || composeBusy}
              onPick={(index, mode) => void pickComposeSlot(index, mode)}
              onRemove={removeComposeSlot}
              onClear={clearCompose}
              onOpen={() => void openComposed()}
            />
          )}
        </main>
      )}

      {mode === "triple" && consoleOpen && (
        <section className="merge-console" aria-label={t("Merge log")}>
          <header className="console-head">
            <strong>{t("Merge log")}</strong>
            <span className="console-count">{consoleEntries.length}</span>
            <span className="console-spacer" />
            <button
              disabled={consoleEntries.length === 0}
              onClick={() => void copyConsole()}
            >
              {t("Copy")}
            </button>
            <button
              disabled={consoleEntries.length === 0}
              onClick={() => {
                consoleEntriesRef.current = [];
                setConsoleEntries([]);
              }}
            >
              {t("Clear")}
            </button>
            <button onClick={() => setConsoleOpen(false)}>{t("Close")}</button>
          </header>
          <div className="console-body">
            {consoleEntries.length === 0 ? (
              <span className="console-empty">{t("No log entries yet")}</span>
            ) : (
              consoleEntries.map((entry, index) => (
                <div
                  className={`console-entry console-${entry.level}`}
                  key={`${entry.at}-${index}`}
                >
                  <span className="console-time">
                    {new Date(entry.at).toLocaleTimeString()}
                  </span>
                  <span className="console-message">{entry.message}</span>
                </div>
              ))
            )}
          </div>
        </section>
      )}

      {mode === "image" ? (
        <footer className="statusbar">
          <span>
            {images
              ? `${images.left.name} · ${images.left.width}×${images.left.height}`
              : t("no images loaded")}
          </span>
          <span className="status-sep">|</span>
          <span>
            {images
              ? `${images.right.name} · ${images.right.width}×${images.right.height}`
              : ""}
          </span>
          <span className="status-right">
            {images ? `${images.elapsed_ms} ms` : ""}
          </span>
        </footer>
      ) : mode === "vc" ? (
        <footer className="statusbar">
          <span>
            {vc
              ? `${vc.vcs} · ${vc.root}${
                  vc.branch ? ` · ${vc.branch}` : ""
                } · ${tp("{count} entry", "{count} entries", vc.entries.length)}`
              : t("no repository loaded")}
          </span>
          <span className="status-right">
            {vc ? `${vc.elapsed_ms} ms` : ""}
          </span>
        </footer>
      ) : mode === "folder" ? (
        <footer className="statusbar">
          <span>
            {folder
              ? tp("{count} file", "{count} files", folder.counts.files)
              : t("no folders loaded")}
          </span>
          <span className="status-right">
            {folder ? `${folder.total_ms} ms total` : ""}
          </span>
        </footer>
      ) : triple && mode === "triple" ? (
        <footer className="statusbar">
          {[triple.local, triple.merged, triple.remote].map((doc, index) => {
            const side = TRIPLE_SIDES[index];
            const cursor = cursors[side];
            return (
              <span key={side}>
                {index > 0 ? <span className="status-sep">| </span> : null}
                {doc.name}: v{doc.version} · {doc.encoding} ·{" "}
                {doc.eol.toUpperCase()}
                {doc.dirty ? ` · ${t("modified")}` : ""}
                {cursor ? ` · L${cursor.line}:${cursor.column}` : ""}
              </span>
            );
          })}
          <span className="status-right">
            {tp("{count} conflict", "{count} conflicts", conflictCount)} ·{" "}
            {tp("{count} chunk", "{count} chunks", triple.chunks.length)} ·{" "}
            {t("diff")} {triple.elapsed_ms} ms
          </span>
        </footer>
      ) : pair ? (
        <footer className="statusbar">
          <span>
            {pair.left.name}: v{pair.left.version} · {pair.left.encoding} ·{" "}
            {pair.left.eol.toUpperCase()}
            {pair.left.dirty ? ` · ${t("modified")}` : ""}
            {cursors.left
              ? ` · L${cursors.left.line}:${cursors.left.column}`
              : ""}
          </span>
          <span className="status-sep">|</span>
          <span>
            {pair.right.name}: v{pair.right.version} · {pair.right.encoding} ·{" "}
            {pair.right.eol.toUpperCase()}
            {pair.right.dirty ? ` · ${t("modified")}` : ""}
            {cursors.right
              ? ` · L${cursors.right.line}:${cursors.right.column}`
              : ""}
          </span>
          <span className="status-right">
            {tp("{count} chunk", "{count} chunks", pair.chunks.length)} ·{" "}
            {t("diff")} {pair.elapsed_ms} ms
          </span>
        </footer>
      ) : null}
      {patch !== null && (
        <PatchDialog
          text={patch}
          reverse={patchReverse}
          busy={patchBusy}
          onReverse={(value) => void loadPatch(value)}
          onCopy={() => void copyPatch()}
          onSave={() => void savePatch()}
          onClose={closePatch}
        />
      )}
      {dropActive && (
        <div className="drop-overlay" aria-hidden="true">
          <div className="drop-card">{t("Drop files or folders to compare")}</div>
        </div>
      )}
      {helpOpen && <HelpDialog onClose={() => setHelpOpen(false)} />}
      {prefsOpen && (
        <PreferencesDialog
          view={viewOptions}
          onView={updateViewOptions}
          ignoreBlank={ignoreBlank}
          onIgnoreBlank={applyIgnoreBlank}
          textFilters={textFilterText}
          onTextFilters={applyTextFilterText}
          folders={folderOptions}
          onFolders={updateFolderOptions}
          folderDisplay={folderDisplay}
          onFolderDisplay={(patch) =>
            setFolderDisplay((previous) => ({ ...previous, ...patch }))
          }
          onReset={resetPreferences}
          onClose={() => setPrefsOpen(false)}
        />
      )}
      {askPrompt && (
        <div className="modal-backdrop">
          <div className="close-prompt" role="dialog" aria-modal="true">
            <h3>{askPrompt.title}</h3>
            <p>{askPrompt.body}</p>
            <div className="close-actions">
              <button onClick={() => setAskPrompt(null)}>{t("Cancel")}</button>
              <button
                className="danger"
                onClick={() => {
                  const run = askPrompt.onConfirm;
                  setAskPrompt(null);
                  run();
                }}
              >
                {askPrompt.confirmLabel}
              </button>
            </div>
          </div>
        </div>
      )}
      {closePromptDocs.length > 0 && (
        <div className="modal-backdrop">
          <div className="close-prompt" role="dialog" aria-modal="true">
            <h3>{t("Unsaved changes")}</h3>
            <p>
              {t("Discard unsaved changes in {names}?", {
                names: closePromptDocs.map((doc) => doc.name).join(", "),
              })}
            </p>
            <div className="close-actions">
              <button onClick={() => setClosePromptDocs([])}>{t("Cancel")}</button>
              <button className="danger" onClick={discardAndClose}>
                {t("Discard and close")}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

