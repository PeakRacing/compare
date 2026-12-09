import type { EntryInfo, FileState, FolderNode, FolderSummary } from "./FolderView";
import type { IconName } from "./ui/Icon";

export function entryVisual(name: string, kind: EntryInfo["kind"], expanded: boolean): { icon: IconName; tone: string } {
  if (kind === "directory") return { icon: expanded ? "folder-open" : "folder", tone: "directory" };
  if (kind === "symlink") return { icon: "link", tone: "link" };
  const dot = name.lastIndexOf(".");
  const extension = dot < 0 ? "" : name.slice(dot + 1).toLowerCase();
  if (/^(rs|[cm]?jsx?|tsx?|[ch](pp)?|py|lua|go|java|cs|cpp|hpp|html?|css|scss|vue|svelte|sh|ps1|sql|json|toml|ya?ml)$/.test(extension)) {
    return { icon: "file-code", tone: "code" };
  }
  if (/^(png|jpe?g|gif|webp|svg|bmp|ico|avif|tiff?)$/.test(extension)) return { icon: "image", tone: "image" };
  if (/^(zip|7z|rar|tar|gz|bz2|xz|zst|cab|iso|tgz|tbz2?|txz|tzst|jar|apk|deb|rpm|cpio|lha|lzh|xar|ar|z|lzma)$/.test(extension)) return { icon: "archive", tone: "archive" };
  return { icon: "file", tone: "file" };
}

// The tab owns its scan summary even while a child comparison is on screen.
// A rescan gets a new summary and therefore cannot reuse obsolete row IDs.
const marksByScan = new WeakMap<FolderSummary, FolderMarks>();

class FolderMarks {
  private ids = new Set<number>();
  private listeners = new Set<() => void>();
  snapshot = (): ReadonlySet<number> => this.ids;
  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => { this.listeners.delete(listener); };
  };
  private publish(ids: Set<number>) {
    this.ids = ids;
    for (const listener of this.listeners) listener();
  }
  toggle(id: number) {
    const next = new Set(this.ids);
    if (!next.delete(id)) next.add(id);
    this.publish(next);
  }
  remove(opened: readonly number[]) {
    if (!opened.length) return;
    const next = new Set(this.ids);
    for (const id of opened) next.delete(id);
    this.publish(next);
  }
  clear() { this.publish(new Set()); }
}

export function marksForScan(summary: FolderSummary) {
  let marks = marksByScan.get(summary);
  if (!marks) {
    marks = new FolderMarks();
    marksByScan.set(summary, marks);
  }
  return marks;
}

export type FolderPage = { rows: FolderNode[]; total: number; next: number | null };
// Wire order of ccmp_fs::FileState::filter_index.
export const folderStates = ["same", "modified", "new", "missing", "error", "type-conflict"] as const;
export type FolderState = typeof folderStates[number];
const rowPriority = ["error", "type-conflict", "modified", "new", "missing", "same-filtered"] as const;

export function folderRowState(states: FileState[], sides: number): FileState {
  return rowPriority.find(candidate => states.some((state, side) =>
    side < sides && state === candidate)) ?? "same";
}
export const allFolderStates = (1 << folderStates.length) - 1;

export function folderStateMask(visible: ReadonlySet<FolderState>): number {
  return folderStates.reduce((bits, state, index) => visible.has(state) ? bits | (1 << index) : bits, 0);
}

type Row = { node: FolderNode; depth: number } | { node: null; parent: number; offset: number; depth: number };

export function createFolderPages(summary: FolderSummary, visible: Set<FolderState>) {
  const mask = folderStateMask(visible);
  const pages = new Map<number, FolderPage>();
  if (mask === allFolderStates) {
    pages.set(summary.root, {
      rows: summary.children,
      total: summary.child_count,
      next: summary.child_count > summary.children.length ? summary.children.length : null,
    });
  }
  return { visible, mask, pages, initialErrors: new Set<number>(), inFlight: null as number | null };
}

export function missingFolderPage(query: ReturnType<typeof createFolderPages>, root: number,
  flat: boolean, expanded: ReadonlySet<number>, rows: readonly Row[]): number | undefined {
  const needsPage = (id: number) => !query.pages.has(id) && !query.initialErrors.has(id);
  if (!query.mask) return;
  if (needsPage(root)) return root;
  if (!flat) {
    return rows.find(({ node }) => node?.is_dir && expanded.has(node.id) && needsPage(node.id))?.node?.id;
  }
}

export function folderRows(pages: ReadonlyMap<number, FolderPage>, root: number, flat: boolean,
  sides: number, expanded: ReadonlySet<number>, visible: ReadonlySet<Exclude<FileState, "same-filtered">>): Row[] {
  const out: Row[] = [];
  if (!visible.size) return out;
  const mask = folderStateMask(visible);
  function walk(parent: number, depth: number) {
    const page = pages.get(parent);
    if (!page) return;
    for (const node of page.rows) {
      if (!flat && node.is_dir) {
        // An older backend has no subtree summary. Keep its ancestors traversable.
        if (node.tree_states !== undefined && !(node.tree_states & mask)) continue;
      } else if (!node.states.some((state, side) =>
        side < sides && visible.has(state === "same-filtered" ? "same" : state))) continue;
      out.push({ node, depth });
      if (!flat && node.is_dir && expanded.has(node.id)) walk(node.id, depth + 1);
    }
    if (page.next !== null) out.push({ node: null, parent, offset: page.next, depth });
  }
  walk(root, 0);
  return out;
}

export function fileSides(node: FolderNode): number[] {
  return node.entries.flatMap((entry, side) => entry?.kind === "file" ? [side] : []);
}

export function opensDirectory(node: FolderNode, side: number | null) {
  const entry = side === null ? node.entries.find(entry => entry != null) : node.entries[side];
  return node.is_dir && (!entry || entry.kind === "directory");
}

export function folderMarkSide(node: FolderNode) {
  const files = fileSides(node);
  return files.length >= 2 ? files[0] : node.is_dir ? -1 : node.entries.findIndex(entry => entry != null);
}

export function displayEntry(node: FolderNode, side: number | null) {
  if (side === null || !node.entries[side] || !node.side_paths) {
    return { name: node.name, path: node.path };
  }
  const path = node.side_paths[side] ?? node.path;
  return { name: path.slice(path.lastIndexOf("/") + 1), path };
}
