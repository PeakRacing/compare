import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { SearchQuery } from "@codemirror/search";
import { EditorState } from "@codemirror/state";

const cases = JSON.parse(readFileSync(new URL(
  "../../../crates/ccmp-service/tests/fixtures/search-literal.json",
  import.meta.url,
), "utf8"));

test("literal compatibility fixture matches CodeMirror ranges and replacement precision", () => {
  for (const { name, text, pattern, caseSensitive, wholeWord, expected } of cases) {
    const query = new SearchQuery({ search: pattern, caseSensitive, wholeWord });
    const bytesAt = (index) => Buffer.byteLength(text.slice(0, index), "utf8");
    const actual = Array.from(query.getCursor(EditorState.create({ doc: text })),
      ({ from, to, precise }) => [bytesAt(from), bytesAt(to), precise]);
    assert.deepEqual(actual, expected, name);
  }
});

test("pasted long code is literal in the editor and across panes", async () => {
  let reply;
  globalThis.self = { postMessage: value => { reply = value; } };
  await import("../src/find.worker.ts");
  const prefix = "函数(🧪)+".repeat(512);
  const needle = prefix + "end";
  const doc = "甲" + needle + "\n乙" + prefix + "END";
  const state = EditorState.create({ doc });
  for (const caseSensitive of [true, false]) {
    const expected = [[1, 1 + needle.length]];
    if (!caseSensitive) expected.push([doc.length - needle.length, doc.length]);
    const query = new SearchQuery({ search: needle, caseSensitive });
    const offsets = hits => Array.from(hits, ({ from, to }) => [from, to]);
    assert.deepEqual(offsets(query.getCursor(state)), expected);
    self.onmessage({ data: { query: needle, regex: false, caseSensitive, inputs: [{ side: "left", text: doc }] } });
    assert.deepEqual(offsets(reply.hits), expected);
  }
});
