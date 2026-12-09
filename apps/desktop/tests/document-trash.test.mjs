import assert from "node:assert/strict";
import { test } from "node:test";
import { previewDocumentTrash, sameTrashDocument } from "../src/documentTrash.ts";

const initial = {
  docId: 7, version: 2, path: "source.txt", name: "source.txt", readonly: false, hasBackingFile: true,
};

test("trash preview captures the version acknowledged by the existing edit queue", async () => {
  let release;
  const pendingEdit = new Promise(resolve => { release = resolve; });
  let active = initial;
  const shown = [];
  const requested = [];
  const pending = previewDocumentTrash(pendingEdit, () => active, async (doc) => {
    requested.push(doc);
    return 42;
  }, (doc, confirmationId) => shown.push({ doc, confirmationId }));

  assert.deepEqual(requested, []);
  active = { ...active, version: 3 };
  release();
  await pending;

  assert.deepEqual(requested, [active]);
  assert.deepEqual(shown, [{ doc: active, confirmationId: 42 }]);
});

test("a trash preview cannot publish after the editor or backing target changes", async () => {
  for (const changed of [
    null,
    { ...initial, docId: 8 },
    { ...initial, version: 3 },
    { ...initial, path: "saved-as.txt" },
    { ...initial, readonly: true },
    { ...initial, hasBackingFile: false },
  ]) {
    let active = initial;
    let started;
    let release;
    const ready = new Promise(resolve => { started = resolve; });
    const reply = new Promise(resolve => { release = resolve; });
    const pending = previewDocumentTrash(Promise.resolve(), () => active, () => {
      started();
      return reply;
    }, () => assert.fail("the obsolete trash dialog must stay closed"));
    await ready;
    active = changed;
    release(17);
    await pending;
    assert.equal(sameTrashDocument(initial, active), false);
  }
});
