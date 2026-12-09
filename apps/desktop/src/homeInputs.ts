import type { SlotKind, StartMode } from "./HomeComposer";

export class HomeIntake {
  private generation = 0;
  private tail = Promise.resolve();

  ticket() {
    const generation = this.generation;
    return () => this.generation === generation;
  }

  invalidate() {
    this.generation++;
    this.tail = Promise.resolve();
  }

  enqueue(check: (current: () => boolean, last: () => boolean) => Promise<void>) {
    const current = this.ticket();
    const next: Promise<void> = this.tail.then(() => current() ? check(current, () => this.tail === tail) : undefined);
    const tail = next.catch(() => {});
    this.tail = tail;
    return next;
  }
}

export function slotFamily(kind: SlotKind, mode: StartMode): "file" | "tree" | "folder" | "archive" | "image" | "comparison" {
  if ((mode === "hex" || mode === "text" || mode === "merge") && kind !== "folder" && kind !== "missing") return "file";
  if (kind === "folder" || kind === "archive") return mode === "auto" ? kind : "tree";
  if (kind === "comparison") return "comparison";
  return kind === "image" ? "image" : "file";
}

// Validate partial selections too, so an incompatible first drop or mode
// switch can be corrected before choosing the remaining inputs.
export function composeModeError(kinds: SlotKind[], mode: StartMode) {
  const families = kinds.map(kind => slotFamily(kind, mode));
  const family = families[0];
  if (families.some(value => value !== family)) return "Pick items of the same kind";
  if (family && (family === "comparison" || kinds.includes("missing")
    || (mode === "image" && family !== "image")
    || (mode === "tree" && family !== "tree")
    || ((mode === "text" || mode === "hex" || mode === "merge") && family !== "file"))) {
    return "The inputs do not match this comparison mode";
  }
  if (kinds.length > 2 && (mode === "hex" || family === "image")) return "This mode takes two inputs.";
  return null;
}

// The middle slot becomes the result file in a three-way merge.
export function inputTargets(slots: readonly unknown[], start: number | null, count: number, mode: StartMode = "auto"): number[] {
  // The pointer locates a single input. A batch keeps its file order and
  // fills vacancies even when it was dropped on an occupied card.
  if (count > 1) start = null;
  const order = count === 2 && slots.every(slot => slot === null) ? [0, 2, 1] : [0, 1, 2];
  if (start !== null && !order.includes(start)) return [];
  if (start !== null) return [start, ...order.filter(i => i !== start)].slice(0, count);
  const empty = order.filter(i => slots[i] === null);
  if (empty.length < count && count >= 2) {
    // Replace an existing pair in its outer slots, leaving the result empty.
    if (count === 2 && mode !== "merge" && slots[1] === null) return [0, 2];
    return order.slice(0, count);
  }
  return empty.slice(0, count);
}
