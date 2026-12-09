import type { DocMeta } from "./diff";

type TrashDocument = Pick<DocMeta, "docId" | "version" | "path" | "name" | "readonly" | "hasBackingFile">;

export function sameTrashDocument(expected: TrashDocument, current: TrashDocument | null) {
  return current !== null && current.hasBackingFile && !current.readonly
    && expected.docId === current.docId && expected.version === current.version && expected.path === current.path;
}

export async function previewDocumentTrash(
  edits: Promise<void>,
  activeTarget: () => TrashDocument | null,
  preview: (target: TrashDocument) => Promise<number>,
  show: (target: TrashDocument, confirmationId: number) => void,
) {
  await edits;
  const target = activeTarget();
  if (!target) return;
  const confirmationId = await preview(target);
  if (sameTrashDocument(target, activeTarget())) show(target, confirmationId);
}
