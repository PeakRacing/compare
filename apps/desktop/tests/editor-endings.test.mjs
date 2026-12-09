import assert from 'node:assert/strict';
import { test } from 'node:test';
import { history, redo, undo, undoDepth } from '@codemirror/commands';
import { EditorState, Transaction } from '@codemirror/state';
import { lineBlockEdit, lineBlockTransaction, wholeFileTransaction } from '../src/blockEdits.ts';
import { editorEdits, endingCopyTransaction, endingHistoryRequest, lineEndingHistory, resyncEditor } from '../src/editorEndings.ts';

function editor(doc) {
  const view = {
    state: EditorState.create({ doc, extensions: [history(), lineEndingHistory] }),
    dispatch(transaction) {
      view.state = transaction.state;
      view.change = editorEdits(transaction);
    },
  };
  return view;
}

test('a committed merge keeps its ending receipt without sending the initial edit again', () => {
  const before = '头🧪\n尾';
  const receipt = {
    docId: 1, formatVersion: 1, changes: [],
    copy: {
      version: 1, start: 0, before: ['lf'], after: ['crlf'],
      original: { eol: 'lf', mixedEol: false }, result: { eol: 'crlf', mixedEol: false },
    },
  };
  for (const after of [before, '头🧪\n新尾']) {
    const view = editor(before);
    view.dispatch(view.state.update({ selection: { anchor: 3, head: 1 } }));
    view.dispatch(resyncEditor(view.state, after, receipt));
    assert.equal(view.change, undefined);
    assert.equal(view.state.doc.toString(), after);
    assert.equal(undoDepth(view.state), 1);
    assert.ok(undo(view));
    assert.equal(view.state.doc.toString(), before);
    assert.equal(view.state.selection.main.anchor, 3);
    assert.equal(view.state.selection.main.head, 1);
    assert.deepEqual(endingHistoryRequest(view.change), { kind: 'replay', edits: [{ receipt, undo: true }] });
    assert.ok(redo(view));
    assert.equal(view.state.doc.toString(), after);
    assert.deepEqual(endingHistoryRequest(view.change), { kind: 'replay', edits: [{ receipt, undo: false }] });
  }
});

test('grouped undo uses late receipts in reverse order and redo replays them forward', () => {
  const input = '头🧪\n甲\n\n乙\n';
  const view = editor(input);
  const from = '头🧪\n甲'.length;
  const captures = [];
  for (let i = 0; i < 2; i++) {
    view.dispatch(view.state.update({
      changes: { from, to: from + 1 },
      userEvent: 'delete.forward',
      annotations: Transaction.time.of(i + 1),
    }));
    assert.deepEqual(view.change.edits, [{ from, to: from + 1, insert: '' }]);
    assert.deepEqual(endingHistoryRequest(view.change), { kind: 'capture' });
    captures.push(view.change.capture);
  }
  assert.equal(undoDepth(view.state), 1);
  assert.equal(view.state.doc.toString(), '头🧪\n甲乙\n');
  assert.equal(undo(view), true);
  const undoChange = view.change;
  assert.equal(view.state.doc.toString(), input);
  assert.deepEqual(undoChange.edits, [{ from, to: from, insert: '\n\n' }]);
  assert.equal(endingHistoryRequest(undoChange), undefined);

  const receipts = ['lf', 'cr'].map((removed) => ({
    docId: 1, formatVersion: 1, changes: [{ start: 1, removed: [removed], added: 0 }],
  }));
  captures.forEach((slot, i) => { slot.receipt = receipts[i]; });
  assert.deepEqual(endingHistoryRequest(undoChange), {
    kind: 'replay', edits: receipts.toReversed().map((receipt) => ({ receipt, undo: true })),
  });

  assert.equal(redo(view), true);
  assert.equal(view.state.doc.toString(), '头🧪\n甲乙\n');
  assert.deepEqual(endingHistoryRequest(view.change), {
    kind: 'replay', edits: receipts.map((receipt) => ({ receipt, undo: false })),
  });
});

test('plain typing sends only text and a bulk resync is its own undoable change', () => {
  const view = editor('甲🧪\n乙');
  view.dispatch(view.state.update({ changes: { from: 1, insert: '字' }, userEvent: 'input.type' }));
  assert.deepEqual(view.change.edits, [{ from: 1, to: 1, insert: '字' }]);
  assert.equal(endingHistoryRequest(view.change), undefined);
  const sameText = resyncEditor(view.state, '甲字🧪\n乙');
  assert.equal(sameText.docChanged, false);
  view.dispatch(sameText);
  assert.equal(undoDepth(view.state), 1);
  const synchronized = resyncEditor(view.state, '新文件\n第一行\n尾');
  view.dispatch(synchronized);
  assert.equal(view.change, undefined);
  assert.equal(undoDepth(view.state), 2);
  assert.equal(undo(view), true);
  assert.equal(view.state.doc.toString(), '甲字🧪\n乙');
  assert.deepEqual(endingHistoryRequest(view.change), { kind: 'capture' });
  assert.equal(undo(view), true);
  assert.equal(view.state.doc.toString(), '甲🧪\n乙');
});

test('a separator-only copy is a separate undo and redo transaction', () => {
  const view = editor('甲🧪\n乙\n');
  const receipt = {
    docId: 1, formatVersion: 1, changes: [],
    copy: {
      version: 2, start: 0, before: ['crlf'], after: ['lf'],
      original: { eol: 'crlf', mixedEol: false }, result: { eol: 'crlf', mixedEol: true },
    },
  };
  view.dispatch(view.state.update({ changes: { from: 0, insert: '字' }, userEvent: 'input.type' }));
  view.dispatch(view.state.update(endingCopyTransaction(receipt)));
  assert.deepEqual(view.change.edits, []);
  assert.deepEqual(endingHistoryRequest(view.change), { kind: 'copy', receipt });
  assert.equal(undoDepth(view.state), 2);
  assert.equal(undo(view), true);
  assert.equal(view.state.doc.toString(), '字甲🧪\n乙\n');
  assert.deepEqual(endingHistoryRequest(view.change), { kind: 'replay', edits: [{ receipt, undo: true }] });
  assert.equal(redo(view), true);
  assert.deepEqual(endingHistoryRequest(view.change), { kind: 'replay', edits: [{ receipt, undo: false }] });
  assert.deepEqual(view.change.edits, []);
});

test('a strict block copy sends text and separators through one history event', () => {
  const original = '头🧪\n旧🙂\n尾';
  const result = '头🧪\n新🧪\n新增\n尾';
  const view = editor(original);
  const source = EditorState.create({ doc: result }).doc;
  const copy = lineBlockEdit(source, [1, 3], view.state.doc, [1, 2]);
  const receipt = {
    docId: 1, formatVersion: 1, changes: [],
    copy: {
      version: 1, start: 1, before: ['crlf'], after: ['lf', 'cr'],
      original: { eol: 'crlf', mixedEol: false }, result: { eol: 'crlf', mixedEol: true },
    },
  };
  view.dispatch(view.state.update(endingCopyTransaction(receipt, lineBlockTransaction(copy))));
  assert.equal(view.state.doc.toString(), result);
  assert.deepEqual(view.change.edits, [{ from: copy.from, to: copy.to, insert: '新🧪\n新增\n' }]);
  assert.deepEqual(endingHistoryRequest(view.change), { kind: 'copy', receipt });

  const at = view.state.selection.main.head;
  view.dispatch(view.state.update({ changes: { from: at, insert: 'Z' }, userEvent: 'input.type' }));
  assert.equal(undoDepth(view.state), 2);
  assert.equal(undo(view), true);
  assert.equal(view.state.doc.toString(), result);
  assert.equal(undo(view), true);
  assert.equal(view.state.doc.toString(), original);
  assert.deepEqual(endingHistoryRequest(view.change), { kind: 'replay', edits: [{ receipt, undo: true }] });
  assert.equal(redo(view), true);
  assert.equal(view.state.doc.toString(), result);
  assert.deepEqual(endingHistoryRequest(view.change), { kind: 'replay', edits: [{ receipt, undo: false }] });
});

test('a strict whole-file copy starts at the top and undoes the original selection and format', () => {
  const original = '头🧪\n甲\n尾\n';
  for (const result of [original, '头🧬\n新\n新增\n尾']) {
    const view = editor(original);
    const source = EditorState.create({ doc: result }).doc;
    view.dispatch(view.state.update({ selection: { anchor: 3, head: 1 } }));
    const receipt = {
      docId: 1, formatVersion: 1, changes: [],
      copy: {
        version: 1, start: 0, before: ['lf', 'lf', 'lf'], after: ['crlf', 'cr', 'lf'],
        original: { eol: 'lf', mixedEol: false }, result: { eol: 'lf', mixedEol: true },
      },
    };
    view.dispatch(view.state.update(endingCopyTransaction(receipt, wholeFileTransaction(source, view.state.doc))));
    assert.equal(view.state.doc.toString(), result);
    assert.equal(view.state.selection.main.head, 0);
    assert.deepEqual(view.change.edits, result === original ? [] : [{ from: 0, to: original.length, insert: result }]);
    assert.deepEqual(endingHistoryRequest(view.change), { kind: 'copy', receipt });
    assert.equal(undoDepth(view.state), 1);
    assert.ok(undo(view));
    assert.equal(view.state.doc.toString(), original);
    assert.equal(view.state.selection.main.anchor, 3);
    assert.equal(view.state.selection.main.head, 1);
    assert.deepEqual(endingHistoryRequest(view.change), { kind: 'replay', edits: [{ receipt, undo: true }] });
    assert.ok(redo(view));
    assert.equal(view.state.doc.toString(), result);
    assert.deepEqual(endingHistoryRequest(view.change), { kind: 'replay', edits: [{ receipt, undo: false }] });
  }
});
