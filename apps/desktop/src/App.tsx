import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
import { EditorState } from "@codemirror/state";
import { EditorView, keymap } from "@codemirror/view";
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

interface Resync {
  docId: number;
  token: number;
  text: string;
}

interface PaneProps {
  doc: DocView | null;
  chunks: Chunk[];
  side: Side;
  resync: Resync | null;
  onReady(view: EditorView | null): void;
  onEdits(docId: number, edits: Edit[]): void;
}

function DiffPane({ doc, chunks, side, resync, onReady, onEdits }: PaneProps) {
  const hostRef = useRef<HTMLDivElement>(null);
  const viewRef = useRef<EditorView | null>(null);
  const suppressEdits = useRef(false);
  const onEditsRef = useRef(onEdits);
  const onReadyRef = useRef(onReady);
  onEditsRef.current = onEdits;
  onReadyRef.current = onReady;

  useEffect(() => {
    if (!hostRef.current || !doc) return;
    const view = new EditorView({
      state: EditorState.create({
        doc: doc.text,
        extensions: [
          ...paneExtensions(doc.path, side, doc.readonly),
          history(),
          keymap.of([...defaultKeymap, ...historyKeymap]),
          EditorView.updateListener.of((update) => {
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
    const onKey = (event: KeyboardEvent) => {
      const mod = event.ctrlKey || event.metaKey;
      if (mod && event.key.toLowerCase() === "s") {
        event.preventDefault();
        saveAllRef.current();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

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
          </span>
          <span className="status-sep">|</span>
          <span>
            {pair.right.name}: v{pair.right.version} · {pair.right.encoding} ·{" "}
            {pair.right.eol.toUpperCase()}
            {pair.right.dirty ? " · modified" : ""}
          </span>
          <span className="status-right">
            {pair.chunks.length} chunks · diff {pair.elapsed_ms} ms
          </span>
        </footer>
      )}
    </div>
  );
}
