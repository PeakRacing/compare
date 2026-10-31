import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import {
  paneExtensions,
  setDiffChunks,
  type Chunk,
  type DocView,
  type PairView,
} from "./diff";

type Side = "left" | "right";

interface PaneProps {
  doc: DocView | null;
  chunks: Chunk[];
  side: Side;
  onView(view: EditorView | null): void;
}

function DiffPane({ doc, chunks, side, onView }: PaneProps) {
  const hostRef = useRef<HTMLDivElement>(null);
  const viewRef = useRef<EditorView | null>(null);

  useEffect(() => {
    if (!hostRef.current) return;
    const view = new EditorView({
      state: EditorState.create({
        doc: doc?.text ?? "",
        extensions: paneExtensions(doc?.path ?? "", side),
      }),
      parent: hostRef.current,
    });
    viewRef.current = view;
    onView(view);
    return () => {
      onView(null);
      view.destroy();
      viewRef.current = null;
    };
    // The editor is created once per side; content changes go through setState
    // below so scroll position and extensions survive file switches.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [side]);

  useEffect(() => {
    const view = viewRef.current;
    if (!view || !doc) return;
    view.setState(
      EditorState.create({
        doc: doc.text,
        extensions: paneExtensions(doc.path, side),
      }),
    );
  }, [doc, side]);

  useEffect(() => {
    viewRef.current?.dispatch({ effects: setDiffChunks.of(chunks) });
  }, [chunks]);

  return <div className="pane-editor" ref={hostRef} />;
}

function basename(path: string): string {
  const parts = path.split(/[\\/]/);
  return parts[parts.length - 1] || path;
}

export default function App() {
  const [leftPath, setLeftPath] = useState<string | null>(null);
  const [rightPath, setRightPath] = useState<string | null>(null);
  const [pair, setPair] = useState<PairView | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [elapsed, setElapsed] = useState<number | null>(null);
  const leftView = useRef<EditorView | null>(null);
  const rightView = useRef<EditorView | null>(null);
  const syncing = useRef(false);

  async function pick(side: Side) {
    const selected = await open({ multiple: false, directory: false });
    if (typeof selected !== "string") return;
    if (side === "left") setLeftPath(selected);
    else setRightPath(selected);
  }

  async function compare() {
    if (!leftPath || !rightPath) return;
    setBusy(true);
    setError(null);
    try {
      const started = performance.now();
      const result = await invoke<PairView>("open_pair", {
        left: leftPath,
        right: rightPath,
      });
      setPair(result);
      setElapsed(performance.now() - started);
    } catch (err) {
      setError(String(err));
      setPair(null);
    } finally {
      setBusy(false);
    }
  }

  useEffect(() => {
    if (leftPath && rightPath) void compare();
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
            {leftPath ? basename(leftPath) : "no file"}
          </span>
        </div>
        <div className="file-picker">
          <button onClick={() => void pick("right")}>Open right…</button>
          <span className="path" title={rightPath ?? ""}>
            {rightPath ? basename(rightPath) : "no file"}
          </span>
        </div>
        <button
          className="primary"
          disabled={!leftPath || !rightPath || busy}
          onClick={() => void compare()}
        >
          {busy ? "Comparing…" : "Compare"}
        </button>
        {pair && (
          <div className="counts">
            <span className="added">+{pair.added}</span>
            <span className="removed">−{pair.removed}</span>
            <span className="timing">{elapsed?.toFixed(0) ?? "—"} ms</span>
          </div>
        )}
      </header>

      {error && <div className="error">{error}</div>}

      <main className={`panes${pair ? "" : " empty"}`}>
        <section className="pane">
          <div className="pane-head">
            <span className="pane-title" title={pair?.left.path ?? ""}>
              {pair ? basename(pair.left.path) : leftPath ? basename(leftPath) : "Left"}
            </span>
            {pair && (
              <span className="pane-meta">
                {pair.left.encoding} · {pair.left.eol.toUpperCase()} ·{" "}
                {pair.left.line_count} lines
                {pair.left.lossy ? " · lossy" : ""}
              </span>
            )}
          </div>
          <DiffPane
            doc={leftDoc}
            chunks={chunks}
            side="left"
            onView={(view) => {
              leftView.current = view;
            }}
          />
        </section>
        <section className="pane">
          <div className="pane-head">
            <span className="pane-title" title={pair?.right.path ?? ""}>
              {pair ? basename(pair.right.path) : rightPath ? basename(rightPath) : "Right"}
            </span>
            {pair && (
              <span className="pane-meta">
                {pair.right.encoding} · {pair.right.eol.toUpperCase()} ·{" "}
                {pair.right.line_count} lines
                {pair.right.lossy ? " · lossy" : ""}
              </span>
            )}
          </div>
          <DiffPane
            doc={rightDoc}
            chunks={chunks}
            side="right"
            onView={(view) => {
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
    </div>
  );
}
