export function zoomImagePane(levels: [number, number], side: 0 | 1, percent: number, synced: boolean): [number, number] {
  const value = Math.min(800, Math.max(10, percent));
  if (synced) return [value, value];
  const next: [number, number] = [...levels];
  next[side] = value;
  return next;
}
