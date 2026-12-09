import { isolateHistory } from "@codemirror/commands";
import { Text, type TransactionSpec } from "@codemirror/state";
import type { LineRange } from "./changeLayout";

const lineFeed = Text.of(["", ""]);

export function wholeFileTransaction(source: Text, target: Text): TransactionSpec {
  const selection = { anchor: 0 };
  if (source.eq(target)) return { selection, scrollIntoView: true };
  return {
    changes: { from: 0, to: target.length, insert: source },
    selection,
    annotations: isolateHistory.of("full"),
    scrollIntoView: true,
  };
}

/** Splice logical lines while retaining separators outside the selected block.
 * Editor offsets are UTF-16 code units, including when a line contains emoji.
 */
export function lineBlockEdit(source: Text, sourceRange: LineRange, target: Text, targetRange: LineRange) {
  const [sourceStart, sourceEnd] = sourceRange;
  const [targetStart, targetEnd] = targetRange;
  for (const [doc, start, end] of [[source, sourceStart, sourceEnd], [target, targetStart, targetEnd]] as const) {
    if (!Number.isInteger(start) || !Number.isInteger(end) || start < 0 || end < start || end > doc.lines) {
      throw new RangeError("Change block is outside the current document");
    }
  }
  const startPos = (line: number) => line === target.lines ? target.length : target.line(line + 1).from;
  let from = startPos(targetStart);
  const to = startPos(targetEnd);
  let insert = Text.empty;
  if (sourceEnd > sourceStart) {
    insert = source.slice(source.line(sourceStart + 1).from, source.line(sourceEnd).to);
    if (targetStart === target.lines) insert = lineFeed.append(insert);
    if (targetEnd < target.lines) insert = insert.append(lineFeed);
  } else if (targetEnd === target.lines && targetStart > 0 && targetEnd > targetStart) {
    // Removing the final logical line also removes its preceding separator.
    from -= 1;
  }
  return { from, to, insert };
}

export function lineBlockTransaction(edit: ReturnType<typeof lineBlockEdit>, scrollIntoView = true): TransactionSpec {
  return {
    changes: edit,
    selection: { anchor: edit.from + edit.insert.length },
    annotations: isolateHistory.of("full"),
    scrollIntoView,
  };
}
