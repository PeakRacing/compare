export type LineRange = readonly [number, number];

export interface GutterChange {
  index: number;
  kind: string;
  left: LineRange;
  right: LineRange;
}

export function changeNeighbors(
  count: number,
  spanAt: (index: number) => LineRange,
  cursorLine: number,
  lastLine: number,
  selected: number,
): readonly [number, number, number] {
  const around = (index: number) => [index - 1, index, index + 1 < count ? index + 1 : -1] as const;
  if (selected >= 0 && selected < count) return around(selected);
  let lower = 0;
  let upper = count;
  while (lower < upper) {
    const middle = (lower + upper) >>> 1;
    if (Math.min(spanAt(middle)[0], lastLine) <= cursorLine) lower = middle + 1;
    else upper = middle;
  }
  const previous = lower - 1;
  if (previous >= 0) {
    const [start, end] = spanAt(previous);
    const atChange = start === end ? Math.min(start, lastLine) === cursorLine : cursorLine < end;
    if (atChange) return around(previous);
  }
  return [previous, -1, lower < count ? lower : -1];
}

/** Both line maps are monotonic. Include zero-length insert/delete anchors. */
export function visibleChangeIndices(
  changes: readonly GutterChange[],
  side: "left" | "right",
  from: number,
  to: number,
): number[] {
  let low = 0;
  let high = changes.length;
  while (low < high) {
    const mid = (low + high) >>> 1;
    if (changes[mid][side][1] < from) low = mid + 1;
    else high = mid;
  }
  const visible: number[] = [];
  for (let i = low; i < changes.length && changes[i][side][0] <= to; i++) visible.push(i);
  return visible;
}

/** Keep hit targets apart when a short line or an empty anchor is near an edge. */
export function placeChangeButtons(
  anchors: readonly { index: number; y: number }[],
  top: number,
  bottom: number,
  height = 24,
): { index: number; y: number }[] {
  if (bottom - top < height) return [];
  const result: { index: number; y: number }[] = [];
  for (const anchor of anchors) {
    const min = result.length ? result[result.length - 1].y + height + 2 : top;
    const y = Math.max(min, Math.min(bottom - height, anchor.y - height / 2));
    if (y + height <= bottom) result.push({ index: anchor.index, y });
  }
  return result;
}
