import assert from "node:assert/strict";
import { test } from "node:test";
import { canWriteFolderEntry } from "../src/folderWrites.ts";

test("folder writes use the chosen side, actual entry type and copy direction", () => {
  const file = { kind: "file" }, dir = { kind: "directory" };
  const onlyRight = { entries: [null, file] };
  assert.equal(canWriteFolderEntry(onlyRight, 0), false);
  assert.equal(canWriteFolderEntry(onlyRight, null), false);
  assert.equal(canWriteFolderEntry(onlyRight, 1), true);
  assert.equal(canWriteFolderEntry(onlyRight, 0, 1), false);
  assert.equal(canWriteFolderEntry(onlyRight, 1, 0), true);
  const conflict = { entries: [dir, file, dir] };
  assert.equal(canWriteFolderEntry(conflict, 0, 1), false);
  assert.equal(canWriteFolderEntry(conflict, 2, 0), true);
  for (const kind of ["symlink", "other"]) {
    const row = { entries: [file, { kind }] };
    assert.equal(canWriteFolderEntry(row, 1), false);
    assert.equal(canWriteFolderEntry(row, 0, 1), false);
  }
});
