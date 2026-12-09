import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { parseFolderExclusions, sameFolderExclusions } from "../src/folderExclusions.ts";

const cases = JSON.parse(readFileSync(new URL("../../../tests/fixtures/folder-exclusions.json", import.meta.url), "utf8"));

test("folder exclusions preserve alternatives, classes and escaped commas across reloads", () => {
  for (const [input, patterns] of cases) {
    assert.deepEqual(parseFolderExclusions(input), patterns, input);
    assert.deepEqual(parseFolderExclusions(patterns.join(", ")), patterns, input);
  }
  assert(sameFolderExclusions(["build/", "*.{tmp,log}"], ["build/", "*.{tmp,log}"]));
  assert(!sameFolderExclusions(["build/", "*.{tmp,log}"], ["*.{tmp,log}", "build/"]));
  assert(!sameFolderExclusions(["build/"], ["build/", "*.{tmp,log}"]));
});
