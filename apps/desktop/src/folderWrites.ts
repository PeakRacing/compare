import type { FolderNode } from "./FolderView";

export function canWriteFolderEntry(node: FolderNode | null, side: number | null, destination?: number): boolean {
  if (!node || side === null || side < 0 || side >= node.entries.length) return false;
  const kind = node.entries[side]?.kind;
  if (kind !== "file" && kind !== "directory") return false;
  if (destination === undefined) return true;
  if (destination === side || destination < 0 || destination >= node.entries.length) return false;
  const target = node.entries[destination];
  return !target || target.kind === kind;
}
