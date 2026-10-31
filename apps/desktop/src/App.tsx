import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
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
  editableCompartment,
  paneExtensions,
  setDiffChunks,
  type Chunk,
  type DiffResult,
  type DocMeta,
  type DocView,
  type Edit,
  type EditResult,
  type PairView,
} from "./diff";

type Side = "left" | "right";

function lineStartPos(doc: Text, line: number): number {
  return line >= doc.lines ? doc.length : doc.line(line + 1).from;
}

function lineRangeText(doc: Text, start: number, end: number): string {
  return doc.sliceString(lineStartPos(doc, start), lineStartPos(doc, end));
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
  chunks: Chunk[];
  side: Side;
  resync: Resync | null;
  onReady(view: EditorView | null): void;
  onEdits(docId: number, edits: Edit[]): void;
  onFocus(side: Side): void;
  onCursor(side: Side, line: number, column: number): void;
}

function DiffPane({
  doc,
  chunks,
  side,
  resync,
  onReady,
  onEdits,
  onFocus,
  onCursor,
}: PaneProps) {
  const hostRef = useRef<HTMLDivElement>(null);
  const viewRef = useRef<EditorView | null>(null);
  const suppressEdits = useRef(false);
  const onEditsRef = useRef(onEdits);
  const onReadyRef = useRef(onReady);
  const onFocusRef = useRef(onFocus);
  const onCursorRef = useRef(onCursor);
  onEditsRef.current = onEdits;
  onReadyRef.current = onReady;
  onFocusRef.current = onFocus;
  onCursorRef.current = onCursor;

  useEffect(() => {
    if (!hostRef.current || !doc) return;
    const view = new EditorView({
      state: EditorState.create({
        doc: doc.text,
        extensions: [
          ...paneExtensions(doc.path, side, doc.readonly),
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
    view.dispatch({
      effects: editableCompartment.reconfigure(
        EditorView.editable.of(!doc.readonly),
      ),
    });
  }, [doc?.readonly]);

  useEffect(() => {
    viewRef.current?.dispatch({ effects: setDiffChunks.of(chunks) });
  }, [chunks]);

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

  return <div className="pane-editor" ref={hostRef} />;
}

export default function App() {
  const [leftPath, setLeftPath] = useState<string | null>(null);
  const [rightPath, setRightPath] = useState<string | null>(null);
  const [pair, setPair] = useState<PairView | null>(null);
  const [busy, setBusy] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [elapsed, setElapsed] = useState<number | null>(null);
  const [resync, setResync] = useState<Resync | null>(null);
  const [activeChange, setActiveChange] = useState(-1);
  const [activeSide, setActiveSide] = useState<Side>("left");
  const [cursors, setCursors] = useState<Partial<Record<Side, Cursor>>>({});
  const [gotoValue, setGotoValue] = useState<string | null>(null);
  const leftView = useRef<EditorView | null>(null);
  const rightView = useRef<EditorView | null>(null);
  const syncing = useRef(false);
  const pairRef = useRef<PairView | null>(null);
  const versions = useRef(new Map<number, number>());
  const queues = useRef(new Map<number, Promise<void>>());
  const diffTimer = useRef<number | null>(null);
  const diffSeq = useRef(0);
  const resyncToken = useRef(0);
  const saveAllRef = useRef<() => void>(() => {});
  const changeActions = useRef({ next: () => {}, previous: () => {} });

  const changes = pair ? pair.chunks.filter((chunk) => chunk.kind !== "equal") : [];

  useEffect(() => {
    pairRef.current = pair;
  }, [pair]);

  function updateDoc(docId: number, patch: Partial<DocView>) {
    setPair((prev) => {
      if (!prev) return prev;
      return {
        ...prev,
        left: prev.left.docId === docId ? { ...prev.left, ...patch } : prev.left,
        right:
          prev.right.docId === docId ? { ...prev.right, ...patch } : prev.right,
      };
    });
  }

  function findDoc(docId: number): DocView | null {
    const current = pairRef.current;
    if (!current) return null;
    if (current.left.docId === docId) return current.left;
    if (current.right.docId === docId) return current.right;
    return null;
  }

  async function pick(side: Side) {
    const selected = await open({ multiple: false, directory: false });
    if (typeof selected !== "string") return;
    if (side === "left") setLeftPath(selected);
    else setRightPath(selected);
  }

  async function openPaths(left: string, right: string) {
    setBusy(true);
    setError(null);
    const previous = pairRef.current;
    if (previous) {
      for (const doc of [previous.left, previous.right]) {
        void invoke("close_doc", { docId: doc.docId }).catch(() => {});
      }
    }
    try {
      const started = performance.now();
      const result = await invoke<PairView>("open_pair", { left, right });
      versions.current = new Map([
        [result.left.docId, result.left.version],
        [result.right.docId, result.right.version],
      ]);
      queues.current.clear();
      setResync(null);
      setPair(result);
      setElapsed(performance.now() - started);
    } catch (err) {
      setError(String(err));
      setPair(null);
    } finally {
      setBusy(false);
    }
  }

  function scheduleDiff() {
    if (diffTimer.current !== null) window.clearTimeout(diffTimer.current);
    diffTimer.current = window.setTimeout(() => {
      const current = pairRef.current;
      if (!current) return;
      const seq = ++diffSeq.current;
      void invoke<DiffResult>("diff_docs", {
        leftId: current.left.docId,
        rightId: current.right.docId,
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
        .catch((err) => setError(String(err)));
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
      .catch((err) => setError(String(err)));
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
    } catch (err) {
      setError(String(err));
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
      setError(String(err));
    } finally {
      setSaving(false);
    }
  }

  async function saveAll() {
    const current = pairRef.current;
    if (!current) return;
    for (const doc of [current.left, current.right]) {
      if (doc.dirty) await saveDoc(doc.docId);
    }
  }
  saveAllRef.current = () => void saveAll();

  async function revertDoc(docId: number) {
    const doc = findDoc(docId);
    if (!doc) return;
    if (doc.dirty && !window.confirm(`Discard changes in ${doc.name}?`)) return;
    await waitForDoc(docId);
    try {
      const view = await invoke<DocView>("revert_doc", { docId });
      versions.current.set(docId, view.version);
      updateDoc(docId, view);
      setResync({ docId, token: ++resyncToken.current, text: view.text });
      scheduleDiff();
    } catch (err) {
      setError(String(err));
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
      setError(String(err));
    }
  }

  async function compare() {
    if (!leftPath || !rightPath) return;
    await openPaths(leftPath, rightPath);
  }

  function scrollToChange(chunk: Chunk) {
    const left = leftView.current;
    const right = rightView.current;
    if (left) {
      left.dispatch({
        effects: EditorView.scrollIntoView(
          lineStartPos(left.state.doc, chunk.base_start),
          { y: "center" },
        ),
      });
    }
    if (right) {
      right.dispatch({
        effects: EditorView.scrollIntoView(
          lineStartPos(right.state.doc, chunk.target_start),
          { y: "center" },
        ),
      });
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

  function changeForAction(): { chunk: Chunk; index: number } | null {
    if (!changes.length) return null;
    const index = activeChange >= 0 ? activeChange : 0;
    return { chunk: changes[index], index };
  }

  function copyChunk(direction: "leftToRight" | "rightToLeft") {
    const selected = changeForAction();
    if (!selected) return;
    const { chunk } = selected;
    const source =
      direction === "leftToRight" ? leftView.current : rightView.current;
    const target =
      direction === "leftToRight" ? rightView.current : leftView.current;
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

  function deleteChange() {
    const selected = changeForAction();
    if (!selected) return;
    const { chunk } = selected;
    const view = activeSide === "left" ? leftView.current : rightView.current;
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

  function activeEditor(): EditorView | null {
    return activeSide === "left" ? leftView.current : rightView.current;
  }

  function findInActive() {
    const view = activeEditor();
    if (!view) return;
    view.focus();
    openSearchPanel(view);
  }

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

  useEffect(() => {
    if (leftPath && rightPath) void openPaths(leftPath, rightPath);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [leftPath, rightPath]);

  // Files given on the command line open immediately (used by `tauri dev` and
  // later by the public CLI/desktop integration).
  useEffect(() => {
    void (async () => {
      try {
        const paths = await invoke<string[]>("initial_paths");
        const files = paths.filter((path) => !path.startsWith("-"));
        if (files.length >= 2) {
          setLeftPath(files[0]);
          setRightPath(files[1]);
        }
      } catch {
        // Not running inside the Tauri shell (e.g. a plain browser preview).
      }
    })();
  }, []);

  useEffect(() => {
    setActiveChange(-1);
    setCursors({});
  }, [pair?.left.docId, pair?.right.docId]);

  useEffect(() => {
    setActiveChange((prev) =>
      prev >= changes.length ? (changes.length ? 0 : -1) : prev,
    );
  }, [changes.length]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.defaultPrevented) return;
      const mod = event.ctrlKey || event.metaKey;
      if (mod && event.key.toLowerCase() === "s") {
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
      } else if (mod && event.key.toLowerCase() === "f") {
        event.preventDefault();
        findInActive();
      } else if (mod && event.key.toLowerCase() === "i") {
        event.preventDefault();
        goToLine();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [activeSide]);

  useEffect(() => {
    const a = leftView.current;
    const b = rightView.current;
    if (!a || !b) return;
    const sync = (from: EditorView, to: EditorView) => {
      if (syncing.current) return;
      const fromMax = from.scrollDOM.scrollHeight - from.scrollDOM.clientHeight;
      const toMax = to.scrollDOM.scrollHeight - to.scrollDOM.clientHeight;
      if (fromMax <= 0 || toMax <= 0) return;
      syncing.current = true;
      to.scrollDOM.scrollTop = (from.scrollDOM.scrollTop / fromMax) * toMax;
      requestAnimationFrame(() => {
        syncing.current = false;
      });
    };
    const onA = () => sync(a, b);
    const onB = () => sync(b, a);
    a.scrollDOM.addEventListener("scroll", onA, { passive: true });
    b.scrollDOM.addEventListener("scroll", onB, { passive: true });
    return () => {
      a.scrollDOM.removeEventListener("scroll", onA);
      b.scrollDOM.removeEventListener("scroll", onB);
    };
  }, [pair]);

  const leftDoc = pair?.left ?? null;
  const rightDoc = pair?.right ?? null;
  const chunks = pair?.chunks ?? [];
  const dirty = Boolean(pair && (pair.left.dirty || pair.right.dirty));

  function paneHeader(doc: DocView | null, side: Side, fallback: string | null) {
    return (
      <div className="pane-head">
        <span className="pane-title" title={doc?.path ?? ""}>
          {doc ? doc.name : fallback ? fallback.split(/[\\/]/).pop() : side === "left" ? "Left" : "Right"}
          {doc?.dirty ? <span className="dirty-dot" title="Unsaved changes" /> : null}
        </span>
        {doc ? (
          <span className="pane-meta">
            {doc.encoding} · {doc.eol.toUpperCase()} · {doc.lineCount} lines
            {doc.readonly ? " · read-only" : ""}
            {doc.lossy ? " · lossy" : ""}
          </span>
        ) : null}
        {doc ? (
          <span className="pane-actions">
            <button title="Save this file" onClick={() => void saveDoc(doc.docId)}>
              Save
            </button>
            <button title="Save as…" onClick={() => void saveDocAs(doc.docId)}>
              Save as
            </button>
            <button
              title="Reload from disk"
              onClick={() => void revertDoc(doc.docId)}
            >
              Revert
            </button>
            <button
              title={doc.readonly ? "Make writable" : "Lock"}
              onClick={() => void toggleReadonly(doc.docId, !doc.readonly)}
            >
              {doc.readonly ? "Writable" : "Lock"}
            </button>
          </span>
        ) : null}
      </div>
    );
  }

  return (
    <div className="app">
      <header className="toolbar">
        <div className="brand">
          <span className="brand-mark">◧</span>
          <span>CodeComparison</span>
        </div>
        <div className="file-picker">
          <button onClick={() => void pick("left")}>Open left…</button>
          <span className="path" title={leftPath ?? ""}>
            {leftPath ? leftPath.split(/[\\/]/).pop() : "no file"}
          </span>
        </div>
        <div className="file-picker">
          <button onClick={() => void pick("right")}>Open right…</button>
          <span className="path" title={rightPath ?? ""}>
            {rightPath ? rightPath.split(/[\\/]/).pop() : "no file"}
          </span>
        </div>
        <button
          className="primary"
          disabled={!leftPath || !rightPath || busy}
          onClick={() => void compare()}
        >
          {busy ? "Comparing…" : "Compare"}
        </button>
        <button
          disabled={!dirty || saving}
          title="Save all modified panes (Ctrl+S)"
          onClick={() => void saveAll()}
        >
          {saving ? "Saving…" : "Save all"}
        </button>
        {pair && (
          <div className="counts">
            <span className="added">+{pair.added}</span>
            <span className="removed">−{pair.removed}</span>
            <span className="timing">{elapsed?.toFixed(0) ?? "—"} ms</span>
          </div>
        )}
      </header>

      <div className="diffbar">
        <button
          disabled={!changes.length}
          title="Previous change (Alt+Up / Ctrl+E)"
          onClick={() => goToChange(-1)}
        >
          ◀ Prev
        </button>
        <button
          disabled={!changes.length}
          title="Next change (Alt+Down / Ctrl+D)"
          onClick={() => goToChange(1)}
        >
          Next ▶
        </button>
        <span className="change-count">
          {changes.length
            ? activeChange >= 0
              ? `${activeChange + 1} / ${changes.length} changes`
              : `${changes.length} changes`
            : "no changes"}
        </span>
        <span className="diffbar-gap" />
        <button
          disabled={!changes.length}
          title="Copy this change to the right pane"
          onClick={() => copyChunk("leftToRight")}
        >
          Copy →
        </button>
        <button
          disabled={!changes.length}
          title="Copy this change to the left pane"
          onClick={() => copyChunk("rightToLeft")}
        >
          ← Copy
        </button>
        <button
          disabled={!changes.length}
          title={`Delete this change on the ${activeSide} pane`}
          onClick={deleteChange}
        >
          Delete change
        </button>
        <span className="diffbar-gap" />
        <button title="Find in active pane (Ctrl+F)" onClick={findInActive}>
          Find…
        </button>
        <button title="Go to line in active pane (Ctrl+I)" onClick={goToLine}>
          Line…
        </button>
        {gotoValue !== null && (
          <form
            className="goto-form"
            onSubmit={(event) => {
              event.preventDefault();
              jumpToLine();
            }}
          >
            <input
              autoFocus
              value={gotoValue}
              inputMode="numeric"
              placeholder="line"
              onChange={(event) => setGotoValue(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Escape") setGotoValue(null);
              }}
            />
          </form>
        )}
        <span className="active-side">active: {activeSide}</span>
      </div>

      {error && (
        <div className="error" onClick={() => setError(null)}>
          {error}
        </div>
      )}

      <main className={`panes${pair ? "" : " empty"}`}>
        <section className="pane">
          {paneHeader(leftDoc, "left", leftPath)}
          <DiffPane
            doc={leftDoc}
            chunks={chunks}
            side="left"
            resync={resync}
            onEdits={sendEdits}
            onFocus={setActiveSide}
            onCursor={(side, line, column) =>
              setCursors((prev) => ({ ...prev, [side]: { line, column } }))
            }
            onReady={(view) => {
              leftView.current = view;
            }}
          />
        </section>
        <section className="pane">
          {paneHeader(rightDoc, "right", rightPath)}
          <DiffPane
            doc={rightDoc}
            chunks={chunks}
            side="right"
            resync={resync}
            onEdits={sendEdits}
            onFocus={setActiveSide}
            onCursor={(side, line, column) =>
              setCursors((prev) => ({ ...prev, [side]: { line, column } }))
            }
            onReady={(view) => {
              rightView.current = view;
            }}
          />
        </section>
        {!pair && !busy && (
          <div className="welcome">
            <h1>Compare anything.</h1>
            <p>Pick a file on each side to start a live line-by-line comparison.</p>
            <p className="hint">
              Rust diff engine · Tauri shell · CodeMirror 6 rendering
            </p>
          </div>
        )}
      </main>

      {pair && (
        <footer className="statusbar">
          <span>
            {pair.left.name}: v{pair.left.version} · {pair.left.encoding} ·{" "}
            {pair.left.eol.toUpperCase()}
            {pair.left.dirty ? " · modified" : ""}
            {cursors.left
              ? ` · L${cursors.left.line}:${cursors.left.column}`
              : ""}
          </span>
          <span className="status-sep">|</span>
          <span>
            {pair.right.name}: v{pair.right.version} · {pair.right.encoding} ·{" "}
            {pair.right.eol.toUpperCase()}
            {pair.right.dirty ? " · modified" : ""}
            {cursors.right
              ? ` · L${cursors.right.line}:${cursors.right.column}`
              : ""}
          </span>
          <span className="status-right">
            {pair.chunks.length} chunks · diff {pair.elapsed_ms} ms
          </span>
        </footer>
      )}
    </div>
  );
}
