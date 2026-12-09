import type { DocMeta, PairView, TripleView } from "./diff";

export function retainedFileInputs(paths: string[], docs: DocMeta[]) {
  const retained = paths.map((path, index) => {
    const own = docs[index];
    if (own?.hasBackingFile && own.path === path) return own;
    return docs.find(doc => doc.hasBackingFile && doc.path === path);
  });
  return {
    sourceDocIds: retained.map(doc => doc?.docId ?? null),
    encodings: retained.map(doc => doc?.encodingOverride ?? null),
  };
}

export function paneForDocument(id: number, pair: PairView | null, triple: TripleView | null) {
  if (pair) {
    if (pair.left.docId === id) return "left";
    if (pair.right.docId === id) return "right";
  }
  if (triple) {
    if (triple.local.docId === id) return "local";
    if (triple.merged.docId === id) return "merged";
    if (triple.remote.docId === id) return "remote";
  }
  return null;
}

export function copyRetry(kind: string, utf8 = false) {
  if (kind === "destination-change" || kind === "temporary-destination") return { label: "Choose another file…", utf8 };
  if (kind === "external-change") return { label: "Save as…", utf8: false };
  return { label: "Save a UTF-8 copy…", utf8: true };
}

// Edits arriving during the copy must use the version acknowledged by recovery.
// A failed copy still releases the queue for another recovery attempt.
export async function queueEditorRecovery(
  queues: Map<number, Promise<void>>, id: number, recover: () => Promise<void>,
) {
  const result = (queues.get(id) ?? Promise.resolve()).then(recover);
  const tail = result.catch(() => {});
  queues.set(id, tail);
  try {
    await result;
  } finally {
    if (queues.get(id) === tail) queues.delete(id);
  }
}
