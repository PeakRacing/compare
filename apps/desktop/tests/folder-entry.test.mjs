import assert from "node:assert/strict";
import { test } from "node:test";
import { createFolderPages, displayEntry, entryVisual, fileSides, folderMarkSide, folderRows, folderRowState, folderStateMask, folderStates, marksForScan, missingFolderPage, opensDirectory } from "../src/folderEntry.ts";

test("folder icons distinguish real suffixes, suffix-only names and plain names", () => {
  for (const [icon, names] of [
    ["file", ["png", "zip", "rs", "photo.png.", ".profile"]],
    ["image", [".PNG", "图像.JpG"]],
    ["archive", ["归档.TGZ", ".APK", "source.tar.xz"]],
    ["file-code", [".Rs", "配置.JSON", "manifest.yaml"]],
  ]) {
    for (const name of names) assert.equal(entryVisual(name, "file", false).icon, icon, name);
  }
  assert.equal(entryVisual("目录.png", "directory", true).icon, "folder-open");
  assert.equal(entryVisual("link.zip", "symlink", false).icon, "link");
});

test("row status uses active sides and gives read errors and type conflicts priority", () => {
  assert.equal(folderRowState(["same", "same", "missing"], 2), "same");
  assert.equal(folderRowState(["same", "same", "missing"], 3), "missing");
  assert.equal(folderRowState(["new", "missing", "error"], 2), "new");
  assert.equal(folderRowState(["modified", "type-conflict", "error"], 2), "type-conflict");
  assert.equal(folderRowState(["modified", "type-conflict", "error"], 3), "error");
  assert.equal(folderRowState(["same-filtered", "same-filtered", "missing"], 2), "same-filtered");
});

test("returning to a scan keeps only unopened marks and a new scan never inherits its IDs", () => {
  const summary = { sessionId: 1, scanRevision: 1 };
  const marks = marksForScan(summary);
  for (const id of [8, 2, 7]) marks.toggle(id);
  const afterReturn = marksForScan(summary);
  let updates = 0;
  const unsubscribe = afterReturn.subscribe(() => updates++);
  marks.remove([2]);
  assert.deepEqual([...afterReturn.snapshot()], [8, 7]);
  assert.equal(updates, 1);
  assert.equal(marksForScan({ ...summary, scanRevision: 2 }).snapshot().size, 0);
  unsubscribe();
  marks.clear();
  assert.equal(updates, 1);
});

test("flat type conflicts obey status filters and never reinsert an expanded folder's children", () => {
  const conflict = { id: 1, is_dir: true, states: ["type-conflict", "type-conflict", "type-conflict"] };
  const child = { id: 2, is_dir: false, states: ["new", "missing", "missing"] };
  const pages = new Map([[0, { rows: [conflict], next: null }], [1, { rows: [child], next: null }],
    [-1, { rows: [conflict, child], next: 256 }]]);
  const rows = (flat, states) => folderRows(pages, flat ? -1 : 0, flat, 3, new Set([1]), new Set(states))
    .map(row => [row.node?.id ?? row.offset, row.depth]);
  assert.deepEqual(rows(true, ["new", "type-conflict"]), [[1, 0], [2, 0], [256, 0]]);
  assert.deepEqual(rows(true, ["new"]), [[2, 0], [256, 0]]);
  assert.deepEqual(rows(false, ["new"]), [[1, 0], [2, 1]]);
});

test("folder cells use the actual spelling for each side including parent directories", () => {
  const node = {
    path: "src/文件.txt", name: "文件.TXT", entries: [{}, {}, null],
    side_paths: ["Src/文件.TXT", null, null],
  };
  assert.deepEqual(displayEntry(node, 0), { path: "Src/文件.TXT", name: "文件.TXT" });
  assert.deepEqual(displayEntry(node, 1), { path: "src/文件.txt", name: "文件.txt" });
  assert.deepEqual(displayEntry(node, 2), { path: node.path, name: node.name });
  assert.deepEqual(displayEntry({ ...node, side_paths: undefined }, 0), { path: node.path, name: node.name });
});

test("tree filters keep matching descendants from unloaded pages and omit unrelated folders", () => {
  const folder = (id, tree_states) => ({ id, is_dir: true, tree_states, states: ["same", "same", "missing"] });
  const pages = new Map([[0, { rows: [folder(1, 1), folder(2, 1 | 8)], next: 256 }]]);
  const rows = states => folderRows(pages, 0, false, 2, new Set(), new Set(states)).map(row => row.node?.id ?? "more");
  assert.deepEqual(rows(["missing"]), [2, "more"]);
  assert.deepEqual(rows(["same"]), [1, 2, "more"]);
  assert.deepEqual(rows([]), []);
});

test("directory conflicts expand from the folder and compare the two actual files", () => {
  for (const dir of [0, 1, 2]) {
    const node = { is_dir: true, entries: [0, 1, 2].map(side => ({ kind: side === dir ? "directory" : "file" })) };
    const files = [0, 1, 2].filter(side => side !== dir);
    assert.deepEqual(fileSides(node), files);
    assert.equal(folderMarkSide(node), files[0]);
    assert.ok(opensDirectory(node, dir));
    assert.equal(opensDirectory(node, null), dir === 0);
    for (const file of files) assert.equal(opensDirectory(node, file), false);
    node.entries[files[0]] = null;
    assert.equal(folderMarkSide(node), -1);
    assert.deepEqual(fileSides(node), [files[1]]);
    node.entries[files[0]] = { kind: "symlink" };
    assert.equal(folderMarkSide(node), -1);
  }
  const absentLeft = { is_dir: false, entries: [null, {kind: "file"}, {kind: "file"}] };
  assert.equal(folderMarkSide(absentLeft), 1);
});

test("marks keep single-side bookmarks and use the first ordinary file when a pair exists", () => {
  const side = kind => kind && { kind };
  for (const [kinds, mark] of [
    [["file", null], 0], [[null, "file"], 1], [["symlink", "symlink"], 0],
    [["symlink", "file", null], 0], [["symlink", "file", "file"], 1],
    [["file", "file", null], 0], [[null, "file", "file"], 1],
  ]) {
    assert.equal(folderMarkSide({ is_dir: false, entries: kinds.map(side) }), mark);
  }
});
test("status filters start a new page query and reload only visible expanded directories", () => {
  const states = new Set(folderStates);
  const folder = { id: 450, parent: 0, is_dir: true, tree_states: 8, states: ["modified", "modified"] };
  const oldChild = { id: 451, is_dir: false, states: ["same", "same"] };
  const summary = { root: 0, children: [folder], child_count: 2 };
  const expanded = new Set([folder.id, 999]);
  const previous = createFolderPages(summary, states);
  assert.equal(previous.pages.get(0).next, 1);
  previous.pages.set(folder.id, { rows: [oldChild], total: 1, next: null });
  assert.equal(folderStateMask(new Set(["modified", "missing", "type-conflict"])), 42);

  const query = createFolderPages(summary, new Set(["missing"]));
  assert.notStrictEqual(query.pages, previous.pages);
  assert.equal(missingFolderPage(query, 0, false, expanded, []), 0);
  assert.equal(missingFolderPage(query, -1, true, expanded, []), -1);
  assert.equal(missingFolderPage(createFolderPages(summary, new Set()), 0, false, expanded, []), undefined);
  query.pages.set(0, { rows: [folder], total: 1, next: null });
  const rows = folderRows(query.pages, 0, false, 2, expanded, query.visible);
  assert.deepEqual(rows.map(row => row.node.id), [folder.id]);
  assert.equal(missingFolderPage(query, 0, false, expanded, rows), folder.id);
  query.initialErrors.add(folder.id);
  assert.equal(missingFolderPage(query, 0, false, expanded, rows), undefined);
  assert.equal(previous.pages.get(folder.id).rows[0], oldChild);
});

