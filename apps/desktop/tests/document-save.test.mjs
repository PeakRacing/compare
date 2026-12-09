import assert from "node:assert/strict";
import { test } from "node:test";
import { paneForDocument, copyRetry, queueEditorRecovery, retainedFileInputs } from "../src/documentSave.ts";

test("reopening keeps backing IDs and decoders by pane, including duplicate paths", () => {
  const docs = [
    { docId: 7, path: "shared.txt", hasBackingFile: true, encodingOverride: "GB2312" },
    { docId: 12, path: "shared.txt", hasBackingFile: true, encodingOverride: "UTF-8" },
    { docId: 13, path: "HEAD", hasBackingFile: false },
  ];
  assert.deepEqual(retainedFileInputs(["shared.txt", "shared.txt", "HEAD"], docs), {
    sourceDocIds: [7, 12, null], encodings: ["GB2312", "UTF-8", null],
  });
  assert.deepEqual(retainedFileInputs(["new.txt", "HEAD", "shared.txt"], docs), {
    sourceDocIds: [null, null, 7], encodings: [null, null, "GB2312"],
  });
});

test("Save As finds the exact pane even when multiple inputs have the same path", () => {
  const doc = (docId) => ({ docId, path: "shared.txt" });
  const pair = { left: doc(1), right: doc(2) };
  assert.equal(paneForDocument(1, pair, null), "left");
  assert.equal(paneForDocument(1, { left: pair.right, right: pair.left }, null), "right");
  const triple = { local: doc(3), merged: doc(4), remote: doc(5) };
  assert.equal(paneForDocument(4, null, triple), "merged");
  assert.equal(paneForDocument(1, null, triple), null);
});

test("retrying a changed destination keeps the selected output encoding", () => {
  for (const utf8 of [true, false]) {
    assert.deepEqual(copyRetry("destination-change", utf8), { label: "Choose another file…", utf8 });
    assert.deepEqual(copyRetry("temporary-destination", utf8), { label: "Choose another file…", utf8 });
  }
  assert.equal(copyRetry("external-change").utf8, false);
  assert.equal(copyRetry("lossy-source").utf8, true);
});

test("an edit queued during recovery uses the recovered version and remains pending", async () => {
  const queues = new Map();
  let release;
  const copying = new Promise(resolve => { release = resolve; });
  let version = 2;
  const recovery = queueEditorRecovery(queues, 7, async () => {
    await copying;
    version = 3;
  });
  const edit = queues.get(7).then(() => {
    assert.equal(version, 3);
    version++;
  });
  queues.set(7, edit);
  release();
  await recovery;
  assert.equal(queues.get(7), edit);
  await edit;
  assert.equal(version, 4);
});

test("a failed recovery reports the error and permits a retry", async () => {
  const queues = new Map();
  const failed = queueEditorRecovery(queues, 2, async () => { throw Error("destination changed"); });
  const retry = queueEditorRecovery(queues, 2, async () => {});
  await assert.rejects(failed, /destination changed/);
  await retry;
  assert.equal(queues.size, 0);
});
