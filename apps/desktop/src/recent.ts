export type RecentKind = "pair" | "triple" | "folder" | "vc" | "image" | "binary";

export interface RecentEntry {
  kind: RecentKind;
  paths: string[];
  at: number;
  forceText?: boolean;
  encodings?: (string | null)[];
}

export const RECENT_LIMIT = 10;
export const DECODERS = ["auto", "UTF-8", "UTF-16LE", "UTF-16BE", "UTF-32LE", "UTF-32BE", "GB2312", "EUC-CN", "GB18030", "Big5", "Shift_JIS", "windows-1252"];

export function recentKey(entry: RecentEntry): string {
  return JSON.stringify([entry.kind, ...entry.paths]);
}

export function makeRecent(
  kind: RecentKind, paths: string[], at: number,
  encodings: unknown = undefined, forceText: unknown = false,
): RecentEntry {
  const entry: RecentEntry = { kind, paths, at };
  if (kind === "pair" && forceText === true) entry.forceText = true;
  if ((kind === "pair" || kind === "triple") && Array.isArray(encodings) && encodings.length === paths.length
      && encodings.every(label => label === null || DECODERS.includes(label))) {
    const choices = encodings.map(label => label === "auto" ? null : label);
    if (choices.some(Boolean)) entry.encodings = choices;
  }
  return entry;
}

export function parseRecent(stored: string): RecentEntry[] {
  const items: unknown = JSON.parse(stored);
  if (!Array.isArray(items)) return [];
  const entries: RecentEntry[] = [];
  const seen = new Set<string>();
  for (const item of items) {
    if (!item || !Array.isArray(item.paths) || !item.paths.every((p: unknown) => typeof p === "string" && p.length > 0)) continue;
    const count = item.paths.length;
    switch (item.kind) {
      case "vc": if (count !== 1) continue; break;
      case "triple": if (count !== 3) continue; break;
      case "folder": if (count !== 2 && count !== 3) continue; break;
      case "pair": case "image": case "binary": if (count !== 2) continue; break;
      default: continue;
    }
    const entry = makeRecent(item.kind, item.paths, Number.isFinite(item.at) ? item.at : 0, item.encodings, item.forceText);
    const key = recentKey(entry);
    if (seen.has(key)) continue;
    seen.add(key);
    entries.push(entry);
    if (entries.length === RECENT_LIMIT) break;
  }
  return entries;
}
