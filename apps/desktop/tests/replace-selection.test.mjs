import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { history, redo, undo } from "@codemirror/commands";
import { replaceAll, replaceNext, search, SearchQuery, setSearchQuery } from "@codemirror/search";
import { EditorSelection, EditorState } from "@codemirror/state";

const cases = JSON.parse(readFileSync(new URL("../../../tests/fixtures/editor-replace-selection.json", import.meta.url)));

test("Replace Next, Replace All, undo and redo match the shared text and selection fixtures", () => {
  for (const sample of cases) {
    const bytes = Buffer.from(sample.doc);
    const [anchor, head] = sample.initial.map(at => bytes.subarray(0, at).toString().length);
    let state = EditorState.create({
      doc: sample.doc, selection: EditorSelection.single(anchor, head), extensions: [history(), search()],
    });
    state = state.update({ effects: setSearchQuery.of(new SearchQuery({
      search: sample.query, replace: sample.replacement, regexp: sample.regex, caseSensitive: true,
    })) }).state;
    const view = {
      get state() { return state; },
      dispatch(transaction) { state = transaction.state ?? state.update(transaction).state; },
    };
    for (const [command, text, selection] of [
      [sample.single ? replaceNext : replaceAll, sample.after, sample.selected], [undo, sample.doc, sample.initial], [redo, sample.after, sample.redo],
    ]) {
      assert.ok(command(view), sample.name);
      assert.equal(state.doc.toString(), text, sample.name);
      const range = state.selection.main;
      assert.deepEqual([range.anchor, range.head].map(at => Buffer.byteLength(state.doc.sliceString(0, at))), selection, sample.name);
    }
  }
});
