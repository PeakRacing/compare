import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState, type SetStateAction } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open, save } from "@tauri-apps/plugin-dialog";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import type { EditorState, Text, TransactionSpec } from "@codemirror/state";
import type { EditorView } from "@codemirror/view";
import {
  defaultFolderDisplay,
  folderRef,
  openFolderBatch,
  FolderView,
  type FolderDisplay,
  type FolderSummary,
} from "./FolderView";
import { VcView, type VcAction, type VcEntry, type VcStatus } from "./VcView";
import { ImagePairView, newImageViewport, type ImageInfo, type ImageDiff } from "./ImageView";
import { PatchDialog } from "./PatchDialog";
import { HelpDialog } from "./HelpDialog";
import {
  HomeComposer,
  type PickMode,
  type SlotKind,
  type SlotValue,
  type StartMode,
} from "./HomeComposer";
import { HomeIntake, composeModeError, inputTargets, slotFamily } from "./homeInputs";
import { useI18n } from "./i18n";
import { Icon } from "./ui/Icon";
import { IconButton } from "./ui/IconButton";
import { Menu } from "./ui/Menu";
import { Popover } from "./ui/Popover";
import { Modal } from "./ui/Modal";
import { LatestWork } from "./latestWork";
import type { SearchReply } from "./find.worker";
import { ChangesNavigator } from "./ChangesNavigator";
import { ChangeGutter, type CopyDirection } from "./ChangeGutter";
import { changeNeighbors } from "./changeLayout";
import { lineBlockEdit, lineBlockTransaction, wholeFileTransaction } from "./blockEdits";
import { launchItems, type LaunchSpec } from "./launch";
import { DECODERS, makeRecent, parseRecent, recentKey, RECENT_LIMIT, type RecentEntry } from "./recent";
import { BinaryView, type BinarySummary } from "./BinaryView";
import { paneForDocument, copyRetry, queueEditorRecovery, retainedFileInputs } from "./documentSave";
import { previewDocumentTrash, sameTrashDocument } from "./documentTrash";
import { defaultViewOptions, performanceMode } from "./editorOptions";
import { parseFolderExclusions, sameFolderExclusions } from "./folderExclusions";
import type { AlignGap, OverviewMark, PaneSide, Resync, SavedEditor } from "./EditorPane";
import type { EditorEdits, EndingReceipt } from "./editorEndings";

type ScanOptions = {
  ignore_case: boolean;
  ignore_symlinks: boolean;
  shallow: boolean;
  time_resolution_ms: number;
  max_entries: number;
  excludes: string[];
};

type FolderOrigin = number | Pick<FolderSummary, "sessionId" | "scanRevision"> | null;

function folderInputs(origin: FolderOrigin) {
  if (origin !== null && typeof origin === "object") {
    return { folderSessionId: origin.sessionId, folderScanRevision: origin.scanRevision };
  }
  return { folderSessionId: origin, folderScanRevision: null };
}

type SavedComparison = {
  kind: string;
  paths: string[];
  fileView?: "text" | "hex" | "image";
  encodings?: (string | null)[];
  labels?: string[];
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
      const parsed = JSON.parse(stored) as Partial<ScanOptions> | null;
      const excludes = Array.isArray(parsed?.excludes)
        ? parsed.excludes.filter((pattern) => typeof pattern === "string")
        : defaultFolderOptions.excludes;
      return { ...defaultFolderOptions, ...parsed, excludes };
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

import type {
  CharMark,
  Chunk,
  DiffResult,
  DocMeta,
  DocView,
  EditResult,
  Highlight,
  MergeChunk,
  PairView,
  ResolvedTheme,
  SyncPoint,
  TripleDiff,
  TripleView,
  ViewOptions,
} from "./diff";

let editor: typeof import("./EditorPane").editorCommands | undefined;
const DiffPane = lazy(async () => {
  const module = await import("./EditorPane");
  editor = module.editorCommands;
  return { default: module.EditorPane };
});


type FindHit = { side: PaneSide; from: number; to: number };
type Mode = "pair" | "triple" | "folder" | "vc" | "image" | "binary";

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
  sourceFolder: number | null;
  vc: VcStatus | null;
  images: ImagePair | null;
  binary: BinarySummary | null;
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

const RECENT_KEY = "ccmp.recent";
const SYNC_ANCHOR = 0.5;
const CONSOLE_LIMIT = 200;
const CHANGE_ACTIONS = [
  { id: "copyAbove", label: "Copy above", offset: -1, direction: "leftToRight" },
  { id: "copyBelow", label: "Copy below", offset: 1, direction: "leftToRight" },
  { id: "copyBack", label: "Copy back", offset: 0, direction: "rightToLeft" },
  { id: "deleteAbove", label: "Delete above", offset: -1, direction: null },
  { id: "deleteBelow", label: "Delete below", offset: 1, direction: null },
] as const;

function pathName(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).pop() ?? path;
}

function encodingDisplayName(label: string): string {
  if (label === "EUC-CN") return "GB2312";
  if (label === "GB2312") return "GBK";
  return label;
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
  let lo = 0;
  let hi = spans.length;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (spans[mid].from[1] <= index) lo = mid + 1;
    else hi = mid;
  }
  const span = spans[lo];
  if (span && span.from[0] <= index) {
    const [fromStart, fromEnd] = span.from;
    const [toStart, toEnd] = span.to;
    const fromLength = fromEnd - fromStart;
    const toLength = toEnd - toStart;
    if (fromLength <= 0 || toLength <= 0) return Math.max(1, toStart + 1);
    const offset = Math.floor(((index - fromStart) / fromLength) * toLength);
    return toStart + Math.min(toLength - 1, Math.max(0, offset)) + 1;
  }
  // Equal gaps inherit the offset of the preceding change, including insertions.
  const last = spans[lo - 1];
  if (last) {
    return Math.max(1, line + (last.to[1] - last.from[1]));
  }
  return line;
}

function loadRecent(): RecentEntry[] {
  try {
    const stored = window.localStorage.getItem(RECENT_KEY);
    if (!stored) return [];
    return parseRecent(stored);
  } catch {
    return [];
  }
}
type OpenedImages = { left: ImageInfo; right: ImageInfo; elapsed_ms: number; session_id: number; protected: boolean };
type ImagePair = OpenedImages & { difference: Promise<ImageDiff | null>; viewport: ReturnType<typeof newImageViewport> };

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
  return doc.docId === docId && (patch.version === undefined || patch.version >= doc.version)
    ? { ...doc, ...patch } : doc;
}

// IPC completions and grouped launches may run before React commits. Keep the
// comparison being acted on available synchronously across those callbacks.
function useLiveState<T>(initial: T) {
  const [value, setValue] = useState(initial);
  const current = useRef(value);
  const update = useCallback((next: SetStateAction<T>) => {
    const resolved = typeof next === "function" ? (next as (before: T) => T)(current.current) : next;
    current.current = resolved;
    setValue(resolved);
  }, []);
  return [value, update, current] as const;
}

interface Cursor {
  line: number;
  column: number;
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
    if (excludesDraft !== folders.excludes.join(", ")) {
      onFolders({ excludes: parseFolderExclusions(excludesDraft) });
    }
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
              {t("Compare only size and mtime")}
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
                placeholder={t("e.g. build/, .git/, *.{log,tmp}")}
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
  const [mode, setMode, modeRef] = useLiveState<Mode>("pair");
  const [leftPath, setLeftPath] = useState<string | null>(null);
  const [rightPath, setRightPath] = useState<string | null>(null);
  const [localPath, setLocalPath] = useState<string | null>(null);
  const [mergedPath, setMergedPath] = useState<string | null>(null);
  const [remotePath, setRemotePath] = useState<string | null>(null);
  const [pair, setPair, pairRef] = useLiveState<PairView | null>(null);
  const [inlineMarks, setInlineMarks] = useState<Record<number, CharMark[]>>({});
  const [triple, setTriple, tripleRef] = useLiveState<TripleView | null>(null);
  const [consoleEntries, setConsoleEntries] = useState<ConsoleEntry[]>([]);
  const [consoleOpen, setConsoleOpen] = useState(false);
  const [folder, setFolder, activeFolder] = useLiveState<FolderSummary | null>(null);
  const [sourceFolder, setSourceFolder, sourceFolderRef] = useLiveState<number | null>(null);
  const retainedFolders = useRef(new Set<number>());
  const [folderJobs, setFolderJobs, folderJobsRef] = useLiveState(0);
  const folderBusy = folderJobs > 0;
  const [vc, setVc, vcRef] = useLiveState<VcStatus | null>(null);
  const [vcBusy, setVcBusy] = useState(false);
  const [vcMessage, setVcMessage] = useState("");
  const [images, setImages, imagesRef] = useLiveState<ImagePair | null>(null);
  const [binary, setBinary, binaryRef] = useLiveState<BinarySummary | null>(null);
  const retainedBinary = useRef(new Set<number>());
  const retainedImages = useRef(new Set<number>());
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
  const [paneLabels, setPaneLabels, paneLabelsRef] = useLiveState<
    Partial<Record<PaneSide, string>>
  >({});
  const [folderOptions, setFolderOptions] = useState<ScanOptions>(() =>
    loadFolderOptions(),
  );
  const [folderDisplay, setFolderDisplay] = useState<FolderDisplay>(() =>
    loadFolderDisplay(),
  );
  const [filterText, setFilterText] = useState(() => folderOptions.excludes.join(", "));
  const folderOptionsRef = useRef(folderOptions);
  const pendingFolderRefresh = useRef<{ sessionId: number; options: ScanOptions } | null>(null);
  const [busy, setBusy] = useState(false);
  const [saving, setSaving] = useState(false);
  const [mergingDocId, setMergingDocId] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [ignoreBlank, setIgnoreBlank] = useState(
    () => loadCompareOptions().ignoreBlank,
  );
  const [ignoreEol, setIgnoreEol] = useState(() => {
    try { return window.localStorage.getItem("ccmp.ignoreEol") !== "false"; } catch { return true; }
  });
  const ignoreEolRef = useRef(ignoreEol);
  const [textFilterText, setTextFilterText] = useState(
    () => loadCompareOptions().textFilters,
  );
  const [prefsOpen, setPrefsOpen] = useState(false);
  const [helpOpen, setHelpOpen] = useState(false);
  const [composeSlots, setComposeSlots, composeSlotsRef] = useLiveState<(SlotValue | null)[]>([
    null,
    null,
    null,
  ]);
  const [composeError, setComposeError] = useState<string | null>(null);
  const [composeMode, setComposeMode, composeModeRef] = useLiveState<StartMode>("auto");
  const [composeDragSlot, setComposeDragSlot] = useState<number | null>(null);
  const [composeBusy, setComposeBusy] = useState(false);
  const [homeIntake] = useState(() => new HomeIntake());
  const homeVisible = !pair && !triple && (mode === "pair" || mode === "triple");
  const homeVisibleRef = useRef(homeVisible);
  homeVisibleRef.current = homeVisible;
  const [folderOptionsOpen, setFolderOptionsOpen] = useState(false);
  const [closePromptDocs, setClosePromptDocs] = useState<DocView[]>([]);
  const [askPrompt, setAskPrompt, askPromptRef] = useLiveState<AskPrompt | null>(null);
  const [trashPreview] = useState(() => new LatestWork());
  const [inactiveTabs, setInactiveTabs, tabsRef] = useLiveState<TabSnapshot[]>([]);
  const currentTabId = useRef(1);
  const nextTabId = useRef(2);
  const tabItems = useRef<HTMLDivElement | null>(null);
  const launchHandled = useRef(false);
  const launchQueue = useRef<Promise<void>>(Promise.resolve());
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
  const [activeSide, setActiveSide, activeSideRef] = useLiveState<PaneSide>("left");
  const [cursors, setCursors] = useState<Partial<Record<PaneSide, Cursor>>>({});
  const [gotoValue, setGotoValue] = useState<string | null>(null);
  const [findOpen, setFindOpen] = useState(false);
  const [findQuery, setFindQuery] = useState("");
  const [findCase, setFindCase] = useState(false);
  const [findRegex, setFindRegex] = useState(false);
  const [findIndex, setFindIndex] = useState(0);
  const [findMatches, setFindMatches] = useState<FindHit[]>([]);
  const [findStatus, setFindStatus] = useState("");
  const [findVersion, setFindVersion] = useState(0);
  const views = useRef<Partial<Record<PaneSide, EditorView | null>>>({});
  const viewDocIds = useRef<Partial<Record<PaneSide, number>>>({});
  const [viewsVersion, setViewsVersion] = useState(0);
  const [viewportVersion, setViewportVersion] = useState(0);
  const viewportFrame = useRef(0);
  const syncEcho = useRef(new Map<EditorView, number>());
  const ignoreBlankRef = useRef(false);
  const versions = useRef(new Map<number, number>());
  const queues = useRef(new Map<number, Promise<void>>());
  const editPending = useRef(new Map<number, number>());
  const editFailures = useRef(new Set<number>());
  const savedEditors = useRef(new Map<number, SavedEditor>());
  const openRequest = useRef(0);
  const diffJobs = useRef(new Map<number, LatestWork>());
  const staleTabs = useRef(new Set<number>());
  const [diffPending, setDiffPending] = useState(false);
  const [saveProblem, setSaveProblem] = useState<{ doc: DocView; kind: string; detail: string; utf8?: boolean } | null>(null);
  const retryCopy = saveProblem && copyRetry(saveProblem.kind, saveProblem.utf8);
  const [navOpen, setNavOpen] = useState(false);
  const [syncScroll, setSyncScroll] = useState(true);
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

  useEffect(() => {
    tabItems.current?.querySelector(".tab-active")?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [currentTabId.current]);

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
    setFilterText(folderOptions.excludes.join(", "));
  }, [folderOptions.excludes]);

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
    comparisonOptionsChanged();
  }

  function comparisonOptionsChanged() {
    for (const tab of tabsRef.current) if (tab.pair || tab.triple) staleTabs.current.add(tab.id);
    scheduleDiff();
  }

  function applyIgnoreEol(value: boolean) {
    setIgnoreEol(value);
    ignoreEolRef.current = value;
    try { window.localStorage.setItem("ccmp.ignoreEol", String(value)); } catch { /* storage unavailable */ }
    comparisonOptionsChanged();
  }

  function applyTextFilterText(value: string) {
    setTextFilterText(value);
    textFiltersRef.current = parseFilterList(value);
    comparisonOptionsChanged();
  }

  function resetPreferences() {
    setViewOptions(defaultViewOptions);
    setIgnoreBlank(false);
    ignoreBlankRef.current = false;
    setTextFilterText("");
    textFiltersRef.current = [];
    updateFolderOptions(defaultFolderOptions);
    setFolderDisplay(defaultFolderDisplay);
    applyIgnoreEol(true);
  }

  useEffect(() => {
    const left = views.current.left;
    const right = views.current.right;
    if (!pair || !left || !right || diffPending || performanceMode(pair.left) || performanceMode(pair.right)) {
      setInlineMarks((previous) => Object.keys(previous).length ? {} : previous);
      return;
    }
    const frame = requestAnimationFrame(() => {
      setInlineMarks(editor?.computeInlineMarks(pair,
        { doc: left.state.doc, visibleRanges: left.visibleRanges },
        { doc: right.state.doc, visibleRanges: right.visibleRanges }) ?? {});
    });
    return () => cancelAnimationFrame(frame);
  }, [pair?.chunks, pair?.left.docId, pair?.right.docId, performanceMode(pair?.left ?? null),
    performanceMode(pair?.right ?? null), diffPending, viewsVersion, viewportVersion]);

  useEffect(() => {
    setFindMatches([]);
    setFindIndex(0);
    setFindStatus("");
    if (!findOpen || !findQuery) return;
    let worker: Worker | null = null;
    let timeout: number | undefined;
    const start = window.setTimeout(() => {
      worker = new Worker(new URL("./find.worker.ts", import.meta.url), { type: "module" });
      worker.onmessage = ({ data }: MessageEvent<SearchReply>) => {
        window.clearTimeout(timeout);
        worker?.terminate();
        setFindMatches(data.hits);
        setFindStatus(data.invalid ? t("Invalid regular expression") : data.truncated ? t("First 5000 matches") : "");
      };
      worker.onerror = () => {
        window.clearTimeout(timeout);
        setFindStatus(t("Search could not start"));
        worker?.terminate();
      };
      const inputs = visibleSides().flatMap((side) => {
        const doc = views.current[side]?.state.doc;
        return doc ? [{ side, text: doc.toString() }] : [];
      });
      worker.postMessage({ query: findQuery, regex: findRegex, caseSensitive: findCase, inputs });
      timeout = window.setTimeout(() => {
        worker?.terminate();
        setFindStatus(t("Search took too long; refine the pattern"));
      }, 1000);
    }, 100);
    return () => { window.clearTimeout(start); window.clearTimeout(timeout); worker?.terminate(); };
  }, [findOpen, findQuery, findCase, findRegex, findVersion, viewsVersion, mode, t]);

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
      editor?.applyFindMarks(view, marks);
    }
  }, [findMatches, findIndex, viewsVersion, mode]);

  function updateViewOptions(patch: Partial<ViewOptions>) {
    setViewOptions((prev) => ({ ...prev, ...patch }));
  }

  const pairChanges = useMemo(() => pair?.chunks.filter((chunk) => chunk.kind !== "equal") ?? [], [pair?.chunks]);
  const tripleChanges = useMemo(() => triple?.chunks.filter((chunk) => chunk.kind !== "equal") ?? [], [triple?.chunks]);
  const changes: (Chunk | MergeChunk)[] =
    mode === "triple" ? tripleChanges : pairChanges;
  const gutterChanges = useMemo(() => ({
    left: changes.map((chunk, index) => ({ index, kind: chunk.kind,
      left: chunkSpan(chunk, mode === "triple" ? "local" : "left"),
      right: chunkSpan(chunk, mode === "triple" ? "merged" : "right") })),
    right: mode === "triple" ? changes.map((chunk, index) => ({ index, kind: chunk.kind,
      left: chunkSpan(chunk, "merged"), right: chunkSpan(chunk, "remote") })) : [],
  }), [changes, mode]);
  const conflictCount = tripleChanges.filter(
    (chunk) => chunk.kind === "conflict",
  ).length;

  useEffect(() => {
    const keep = new Set<number>();
    for (const id of [folder?.sessionId, sourceFolder, ...inactiveTabs.flatMap((tab) => [tab.folder?.sessionId, tab.sourceFolder])]) {
      if (id != null) keep.add(id);
    }
    for (const id of retainedFolders.current) {
      if (!keep.has(id)) void invoke("folder_close", { sessionId: id }).catch(() => {});
    }
    retainedFolders.current = keep;
  }, [folder?.sessionId, sourceFolder, inactiveTabs]);

  useEffect(() => {
    const keep = new Set([binary?.sessionId, ...inactiveTabs.map((tab) => tab.binary?.sessionId)]
      .filter((id): id is number => id != null));
    for (const id of retainedBinary.current) {
      if (!keep.has(id)) void invoke("binary_close", { sessionId: id }).catch(() => {});
    }
    retainedBinary.current = keep;
  }, [binary?.sessionId, inactiveTabs]);

  useEffect(() => {
    const keep = new Set([images?.session_id, ...inactiveTabs.map(tab => tab.images?.session_id)]
      .filter((id): id is number => id != null));
    for (const id of retainedImages.current) {
      if (!keep.has(id)) void invoke("image_close", { sessionId: id }).catch(() => {});
    }
    retainedImages.current = keep;
  }, [images?.session_id, inactiveTabs]);

  useEffect(() => {
    let dispose: (() => void) | undefined;
    let mounted = true;
    void (async () => {
      try {
        const win = getCurrentWindow();
        const unlisten = await win.onCloseRequested((event) => {
          if (forceClose.current) return;
          const dirty = dirtyDocs([...docsList(), ...tabsRef.current.flatMap(snapshotDocs)]);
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
    if (mode === "binary" && binary) return binary.paths.map((path) => baseName(path)).join(" ↔ ");
    return t("New comparison");
  }

  function captureSnapshot(): TabSnapshot | null {
    // Launch can open several comparisons before React re-renders this effect's
    // closure, so read the live views from refs instead of state.
    const activePair = pairRef.current;
    const activeTriple = tripleRef.current;
    const folder = activeFolder.current;
    const vc = vcRef.current;
    const images = imagesRef.current;
    const binary = binaryRef.current;
    if (
      !activePair &&
      !activeTriple &&
      !folder &&
      !vc &&
      !images && !binary
    ) {
      return null;
    }
    const title = activePair
      ? `${baseName(activePair.left.path)} ↔ ${baseName(activePair.right.path)}`
      : activeTriple
        ? `${baseName(activeTriple.local.path)} ⇄ ${baseName(activeTriple.remote.path)}`
        : folder ? folder.roots.map((root) => baseName(root)).join(" ⇄ ")
          : vc ? `${baseName(vc.root)} (${vc.vcs})`
            : images ? `${baseName(images.left.path)} ↔ ${baseName(images.right.path)}`
              : binary ? binary.paths.map((path) => baseName(path)).join(" ↔ ") : currentTitle();
    return {
      id: currentTabId.current,
      title,
      mode: activePair ? "pair" : activeTriple ? "triple" : modeRef.current,
      pair: activePair,
      triple: activeTriple,
      folder,
      sourceFolder: sourceFolderRef.current,
      vc,
      images,
      binary,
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
    trashPreview.invalidate();
    setAskPrompt({ title, body, confirmLabel, onConfirm });
  }

  function fail(err: unknown) {
    setError(t("Operation failed: {message}", { message: String(err) }));
  }

  function dirtyDocs(docs: DocView[]): DocView[] {
    return docs.filter((doc) => doc.dirty || (editPending.current.get(doc.docId) ?? 0) > 0 || editFailures.current.has(doc.docId));
  }

  function docsInUse(excluding: TabSnapshot | null = null): Set<number> {
    const ids = new Set<number>();
    for (const doc of docsList()) ids.add(doc.docId);
    for (const tab of tabsRef.current) {
      if (tab.id === excluding?.id) continue;
      for (const docId of snapshotDocIds(tab)) ids.add(docId);
    }
    return ids;
  }

  function stashCurrent() {
    const snapshot = captureSnapshot();
    if (!snapshot) return;
    setInactiveTabs((previous) => [...previous.filter((tab) => tab.id !== snapshot.id), snapshot]);
    currentTabId.current = nextTabId.current++;
  }

  function restoreSnapshot(snapshot: TabSnapshot) {
    homeIntake.invalidate();
    currentTabId.current = snapshot.id;
    setMode(snapshot.mode);
    setPair(snapshot.pair);
    setTriple(snapshot.triple);
    setFolder(snapshot.folder);
    setSourceFolder(snapshot.sourceFolder);
    setVc(snapshot.vc);
    setImages(snapshot.images);
    setBinary(snapshot.binary);
    setPaneLabels(snapshot.paneLabels);
    updateSyncPoints(snapshot.syncPoints);
    consoleEntriesRef.current = snapshot.consoleEntries;
    consoleOpenRef.current = snapshot.consoleOpen;
    setConsoleEntries(snapshot.consoleEntries);
    setConsoleOpen(snapshot.consoleOpen);
    setLeftPath(snapshot.pair?.left.path ?? snapshot.leftPath);
    setRightPath(snapshot.pair?.right.path ?? snapshot.rightPath);
    setLocalPath(snapshot.triple?.local.path ?? snapshot.localPath);
    setMergedPath(snapshot.triple?.merged.path ?? snapshot.mergedPath);
    setRemotePath(snapshot.triple?.remote.path ?? snapshot.remotePath);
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
    views.current = {};
    syncEcho.current.clear();
    const stale = staleTabs.current.has(snapshot.id);
    setDiffPending(stale);
    if (stale) scheduleDiff();
  }

  function switchTab(snapshot: TabSnapshot) {
    const target = tabsRef.current.find((tab) => tab.id === snapshot.id);
    if (!target) return;
    openRequest.current += 1;
    setBusy(false);
    const current = captureSnapshot();
    setInactiveTabs((previous) => {
      const kept = previous.filter((tab) => tab.id !== target.id && tab.id !== current?.id);
      return current ? [...kept, current] : kept;
    });
    restoreSnapshot(target);
  }

  function clearView() {
    setPair(null);
    setTriple(null);
    setFolder(null);
    setSourceFolder(null);
    setVc(null);
    setImages(null);
    setBinary(null);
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
    setDiffPending(false);
    setGotoValue(null);
    pairRef.current = null;
    tripleRef.current = null;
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
    diffJobs.current.get(snapshot.id)?.invalidate();
    diffJobs.current.delete(snapshot.id);
    staleTabs.current.delete(snapshot.id);
    const used = docsInUse(snapshot);
    for (const docId of snapshotDocIds(snapshot)) {
      if (!used.has(docId)) releaseDoc(docId);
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
    openRequest.current += 1;
    diffJobs.current.get(currentTabId.current)?.invalidate();
    diffJobs.current.delete(currentTabId.current);
    staleTabs.current.delete(currentTabId.current);
    setBusy(false);
    const ids = activeDocs.map((doc) => doc.docId);
    const used = new Set<number>();
    for (const tab of tabsRef.current) {
      for (const docId of snapshotDocIds(tab)) used.add(docId);
    }
    for (const docId of ids) {
      if (!used.has(docId)) releaseDoc(docId);
    }
    const next = tabsRef.current.at(-1);
    clearView();
    if (next) {
      setInactiveTabs((prev) => prev.filter((tab) => tab.id !== next.id));
      restoreSnapshot(next);
    } else {
      currentTabId.current = nextTabId.current;
      nextTabId.current += 1;
    }
  }

  function newComparison() {
    openRequest.current += 1;
    setBusy(false);
    stashCurrent();
    clearView();
    currentTabId.current = nextTabId.current;
    nextTabId.current += 1;
  }

  async function backToFiles() {
    const tab = [...inactiveTabs]
      .reverse()
      .find(
        (item) =>
          item.mode === "pair" || item.mode === "triple" || item.mode === "image" || item.mode === "binary",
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
    const pairPatch = (value: PairView) => ({ ...value, left: patchDoc(value.left, docId, patch), right: patchDoc(value.right, docId, patch) });
    const triplePatch = (value: TripleView) => ({ ...value, local: patchDoc(value.local, docId, patch),
      merged: patchDoc(value.merged, docId, patch), remote: patchDoc(value.remote, docId, patch) });
    const pair = pairRef.current;
    const triple = tripleRef.current;
    if (pair && (pair.left.docId === docId || pair.right.docId === docId)) setPair(pairPatch(pair));
    else if (triple && [triple.local, triple.merged, triple.remote].some((doc) => doc.docId === docId)) setTriple(triplePatch(triple));
    else if (tabsRef.current.some((tab) => snapshotDocIds(tab).includes(docId))) {
      setInactiveTabs((before) => before.map((tab) => {
        if (!snapshotDocIds(tab).includes(docId)) return tab;
        const pair = tab.pair && pairPatch(tab.pair);
        const triple = tab.triple && triplePatch(tab.triple);
        let title = tab.title;
        if (patch.path && pair) title = `${baseName(pair.left.path)} ↔ ${baseName(pair.right.path)}`;
        if (patch.path && triple) title = `${baseName(triple.local.path)} ⇄ ${baseName(triple.remote.path)}`;
        return { ...tab, pair, triple, title };
      }));
    }
  }

  function findDoc(docId: number): DocView | null {
    return docsList().find((doc) => doc.docId === docId)
      ?? tabsRef.current.flatMap(snapshotDocs).find((doc) => doc.docId === docId) ?? null;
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

  function releaseDoc(docId: number) {
    versions.current.delete(docId);
    queues.current.delete(docId);
    editPending.current.delete(docId);
    editFailures.current.delete(docId);
    savedEditors.current.delete(docId);
    void invoke("close_doc", { docId }).catch(() => {});
  }

  function closeDocs() {
    for (const doc of docsList()) releaseDoc(doc.docId);
  }

  function rememberRecent(kind: RecentEntry["kind"], paths: string[], encodings?: (string | null)[], forceText = false) {
    if (paths.length < 2 && kind !== "vc") return;
    const entry = makeRecent(kind, paths, Date.now(), encodings, forceText);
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
    homeIntake.invalidate();
    setComposeError(null);
    if (entry.kind === "folder") {
      void scanFolders(entry.paths, folderOptionsRef.current);
    } else if (entry.kind === "vc") {
      void openVc(entry.paths[0]);
    } else if (entry.kind === "binary") {
      void openBinary(entry.paths[0], entry.paths[1]);
    } else if (entry.kind === "image") {
      void openImages(entry.paths[0], entry.paths[1]);
    } else if (entry.kind === "triple") {
      void openTriple(entry.paths[0], entry.paths[1], entry.paths[2], false, true, null, entry.encodings);
    } else {
      void openPaths(entry.paths[0], entry.paths[1], false, true, null, entry.encodings, entry.forceText);
    }
  }

  function beginTextView(docs: DocView[], fromFolder: number | null) {
    for (const doc of docs) versions.current.set(doc.docId, doc.version);
    staleTabs.current.delete(currentTabId.current);
    setDiffPending(false);
    setFolder(null);
    setSourceFolder(fromFolder);
    setVc(null);
    setImages(null);
    setBinary(null);
    setResync(null);
  }

  function adoptPair(result: PairView, fromFolder: number | null = null) {
    beginTextView([result.left, result.right], fromFolder);
    setTriple(null);
    setPair(result);
    setMode("pair");
  }

  function adoptTriple(result: TripleView, fromFolder: number | null = null) {
    beginTextView([result.local, result.merged, result.remote], fromFolder);
    setPair(null);
    setTriple(result);
    setMode("triple");
  }

  function replaceComparison(newTab: boolean) {
    homeIntake.invalidate();
    if (newTab || dirtyDocs(docsList()).length) stashCurrent();
    else closeDocs();
    setPaneLabels({});
    updateSyncPoints([]);
    setNotice(null);
    setActiveChange(-1);
    setCursors({});
    consoleEntriesRef.current = [];
    consoleOpenRef.current = false;
    setConsoleEntries([]);
    setConsoleOpen(false);
  }

  async function openImages(left: string, right: string, fromFolder: FolderOrigin = null, readonly = false) {
    const request = ++openRequest.current;
    const folder = folderInputs(fromFolder);
    setBusy(true);
    setError(null);
    try {
      const result = await invoke<OpenedImages>("open_images", { left, right, snapshot: true, ...folder });
      if (request !== openRequest.current) {
        void invoke("image_close", { sessionId: result.session_id }).catch(() => {});
        return false;
      }
      retainedImages.current.add(result.session_id);
      replaceComparison(true);
      beginTextView([], folder.folderSessionId);
      setPair(null);
      setTriple(null);
      const difference = invoke<ImageDiff>("image_diff", { left, right, sessionId: result.session_id }).catch(() => null);
      setImages({ ...result, difference, viewport: newImageViewport(), protected: result.protected || readonly });
      setLeftPath(left);
      setRightPath(right);
      setMode("image");
      setElapsed(result.elapsed_ms);
      if (!result.protected && !readonly) rememberRecent("image", [left, right]);
      return true;
    } catch (err) {
      if (request === openRequest.current) fail(err);
      return false;
    } finally {
      if (request === openRequest.current) setBusy(false);
    }
  }

  async function openBinary(left: string, right: string, fromFolder: FolderOrigin = null, readonly = false, sourceDocIds?: (number | null)[], encodings: (string | null)[] = []) {
    const request = ++openRequest.current;
    const folder = folderInputs(fromFolder);
    setBusy(true);
    setError(null);
    try {
      const result = await invoke<BinarySummary>("binary_open", { left, right, ...folder, protected: readonly, sourceDocIds });
      if (request !== openRequest.current) {
        void invoke("binary_close", { sessionId: result.sessionId }).catch(() => {});
        return false;
      }
      replaceComparison(true);
      beginTextView([], folder.folderSessionId);
      setPair(null);
      setTriple(null);
      setBinary({ ...result, encodings });
      setMode("binary");
      if (!result.protected) rememberRecent("binary", result.paths);
      return true;
    } catch (err) {
      if (request === openRequest.current) fail(err);
      return false;
    } finally {
      if (request === openRequest.current) setBusy(false);
    }
  }

  async function openPaths(
    left: string,
    right: string,
    readonly = false,
    newTab = true,
    fromFolder: FolderOrigin = null,
    encodings: (string | null)[] = [],
    forceText = false,
    source?: { sourceDocIds: (number | null)[] } | { binarySessionId: number },
  ) {
    if (!forceText && isImagePath(left) && isImagePath(right)) return openImages(left, right, fromFolder, readonly);
    const request = ++openRequest.current;
    const folder = folderInputs(fromFolder);
    setBusy(true);
    setError(null);
    try {
      const started = performance.now();
      const result = await invoke<PairView>("open_pair", {
        left, right,
        format: { ...source, ...folder, protected: readonly, encodings, forceText, compareEol: !ignoreEolRef.current },
        ignoreBlankLines: ignoreBlankRef.current, textFilters: textFiltersRef.current, syncPoints: [],
      });
      if (request !== openRequest.current) {
        releaseDoc(result.left.docId);
        releaseDoc(result.right.docId);
        return false;
      }
      replaceComparison(newTab);
      adoptPair(result, folder.folderSessionId);
      setLeftPath(result.left.path);
      setRightPath(result.right.path);
      setLocalPath(null);
      setMergedPath(null);
      setRemotePath(null);
      setElapsed(performance.now() - started);
      if (!result.left.protected && !result.right.protected) rememberRecent("pair", [left, right], encodings, forceText);
      return true;
    } catch (err) {
      if (request === openRequest.current && !forceText && String(err).startsWith("binary-input:")) {
        return openBinary(left, right, fromFolder, readonly, source && "sourceDocIds" in source ? source.sourceDocIds : undefined, encodings);
      }
      if (request === openRequest.current) fail(err);
      return false;
    } finally {
      if (request === openRequest.current) setBusy(false);
    }
  }

  async function openTriple(
    local: string,
    merged: string,
    remote: string,
    readonly = false,
    newTab = true,
    fromFolder: FolderOrigin = null,
    encodings: (string | null)[] = [],
    sourceDocIds?: (number | null)[],
  ): Promise<TripleView | null> {
    const request = ++openRequest.current;
    const folder = folderInputs(fromFolder);
    setBusy(true);
    setError(null);
    try {
      const started = performance.now();
      const result = await invoke<TripleView>("open_triple", {
        local, merged, remote,
        format: { ...folder, protected: readonly, sourceDocIds, encodings, compareEol: !ignoreEolRef.current },
      });
      if (request !== openRequest.current) {
        for (const doc of [result.local, result.merged, result.remote]) releaseDoc(doc.docId);
        return null;
      }
      replaceComparison(newTab);
      adoptTriple(result, folder.folderSessionId);
      setLocalPath(result.local.path);
      setMergedPath(result.merged.path);
      setRemotePath(result.remote.path);
      setLeftPath(null);
      setRightPath(null);
      setElapsed(performance.now() - started);
      if (![result.local, result.merged, result.remote].some(doc => doc.protected)) rememberRecent("triple", [local, merged, remote], encodings);
      return result;
    } catch (err) {
      if (request === openRequest.current) fail(err);
      return null;
    } finally {
      if (request === openRequest.current) setBusy(false);
    }
  }

  async function openFolders(count: 2 | 3 = 2) {
    const paths: string[] = [];
    for (let i = 0; i < count; i += 1) {
      const picked = await open({ directory: true, multiple: false });
      if (typeof picked !== "string") return;
      paths.push(picked);
    }
    await scanFolders(paths, folderOptionsRef.current);
  }

  function applyFolderSummary(summary: FolderSummary) {
    const active = activeFolder.current;
    if (active?.sessionId === summary.sessionId && active.scanRevision <= summary.scanRevision) {
      setFolder(summary);
      if (summary.action_error) fail(summary.action_error);
    } else if (tabsRef.current.some((tab) => tab.folder?.sessionId === summary.sessionId)) {
      setInactiveTabs((before) => before.map((tab) => tab.folder?.sessionId === summary.sessionId
        && tab.folder.scanRevision <= summary.scanRevision ? { ...tab, folder: summary } : tab));
    }
  }

  function completeFolderJob() {
    setFolderJobs((count) => count - 1);
    const pending = pendingFolderRefresh.current;
    if (folderJobsRef.current || !pending) return;
    pendingFolderRefresh.current = null;
    if (activeFolder.current?.sessionId === pending.sessionId) void refreshFolders(pending.options);
  }

  async function refreshFolders(options?: ScanOptions) {
    const before = activeFolder.current;
    if (!before || folderJobsRef.current) return;
    setFolderJobs((count) => count + 1);
    setError(null);
    try {
      const summary = await invoke<FolderSummary>("folder_refresh", {
        ...folderRef(before), options: options ?? folderOptionsRef.current, reloadArchives: options === undefined,
      });
      applyFolderSummary(summary);
    } catch (err) {
      if (activeFolder.current?.sessionId === before.sessionId) fail(err);
    } finally {
      completeFolderJob();
    }
  }

  function adoptFolder(summary: FolderSummary, newTab: boolean) {
    replaceComparison(newTab);
    beginTextView([], null);
    setPair(null);
    setTriple(null);
    setFolder(summary);
    setMode("folder");
    if (!summary.temporary_roots) rememberRecent("folder", summary.roots);
  }

  async function scanFolders(paths: string[], options: ScanOptions, newTab = true) {
    if (!newTab && activeFolder.current?.roots.join("\0") === paths.join("\0")) {
      return refreshFolders(options);
    }
    const request = ++openRequest.current;
    setFolderJobs((count) => count + 1);
    setError(null);
    try {
      const summary = await invoke<FolderSummary>("folder_open", { paths, options });
      if (request !== openRequest.current) {
        void invoke("folder_close", { sessionId: summary.sessionId }).catch(() => {});
        return;
      }
      adoptFolder(summary, newTab);
      return summary;
    } catch (err) {
      if (request === openRequest.current) fail(err);
    } finally {
      completeFolderJob();
    }
  }

  function updateFolderOptions(patch: Partial<ScanOptions>) {
    const previous = folderOptionsRef.current;
    const next = { ...previous, ...patch };
    if (next.ignore_case === previous.ignore_case && next.ignore_symlinks === previous.ignore_symlinks
      && next.shallow === previous.shallow && next.time_resolution_ms === previous.time_resolution_ms
      && next.max_entries === previous.max_entries && sameFolderExclusions(next.excludes, previous.excludes)) return;
    folderOptionsRef.current = next;
    setFolderOptions(next);
    const active = activeFolder.current;
    if (!active) return;
    if (folderJobsRef.current) {
      pendingFolderRefresh.current = { sessionId: active.sessionId, options: next };
    } else {
      pendingFolderRefresh.current = null;
      void refreshFolders(next);
    }
  }

  function applyFolderFilters() {
    if (filterText !== folderOptionsRef.current.excludes.join(", ")) {
      updateFolderOptions({ excludes: parseFolderExclusions(filterText) });
    }
  }

  async function openFolderPaths(paths: string[], source: FolderSummary) {
    if (paths.length >= 3) return Boolean(await openTriple(paths[0], paths[1], paths[2], source.readonly, true, source));
    if (paths.length === 2) {
      return openPaths(paths[0], paths[1], source.readonly, true, source);
    }
    return false;
  }

  async function openVc(target?: string) {
    let path = target;
    if (!path) {
      const picked = await open({ directory: true, multiple: false });
      if (typeof picked !== "string") return;
      path = picked;
    }
    const request = ++openRequest.current;
    setVcBusy(true);
    setError(null);
    setNotice(null);
    try {
      const status = await invoke<VcStatus>("vc_status", { path });
      if (request !== openRequest.current) return;
      replaceComparison(true);
      beginTextView([], null);
      setPair(null);
      setTriple(null);
      setVc(status);
      setVcMessage("");
      setImages(null);
      setMode("vc");
      rememberRecent("vc", [status.root]);
      return true;
    } catch (err) {
      if (request === openRequest.current) fail(err);
    } finally {
      setVcBusy(false);
    }
  }

  function composeFamily(except?: number): ReturnType<typeof slotFamily> | null {
    const first = composeSlotsRef.current.find(
      (slot, index): slot is SlotValue => index !== except && slot !== null,
    );
    return first ? slotFamily(first.kind, composeModeRef.current) : null;
  }

  async function classifyComposePaths(paths: string[], retained: (SlotValue | null)[]) {
    const classified = await invoke<{ path: string; kind: SlotKind; resolved?: string }[]>("path_kinds", {
      paths: [...paths, ...retained.flatMap(slot => slot ? [slot.path] : [])],
      resolve: true,
    });
    const incoming = classified.slice(0, paths.length).map((entry) => ({
      path: entry.path,
      name: baseName(entry.path),
      kind: entry.kind,
    }));
    return { incoming, keys: new Map(classified.map(entry => [entry.path, entry.resolved ?? entry.path])) };
  }

  function familyLabel(family: ReturnType<typeof slotFamily>): string {
    if (family === "folder") return t("Folder");
    if (family === "archive") return t("Archive");
    if (family === "tree") return t("Folder or archive");
    if (family === "image") return t("Image");
    if (family === "comparison") return t("Comparison file");
    return t("File");
  }

  function assignComposePaths(start: number | null, paths: string[]) {
    return homeIntake.enqueue((current, last) => checkComposePaths(start, paths, current, last));
  }

  async function checkComposePaths(start: number | null, paths: string[], isCurrent: () => boolean, last: () => boolean) {
    if (paths.length === 0) return;
    setComposeError(null);
    if (paths.length > 3) {
      setComposeError(t("Pick at most three items"));
      return;
    }
    let incoming: SlotValue[];
    let keys: Map<string, string>;
    const current = composeSlotsRef.current;
    try {
      ({ incoming, keys } = await classifyComposePaths(paths, current));
    } catch (err) {
      if (isCurrent()) setComposeError(String(err));
      return;
    }
    if (!isCurrent()) return;
    const mode = composeModeRef.current;
    if (mode !== "text" && mode !== "hex" && mode !== "merge" && incoming.some((slot) => slot.kind === "comparison")) {
      if (incoming.length !== 1) {
        setComposeError(t("A comparison file cannot be mixed with other items"));
        return;
      }
      const notes: string[] = [];
      const error = await applySavedComparison(incoming[0].path, notes, isCurrent);
      if (isCurrent() && error) setComposeError(error);
      return;
    }
    if (incoming.some((slot) => slot.kind === "missing")) {
      const missing = incoming.find((slot) => slot.kind === "missing");
      setComposeError(t("File not found: {path}", { path: missing?.path ?? "" }));
      return;
    }
    const modeError = composeModeError(incoming.map(slot => slot.kind), mode);
    if (modeError) {
      setComposeError(t(modeError));
      return;
    }
    const incomingFamily = slotFamily(incoming[0].kind, mode);
    const currentFamily = composeFamily();
    const pairOnly = incomingFamily === "image" || mode === "image" || mode === "hex";
    const targets = inputTargets(current, start, incoming.length, mode);
    if (targets.length !== incoming.length) {
      setComposeError(t("Not enough empty slots for these items"));
      return;
    }
    const overwritten = new Set(targets);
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
    const seen = new Set<string>();
    current.forEach((slot, index) => {
      if (slot && !overwritten.has(index)) seen.add(keys.get(slot.path) ?? slot.path);
    });
    for (const slot of incoming) {
      const key = keys.get(slot.path) ?? slot.path;
      if (seen.has(key)) {
        setComposeError(t("That item is already in another slot"));
        return;
      }
      seen.add(key);
    }
    const next = [...current];
    incoming.forEach((slot, offset) => {
      next[targets[offset]] = slot;
    });
    if (next.filter(Boolean).length > 2 && pairOnly) {
      setComposeError(t("This mode takes two inputs."));
      return;
    }
    setComposeSlots(next);
    setComposeError(null);
    if (last() && next.filter(Boolean).length >= (mode === "merge" ? 3 : 2)) await openComposed();
  }

  function clearCompose() {
    homeIntake.invalidate();
    setComposeSlots([null, null, null]);
    setComposeError(null);
    setComposeDragSlot(null);
    setComposeMode("auto");
  }

  function chooseComposeMode(next: StartMode) {
    const error = composeModeError(composeSlotsRef.current.flatMap(slot => slot ? [slot.kind] : []), next);
    if (error) {
      setComposeError(t(error));
      return;
    }
    if (next !== composeMode) homeIntake.invalidate();
    setComposeMode(next);
    setComposeError(null);
  }

  function removeComposeSlot(index: number) {
    homeIntake.invalidate();
    setComposeSlots((current) =>
      current.map((slot, slotIndex) => (slotIndex === index ? null : slot)),
    );
    setComposeError(null);
  }

  async function composeFilters(format: "image" | "archive") {
    const extensions = await invoke<string[]>("picker_extensions", { format });
    return [{ name: t(format === "image" ? "Images" : "Archive"), extensions }];
  }

  async function pickComposeSlot(index: number, mode: PickMode) {
    const current = homeIntake.ticket();
    const family = composeFamily(index);
    const directory = mode === "folder";
    const format = composeMode === "image" || family === "image" ? "image"
      : composeMode === "tree" || family === "archive" ? "archive" : null;
    const filters = !directory && format ? await composeFilters(format) : undefined;
    if (!current()) return;
    const picked = await open({
      multiple: false,
      directory,
      filters,
      title: directory ? t("Choose a folder") : t("Choose a file"),
    });
    if (current() && typeof picked === "string") {
      await assignComposePaths(index, [picked]);
    }
  }

  async function openComposed() {
    const slots = composeSlotsRef.current;
    const composeMode = composeModeRef.current;
    const ordered = slots.filter((slot): slot is SlotValue => slot !== null);
    if (ordered.length < 2) {
      setComposeError(t("Select at least two items"));
      return;
    }
    const family = slotFamily(ordered[0].kind, composeMode);
    if (ordered.some((slot) => slotFamily(slot.kind, composeMode) !== family)) {
      setComposeError(t("Pick items of the same kind"));
      return;
    }
    if (family === "image" && ordered.length !== 2) {
      setComposeError(t("Image comparisons need exactly two images"));
      return;
    }
    if ((composeMode === "merge" && (family !== "file" || ordered.length !== 3))
      || (composeMode === "text" && family !== "file")
      || (composeMode === "image" && family !== "image")
      || (composeMode === "tree" && family !== "tree")
      || (composeMode === "hex" && (ordered.length !== 2 || ordered.some((slot) => slot.kind === "folder")))) {
      setComposeError(t("The inputs do not match this comparison mode"));
      return;
    }
    const paths = ordered.map((slot) => slot.path);
    homeIntake.invalidate();
    setComposeBusy(true);
    setComposeError(null);
    try {
      if (composeMode === "hex") {
        await openBinary(paths[0], paths[1]);
      } else if (family === "tree" || family === "folder" || family === "archive") {
        await scanFolders(paths, folderOptionsRef.current);
      } else if (family === "image") {
        await openImages(paths[0], paths[1]);
      } else if (paths.length === 3) {
        const sources = ordered.flatMap(slot => {
          const doc = slot.sourceDocId === undefined ? null : findDoc(slot.sourceDocId);
          return doc ? [doc] : [];
        });
        const inputs = retainedFileInputs(paths, sources);
        await openTriple(paths[0], paths[1], paths[2], false, true, null, inputs.encodings, inputs.sourceDocIds);
      } else {
        await openPaths(paths[0], paths[1], false, true, null, [], composeMode === "text");
      }
    } finally {
      setComposeBusy(false);
    }
  }

  function addThirdInput() {
    const paths = folder && mode === "folder" ? folder.roots : pair ? [pair.left.path, pair.right.path] : [];
    if (paths.length !== 2) return;
    const retained = composeSlotsRef.current;
    const selected = retained.filter((slot): slot is SlotValue => slot !== null);
    const slots = selected.length === 2 && selected.every((slot, index) => slot.path === paths[index])
      ? [...retained]
      : [paths[0], null, paths[1]].map(path => path ? {
          path, name: baseName(path), kind: mode === "folder" ? "folder" as const : "file" as const,
        } : null);
    const nextMode = mode === "folder" ? "tree" : "merge";
    newComparison();
    setComposeMode(nextMode);
    setComposeSlots(slots.map(slot => {
      if (slot && mode === "folder" && folder) {
        const side = paths.indexOf(slot.path);
        return { ...slot, kind: folder.archive_sides.includes(side) ? "archive" : "folder" };
      }
      if (!slot || mode !== "pair" || !pair) return slot;
      const source = [pair.left, pair.right].find(doc => doc.path === slot.path);
      return source ? { ...slot, sourceDocId: source.docId } : slot;
    }));
  }

  async function startComposePick(kind: "file" | "folder" | "image") {
    newComparison();
    if (kind === "image") setComposeMode("image");
    if (kind === "folder") setComposeMode("tree");
    const current = homeIntake.ticket();
    const filters = kind === "image" ? await composeFilters("image") : undefined;
    if (!current()) return;
    const picked = await open({
      multiple: kind !== "image",
      directory: kind === "folder",
      filters,
      title:
        kind === "folder"
          ? t("Choose folders")
          : kind === "image"
            ? t("Choose images")
            : t("Choose files"),
    });
    if (!current()) return;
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
    if (!vc || entry.path === "." || entry.state === "error") return;
    const emptySide = !entry.old_path && (entry.state === "new" || entry.state === "unversioned");
    const request = ++openRequest.current;
    setVcBusy(true);
    setError(null);
    setNotice(null);
    try {
      const result = await invoke<VcCompare>("vc_compare", {
        root: vc.root,
        path: entry.path,
        previousPath: entry.old_path,
        conflicted: entry.state === "conflict",
        untracked: emptySide,
      });
      if (request !== openRequest.current) {
        if (result.pair) for (const doc of [result.pair.left, result.pair.right]) releaseDoc(doc.docId);
        if (result.triple) for (const doc of [result.triple.local, result.triple.merged, result.triple.remote]) releaseDoc(doc.docId);
        return;
      }
      replaceComparison(true);
      if (result.kind === "triple" && result.triple) {
        setPaneLabels({
          local: `${entry.path} (local)`,
          merged: entry.path,
          remote: `${entry.path} (remote)`,
        });
        adoptTriple(result.triple);
        setElapsed(result.triple.elapsed_ms);
      } else if (result.pair) {
        const gitAncestor = vc.vcs === "git" && entry.state === "conflict";
        const revision = gitAncestor ? t("Merge base") : vc.vcs === "svn" ? "BASE" : "HEAD";
        setPaneLabels({
          left: emptySide ? `${entry.path} (empty)` : `${entry.old_path ?? entry.path} (${revision})`,
          right: result.pair.right.hasBackingFile ? entry.path : `${entry.path} (missing)`,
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
    action: VcAction,
    entry: VcEntry,
  ) {
    if (!vc || entry.path === "." || entry.state === "error") return;
    setVcBusy(true);
    setError(null);
    try {
      await invoke("vc_action", {
        root: vc.root,
        action,
        paths: [entry.path],
        renameFrom: action === "unstage" && entry.staged && entry.state === "removed" ? entry.old_path : null,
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

  function diffJob(tabId: number) {
    let job = diffJobs.current.get(tabId);
    if (!job) diffJobs.current.set(tabId, job = new LatestWork());
    return job;
  }

  function scheduleDiff() {
    const tabId = currentTabId.current;
    const docs = docsList();
    if (!docs.length) return;
    const ids = docs.map((doc) => doc.docId);
    const sameView = () => currentTabId.current === tabId && ids.join() === docsList().map((doc) => doc.docId).join();
    staleTabs.current.add(tabId);
    setDiffPending(true);
    diffJob(tabId).schedule(async (current) => {
      try {
        await Promise.all(ids.map(waitForDoc));
        if (!current() || !sameView() || ids.some((id) => editFailures.current.has(id))) return;
        const expected = ids.map((id) => versions.current.get(id) ?? 0);
        const isValid = () => current() && sameView()
          && ids.every((id, index) => versions.current.get(id) === expected[index] && !editPending.current.get(id));
        if (ids.length === 3) {
          const result = await invoke<TripleDiff>("diff_triple", {
            localId: ids[0], mergedId: ids[1], remoteId: ids[2], versions: expected, compareEol: !ignoreEolRef.current,
          });
          if (!isValid()) return;
          setTriple((previous) => previous ? { ...previous, ...result } : previous);
        } else {
          const result = await invoke<DiffResult>("diff_docs", {
            leftId: ids[0], rightId: ids[1], versions: expected, compareEol: !ignoreEolRef.current,
            ignoreBlankLines: ignoreBlankRef.current, textFilters: textFiltersRef.current, syncPoints: syncPointsRef.current,
          });
          if (!isValid()) return;
          setPair((previous) => previous ? { ...previous, ...result } : previous);
          if (window.__CCMP_QA_INTERACTIONS__ === true) {
            document.documentElement.dataset.qaPairVersions = expected.join(",");
          }
        }
        staleTabs.current.delete(tabId);
        setDiffPending(false);
      } catch (err) {
        if (current() && sameView()) fail(err);
      }
    }, 80);
  }

  function sendEdits(docId: number, change: EditorEdits) {
    if (!versions.current.has(docId)) return;
    const tabId = currentTabId.current;
    editPending.current.set(docId, (editPending.current.get(docId) ?? 0) + 1);
    updateDoc(docId, { dirty: true });
    diffJob(tabId).invalidate();
    staleTabs.current.add(tabId);
    setDiffPending(true);
    setFindVersion((value) => value + 1);
    const previous = queues.current.get(docId) ?? Promise.resolve();
    const next = previous.then(async () => {
      let result: EditResult | undefined;
      try {
        const baseVersion = versions.current.get(docId);
        if (baseVersion === undefined || editFailures.current.has(docId)) return;
        result = await invoke<EditResult>("apply_edits", {
          docId, baseVersion, edits: change.edits,
          endingHistory: editor?.endingHistoryRequest(change),
        });
        if (!versions.current.has(docId)) return;
        versions.current.set(docId, result.version);
        if (!result.applied) throw new Error(t("The editor and document fell out of sync. Your text is still in the editor; use Save as to keep a copy."));
        if (change.capture) change.capture.receipt = result.endingReceipt;
      } catch (err) {
        if (versions.current.has(docId)) {
          editFailures.current.add(docId);
          fail(err);
        }
      } finally {
        if (versions.current.has(docId)) {
          const pending = Math.max(0, (editPending.current.get(docId) ?? 1) - 1);
          if (pending) editPending.current.set(docId, pending);
          else editPending.current.delete(docId);
          if (result?.applied) {
            updateDoc(docId, { version: result.version, dirty: result.dirty || pending > 0,
              lineCount: result.lineCount, byteLength: result.byteLength, ...result.endingFormat });
          }
        }
      }
    });
    queues.current.set(docId, next);
    void next.then(() => {
      if (queues.current.get(docId) === next) queues.current.delete(docId);
      if (!editPending.current.has(docId) && docsList().some((doc) => doc.docId === docId)) scheduleDiff();
    });
  }

  function editorFor(docId: number): EditorState | undefined {
    const side = paneForDocument(docId, pairRef.current, tripleRef.current);
    return (side && views.current[side]?.state) || savedEditors.current.get(docId)?.state;
  }

  async function waitForDoc(docId: number) {
    await (queues.current.get(docId) ?? Promise.resolve());
  }

  function reportSaveProblem(err: unknown, doc: DocView) {
    const problem = err as { kind?: string; path?: string; encoding?: string; message?: string; utf8?: boolean };
    if (problem?.kind === "external-change" || problem?.kind === "destination-change" || problem?.kind === "temporary-destination" || problem?.kind === "encoding-loss" || problem?.kind === "lossy-source") {
      setSaveProblem({ doc, kind: problem.kind, detail: problem.path ?? problem.encoding ?? "", utf8: problem.utf8 });
    } else {
      fail(problem?.message ?? err);
    }
  }

  function commitSave(meta: DocMeta, previous: DocView) {
    const newer = (versions.current.get(meta.docId) ?? 0) > meta.version;
    const dirty = newer || meta.dirty || Boolean(editPending.current.get(meta.docId)) || editFailures.current.has(meta.docId);
    updateDoc(meta.docId, newer
      ? { path: meta.path, name: meta.name, encoding: meta.encoding, encodingOverride: meta.encodingOverride, bom: meta.bom, eol: meta.eol, protected: meta.protected,
          readonly: meta.readonly, mixedEol: meta.mixedEol, lossy: meta.lossy, dirty }
      : { ...meta, dirty });
    if (meta.path !== previous.path) {
      const side = paneForDocument(meta.docId, pairRef.current, tripleRef.current);
      if (side) {
        const setter = { left: setLeftPath, right: setRightPath, local: setLocalPath, merged: setMergedPath, remote: setRemotePath }[side];
        setter((path) => path === previous.path ? meta.path : path);
      }
    }
  }

  async function saveDoc(docId: number) {
    await waitForDoc(docId);
    const latest = findDoc(docId);
    if (!latest || latest.readonly) return;
    if (editFailures.current.has(docId)) {
      setSaveProblem({ doc: latest, kind: "editor-copy", detail: "" });
      return;
    }
    setSaving(true);
    try {
      const meta = await invoke<DocMeta>("save_doc", { docId });
      commitSave(meta, latest);
      logConsole(docId, "info", t("Saved {name}", { name: pathName(latest.path) }));
    } catch (err) {
      reportSaveProblem(err, latest);
    } finally {
      setSaving(false);
    }
  }

  async function saveDocAs(docId: number, utf8 = false) {
    const latest = findDoc(docId);
    if (!latest) return;
    try {
      const target = await save({ defaultPath: latest.protected ? undefined : latest.path });
      if (typeof target !== "string") return;
      await waitForDoc(docId);
      setSaving(true);
      if (editFailures.current.has(docId)) {
        const editor = editorFor(docId);
        if (!editor) throw new Error(t("The editor buffer is unavailable"));
        const snapshot = editor.doc;
        await queueEditorRecovery(queues.current, docId, async () => {
          const meta = await invoke<DocMeta>("save_editor_copy", { docId, path: target, text: snapshot.toString() });
          if (!versions.current.has(docId)) return;
          versions.current.set(docId, meta.version);
          editFailures.current.delete(docId);
          commitSave(meta, latest);
          if (docsList().some((doc) => doc.docId === docId)) scheduleDiff();
        });
        return;
      }
      const meta = await invoke<DocMeta>("save_doc_as", { docId, path: target, utf8 });
      commitSave(meta, latest);
    } catch (err) {
      reportSaveProblem(err, latest);
    } finally {
      setSaving(false);
    }
  }

  async function saveAll() {
    for (const doc of docsList()) {
      if (dirtyDocs([doc]).length && !doc.readonly) await saveDoc(doc.docId);
    }
  }
  saveAllRef.current = () => void saveAll();

  async function revertDoc(docId: number) {
    const doc = findDoc(docId);
    if (!doc) return;
    if (dirtyDocs([doc]).length) {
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
      editFailures.current.delete(docId);
      updateDoc(docId, view);
      syncEditor(view);
    } catch (err) {
      fail(err);
    }
  }

  function syncEditor(doc: DocView, endings?: EndingReceipt) {
    const docId = doc.docId;
    if (docsList().some((item) => item.docId === docId)) {
      setResync({ docId, token: ++resyncToken.current, text: doc.text, endings });
      setFindVersion((value) => value + 1);
      scheduleDiff();
    } else {
      const retained = savedEditors.current.get(docId);
      const transaction = retained && editor?.resyncEditor(retained.state, doc.text, endings);
      if (retained && transaction) {
        savedEditors.current.set(docId, { ...retained, state: transaction.state });
      }
      const tab = tabsRef.current.find((snapshot) => snapshotDocIds(snapshot).includes(docId));
      if (tab) staleTabs.current.add(tab.id);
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

  async function changeDecoder(docId: number, encoding: string) {
    const docs = docsList();
    if (!docs.every((doc) => doc.hasBackingFile)) return;
    const source = sourceFolderRef.current;
    const keep = dirtyDocs(docs).length > 0;
    const sourceDocIds = docs.map(doc => doc.docId);
    const encodings = docs.map((doc) => doc.docId === docId ? encoding : doc.encodingOverride ?? null);
    const opened = docs.length === 2
      ? await openPaths(docs[0].path, docs[1].path, false, keep, source, encodings, true, { sourceDocIds })
      : docs.length === 3 && await openTriple(docs[0].path, docs[1].path, docs[2].path, false, keep, source, encodings, sourceDocIds);
    if (opened && keep) setNotice(t("Opened a new tab to preserve unsaved edits"));
  }

  async function changeEndings(docId: number, eol: string) {
    await waitForDoc(docId);
    if (editFailures.current.has(docId)) return;
    try {
      const meta = await invoke<DocMeta>("set_doc_endings", { docId, eol, version: versions.current.get(docId) });
      versions.current.set(docId, meta.version);
      updateDoc(docId, meta);
      scheduleDiff();
    } catch (err) { fail(err); }
  }

  async function compare() {
    const docs = docsList();
    const keepDraft = dirtyDocs(docs).length > 0;
    if (mode === "triple") {
      if (!localPath || !mergedPath || !remotePath) return;
      if (triple && triple.local.path === localPath && triple.merged.path === mergedPath && triple.remote.path === remotePath) {
        scheduleDiff();
      } else {
        const inputs = retainedFileInputs([localPath, mergedPath, remotePath], docs);
        await openTriple(localPath, mergedPath, remotePath, false, keepDraft, sourceFolder,
          inputs.encodings, inputs.sourceDocIds);
      }
    } else {
      if (!leftPath || !rightPath) return;
      if (pair && pair.left.path === leftPath && pair.right.path === rightPath) scheduleDiff();
      else {
        const inputs = retainedFileInputs([leftPath, rightPath], docs);
        await openPaths(leftPath, rightPath, false, keepDraft, sourceFolder,
          inputs.encodings, false, { sourceDocIds: inputs.sourceDocIds });
      }
    }
  }

  function scrollView(side: PaneSide, line: number) {
    const view = views.current[side];
    if (!view) return;
    view.dispatch({
      effects: editor?.scrollIntoView(lineStartPos(view.state.doc, line), {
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
    if (!changes.length || staleTabs.current.has(currentTabId.current)) return;
    const next =
      activeChange < 0
        ? delta > 0
          ? 0
          : changes.length - 1
        : (activeChange + delta + changes.length) % changes.length;
    selectChange(next);
  }

  function selectChange(index: number) {
    if (!changes[index] || staleTabs.current.has(currentTabId.current)) return;
    setActiveChange(index);
    scrollToChange(changes[index]);
  }

  function changeForAction(): { chunk: Chunk | MergeChunk; index: number } | null {
    if (staleTabs.current.has(currentTabId.current) || !changes.length) return null;
    const index = activeChange >= 0 ? activeChange : 0;
    return { chunk: changes[index], index };
  }

  function copyChunk(direction: "leftToRight" | "rightToLeft") {
    const selected = changeForAction();
    if (!selected || "merged_start" in selected.chunk) return;
    applyCopy(selected.chunk, direction);
  }

  function adjacentChunks(): (Chunk | undefined)[] {
    if (staleTabs.current.has(currentTabId.current) || (activeSide !== "left" && activeSide !== "right")) return [];
    const current = pairRef.current;
    const view = liveView(activeSide);
    if (!current || !view || view.composing) return [];
    const { doc, selection } = view.state;
    const line = doc.lineAt(selection.main.head).number - 1;
    const indices = changeNeighbors(
      current.chunks.length,
      (i) => chunkSpan(current.chunks[i], activeSide),
      line,
      doc.lines - 1,
      activeChange,
    );
    return indices.map((index) => current.chunks[index]);
  }

  function applyCopy(
    chunk: Chunk,
    direction: "leftToRight" | "rightToLeft",
  ) {
    const [from, to] = direction === "leftToRight" ? ["left", "right"] as const : ["right", "left"] as const;
    const source = liveView(from);
    const target = liveView(to);
    if (!source || !target || source.composing || target.composing || target.state.readOnly || staleTabs.current.has(currentTabId.current)
      || !pairRef.current?.chunks.includes(chunk)) return;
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
    const edit = lineBlockEdit(source.state.doc, [sourceStart, sourceEnd], target.state.doc, [targetStart, targetEnd]);
    if (!ignoreEolRef.current) {
      void applyStrictCopy(from, to, { chunk, edit });
      return;
    }
    if (target.state.doc.slice(edit.from, edit.to).eq(edit.insert)) return;
    target.dispatch(lineBlockTransaction(edit));
    target.focus();
    setActiveChange(-1);
  }

  function useSide(source: "local" | "remote") {
    const selected = changeForAction();
    if (!selected || !("merged_start" in selected.chunk)) return;
    applySide(selected.chunk, source);
  }

  function applySide(chunk: MergeChunk, source: "local" | "remote") {
    const srcView = liveView(source);
    const mergedView = liveView("merged");
    if (!srcView || !mergedView || srcView.composing || mergedView.composing || mergedView.state.readOnly
      || staleTabs.current.has(currentTabId.current) || !tripleRef.current?.chunks.includes(chunk)) return;
    const [sourceStart, sourceEnd] =
      source === "local"
        ? [chunk.local_start, chunk.local_end]
        : [chunk.remote_start, chunk.remote_end];
    const edit = lineBlockEdit(srcView.state.doc, [sourceStart, sourceEnd],
      mergedView.state.doc, [chunk.merged_start, chunk.merged_end]);
    if (!ignoreEolRef.current) {
      void applyStrictCopy(source, "merged", { chunk, edit });
      return;
    }
    if (mergedView.state.doc.slice(edit.from, edit.to).eq(edit.insert)) return;
    mergedView.dispatch(lineBlockTransaction(edit));
    mergedView.focus();
    setActiveChange(-1);
  }

  async function applyStrictCopy(
    from: PaneSide,
    to: PaneSide,
    block?: { chunk: Chunk | MergeChunk; edit: ReturnType<typeof lineBlockEdit> },
  ): Promise<boolean> {
    const targetView = liveView(to);
    const sourceView = liveView(from);
    const sourceId = viewDocIds.current[from];
    const targetId = viewDocIds.current[to];
    if (!sourceView || !targetView || sourceId === undefined || targetId === undefined) return false;

    const sourceText = sourceView.state.doc;
    const targetText = targetView.state.doc;
    const tab = currentTabId.current;
    const visible = () => !ignoreEolRef.current && currentTabId.current === tab
      && liveView(to) === targetView && liveView(from) === sourceView
      && sourceView.state.doc === sourceText && targetView.state.doc === targetText
      && !sourceView.composing && !targetView.composing && !targetView.state.readOnly;
    if (!visible()) return false;
    // A whole-file copy can be requested before the diff has caught up. The
    // latest typed text must reach the service before it prepares separators.
    if (!block) await Promise.all([waitForDoc(sourceId), waitForDoc(targetId)]);

    function input(side: PaneSide, docId: number, lines: number) {
      const version = versions.current.get(docId);
      if (version === undefined) return undefined;
      const [start, end] = block ? chunkSpan(block.chunk, side) : [0, lines];
      return { docId, version, start, end };
    }
    const source = input(from, sourceId, sourceText.lines);
    const target = input(to, targetId, targetText.lines);
    if (!source || !target) return false;
    const current = () => {
      if (!visible() || ![source, target].every(({ docId, version }) =>
        versions.current.get(docId) === version && !editPending.current.has(docId) && !editFailures.current.has(docId))) return false;
      if (!block) return true;
      if (staleTabs.current.has(tab)) return false;
      const { chunk } = block;
      return "merged_start" in chunk ? tripleRef.current?.chunks.includes(chunk) : pairRef.current?.chunks.includes(chunk);
    };
    if (!current()) return false;
    try {
      const receipt = await invoke<EndingReceipt | null>("prepare_ending_copy", { source, target });
      if (!current() || !editor) return false;
      let text: TransactionSpec | undefined;
      if (block) {
        const { edit } = block;
        if (!targetText.slice(edit.from, edit.to).eq(edit.insert)) text = lineBlockTransaction(edit);
      } else {
        text = wholeFileTransaction(sourceText, targetText);
      }
      if (receipt) targetView.dispatch(editor.endingCopyTransaction(receipt, text));
      else if (text) targetView.dispatch(text);
      else return false;
      targetView.focus();
      setActiveChange(-1);
      return true;
    } catch (error) {
      if (current()) fail(error);
      return false;
    }
  }

  function logConsole(docId: number, level: "info" | "error", message: string) {
    const entry = { at: Date.now(), level, message };
    const append = (entries: ConsoleEntry[]) => [...entries.slice(1 - CONSOLE_LIMIT), entry];
    if (tripleRef.current?.merged.docId !== docId) {
      if (tabsRef.current.some((tab) => tab.triple?.merged.docId === docId)) {
        setInactiveTabs((tabs) => tabs.map((tab) => tab.triple?.merged.docId === docId
          ? { ...tab, consoleEntries: append(tab.consoleEntries), consoleOpen: true } : tab));
      }
      return;
    }
    const next = append(consoleEntriesRef.current);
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
    if (!current || current.merged.readonly || mergingDocId !== null) return;
    const ids = [current.local.docId, current.merged.docId, current.remote.docId];
    setMergingDocId(current.merged.docId);
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      await Promise.all(ids.map(waitForDoc));
      if (ids.some((id) => editFailures.current.has(id))) return;
      const result = await invoke<{
        doc: DocView;
        unresolved: number;
        applied: number;
        endingReceipt?: EndingReceipt;
      }>("auto_merge", {
        localId: current.local.docId,
        mergedId: current.merged.docId,
        remoteId: current.remote.docId,
        versions: ids.map((id) => versions.current.get(id)),
        compareEol: !ignoreEolRef.current,
      });
      const message = result.unresolved
        ? t("Auto-merged {count} chunk(s); {conflicts} conflict(s) remain", {
            count: result.applied,
            conflicts: result.unresolved,
          })
        : t("Auto-merged {count} chunk(s)", { count: result.applied });
      logConsole(current.merged.docId, "info", message);
      applyMergedView(result, message);
    } catch (err) {
      logConsole(current.merged.docId, "error", t("Auto-merge failed: {message}", { message: String(err) }));
      fail(err);
    } finally {
      setMergingDocId(null);
      setBusy(false);
    }
  }

  autoMergeRef.current = () => void autoMerge();

  function applyMergedView(
    result: { doc: DocView; endingReceipt?: EndingReceipt },
    message: string,
  ) {
    if (!versions.current.has(result.doc.docId)) return;
    versions.current.set(result.doc.docId, result.doc.version);
    updateDoc(result.doc.docId, result.doc);
    syncEditor(result.doc, result.endingReceipt);
    if (tripleRef.current?.merged.docId === result.doc.docId) {
      setActiveChange(-1);
      setNotice(message);
    }
  }

  async function mergeAll(side: "local" | "remote", resolve: boolean) {
    const current = tripleRef.current;
    if (!current || current.merged.readonly || mergingDocId !== null) return;
    const ids = [current.local.docId, current.merged.docId, current.remote.docId];
    setMergingDocId(current.merged.docId);
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      await Promise.all(ids.map(waitForDoc));
      if (ids.some((id) => editFailures.current.has(id))) return;
      const result = await invoke<{
        doc: DocView;
        unresolved: number;
        applied: number;
        endingReceipt?: EndingReceipt;
      }>("merge_all", {
        localId: current.local.docId,
        mergedId: current.merged.docId,
        remoteId: current.remote.docId,
        versions: ids.map((id) => versions.current.get(id)),
        side,
        resolve,
        compareEol: !ignoreEolRef.current,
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
      logConsole(current.merged.docId, "info", message);
      applyMergedView(result, message);
    } catch (err) {
      logConsole(current.merged.docId, "error", t("Merge all failed: {message}", { message: String(err) }));
      fail(err);
    } finally {
      setMergingDocId(null);
      setBusy(false);
    }
  }

  autoMergeRef.current = () => void autoMerge();

  function deleteChange() {
    const selected = changeForAction();
    if (!selected || "merged_start" in selected.chunk) return;
    applyDelete(selected.chunk);
  }

  function applyDelete(chunk: Chunk) {
    const view = liveView(activeSide);
    if (!view || view.composing || view.state.readOnly || staleTabs.current.has(currentTabId.current)
      || !pairRef.current?.chunks.includes(chunk)) return;
    const start = activeSide === "left" ? chunk.base_start : chunk.target_start;
    const end = activeSide === "left" ? chunk.base_end : chunk.target_end;
    if (start === end) return;
    const edit = lineBlockEdit(view.state.doc, [0, 0], view.state.doc, [start, end]);
    view.dispatch(lineBlockTransaction(edit, false));
    view.focus();
    setActiveChange(-1);
  }

  function activeEditor(): EditorView | null {
    return liveView(activeSide);
  }

  function liveView(side: PaneSide): EditorView | null {
    return viewDocIds.current[side] === docForSide(side)?.docId
      ? views.current[side] ?? null : null;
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
    const owner = currentTabId.current;
    const source = sourceFolderRef.current;
    const inverted = syncPointsRef.current.map((point) => ({
      base: point.target,
      target: point.base,
    }));
    try {
      await Promise.all([waitForDoc(current.left.docId), waitForDoc(current.right.docId)]);
      if (currentTabId.current !== owner || [current.left.docId, current.right.docId].some((id) => editFailures.current.has(id))) return;
      const next = await invoke<PairView>("swap_docs", {
        leftId: current.left.docId,
        rightId: current.right.docId,
        ignoreBlankLines: ignoreBlankRef.current,
        textFilters: textFiltersRef.current,
        syncPoints: inverted,
      });
      if (currentTabId.current !== owner || pairRef.current?.left.docId !== current.left.docId) return;
      updateSyncPoints(inverted);
      adoptPair({ ...next, left: pairRef.current.right, right: pairRef.current.left }, source);
      setLeftPath(next.left.path);
      setRightPath(next.right.path);
      scheduleDiff();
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
      if (!ignoreEolRef.current) {
        if (!await applyStrictCopy(from, targetSide)) return;
      } else {
        const sourceView = liveView(from);
        if (!sourceView || view.state.readOnly) return;
        view.dispatch(wholeFileTransaction(sourceView.state.doc, view.state.doc));
        view.focus();
      }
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

  function deleteActiveFile() {
    const side = activeSideRef.current;
    const initial = docForSide(side);
    const modalOpen = () => askPromptRef.current !== null || document.querySelector("dialog[open]") !== null;
    if (!initial?.hasBackingFile || initial.readonly || liveView(side)?.composing || modalOpen()) return;

    const tab = currentTabId.current;
    const opening = openRequest.current;
    const focus = document.activeElement;
    const edits = queues.current.get(initial.docId) ?? Promise.resolve();
    const sameOwner = () => currentTabId.current === tab && openRequest.current === opening;
    const currentTarget = () => {
      const doc = docForSide(side);
      if (!sameOwner() || activeSideRef.current !== side
        || !doc?.hasBackingFile || doc.readonly || doc.docId !== initial.docId || doc.path !== initial.path
        || liveView(side)?.composing || editPending.current.has(doc.docId) || editFailures.current.has(doc.docId)
        || versions.current.get(doc.docId) !== doc.version) return null;
      return doc;
    };

    // One running preview prevents an older IPC request from replacing the newer ticket.
    trashPreview.schedule(async (current) => {
      const canShow = () => current() && sameOwner() && document.activeElement === focus && !modalOpen();
      try {
        await previewDocumentTrash(
          edits,
          () => canShow() ? currentTarget() : null,
          (doc) => invoke<number>("preview_doc_trash", {
            docId: doc.docId,
            expectedVersion: doc.version,
            expectedPath: doc.path,
          }),
          (doc, confirmationId) => setAskPrompt({
            title: t("Delete file"),
            body: t("Move {name} to the trash?", { name: doc.path }),
            confirmLabel: t("Move to trash"),
            onConfirm: () => {
              if (!current() || !sameOwner()) return;
              if (!sameTrashDocument(doc, currentTarget())) {
                setError(t("The file or its edits changed. Confirm the target again."));
                return;
              }
              void performDelete(doc, confirmationId, sameOwner);
            },
          }),
        );
      } catch (err) {
        if (canShow() && currentTarget()) fail(err);
      }
    }, 0);
  }

  async function performDelete(
    doc: Pick<DocMeta, "docId" | "version" | "path" | "name">,
    confirmationId: number,
    sameOwner: () => boolean,
  ) {
    try {
      const meta = await invoke<DocMeta>("delete_doc", {
        docId: doc.docId,
        expectedVersion: doc.version,
        expectedPath: doc.path,
        confirmationId,
      });
      updateDoc(doc.docId, meta);
      if (sameOwner()) setNotice(t("Moved {name} to the trash", { name: doc.name }));
    } catch (err) {
      if (sameOwner()) fail(err);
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

  const temporaryComparison = mode === "folder" ? folder?.temporary_roots : mode === "image" ? images?.protected : mode === "binary" ? binary?.protected :
    (mode === "pair" || mode === "triple") && docsList().some(doc => doc.protected);

  async function saveComparison() {
    if (temporaryComparison) return;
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
            : mode === "binary" ? (binary?.paths ?? []) : mode === "image"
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
    const encodings = mode === "pair" || mode === "triple" ? docsList().map(doc => doc.encodingOverride ?? null) : [];
    const labels = mode === "triple" ? [paneLabels.local, paneLabels.merged, paneLabels.remote]
      : mode === "pair" ? [paneLabels.left, paneLabels.right] : [];
    try {
      const target = await save({
        defaultPath: "comparison.meldcmp",
        filters: [{ name: "Meld comparison", extensions: ["meldcmp"] }],
      });
      if (!target) return;
      const fileView = mode === "binary" ? "hex" : mode === "image" ? "image" : mode === "pair" && pair ? "text" : null;
      await invoke("write_comparison_file", { path: target, kind, paths, fileView, encodings, labels: labels.map(label => label ?? "") });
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
    editor?.openSearchPanel(view);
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
      effects: editor?.scrollIntoView(hit.from, { y: "center" }),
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
      effects: editor?.scrollIntoView(pos, { y: "center" }),
    });
    view.focus();
  }

  changeActions.current = {
    next: () => goToChange(1),
    previous: () => goToChange(-1),
  };

  async function applySavedComparison(path: string, notes: string[], isCurrent = () => true) {
    try {
      const saved = await invoke<SavedComparison>("read_comparison_file", {
        path,
      });
      if (!isCurrent()) return;
      const files = saved.paths;
      const kind = saved.kind.toLowerCase();
      if (kind === "folder") {
        if (!await scanFolders(files.slice(0, 3), folderOptionsRef.current)) return;
      } else if (kind === "version control") {
        if (!await openVc(files[0])) return;
      } else if (kind === "merge" || files.length >= 3) {
        if (!await openTriple(files[0], files[1], files[2], false, true, null, saved.encodings)) return;
        if (isCurrent() && saved.labels?.length === 3) {
          setPaneLabels({ local: saved.labels[0], merged: saved.labels[1], remote: saved.labels[2] });
        }
      } else if (files.length === 2) {
        if (saved.fileView === "hex") {
          if (!await openBinary(files[0], files[1])) return;
        } else if (saved.fileView === "text" || saved.encodings?.some(Boolean) || saved.labels?.some(Boolean)) {
          if (!await openPaths(files[0], files[1], false, true, null, saved.encodings, true)) return;
          if (isCurrent() && saved.labels?.length === 2) setPaneLabels({ left: saved.labels[0], right: saved.labels[1] });
        } else if (saved.fileView === "image" || (isImagePath(files[0]) && isImagePath(files[1]))) {
          if (!await openImages(files[0], files[1])) return;
        } else {
          if (!await openPaths(files[0], files[1])) return;
        }
      } else {
        if (!await openVc(files[0])) return;
      }
      notes.push(`opened ${kind} comparison ${path}`);
    } catch (error) {
      notes.push(`cannot load ${path}: ${error}`);
      return String(error);
    }
  }

  // Command-line comparisons open immediately (Meld-compatible options are
  // parsed by the Rust side; multiple `--diff` groups are queued for tabs).
  async function applyLaunchSpec(spec: LaunchSpec) {
    const notes: string[] = [];
    for (const item of launchItems(spec)) {
      if (item.kind === "blank") {
        newComparison();
        continue;
      }
      if (item.kind === "saved") {
        if (item.path !== spec.comparisonFile) {
          const [input] = await invoke<{ kind: string }[]>("path_kinds", { paths: [item.path] });
          if (input?.kind === "folder") {
            await openVc(item.path);
            continue;
          }
        }
        await applySavedComparison(item.path, notes);
        continue;
      }
      const group = item.group;
      const files = group.paths;
      if (files.length >= 2 && !group.autoMerge) {
        const kinds = await invoke<{ kind: string }[]>("path_kinds", { paths: files });
        if (kinds.every(({ kind }) => kind === "folder" || kind === "archive")) {
          const folder = await scanFolders(files, folderOptionsRef.current);
          if (folder && group.autoCompare) {
            try {
              await openFolderBatch(folder, null, () => activeFolder.current?.sessionId === folder.sessionId
                && activeFolder.current.scanRevision === folder.scanRevision, openFolderPaths, setNotice, t);
            } catch (error) {
              fail(error);
            }
          }
          continue;
        }
      }
      if (files.length >= 3) {
        const triple = await openTriple(files[0], files[1], files[2]);
        if (!triple) continue;
        if (group.labels.length) {
          setPaneLabels({ local: group.labels[0], merged: group.labels[1], remote: group.labels[2] });
        }
        if (!group.autoMerge) continue;

        let merged: { doc: DocView; unresolved: number; applied: number; endingReceipt?: EndingReceipt };
        setMergingDocId(triple.merged.docId);
        try {
          merged = await invoke("auto_merge", {
            localId: triple.local.docId,
            mergedId: triple.merged.docId,
            remoteId: triple.remote.docId,
            versions: [triple.local.version, triple.merged.version, triple.remote.version],
            compareEol: !ignoreEolRef.current,
          });
          const message = merged.unresolved
            ? t("Auto-merged {count} chunk(s); {conflicts} conflict(s) remain", {
                count: merged.applied, conflicts: merged.unresolved,
              })
            : t("Auto-merged {count} chunk(s)", { count: merged.applied });
          applyMergedView(merged, message);
          logConsole(triple.merged.docId, "info", message);
        } catch (error) {
          fail(error);
          continue;
        } finally {
          setMergingDocId(null);
        }
        if (group.output) {
          try {
            const meta = await invoke<DocMeta>("save_doc_as", {
              docId: merged.doc.docId, path: group.output, version: merged.doc.version,
            });
            commitSave(meta, merged.doc);
            notes.push(t("Saved {name}", { name: group.output }));
          } catch (error) {
            reportSaveProblem(error, merged.doc);
          }
        }
      } else if (files.length >= 2) {
        if (await openPaths(files[0], files[1]) && group.labels.length) {
          setPaneLabels({ left: group.labels[0], right: group.labels[1] });
        }
      } else if (files.length === 1) {
        await openVc(files[0]);
      }
    }
    if (notes.length) setNotice(notes.join("; "));
  }

  useEffect(() => {
    if (launchHandled.current) return;
    launchHandled.current = true;
    launchQueue.current = invoke<LaunchSpec>("launch_spec").then(applyLaunchSpec).catch((err) => {
      if (isTauri()) fail(err);
    });
  }, []);

  // A second launch (double-click, CLI, or `--diff`) reuses this window and
  // opens the requested comparisons as extra tabs.
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let disposed = false;
    void listen<LaunchSpec>("launch-spec", (event) => {
      launchQueue.current = launchQueue.current.then(() => applyLaunchSpec(event.payload)).catch(fail);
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
      const kinds = await invoke<{ kind: string }[]>("path_kinds", { paths });
      const trees = kinds.map(({ kind }) => kind === "folder" || kind === "archive");
      if (trees.every(Boolean)) {
        if (paths.length > 1) await scanFolders(paths, folderOptionsRef.current);
        else if (kinds[0].kind === "folder") await openVc(paths[0]);
        else setNotice(t("Choose another folder or archive to compare"));
        return;
      }
      if (trees.some(Boolean)) {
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
            setDropActive(true);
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
      if (event.defaultPrevented || document.querySelector("dialog[open]")) return;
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
    if (!syncScroll) return;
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
    let frame = 0;
    let driver: EditorView | null = null;
    const listeners = [...viewsBySide.values()].map((view) => {
      const listener = () => {
        const expected = syncEcho.current.get(view);
        if (expected !== undefined) {
          syncEcho.current.delete(view);
          if (Math.abs(expected - view.scrollDOM.scrollTop) <= 1.5) return;
        }
        driver = view;
        if (frame) return;
        frame = requestAnimationFrame(() => {
          frame = 0;
          if (!driver) return;
          const start = document.documentElement.dataset.qaTiming === "1" ? performance.now() : null;
          sync(driver);
          if (start !== null) {
            performance.measure("ccmp:scroll-sync", { start, end: performance.now() });
            performance.clearMeasures("ccmp:scroll-sync");
          }
        });
      };
      view.scrollDOM.addEventListener("scroll", listener, { passive: true });
      return [view, listener] as const;
    });
    return () => {
      cancelAnimationFrame(frame);
      for (const [view, listener] of listeners) {
        view.scrollDOM.removeEventListener("scroll", listener);
      }
    };
  }, [pair?.chunks, triple?.chunks, mode, viewOptions.wrap, viewsVersion, syncScroll]);

  const leftDoc = pair?.left ?? null;
  const rightDoc = pair?.right ?? null;
  const hasView = Boolean(pair || triple || folder || vc || images || binary);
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
  const gaps = useMemo(() => {
    const panes = triple ? TRIPLE_SIDES : PAIR_SIDES;
    const chunks = triple?.chunks ?? pair?.chunks ?? [];
    return Object.fromEntries(panes.map((side) => [side, alignGapsFor(chunks, panes, side)]));
  }, [pair?.chunks, triple?.chunks]);

  function sideLabel(side: PaneSide): string {
    return t(({ left: "Left", right: "Right", local: "Local", merged: "Result", remote: "Remote" })[side]);
  }

  function renderGutter(left: PaneSide, right: PaneSide, directions: readonly CopyDirection[]) {
    const session = currentTabId.current;
    const displayed = changes;
    return <ChangeGutter key={left + right} sides={left + "-" + right}
      left={liveView(left)} right={liveView(right)}
      changes={left === "merged" ? gutterChanges.right : gutterChanges.left}
      leftLabel={sideLabel(left)} rightLabel={sideLabel(right)} directions={directions}
      disabled={busy || diffPending || mergingDocId !== null}
      leftReadonly={docForSide(left)?.readonly ?? true} rightReadonly={docForSide(right)?.readonly ?? true}
      active={activeChange} geometryVersion={viewportVersion}
      onCopy={(index, direction) => {
        if (session !== currentTabId.current || staleTabs.current.has(session)) return;
        const chunk = displayed[index];
        if (!chunk) return;
        if ("base_start" in chunk) applyCopy(chunk, direction);
        else {
          const source = direction === "leftToRight" ? left : right;
          const target = direction === "leftToRight" ? right : left;
          if (target === "merged" && (source === "local" || source === "remote")) applySide(chunk, source);
        }
      }} />;
  }

  function paneHeader(
    doc: DocView | null,
    side: PaneSide,
    fallback: string | null,
    label?: string,
  ) {
    return (
      <div className="pane-head">
        <span className={"pane-role role-" + side}>{sideLabel(side)}</span>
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
            <select className="format-select" value="" aria-label={t("Text encoding")}
              title={t("Reopen using a different encoding")}
              disabled={busy || !docsList().every((item) => item.hasBackingFile)}
              onChange={(event) => void changeDecoder(doc.docId, event.target.value)}>
              <option value="" disabled>{encodingDisplayName(doc.encoding)}</option>
              {DECODERS.map((label) => <option key={label} value={label}>
                {label === "auto" ? t("Automatic encoding") : encodingDisplayName(label)}
              </option>)}
            </select>
            <select className="format-select ending-select" value={doc.mixedEol ? "mixed" : doc.eol}
              aria-label={t("Line endings")} title={t("Change line endings")}
              disabled={doc.readonly || busy} onChange={(event) => void changeEndings(doc.docId, event.target.value)}>
              <option value="mixed" disabled>{t("Mixed line endings")}</option>
              <option value="lf">LF</option><option value="crlf">CRLF</option><option value="cr">CR</option>
            </select>
            <span className="pane-line-count">{" · "}
            {tp("{count} line", "{count} lines", doc.lineCount)}
            </span>
            {doc.readonly ? ` · ${t("read-only")}` : ""}
            {doc.lossy ? ` · ${t("lossy")}` : ""}
            {performanceMode(doc) && <span className="perf-badge" title={t("Only highlighting is reduced; editing stays enabled")}>{t("Fast view")}</span>}
          </span>
        ) : null}
        {doc ? (
          <span className="pane-actions">
            <IconButton
              icon="save"
              label={t("Save this file")}
              title={t("Save this file")}
              disabled={doc.readonly || !doc.dirty}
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
              disabled={doc.protected}
              onClick={() => void revertDoc(doc.docId)}
            />
            <IconButton
              icon={doc.readonly ? "lock" : "unlock"}
              label={doc.readonly ? t("Make writable") : t("Lock")}
              title={doc.readonly ? t("Make writable") : t("Lock")}
              disabled={doc.protected}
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
    const alignGaps = gaps[side] ?? [];
    return (
      <section className={"pane" + (activeSide === side ? " pane-active" : "")} key={side} data-side={side}>
        {paneHeader(doc, side, fallback, paneLabels[side])}
        {doc ? (
          <Suspense fallback={<div className="pane-empty" role="status">{t("Opening editor…")}</div>}>
          <DiffPane
            doc={mergingDocId === doc.docId ? { ...doc, readonly: true } : doc}
            highlights={highlights}
            charMarks={doc ? (inlineMarks[doc.docId] ?? []) : []}
            overview={overview}
            alignGaps={alignGaps}
            side={side}
            resync={resync}
            viewOptions={viewOptions}
            theme={resolvedTheme}
            savedEditors={savedEditors.current}
            isRetained={(docId) => versions.current.has(docId)}
            onViewport={() => {
              if (viewportFrame.current) return;
              viewportFrame.current = requestAnimationFrame(() => {
                viewportFrame.current = 0;
                setViewportVersion((value) => value + 1);
              });
            }}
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
              if (view) viewDocIds.current[side] = doc.docId;
              else delete viewDocIds.current[side];
              setViewsVersion((version) => version + 1);
            }}
          />
          </Suspense>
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

  const nearbyChanges = pair ? adjacentChunks() : [];
  const changeMenuItems = CHANGE_ACTIONS.map((action) => {
    const chunk = nearbyChanges[action.offset + 1];
    const target = action.direction === null ? activeSide : action.direction === "leftToRight" ? "right" : "left";
    const view = chunk ? liveView(target) : null;
    const span = chunk && chunkSpan(chunk, target);
    return {
      id: action.id,
      label: t(action.label),
      disabled: !view || view.composing || view.state.readOnly || (action.direction === null && span?.[0] === span?.[1]),
    };
  });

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
                : recent.map((entry) => ({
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
          title={t(temporaryComparison ? mode === "folder" ? "Choose permanent folders to save this comparison" : "Save a separate copy of the protected files first" : "Save comparison…")}
          disabled={saving || temporaryComparison}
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
          <div className="tab-items" ref={tabItems}>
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
                            : tab.mode === "binary" ? "hash" : tab.mode === "image"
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
                            : mode === "binary" ? "hash" : mode === "image"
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
          </div>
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
                  onClick={() => { if (mode !== "pair") newComparison(); }}
                >
                  {t("Two panes")}
                </button>
                <button
                  className={mode === "triple" ? "active" : ""}
                  disabled={Boolean(pair && (pair.left.protected || pair.right.protected || pair.left.dirty || pair.right.dirty))}
                  onClick={() => { if (mode !== "triple" && pair && !pair.left.protected && !pair.right.protected) addThirdInput(); }}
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
            <button type="button" className="workspace-tool" aria-pressed={navOpen} onClick={() => setNavOpen(!navOpen)}>
              <Icon name="diff" size={15} /><span>{t("Differences")}</span>
            </button>
            <IconButton
              icon="chevron-left"
              size="sm"
              label={t("Previous change")}
              title={t("Previous change")}
              disabled={diffPending || changes.length === 0}
              onClick={() => goToChange(-1)}
            />
            <IconButton
              icon="chevron-right"
              size="sm"
              label={t("Next change")}
              title={t("Next change")}
              disabled={diffPending || changes.length === 0}
              onClick={() => goToChange(1)}
            />
            <span className="change-count">
              {diffPending ? t("Updating differences…") : `${activeChange >= 0 ? activeChange + 1 : 0} / ${changes.length}`}
            </span>
            <IconButton icon="columns" label={t("Sync scrolling")} active={syncScroll} aria-pressed={syncScroll} onClick={() => setSyncScroll(!syncScroll)} />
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
                  items={changeMenuItems}
                  disabled={changeMenuItems.every((item) => item.disabled)}
                  onSelect={(id) => {
                    const action = CHANGE_ACTIONS.find((entry) => entry.id === id);
                    if (!action) return;
                    const chunk = nearbyChanges[action.offset + 1];
                    if (!chunk || adjacentChunks()[action.offset + 1] !== chunk) return;
                    if (action.direction) applyCopy(chunk, action.direction);
                    else applyDelete(chunk);
                  }}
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
                <span className="find-count" role="status">
                  {findStatus || (findMatches.length === 0
                    ? "0 / 0"
                    : `${findIndex + 1} / ${findMatches.length}`)}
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
                { id: "eol", label: t("Ignore line ending style"), checked: ignoreEol },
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
                else if (id === "eol") applyIgnoreEol(!ignoreEol);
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
                { id: "hex", label: t("Open as hex"), icon: "hash", disabled: !pair || !docsList().every((doc) => doc.hasBackingFile) },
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
                else if (id === "hex" && pair) void openBinary(pair.left.path, pair.right.path, sourceFolder, false, [pair.left.docId, pair.right.docId], [pair.left.encodingOverride ?? null, pair.right.encodingOverride ?? null]);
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

      {mode !== "pair" && mode !== "triple" && mode !== "binary" && (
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
                    {t("Compare only size and mtime")}
                  </label>
                  <label className="option-field">
                    <span>{t("Filters")}</span>
                    <input
                      className="folder-filter"
                      placeholder={t("e.g. build/, .git/, *.{log,tmp}")}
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
                      if (folder?.roots.length === 2 && !folder.temporary_roots) addThirdInput();
                      else void openFolders(3);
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

      {mode === "binary" && binary ? (
        <BinaryView key={binary.sessionId} comparison={binary} onText={() => void openPaths(
          binary.paths[0], binary.paths[1], false, true, sourceFolder, binary.encodings, true, { binarySessionId: binary.sessionId },
        )} />
      ) : mode === "image" ? (
        <main className="image-main">
          {images ? (
            <ImagePairView key={images.session_id} left={images.left} right={images.right} difference={images.difference} viewport={images.viewport} />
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
              key={folder.sessionId + ":" + folder.scanRevision}
              summary={folder}
              onOpenPaths={openFolderPaths}
              onNotice={setNotice}
              onUpdate={applyFolderSummary}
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
        <main className="workspace">
          {navOpen && (pair || triple) && <ChangesNavigator changes={changes} active={activeChange} pending={diffPending}
            onSelect={selectChange} onClose={() => setNavOpen(false)} />}
          <div
          className={`panes${pair || triple ? " with-change-gutters" : ""}${mode === "triple" ? " triple" : ""}${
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
              {renderGutter("local", "merged", ["leftToRight"])}
              {renderPane(
                "merged",
                mergedDoc,
                mergedPath,
                mergedHighlights,
                triple && mergedDoc
                  ? overviewMarks(triple.chunks, "merged", mergedDoc.lineCount)
                  : [],
              )}
              {renderGutter("merged", "remote", ["rightToLeft"])}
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
              {renderGutter("left", "right", ["leftToRight", "rightToLeft"])}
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
              mode={composeMode}
              dragSlot={composeDragSlot}
              dragging={dropActive}
              error={composeError ?? error}
              busy={busy || composeBusy || folderBusy || vcBusy}
              recent={recent.map((entry) => ({
                key: recentKey(entry), label: recentLabel(entry),
                icon: entry.kind === "folder" ? "folder" : entry.kind === "vc" ? "branch" : entry.kind === "image" ? "image" : entry.kind === "binary" ? "hash" : "diff",
                open: () => openRecent(recentKey(entry)),
              }))}
              onMode={chooseComposeMode}
              onPick={(index, mode) => void pickComposeSlot(index, mode)}
              onRemove={removeComposeSlot}
              onClear={clearCompose}
              onRepository={() => void openVc()}
              onOpen={() => void openComposed()}
            />
          )}
          </div>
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
                {doc.name}: v{doc.version} · {encodingDisplayName(doc.encoding)} ·{" "}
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
            {pair.left.name}: v{pair.left.version} · {encodingDisplayName(pair.left.encoding)} ·{" "}
            {pair.left.eol.toUpperCase()}
            {pair.left.dirty ? ` · ${t("modified")}` : ""}
            {cursors.left
              ? ` · L${cursors.left.line}:${cursors.left.column}`
              : ""}
          </span>
          <span className="status-sep">|</span>
          <span>
            {pair.right.name}: v{pair.right.version} · {encodingDisplayName(pair.right.encoding)} ·{" "}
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
      {dropActive && !homeVisible && (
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
        <Modal title={askPrompt.title} onClose={() => setAskPrompt(null)}>
            <p>{askPrompt.body}</p>
            <div className="close-actions">
              <button autoFocus onClick={() => setAskPrompt(null)}>{t("Cancel")}</button>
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
        </Modal>
      )}
      {saveProblem && retryCopy && (
        <Modal title={t("Save needs attention")} onClose={() => setSaveProblem(null)}>
          <p>{saveProblem.kind === "external-change"
            ? t("The file changed on disk. Your edits are still in this tab.")
            : saveProblem.kind === "destination-change"
              ? t("The copy destination changed. Your edits are still in this tab.")
            : saveProblem.kind === "temporary-destination"
              ? t("Choose a file outside the temporary archive directory.")
            : saveProblem.kind === "encoding-loss"
              ? t("{encoding} cannot represent all of the new text. The original is unchanged.", { encoding: encodingDisplayName(saveProblem.detail) })
              : saveProblem.kind === "lossy-source"
                ? t("The source could not be decoded without loss. Save a UTF-8 copy to keep the source intact.")
                : t("The editor text is available. Save a copy to recover your edits.")}</p>
          <p className="operation-path">{saveProblem.kind === "destination-change" || saveProblem.kind === "temporary-destination" ? saveProblem.detail : saveProblem.doc.path}</p>
          <div className="close-actions">
            <button autoFocus onClick={() => setSaveProblem(null)}>{t("Cancel")}</button>
            {saveProblem.kind === "external-change" && <button onClick={() => {
              const id = saveProblem.doc.docId;
              setSaveProblem(null);
              void revertDoc(id);
            }}>{t("Reload from disk")}</button>}
            <button className="btn-primary" onClick={() => {
              const { doc } = saveProblem;
              setSaveProblem(null);
              void saveDocAs(doc.docId, retryCopy.utf8);
            }}>{t(retryCopy.label)}</button>
          </div>
        </Modal>
      )}
      {closePromptDocs.length > 0 && (
        <Modal title={t("Unsaved changes")} onClose={() => setClosePromptDocs([])}>
            <p>
              {t("Discard unsaved changes in {names}?", {
                names: closePromptDocs.map((doc) => doc.name).join(", "),
              })}
            </p>
            <div className="close-actions">
              <button autoFocus onClick={() => setClosePromptDocs([])}>{t("Cancel")}</button>
              <button className="danger" onClick={discardAndClose}>
                {t("Discard and close")}
              </button>
            </div>
        </Modal>
      )}
    </div>
  );
}

