import { invertedEffects, isolateHistory } from "@codemirror/commands";
import { Annotation, StateEffect, type ChangeSet, type EditorState, type Transaction, type TransactionSpec } from "@codemirror/state";
import type { Edit } from "./diff";

type LineEnding = "lf" | "crlf" | "cr";

export interface EndingFormat {
  eol: LineEnding;
  mixedEol: boolean;
}

export interface EndingReceipt {
  docId: number;
  formatVersion: number;
  changes: readonly { start: number; removed: readonly LineEnding[]; added: number }[];
  copy?: { version: number; start: number; before: readonly LineEnding[]; after: readonly LineEnding[]; original: EndingFormat; result: EndingFormat };
}

interface ReceiptSlot {
  receipt?: EndingReceipt;
}

interface EndingReplay {
  slot: ReceiptSlot;
  undo: boolean;
}

export interface EditorEdits {
  edits: Edit[];
  capture?: ReceiptSlot;
  replay?: EndingReplay[];
  copy?: EndingReceipt;
}

const restoreEndings = StateEffect.define<EndingReplay>();
const captureSlots = new WeakMap<Transaction, ReceiptSlot>();
const documentResync = Annotation.define<boolean>();
const copyEndings = Annotation.define<EndingReceipt>();

export function endingCopyTransaction(receipt: EndingReceipt, change?: TransactionSpec): TransactionSpec {
  return { ...change, annotations: [copyEndings.of(receipt), isolateHistory.of("full")] };
}

export function resyncEditor(state: EditorState, text: string, endings?: EndingReceipt): Transaction {
  const replacement = state.toText(text);
  const annotations: Annotation<unknown>[] = [documentResync.of(true), isolateHistory.of("full")];
  if (endings) annotations.push(copyEndings.of(endings));
  return state.update({
    changes: replacement.eq(state.doc) ? undefined : { from: 0, to: state.doc.length, insert: replacement },
    annotations,
  });
}

function replayEffects(transaction: Transaction): EndingReplay[] {
  const replay: EndingReplay[] = [];
  for (const effect of transaction.effects) {
    if (effect.is(restoreEndings)) replay.push(effect.value);
  }
  return replay;
}

export const lineEndingHistory = invertedEffects.of((transaction) => {
  const replay = replayEffects(transaction);
  if (replay.length) {
    return replay.reverse().map(({ slot, undo }) => restoreEndings.of({ slot, undo: !undo }));
  }
  const copy = transaction.annotation(copyEndings);
  if (copy) return [restoreEndings.of({ slot: { receipt: copy }, undo: true })];
  if (!transaction.docChanged || transaction.annotation(documentResync)) return [];

  let structural = false;
  transaction.changes.iterChanges((from, to, _newFrom, _newTo, inserted) => {
    if (structural || (from === to && inserted.lines === 1)) return;
    const doc = transaction.startState.doc;
    const removedLines = from === to ? 0 : doc.lineAt(to).number - doc.lineAt(from).number;
    structural = removedLines !== inserted.lines - 1;
  });
  if (!structural) return [];
  const slot: ReceiptSlot = {};
  captureSlots.set(transaction, slot);
  return [restoreEndings.of({ slot, undo: true })];
});

function textEdits(changes: ChangeSet): Edit[] {
  const edits: Edit[] = [];
  changes.iterChanges((from, to, _newFrom, _newTo, inserted) => {
    edits.push({ from, to, insert: inserted.toString() });
  });
  return edits;
}

/** Send transactions in order. CodeMirror can combine several receipts in one undo. */
export function editorEdits(transaction: Transaction): EditorEdits | undefined {
  if (transaction.annotation(documentResync)) return undefined;
  const replay = replayEffects(transaction);
  const copy = transaction.annotation(copyEndings);
  if (!transaction.docChanged && !replay.length && !copy) return undefined;
  return {
    edits: textEdits(transaction.changes),
    capture: captureSlots.get(transaction),
    replay: replay.length ? replay : undefined,
    copy,
  };
}

/** Call after preceding IPC edits complete, so a quick undo sees their receipts. */
export function endingHistoryRequest(change: EditorEdits) {
  if (change.copy) return { kind: "copy", receipt: change.copy } as const;
  if (change.capture) return { kind: "capture" } as const;
  const edits = change.replay?.flatMap(({ slot, undo }) => slot.receipt ? [{ receipt: slot.receipt, undo }] : []);
  return edits?.length ? { kind: "replay", edits } as const : undefined;
}
