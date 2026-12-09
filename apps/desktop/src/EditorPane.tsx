import { useEffect, useRef } from "react";
import { Compartment, EditorState } from "@codemirror/state";
import { EditorView, keymap } from "@codemirror/view";
import { openSearchPanel, search, searchKeymap } from "@codemirror/search";
import { defaultKeymap, history, historyKeymap, insertBlankLine } from "@codemirror/commands";
import {
  computeInlineMarks, editableCompartment, editorPhrases, highlightCompartment, highlightExtension,
  languageCompartment, loadLanguageFor, paneExtensions, phrasesCompartment, themeCompartment, themeExtension,
  setCharMarks, setAlignSpacers, setFindMarks, setHighlights, viewOptionExtensions, viewOptionsCompartment,
  type AlignSpacer, type CharMark, type ChangeKind, type DocView, type FindMark,
  type Highlight, type ResolvedTheme, type ViewOptions,
} from "./diff";
import { useI18n } from "./i18n";
import { performanceMode } from "./editorOptions";
import { blankBelowSelection } from "./editorNewline";
import { editorEdits, endingCopyTransaction, endingHistoryRequest, lineEndingHistory, resyncEditor, type EditorEdits, type EndingReceipt } from "./editorEndings";

export type PaneSide = "left" | "right" | "local" | "merged" | "remote";
declare global {
  interface Window {
    __CCMP_QA_INTERACTIONS__?: true;
  }
}
export type AlignGap = { line: number; lines: number; kind: ChangeKind };
export type OverviewMark = { from: number; to: number; kind: string };
export interface Resync { docId: number; token: number; text: string; endings?: EndingReceipt }

export const editorCommands = {
  scrollIntoView: EditorView.scrollIntoView,
  openSearchPanel,
  computeInlineMarks,
  endingCopyTransaction,
  endingHistoryRequest,
  resyncEditor,
  applyFindMarks(view: EditorView, marks: FindMark[]) {
    view.dispatch({ effects: setFindMarks.of(marks) });
  },
};

export interface SavedEditor { state: EditorState; top: number; left: number }
const interactionCompartment = new Compartment();
const editorKeymap = defaultKeymap.map(binding =>
  binding.run === insertBlankLine ? { ...binding, run: blankBelowSelection } : binding
);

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
  savedEditors: Map<number, SavedEditor>;
  isRetained(docId: number): boolean;
  onViewport(): void;
  onReady(view: EditorView | null): void;
  onEdits(docId: number, change: EditorEdits): void;
  onFocus(side: PaneSide): void;
  onCursor(side: PaneSide, line: number, column: number): void;
}

export function EditorPane({
  doc,
  highlights,
  charMarks,
  overview,
  alignGaps,
  side,
  resync,
  viewOptions,
  theme,
  savedEditors,
  isRetained,
  onViewport,
  onReady,
  onEdits,
  onFocus,
  onCursor,
}: PaneProps) {
  const { t, locale } = useI18n();
  const hostRef = useRef<HTMLDivElement>(null);
  const viewRef = useRef<EditorView | null>(null);
  const appliedResync = useRef(0);
  const onEditsRef = useRef(onEdits);
  const onReadyRef = useRef(onReady);
  const onFocusRef = useRef(onFocus);
  const onCursorRef = useRef(onCursor);
  const onViewportRef = useRef(onViewport);
  const viewOptionsRef = useRef(viewOptions);
  onEditsRef.current = onEdits;
  onReadyRef.current = onReady;
  onFocusRef.current = onFocus;
  onCursorRef.current = onCursor;
  onViewportRef.current = onViewport;
  viewOptionsRef.current = viewOptions;

  useEffect(() => {
    if (!hostRef.current || !doc) return;
    const bindings = [
      EditorView.domEventHandlers({
        focus: () => { onFocusRef.current(side); return false; },
      }),
      EditorView.updateListener.of((update) => {
        if (update.selectionSet) {
          const head = update.state.selection.main.head;
          const line = update.state.doc.lineAt(head);
          onCursorRef.current(side, line.number, head - line.from + 1);
        }
        if (update.viewportChanged || update.geometryChanged) onViewportRef.current();
        for (const transaction of update.transactions) {
          const change = editorEdits(transaction);
          if (change) onEditsRef.current(doc.docId, change);
        }
      }),
    ];
    const retained = savedEditors.get(doc.docId);
    const state = retained
      ? retained.state.update({ effects: interactionCompartment.reconfigure(bindings) }).state
      : EditorState.create({
        doc: doc.text,
        extensions: [
          ...paneExtensions(doc.readonly, viewOptionsRef.current, locale, theme),
          history(), lineEndingHistory, search({ top: true }),
          keymap.of([...searchKeymap, ...editorKeymap, ...historyKeymap]),
          interactionCompartment.of(bindings),
        ],
      });
    const view = new EditorView({ state, parent: hostRef.current });
    viewRef.current = view;
    onReadyRef.current(view);
    const qa = window.__CCMP_QA_INTERACTIONS__ === true;
    if (qa) {
      window.dispatchEvent(new CustomEvent("ccmp:qa-editor", { detail: { side, view, version: doc.version } }));
    }
    let frame = 0;
    if (retained) {
      frame = requestAnimationFrame(() => {
        view.scrollDOM.scrollTop = retained.top;
        view.scrollDOM.scrollLeft = retained.left;
      });
    }
    return () => {
      cancelAnimationFrame(frame);
      if (isRetained(doc.docId)) {
        savedEditors.set(doc.docId, { state: view.state, top: view.scrollDOM.scrollTop, left: view.scrollDOM.scrollLeft });
      }
      onReadyRef.current(null);
      if (qa) window.dispatchEvent(new CustomEvent("ccmp:qa-editor", { detail: { side, view: null } }));
      view.destroy();
      viewRef.current = null;
    };
    // The editor state is retained by document, independent of the tab or pane.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [doc?.docId, side]);

  useEffect(() => {
    const view = viewRef.current;
    if (!view || !doc) return;
    if (performanceMode(doc)) {
      view.dispatch({ effects: languageCompartment.reconfigure([]) });
      return;
    }
    let cancelled = false;
    void loadLanguageFor(doc.path).then((support) => {
      if (cancelled || !support || viewRef.current !== view) return;
      view.dispatch({ effects: languageCompartment.reconfigure(support) });
    });
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [doc?.path, doc?.docId, performanceMode(doc)]);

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
        [EditorView.editable.of(!doc.readonly), EditorState.readOnly.of(doc.readonly)],
      ),
    });
  }, [doc?.readonly, doc?.docId]);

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
    if (!resync || !doc || resync.docId !== doc.docId || resync.token === appliedResync.current) return;
    const view = viewRef.current;
    if (!view) return;
    appliedResync.current = resync.token;
    view.dispatch(resyncEditor(view.state, resync.text, resync.endings));
  }, [resync, doc?.docId]);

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

