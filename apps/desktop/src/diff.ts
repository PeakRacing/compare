import {
  Compartment,
  EditorState,
  RangeSetBuilder,
  StateEffect,
  StateField,
  type Extension,
} from "@codemirror/state";
import {
  Decoration,
  EditorView,
  lineNumbers,
  type DecorationSet,
} from "@codemirror/view";
import { javascript } from "@codemirror/lang-javascript";

export type ChangeKind = "equal" | "insert" | "delete" | "replace" | "conflict";

export interface Chunk {
  kind: ChangeKind;
  base_start: number;
  base_end: number;
  target_start: number;
  target_end: number;
}

export interface DocMeta {
  docId: number;
  path: string;
  name: string;
  encoding: string;
  eol: string;
  bom: string;
  readonly: boolean;
  dirty: boolean;
  version: number;
  lineCount: number;
  mixedEol: boolean;
  lossy: boolean;
}

export interface DocView extends DocMeta {
  text: string;
}

export interface PairView {
  left: DocView;
  right: DocView;
  chunks: Chunk[];
  added: number;
  removed: number;
  elapsed_ms: number;
}

export interface DiffResult {
  chunks: Chunk[];
  added: number;
  removed: number;
  elapsed_ms: number;
}

export interface Edit {
  from: number;
  to: number;
  insert: string;
}

export interface EditResult {
  version: number;
  dirty: boolean;
  lineCount: number;
  applied: boolean;
}

export const setDiffChunks = StateEffect.define<Chunk[]>();

export const editableCompartment = new Compartment();

type Side = "left" | "right";

function lineClass(chunk: Chunk, side: Side): string | null {
  if (chunk.kind === "equal") return null;
  if (side === "left" && chunk.kind === "insert") return null;
  if (side === "right" && chunk.kind === "delete") return null;
  switch (chunk.kind) {
    case "insert":
      return "ccmp-line-ins";
    case "delete":
      return "ccmp-line-del";
    case "replace":
      return "ccmp-line-mod";
    case "conflict":
      return "ccmp-line-conflict";
    default:
      return null;
  }
}

function buildDecorations(
  chunks: Chunk[],
  doc: EditorState["doc"],
  side: Side,
): DecorationSet {
  const builder = new RangeSetBuilder<Decoration>();
  for (const chunk of chunks) {
    const cls = lineClass(chunk, side);
    if (!cls) continue;
    const start = side === "left" ? chunk.base_start : chunk.target_start;
    const end = side === "left" ? chunk.base_end : chunk.target_end;
    for (let line = start; line < end && line < doc.lines; line += 1) {
      const from = doc.line(line + 1).from;
      builder.add(from, from, Decoration.line({ class: cls }));
    }
  }
  return builder.finish();
}

function makeDiffField(side: Side): StateField<DecorationSet> {
  return StateField.define<DecorationSet>({
    create: () => Decoration.none,
    update(value, tr) {
      let next = value.map(tr.changes);
      for (const effect of tr.effects) {
        if (effect.is(setDiffChunks)) {
          next = buildDecorations(effect.value, tr.state.doc, side);
        }
      }
      return next;
    },
    provide: (field) => EditorView.decorations.from(field),
  });
}

const sharedTheme = EditorView.theme(
  {
    "&": {
      color: "#d8dee9",
      backgroundColor: "#11151c",
      height: "100%",
    },
    ".cm-scroller": {
      fontFamily:
        'ui-monospace, "Cascadia Code", "JetBrains Mono", Consolas, monospace',
      fontSize: "13px",
      lineHeight: "1.55",
      overflow: "auto",
    },
    ".cm-content": {
      padding: "8px 0 40vh 0",
    },
    ".cm-gutters": {
      backgroundColor: "#0d1117",
      color: "#52606d",
      border: "none",
    },
    ".cm-lineNumbers .cm-gutterElement": {
      padding: "0 10px 0 8px",
    },
    ".cm-activeLine": {
      backgroundColor: "rgba(255, 255, 255, 0.03)",
    },
    ".ccmp-line-ins": {
      backgroundColor: "rgba(46, 160, 67, 0.20)",
      boxShadow: "inset 2px 0 0 #2ea043",
    },
    ".ccmp-line-del": {
      backgroundColor: "rgba(248, 81, 73, 0.20)",
      boxShadow: "inset 2px 0 0 #f85149",
    },
    ".ccmp-line-mod": {
      backgroundColor: "rgba(210, 153, 34, 0.18)",
      boxShadow: "inset 2px 0 0 #d29922",
    },
    ".ccmp-line-conflict": {
      backgroundColor: "rgba(219, 109, 40, 0.22)",
      boxShadow: "inset 2px 0 0 #db6d28",
    },
  },
  { dark: true },
);

function languageFor(path: string): Extension[] {
  const ext = path.toLowerCase().split(".").pop() ?? "";
  if (["js", "jsx", "mjs", "cjs", "ts", "tsx", "json"].includes(ext)) {
    return [
      javascript({
        jsx: ext === "jsx" || ext === "tsx",
        typescript: ext === "ts" || ext === "tsx",
      }),
    ];
  }
  return [];
}

export function paneExtensions(
  path: string,
  side: Side,
  readonly: boolean,
): Extension[] {
  return [
    lineNumbers(),
    editableCompartment.of(EditorView.editable.of(!readonly)),
    EditorView.lineWrapping,
    sharedTheme,
    languageFor(path),
    makeDiffField(side),
  ];
}
