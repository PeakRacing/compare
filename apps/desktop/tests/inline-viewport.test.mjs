import assert from "node:assert/strict";
import { test } from "node:test";
import { readFile } from "node:fs/promises";
import { Text } from "@codemirror/state";
import { createServer } from "vite";

test("Unicode inline spans match the shared UTF-16 fixtures", async () => {
  const server = await createServer({
    configFile: false, appType: "custom", server: { middlewareMode: true, watch: null },
  });
  try {
    const { wordRanges } = await server.ssrLoadModule("/src/diff.ts");
    const fixtures = JSON.parse(await readFile(new URL("../../../tests/fixtures/inline-unicode.json", import.meta.url), "utf8"));
    for (const [left, right, base, target] of fixtures) {
      assert.deepEqual(wordRanges(left, right), { base, target }, JSON.stringify([left, right]));
    }
  } finally {
    await server.close();
  }
});

test("a skipped long pair leaves word highlighting available for later visible rows", async () => {
  const server = await createServer({
    configFile: false, appType: "custom", server: { middlewareMode: true, watch: null },
  });
  try {
    const { computeInlineMarks } = await server.ssrLoadModule("/src/diff.ts");
    const left = Text.of(["甲".repeat(51_000), "词 old", "相同"]);
    const right = Text.of(["乙".repeat(51_000), "词 new", "相同"]);
    const pair = {
      left: { docId: 1 }, right: { docId: 2 },
      chunks: [{ kind: "replace", base_start: 0, base_end: 2, target_start: 0, target_end: 2 }],
    };
    const viewport = (doc, from) => ({ doc, visibleRanges: [{ from, to: doc.length }] });
    for (const [a, b] of [[0, 0], [0, right.line(2).from], [left.line(2).from, 0]]) {
      const marks = computeInlineMarks(pair, viewport(left, a), viewport(right, b));
      for (const [id, doc, kind] of [[1, left, "delete"], [2, right, "insert"]]) {
        assert.deepEqual(marks[id], [{ from: doc.line(2).from + 2, to: doc.line(2).to, kind }]);
      }
    }
    for (const extra of [0, 1]) {
      const docs = [0, 1].map(side => Text.of(side === extra
        ? ["edit", "你好 😀", "anchor"] : ["old", "anchor"]));
      const chunk = { kind: "replace", base_start: 0, target_start: 0,
        base_end: extra === 0 ? 2 : 1, target_end: extra === 1 ? 2 : 1 };
      const marks = computeInlineMarks({ ...pair, chunks: [chunk] },
        ...docs.map(doc => viewport(doc, doc.line(2).from)));
      assert.deepEqual(marks[extra + 1].map(m => docs[extra].sliceString(m.from, m.to)), ["你好", "😀"]);
      assert.deepEqual(marks[2 - extra], []);
    }
    const dense = ["旧", "新"].map(word => Text.of(Array(5).fill(Array(140).fill(word).join(" "))));
    const chunk = { kind: "replace", base_start: 0, target_start: 0, base_end: 5, target_end: 5 };
    const denseMarks = computeInlineMarks({ ...pair, chunks: [chunk] },
      ...dense.map(doc => viewport(doc, 0)));
    for (const [side, doc] of dense.entries()) {
      const expected = Array.from(doc.toString().matchAll(/\S/gu), match => [match.index, match.index + 1]);
      assert.deepEqual(denseMarks[side + 1].map(({ from, to }) => [from, to]), expected);
    }
    const longPairs = ["LEFT", "RIGHT"].map(word => Text.of([
      "IME-" + word + " KEEP " + word + (" " + word).repeat(96),
    ]));
    const oneRow = { ...chunk, base_end: 1, target_end: 1 };
    const paired = computeInlineMarks({ ...pair, chunks: [oneRow] },
      ...longPairs.map(doc => viewport(doc, 0)));
    for (const [side, doc] of longPairs.entries()) {
      assert.deepEqual(paired[side + 1].map(m => doc.sliceString(m.from, m.to)),
        Array(98).fill(side === 0 ? "LEFT" : "RIGHT"));
    }
    const rows = [];
    const chunks = [];
    const highlighted = [];
    for (const count of [401, ...Array(162).fill(1)]) {
      const start = rows.length;
      rows.push(...Array(count).fill(true), false);
      chunks.push({ kind: "replace", base_start: start, target_start: start,
        base_end: start + count, target_end: start + count });
      for (let i = 0; i < Math.min(count, 400); i++) highlighted.push(start + i + 1);
    }
    const tall = ["old", "new"].map(word => Text.of(rows.map(changed => changed ? word : "same")));
    const tallMarks = computeInlineMarks({ ...pair, chunks }, ...tall.map(doc => viewport(doc, 0)));
    for (const [side, doc] of tall.entries()) {
      assert.deepEqual(tallMarks[side + 1].map(({ from, to }) => [from, to]),
        highlighted.map(row => [doc.line(row).from, doc.line(row).to]));
    }
  } finally {
    await server.close();
  }
});
