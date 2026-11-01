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
  highlightActiveLine,
  highlightWhitespace,
  lineNumbers,
  WidgetType,
  type DecorationSet,
} from "@codemirror/view";
import {
  HighlightStyle,
  LanguageDescription,
  syntaxHighlighting,
} from "@codemirror/language";
import { languages } from "@codemirror/language-data";
import { tags } from "@lezer/highlight";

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

export interface MergeChunk {
  kind: ChangeKind;
  merged_start: number;
  merged_end: number;
  local_start: number;
  local_end: number;
  remote_start: number;
  remote_end: number;
}

export interface TripleView {
  local: DocView;
  merged: DocView;
  remote: DocView;
  chunks: MergeChunk[];
  elapsed_ms: number;
}

export interface TripleDiff {
  chunks: MergeChunk[];
  elapsed_ms: number;
}

export type HighlightKind = ChangeKind | "sync";

export interface Highlight {
  kind: HighlightKind;
  start: number;
  end: number;
}

export interface SyncPoint {
  base: number;
  target: number;
}

/** Character-level mark inside a changed line. */
export interface CharMark {
  from: number;
  to: number;
  kind: "insert" | "delete" | "replace";
}

export const setCharMarks = StateEffect.define<CharMark[]>();

export interface FindMark {
  from: number;
  to: number;
  current: boolean;
}

export const setFindMarks = StateEffect.define<FindMark[]>();

interface WordToken {
  start: number;
  end: number;
  text: string;
}

interface WordChange {
  base: Array<[number, number]>;
  target: Array<[number, number]>;
}

const wordTokenPattern = /[\p{L}\p{N}_]+|\s+|[^\s]/gu;

function tokenizeLine(line: string): WordToken[] {
  const tokens: WordToken[] = [];
  wordTokenPattern.lastIndex = 0;
  let match: RegExpExecArray | null = wordTokenPattern.exec(line);
  while (match) {
    tokens.push({
      start: match.index,
      end: match.index + match[0].length,
      text: match[0],
    });
    match = wordTokenPattern.exec(line);
  }
  return tokens;
}

function markedRanges(
  tokens: WordToken[],
  from: number,
  to: number,
  marked: Uint8Array,
): Array<[number, number]> {
  const ranges: Array<[number, number]> = [];
  for (let index = 0; index < to - from; index += 1) {
    if (!marked[index]) continue;
    const token = tokens[from + index];
    if (!/\S/.test(token.text)) continue;
    const last = ranges[ranges.length - 1];
    if (last && token.start <= last[1]) {
      last[1] = Math.max(last[1], token.end);
    } else {
      ranges.push([token.start, token.end]);
    }
  }
  return ranges;
}

/** Word-level difference between two changed lines, in UTF-16 offsets. */
export function wordRanges(base: string, target: string): WordChange {
  if (!base || !target || base.length + target.length > 8000) {
    return { base: [], target: [] };
  }
  const baseTokens = tokenizeLine(base);
  const targetTokens = tokenizeLine(target);
  let start = 0;
  while (
    start < baseTokens.length &&
    start < targetTokens.length &&
    baseTokens[start].text === targetTokens[start].text
  ) {
    start += 1;
  }
  let baseEnd = baseTokens.length;
  let targetEnd = targetTokens.length;
  while (
    baseEnd > start &&
    targetEnd > start &&
    baseTokens[baseEnd - 1].text === targetTokens[targetEnd - 1].text
  ) {
    baseEnd -= 1;
    targetEnd -= 1;
  }
  const baseCount = baseEnd - start;
  const targetCount = targetEnd - start;
  const baseMarked = new Uint8Array(baseCount);
  const targetMarked = new Uint8Array(targetCount);
  if (baseCount > 0 && targetCount > 0) {
    if (baseCount * targetCount <= 250_000) {
      const width = targetCount + 1;
      const table = new Uint16Array((baseCount + 1) * width);
      for (let i = baseCount - 1; i >= 0; i -= 1) {
        for (let j = targetCount - 1; j >= 0; j -= 1) {
          table[i * width + j] =
            baseTokens[start + i].text === targetTokens[start + j].text
              ? table[(i + 1) * width + j + 1] + 1
              : Math.max(table[(i + 1) * width + j], table[i * width + j + 1]);
        }
      }
      let i = 0;
      let j = 0;
      while (i < baseCount && j < targetCount) {
        if (baseTokens[start + i].text === targetTokens[start + j].text) {
          i += 1;
          j += 1;
        } else if (table[(i + 1) * width + j] >= table[i * width + j + 1]) {
          baseMarked[i] = 1;
          i += 1;
        } else {
          targetMarked[j] = 1;
          j += 1;
        }
      }
      while (i < baseCount) {
        baseMarked[i] = 1;
        i += 1;
      }
      while (j < targetCount) {
        targetMarked[j] = 1;
        j += 1;
      }
    } else {
      baseMarked.fill(1);
      targetMarked.fill(1);
    }
  } else if (baseCount > 0) {
    baseMarked.fill(1);
  } else {
    targetMarked.fill(1);
  }
  return {
    base: markedRanges(baseTokens, start, baseEnd, baseMarked),
    target: markedRanges(targetTokens, start, targetEnd, targetMarked),
  };
}

function lineStarts(lines: string[]): number[] {
  const starts = new Array<number>(lines.length);
  let offset = 0;
  for (let index = 0; index < lines.length; index += 1) {
    starts[index] = offset;
    offset += lines[index].length + 1;
  }
  return starts;
}

/** Character-level marks for aligned lines of replace chunks in pair mode. */
export function computeInlineMarks(
  pair: PairView,
): Record<number, CharMark[]> {
  const marks: Record<number, CharMark[]> = {
    [pair.left.docId]: [],
    [pair.right.docId]: [],
  };
  if (pair.left.text.length + pair.right.text.length > 12_000_000) return marks;
  const leftLines = pair.left.text.split("\n");
  const rightLines = pair.right.text.split("\n");
  const leftStarts = lineStarts(leftLines);
  const rightStarts = lineStarts(rightLines);
  let budget = 40_000;
  for (const chunk of pair.chunks) {
    if (chunk.kind !== "replace" || budget <= 0) continue;
    const count = Math.min(
      chunk.base_end - chunk.base_start,
      chunk.target_end - chunk.target_start,
    );
    for (let index = 0; index < count && budget > 0; index += 1) {
      const leftLine = chunk.base_start + index;
      const rightLine = chunk.target_start + index;
      if (leftLine >= leftLines.length || rightLine >= rightLines.length) break;
      const change = wordRanges(leftLines[leftLine], rightLines[rightLine]);
      for (const [from, to] of change.base) {
        marks[pair.left.docId].push({
          from: leftStarts[leftLine] + from,
          to: leftStarts[leftLine] + to,
          kind: "delete",
        });
      }
      for (const [from, to] of change.target) {
        marks[pair.right.docId].push({
          from: rightStarts[rightLine] + from,
          to: rightStarts[rightLine] + to,
          kind: "insert",
        });
      }
      budget -= change.base.length + change.target.length;
    }
  }
  const limit = 20_000;
  for (const key of Object.keys(marks)) {
    const docId = Number(key);
    if (marks[docId].length > limit) marks[docId] = marks[docId].slice(0, limit);
  }
  return marks;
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

export const setHighlights = StateEffect.define<Highlight[]>();

export const editableCompartment = new Compartment();

export interface ViewOptions {
  wrap: boolean;
  lineNumbers: boolean;
  activeLine: boolean;
  whitespace: boolean;
  fontSize: number;
  tabSize: number;
  theme: ThemeMode;
}

export const defaultViewOptions: ViewOptions = {
  wrap: false,
  lineNumbers: true,
  activeLine: false,
  whitespace: false,
  fontSize: 13,
  tabSize: 4,
  theme: "system",
};

export const viewOptionsCompartment = new Compartment();

export function viewOptionExtensions(options: ViewOptions): Extension[] {
  const extensions: Extension[] = [
    EditorView.theme({
      ".cm-scroller": { fontSize: `${options.fontSize}px` },
    }),
    EditorState.tabSize.of(options.tabSize),
  ];
  if (options.wrap) extensions.push(EditorView.lineWrapping);
  if (options.lineNumbers) extensions.push(lineNumbers());
  if (options.activeLine) extensions.push(highlightActiveLine());
  if (options.whitespace) extensions.push(highlightWhitespace());
  return extensions;
}

function lineClass(kind: HighlightKind): string | null {
  switch (kind) {
    case "insert":
      return "ccmp-line-ins";
    case "delete":
      return "ccmp-line-del";
    case "replace":
      return "ccmp-line-mod";
    case "conflict":
      return "ccmp-line-conflict";
    case "sync":
      return "ccmp-line-sync";
    default:
      return null;
  }
}

function buildDecorations(
  highlights: Highlight[],
  doc: EditorState["doc"],
): DecorationSet {
  const builder = new RangeSetBuilder<Decoration>();
  const classes = new Map<number, Set<string>>();
  for (const highlight of highlights) {
    const cls = lineClass(highlight.kind);
    if (!cls) continue;
    for (let line = highlight.start; line < highlight.end && line < doc.lines; line += 1) {
      const from = doc.line(line + 1).from;
      const set = classes.get(from);
      if (set) {
        set.add(cls);
      } else {
        classes.set(from, new Set([cls]));
      }
    }
  }
  const ordered = [...classes.entries()].sort((left, right) => left[0] - right[0]);
  for (const [from, set] of ordered) {
    builder.add(from, from, Decoration.line({ class: [...set].join(" ") }));
  }
  return builder.finish();
}

function makeHighlightField(): StateField<DecorationSet> {
  return StateField.define<DecorationSet>({
    create: () => Decoration.none,
    update(value, tr) {
      let next = value.map(tr.changes);
      for (const effect of tr.effects) {
        if (effect.is(setHighlights)) {
          next = buildDecorations(effect.value, tr.state.doc);
        }
      }
      return next;
    },
    provide: (field) => EditorView.decorations.from(field),
  });
}

function charClass(kind: CharMark["kind"]): string {
  switch (kind) {
    case "insert":
      return "ccmp-word-ins";
    case "delete":
      return "ccmp-word-del";
    default:
      return "ccmp-word-mod";
  }
}

function buildCharDecorations(marks: CharMark[], doc: EditorState["doc"]): DecorationSet {
  const builder = new RangeSetBuilder<Decoration>();
  const sorted = marks
    .filter((mark) => mark.to > mark.from)
    .slice()
    .sort((left, right) => left.from - right.from || left.to - right.to);
  let previousTo = 0;
  for (const mark of sorted) {
    const from = Math.max(0, Math.min(mark.from, doc.length));
    const to = Math.max(from, Math.min(mark.to, doc.length));
    if (to <= from || from < previousTo) continue;
    builder.add(from, to, Decoration.mark({ class: charClass(mark.kind) }));
    previousTo = to;
  }
  return builder.finish();
}

function makeCharField(): StateField<DecorationSet> {
  return StateField.define<DecorationSet>({
    create: () => Decoration.none,
    update(value, tr) {
      let next = value.map(tr.changes);
      for (const effect of tr.effects) {
        if (effect.is(setCharMarks)) {
          next = buildCharDecorations(effect.value, tr.state.doc);
        }
      }
      return next;
    },
    provide: (field) => EditorView.decorations.from(field),
  });
}

/** A vertical gap inserted so both panes line up chunk for chunk. */
export interface AlignSpacer {
  /** 0-based line the spacer sits above; equal to the document line count means "at the end". */
  line: number;
  /** Gap height in CSS pixels. */
  height: number;
  /** Change kind used for the filler tint. */
  kind: ChangeKind;
}

export const setAlignSpacers = StateEffect.define<AlignSpacer[]>();

class SpacerWidget extends WidgetType {
  constructor(
    readonly height: number,
    readonly kind: ChangeKind,
  ) {
    super();
  }

  eq(other: SpacerWidget): boolean {
    return other.height === this.height && other.kind === this.kind;
  }

  get estimatedHeight(): number {
    return this.height;
  }

  toDOM(): HTMLElement {
    const element = document.createElement("div");
    element.className = `ccmp-align-spacer ccmp-align-${this.kind}`;
    element.style.height = `${this.height}px`;
    element.setAttribute("aria-hidden", "true");
    return element;
  }

  ignoreEvent(): boolean {
    return true;
  }
}

function buildAlignDecorations(spacers: AlignSpacer[], doc: EditorState["doc"]): DecorationSet {
  const builder = new RangeSetBuilder<Decoration>();
  const heights = new Map<number, { height: number; kind: ChangeKind }>();
  for (const spacer of spacers) {
    if (spacer.height <= 0) continue;
    const line = Math.max(0, Math.min(spacer.line, doc.lines));
    const position = line >= doc.lines ? doc.length : doc.line(line + 1).from;
    const existing = heights.get(position);
    if (existing) {
      existing.height += spacer.height;
    } else {
      heights.set(position, { height: spacer.height, kind: spacer.kind });
    }
  }
  const ordered = [...heights.entries()].sort((left, right) => left[0] - right[0]);
  for (const [position, { height, kind }] of ordered) {
    builder.add(
      position,
      position,
      Decoration.widget({
        widget: new SpacerWidget(height, kind),
        block: true,
        side: -1,
      }),
    );
  }
  return builder.finish();
}

function makeAlignField(): StateField<DecorationSet> {
  return StateField.define<DecorationSet>({
    create: () => Decoration.none,
    update(value, tr) {
      let next = value.map(tr.changes);
      for (const effect of tr.effects) {
        if (effect.is(setAlignSpacers)) {
          next = buildAlignDecorations(effect.value, tr.state.doc);
        }
      }
      return next;
    },
    provide: (field) => EditorView.decorations.from(field),
  });
}

function buildFindDecorations(marks: FindMark[], doc: EditorState["doc"]): DecorationSet {
  const builder = new RangeSetBuilder<Decoration>();
  const sorted = marks
    .filter((mark) => mark.to > mark.from)
    .slice()
    .sort((left, right) => left.from - right.from || left.to - right.to);
  let previousTo = 0;
  for (const mark of sorted) {
    const from = Math.max(0, Math.min(mark.from, doc.length));
    const to = Math.max(from, Math.min(mark.to, doc.length));
    if (to <= from || from < previousTo) continue;
    builder.add(
      from,
      to,
      Decoration.mark({ class: mark.current ? "ccmp-find-current" : "ccmp-find" }),
    );
    previousTo = to;
  }
  return builder.finish();
}

function makeFindField(): StateField<DecorationSet> {
  return StateField.define<DecorationSet>({
    create: () => Decoration.none,
    update(value, tr) {
      let next = value.map(tr.changes);
      for (const effect of tr.effects) {
        if (effect.is(setFindMarks)) {
          next = buildFindDecorations(effect.value, tr.state.doc);
        }
      }
      return next;
    },
    provide: (field) => EditorView.decorations.from(field),
  });
}

export type ThemeMode = "system" | "light" | "dark";
export type ResolvedTheme = "light" | "dark";

function editorTheme(dark: boolean): Extension {
  const c = dark
    ? {
        text: "#d8dee9",
        background: "#11151c",
        gutterBg: "#0d1117",
        gutterText: "#52606d",
        activeLine: "rgba(255, 255, 255, 0.03)",
        panel: "#0f141b",
        border: "#21262d",
        inputBg: "#161b22",
        inputBorder: "#30363d",
        inputHover: "#21262d",
        label: "#8b949e",
        selection: "#264f78",
      }
    : {
        text: "#1f2328",
        background: "#ffffff",
        gutterBg: "#f6f8fa",
        gutterText: "#6e7781",
        activeLine: "rgba(0, 0, 0, 0.035)",
        panel: "#f6f8fa",
        border: "#d0d7de",
        inputBg: "#ffffff",
        inputBorder: "#d0d7de",
        inputHover: "#eaeef2",
        label: "#57606a",
        selection: "#b6d7ff",
      };
  return EditorView.theme(
    {
      "&": {
        color: c.text,
        backgroundColor: c.background,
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
        backgroundColor: c.gutterBg,
        color: c.gutterText,
        border: "none",
      },
      ".cm-lineNumbers .cm-gutterElement": {
        padding: "0 10px 0 8px",
      },
      ".cm-activeLine": {
        backgroundColor: c.activeLine,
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
        backgroundColor: "rgba(210, 153, 34, 0.30)",
        boxShadow: "inset 2px 0 0 #d29922",
      },
      ".ccmp-line-conflict": {
        backgroundColor: "rgba(219, 109, 40, 0.22)",
        boxShadow: "inset 2px 0 0 #db6d28",
      },
      ".ccmp-line-sync": {
        backgroundColor: "rgba(56, 189, 248, 0.08)",
        boxShadow: "inset 2px 0 0 #38bdf8",
      },
      ".ccmp-align-spacer": {
        width: "100%",
        pointerEvents: "none",
      },
      ".ccmp-align-insert": {
        backgroundColor: "rgba(46, 160, 67, 0.30)",
        boxShadow: "inset 2px 0 0 rgba(46, 160, 67, 0.70)",
      },
      ".ccmp-align-delete": {
        backgroundColor: "rgba(248, 81, 73, 0.30)",
        boxShadow: "inset 2px 0 0 rgba(248, 81, 73, 0.70)",
      },
      ".ccmp-align-replace": {
        backgroundColor: "rgba(210, 153, 34, 0.30)",
        boxShadow: "inset 2px 0 0 rgba(210, 153, 34, 0.70)",
      },
      ".ccmp-align-conflict": {
        backgroundColor: "rgba(219, 109, 40, 0.32)",
        boxShadow: "inset 2px 0 0 rgba(219, 109, 40, 0.75)",
      },
      ".ccmp-word-ins": {
        backgroundColor: "rgba(46, 160, 67, 0.55)",
        borderRadius: "2px",
      },
      ".ccmp-word-del": {
        backgroundColor: "rgba(248, 81, 73, 0.5)",
        borderRadius: "2px",
      },
      ".ccmp-word-mod": {
        backgroundColor: "rgba(210, 153, 34, 0.5)",
        borderRadius: "2px",
      },
      ".ccmp-find": {
        backgroundColor: "rgba(210, 153, 34, 0.35)",
        borderRadius: "2px",
      },
      ".ccmp-find-current": {
        backgroundColor: "rgba(210, 153, 34, 0.85)",
        outline: "1px solid #f0b429",
        borderRadius: "2px",
      },
      ".cm-panels": {
        backgroundColor: c.panel,
        color: c.text,
      },
      ".cm-panels.cm-panels-top": {
        borderBottom: `1px solid ${c.border}`,
      },
      ".cm-panel.cm-search": {
        padding: "6px 8px",
        fontFamily:
          'ui-monospace, "Cascadia Code", "JetBrains Mono", Consolas, monospace',
        fontSize: "11.5px",
      },
      ".cm-panel.cm-search input, .cm-panel.cm-search button": {
        backgroundColor: c.inputBg,
        color: c.text,
        border: `1px solid ${c.inputBorder}`,
        borderRadius: "4px",
        padding: "2px 6px",
        fontSize: "11.5px",
      },
      ".cm-panel.cm-search button:hover": {
        backgroundColor: c.inputHover,
      },
      ".cm-panel.cm-search label": {
        color: c.label,
        fontSize: "11px",
      },
      ".cm-searchMatch": {
        backgroundColor: "rgba(210, 153, 34, 0.32)",
        outline: "1px solid rgba(210, 153, 34, 0.5)",
      },
      ".cm-searchMatch.cm-searchMatch-selected": {
        backgroundColor: "rgba(210, 153, 34, 0.55)",
      },
      ".cm-selectionBackground, ::selection": {
        backgroundColor: c.selection,
      },
    },
    { dark },
  );
}

const darkTheme = editorTheme(true);
const lightTheme = editorTheme(false);

/** Compartment holding the resolved editor theme for one pane. */
export const themeCompartment = new Compartment();

/** Compartment holding the syntax highlight style for one pane. */
export const highlightCompartment = new Compartment();

export function themeExtension(theme: ResolvedTheme): Extension {
  return theme === "dark" ? darkTheme : lightTheme;
}

function highlightStyle(theme: ResolvedTheme): HighlightStyle {
  return theme === "dark" ? codeHighlightStyle : lightHighlightStyle;
}

export function highlightExtension(theme: ResolvedTheme): Extension {
  return syntaxHighlighting(highlightStyle(theme));
}

/** Editor theme used by every pane. */
const codeHighlightStyle = HighlightStyle.define([
  { tag: tags.keyword, color: "#c792ea" },
  { tag: [tags.name, tags.propertyName, tags.macroName], color: "#82aaff" },
  { tag: [tags.function(tags.variableName), tags.labelName], color: "#82aaff" },
  { tag: [tags.color, tags.constant(tags.name), tags.standard(tags.name)], color: "#ffcb6b" },
  { tag: [tags.definition(tags.name), tags.separator], color: "#f07178" },
  {
    tag: [
      tags.typeName,
      tags.className,
      tags.number,
      tags.changed,
      tags.annotation,
      tags.modifier,
      tags.self,
      tags.namespace,
    ],
    color: "#ffcb6b",
  },
  {
    tag: [tags.operator, tags.operatorKeyword, tags.url, tags.escape, tags.regexp],
    color: "#89ddff",
  },
  { tag: [tags.meta, tags.comment], color: "#6b7d8f", fontStyle: "italic" },
  { tag: tags.strong, fontWeight: "bold" },
  { tag: tags.emphasis, fontStyle: "italic" },
  { tag: tags.strikethrough, textDecoration: "line-through" },
  { tag: tags.link, color: "#82aaff", textDecoration: "underline" },
  { tag: tags.heading, fontWeight: "bold", color: "#82aaff" },
  { tag: [tags.atom, tags.bool, tags.special(tags.variableName)], color: "#f78c6c" },
  { tag: [tags.processingInstruction, tags.string, tags.inserted], color: "#c3e88d" },
  { tag: tags.invalid, color: "#ff5370" },
]);

const lightHighlightStyle = HighlightStyle.define([
  { tag: tags.keyword, color: "#7c3aed" },
  { tag: [tags.name, tags.propertyName, tags.macroName], color: "#1d4ed8" },
  { tag: [tags.function(tags.variableName), tags.labelName], color: "#1d4ed8" },
  { tag: [tags.color, tags.constant(tags.name), tags.standard(tags.name)], color: "#b45309" },
  { tag: [tags.definition(tags.name), tags.separator], color: "#b91c1c" },
  {
    tag: [
      tags.typeName,
      tags.className,
      tags.number,
      tags.changed,
      tags.annotation,
      tags.modifier,
      tags.self,
      tags.namespace,
    ],
    color: "#b45309",
  },
  {
    tag: [tags.operator, tags.operatorKeyword, tags.url, tags.escape, tags.regexp],
    color: "#0f766e",
  },
  { tag: [tags.meta, tags.comment], color: "#6b7280", fontStyle: "italic" },
  { tag: tags.strong, fontWeight: "bold" },
  { tag: tags.emphasis, fontStyle: "italic" },
  { tag: tags.strikethrough, textDecoration: "line-through" },
  { tag: tags.link, color: "#1d4ed8", textDecoration: "underline" },
  { tag: tags.heading, fontWeight: "bold", color: "#1d4ed8" },
  { tag: [tags.atom, tags.bool, tags.special(tags.variableName)], color: "#c2410c" },
  { tag: [tags.processingInstruction, tags.string, tags.inserted], color: "#15803d" },
  { tag: tags.invalid, color: "#b91c1c" },
]);

/** Compartment holding the language support for one pane. */
export const languageCompartment = new Compartment();

/** Compartment holding CodeMirror's own UI phrases (search panel, go to line). */
export const phrasesCompartment = new Compartment();

/** CodeMirror UI phrases for a locale; keeps the search panel bilingual. */
export function editorPhrases(locale: string): Extension {
  const chinese = locale === "zh-CN";
  return EditorState.phrases.of({
      Find: chinese ? "查找" : "Find",
      Replace: chinese ? "替换" : "Replace",
      next: chinese ? "下一个" : "next",
      previous: chinese ? "上一个" : "previous",
      all: chinese ? "全部" : "all",
      "match case": chinese ? "区分大小写" : "match case",
      regexp: chinese ? "正则" : "regexp",
      "by word": chinese ? "全词匹配" : "by word",
      replace: chinese ? "替换" : "replace",
      "replace all": chinese ? "全部替换" : "replace all",
      close: chinese ? "关闭" : "close",
      "Go to line": chinese ? "跳转到行" : "Go to line",
      go: chinese ? "跳转" : "go",
      "current position": chinese ? "当前位置" : "current position",
      "on line": chinese ? "在行" : "on line",
      "replaced match on line $": chinese ? "已替换第 $ 行" : "replaced match on line $",
      "replaced $ matches on line $": chinese ? "已替换第 $ 行的 $ 处" : "replaced $ matches on line $",
      "Did not find anything": chinese ? "未找到" : "Did not find anything",
    });
}


const languageLoads = new Map<string, Promise<Extension | null>>();

/** Resolve a file name to a CodeMirror language, loading its grammar lazily. */
export function loadLanguageFor(path: string): Promise<Extension | null> {
  const base = path.split(/[\\/]/).pop() ?? path;
  const description =
    LanguageDescription.matchFilename(languages, path) ??
    LanguageDescription.matchFilename(languages, base) ??
    LanguageDescription.matchFilename(languages, base.toLowerCase());
  if (!description) return Promise.resolve(null);
  const cached = languageLoads.get(description.name);
  if (cached) return cached;
  const promise = description
    .load()
    .then((support) => support as Extension)
    .catch(() => null);
  languageLoads.set(description.name, promise);
  return promise;
}

export function paneExtensions(
  readonly: boolean,
  viewOptions: ViewOptions,
  locale: string,
  theme: ResolvedTheme,
): Extension[] {
  return [
    viewOptionsCompartment.of(viewOptionExtensions(viewOptions)),
    editableCompartment.of(EditorView.editable.of(!readonly)),
    themeCompartment.of(themeExtension(theme)),
    highlightCompartment.of(highlightExtension(theme)),
    languageCompartment.of([]),
    phrasesCompartment.of(editorPhrases(locale)),
    makeHighlightField(),
    makeCharField(),
    makeAlignField(),
    makeFindField(),
  ];
}
