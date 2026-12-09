import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { SearchQuery } from "@codemirror/search";
import { EditorState } from "@codemirror/state";
import { loadLanguageFor } from "../src/editorLanguage.ts";

const cases = JSON.parse(readFileSync(new URL(
  "../../../crates/ccmp-service/tests/fixtures/search-regex.json",
  import.meta.url,
), "utf8"));

let reply;
globalThis.self = { postMessage: (value) => { reply = value; } };
await import("../src/find.worker.ts");

for (const scope of ["all", "editor"]) {
  test("regex compatibility fixture matches Tauri " + scope + " search", () => {
    for (const sample of cases.filter((item) => (item.scope ?? "all") === scope)) {
      const { pattern, text, caseSensitive = true, wholeWord, expected, name } = sample;
      let ranges;
      if (scope === "editor") {
        const query = new SearchQuery({ search: pattern, regexp: true, caseSensitive, wholeWord });
        ranges = query.valid ? query.getCursor(EditorState.create({ doc: text })) : null;
      } else {
        reply = undefined;
        self.onmessage({
          data: { query: pattern, regex: true, caseSensitive, inputs: [{ side: "left", text }] },
        });
        assert.ok(reply, name);
        ranges = reply.invalid ? null : reply.hits;
      }
      const bytesAt = (index) => Buffer.byteLength(text.slice(0, index), "utf8");
      const actual = ranges === null ? null :
        Array.from(ranges, ({ from, to }) => [bytesAt(from), bytesAt(to)]);
      assert.deepEqual(actual, expected, name);
    }
  });
}

test("whole-word replacement uses the language at the primary selection", async () => {
  const words = JSON.parse(readFileSync(new URL(
    "../../../tests/fixtures/editor-search-words.json",
    import.meta.url,
  ), "utf8"));
  for (const { file, text, cursorAfter, query, replacement, expected } of words) {
    const syntax = await loadLanguageFor(file);
    const anchor = cursorAfter ? text.indexOf(cursorAfter) + cursorAfter.length : 0;
    const state = EditorState.create({
      doc: text,
      selection: { anchor },
      extensions: syntax ? [syntax] : [],
    });
    for (const regexp of [false, true]) {
      const search = new SearchQuery({ search: query, wholeWord: true, regexp });
      const changes = [...search.getCursor(state)].map(({ from, to }) => ({
        from, to, insert: replacement,
      }));
      assert.equal(state.update({ changes }).state.doc.toString(), expected, `${file}, regexp=${regexp}`);
    }
  }
});

test("moving the primary selection changes embedded whole-word matches", async () => {
  const doc = '🧪<div class="foo-bar">$foo foo</div>\n<script>let $foo = 1; let foo = 2;</script>';
  const html = await loadLanguageFor("left.html");
  const markup = EditorState.create({ doc, extensions: [html] });
  const script = markup.update({ selection: { anchor: doc.indexOf("let $foo") } }).state;
  const classWord = doc.indexOf("foo-bar");
  const markupWord = doc.indexOf("$foo foo") + 1;
  const embeddedWord = doc.indexOf("let $foo") + 5;
  const last = doc.indexOf("foo = 2");
  for (const regexp of [false, true]) {
    const query = new SearchQuery({ search: "foo", wholeWord: true, regexp });
    const starts = state => Array.from(query.getCursor(state), hit => hit.from);
    assert.deepEqual(starts(markup), [markupWord, markupWord + 4, embeddedWord, last]);
    assert.deepEqual(starts(script), [classWord, markupWord + 4, last]);
  }
});
