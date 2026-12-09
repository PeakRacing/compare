import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { EditorSelection, EditorState } from "@codemirror/state";
import { Direction, EditorView } from "@codemirror/view";

const fixtures = JSON.parse(readFileSync(new URL("../../../tests/fixtures/editor-bidi.json", import.meta.url), "utf8"));
const graphemes = new Intl.Segmenter(undefined, { granularity: "grapheme" });

// Caret triples store an absolute UTF-16 offset, association, and bidi level.
// Spans store line-relative UTF-16 ranges in visual order.
function caret({ head, assoc, bidiLevel }) {
  return [head, assoc, bidiLevel];
}

for (const { name, doc, spans, right, left, steps = [] } of fixtures) {
  test(`CodeMirror visual cursor in ${name}`, () => {
    const state = EditorState.create({ doc });
    const view = {
      state,
      bidiCache: [],
      bidiSpans: EditorView.prototype.bidiSpans,
      textDirectionAt: () => Direction.LTR,
    };
    const move = (selection, forward) => EditorView.prototype.moveByChar.call(view, selection, forward);
    const byLine = Array.from({ length: state.doc.lines }, (_, index) =>
      view.bidiSpans(state.doc.line(index + 1)).map(({ from, to, level }) => [from, to, level]));
    assert.deepEqual(byLine, spans);

    const boundaries = new Set(Array.from(graphemes.segment(doc), ({ index }) => index));
    boundaries.add(doc.length);
    for (const [forward, sequence] of [[true, right], [false, left]]) {
      const direction = forward ? "right" : "left";
      let selection = EditorSelection.cursor(forward ? 0 : doc.length, forward ? -1 : 1);
      for (const [index, expected] of sequence.entries()) {
        const label = `${direction}, position ${index}`;
        assert.deepEqual(caret(selection), expected, label);
        assert.ok(boundaries.has(selection.head), `${label} splits a grapheme`);
        selection = move(selection, forward);
      }
      assert.deepEqual(caret(selection), sequence.at(-1), `${direction} stops at the document edge`);
    }

    for (const { start: [head, assoc, level], left, right } of steps) {
      const selection = EditorSelection.cursor(head, assoc, level ?? undefined);
      assert.deepEqual(caret(move(selection, false)), left, `left from ${head}/${assoc}/${level}`);
      assert.deepEqual(caret(move(selection, true)), right, `right from ${head}/${assoc}/${level}`);
    }
  });
}
