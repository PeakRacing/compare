import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { defaultKeymap } from "@codemirror/commands";
import { EditorSelection, EditorState } from "@codemirror/state";

const cases = JSON.parse(readFileSync(new URL("../../../tests/fixtures/editor-caret-keys.json", import.meta.url), "utf8"));

test("macOS caret edits match the native comparison fixtures", () => {
  for (const [key, text, [anchor, head], expected, caret, handled] of cases) {
    const command = defaultKeymap.find(binding => binding.mac === key)?.run;
    assert.ok(command, key);
    let state = EditorState.create({ doc: text, selection: EditorSelection.range(anchor, head) });
    const view = {
      get state() { return state; },
      lineBlockAt: position => state.doc.lineAt(position),
      dispatch(transaction) { state = transaction.state; },
    };
    const label = `${key} at ${anchor}:${head} in ${JSON.stringify(text)}`;
    assert.equal(command(view), handled, label);
    assert.equal(state.doc.toString(), expected, label);
    assert.deepEqual(
      [state.selection.main.anchor, state.selection.main.head],
      [handled ? caret : anchor, caret],
      label,
    );
  }
});
