import assert from "node:assert/strict";
import { test } from "node:test";
import { makeRecent, parseRecent, recentKey } from "../src/recent.ts";

test("older duplicates do not hide other comparisons or replace manual decoders", () => {
  const paths = ["left", "right"];
  const pair = makeRecent("pair", paths, 12, ["EUC-CN", null], true);
  const hex = makeRecent("binary", paths, 10);
  const remaining = Array.from({ length: 9 }, (_, i) => makeRecent("pair", ["left", String(i)], i));
  const stored = [pair, ...Array(12).fill(makeRecent("pair", paths, 11)), null, hex, ...remaining];
  assert.deepEqual(parseRecent(JSON.stringify(stored)), [pair, hex, ...remaining.slice(0, 8)]);
});

test("history restores pair and merge view choices in pane order", () => {
  const paths = ["左.txt", "结果.txt", "远端.txt"];
  const pair = makeRecent("pair", paths.slice(0, 2), 7, ["auto", "GB2312"], true);
  const merge = makeRecent("triple", paths, 8, ["EUC-CN", "GB2312", "UTF-16BE"]);
  const hex = makeRecent("binary", pair.paths, 9, ["auto", "UTF-8"], true);
  const restored = parseRecent(JSON.stringify([pair, merge, hex]));
  assert.deepEqual(restored, [pair, merge, hex]);
  assert.equal(restored[0].forceText, true);
  assert.deepEqual(restored[0].encodings, [null, "GB2312"]);
  assert.deepEqual(restored[1].encodings, ["EUC-CN", "GB2312", "UTF-16BE"]);
  assert.deepEqual(restored[2], { kind: "binary", paths: pair.paths, at: 9 });
  assert.notEqual(recentKey(pair), recentKey(hex));
  assert.equal(recentKey(pair), recentKey(makeRecent("pair", pair.paths, 10, [null, null])));
});

test("legacy history reopens in automatic mode and damaged hints keep valid paths", () => {
  const legacy = { kind: "pair", paths: ["a", "b"], at: 2 };
  assert.deepEqual(parseRecent(JSON.stringify([null, legacy, { ...legacy, paths: [null, "b"] }])), [legacy]);
  for (const encodings of [["UTF-8"], ["XX", null], [], ["auto", null]]) {
    assert.deepEqual(parseRecent(JSON.stringify([{ ...legacy, encodings }])), [legacy]);
  }
  assert.notEqual(recentKey({ ...legacy, paths: ["a|b", "c"] }), recentKey({ ...legacy, paths: ["a", "b|c"] }));
});
