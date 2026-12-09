import assert from 'node:assert/strict';
import { test } from 'node:test';
import { EditorSelection, EditorState, Text, Transaction } from '@codemirror/state';
import { history, redo, undo, undoDepth } from '@codemirror/commands';
import { lineBlockEdit, lineBlockTransaction, wholeFileTransaction } from '../src/blockEdits.ts';

const text = value => Text.of(value.split('\n'));

test('copying a change in either direction restores the target selection and its direction on replay', () => {
  for (const [oldLine, newLine] of [['新值', '待替换'], ['待替换', '新值']]) {
    const original = `标题🧪\n${oldLine}\n末行\n`;
    const copied = `标题🧪\n${newLine}\n末行\n`;
    const selection = doc => [doc.indexOf('末行') + 2, doc.indexOf('末行')];
    let state = EditorState.create({
      doc: original, selection: EditorSelection.single(...selection(original)), extensions: [history()],
    });
    const target = { get state() { return state; }, dispatch(tr) { state = tr.state; } };
    const range = () => [state.selection.main.anchor, state.selection.main.head];
    const edit = lineBlockEdit(text(copied), [1, 2], state.doc, [1, 2]);
    target.dispatch(state.update(lineBlockTransaction(edit)));
    assert.deepEqual(range(), Array(2).fill(copied.indexOf('末行')));
    assert.ok(undo(target));
    assert.deepEqual(range(), selection(original));
    assert.ok(redo(target));
    assert.deepEqual(range(), selection(copied));
  }
});

for (const [name, copy] of [
  ['change block', (source, target) => lineBlockTransaction(lineBlockEdit(source, [1, 2], target, [1, 2]))],
  ['whole file', wholeFileTransaction],
]) {
  test(`${name} copy undoes separately from adjacent typing`, () => {
    const original = '标题🧪\n';
    const copied = `${original}甲`;
    for (const priorInput of ['', '乙']) {
      let state = EditorState.create({ doc: original, extensions: [history()] });
      const target = { get state() { return state; }, dispatch(tr) { state = tr.state; } };
      const dispatch = (spec, time) => target.dispatch(state.update(spec, { annotations: Transaction.time.of(time) }));
      const type = (value, time) => dispatch({
        changes: { from: state.doc.length, insert: value }, userEvent: 'input.type',
      }, time);
      if (priorInput) type(priorInput, 10_000);
      dispatch(copy(text(copied), state.doc), 10_020);
      type('丙', 10_040);

      assert.equal(undoDepth(state), priorInput ? 3 : 2);
      assert.ok(undo(target));
      assert.equal(state.doc.toString(), copied);
      assert.ok(undo(target));
      assert.equal(state.doc.toString(), `${original}${priorInput}`);
      assert.ok(redo(target));
      assert.equal(state.doc.toString(), copied);
      assert.ok(redo(target));
      assert.equal(state.doc.toString(), `${copied}丙`);
    }
  });
}

test('whole copy focuses the start and keeps CodeMirror undo and redo selections', () => {
  const source = text('源🧪\n第三行\n');
  for (const [anchor, head, redoAnchor, redoHead] of [
    [1, 5, source.length, 0], [5, 1, 0, source.length], [0, 0, 0, 0], [3, 3, source.length, source.length],
  ]) {
    let state = EditorState.create({ doc: 'abc🧪剩余', selection: EditorSelection.single(anchor, head), extensions: [history()] });
    const target = { get state() { return state; }, dispatch(tr) { state = tr.state; } };
    const range = () => [state.selection.main.anchor, state.selection.main.head];
    target.dispatch(state.update(wholeFileTransaction(source, state.doc)));
    assert.deepEqual(range(), [0, 0]);
    assert.ok(state.doc.eq(source));
    assert.ok(undo(target));
    assert.equal(state.doc.toString(), 'abc🧪剩余');
    assert.deepEqual(range(), [anchor, head]);
    assert.ok(redo(target));
    assert.deepEqual(range(), [redoAnchor, redoHead]);
    const depth = undoDepth(state);
    const identical = state.update(wholeFileTransaction(text(state.doc.toString()), state.doc));
    assert.equal(identical.docChanged, false);
    target.dispatch(identical);
    assert.deepEqual(range(), [0, 0]);
    assert.equal(undoDepth(state), depth);
  }
});
const apply = (source, sourceRange, target, targetRange) => {
  const edit=lineBlockEdit(text(source), sourceRange, text(target), targetRange);
  return target.slice(0,edit.from)+edit.insert.toString()+target.slice(edit.to);
};

test('block copying handles final newlines, EOF insertion, deletion and Unicode offsets', () => {
  assert.equal(apply('a\nkeep\n新增🧪',[2,3],'a\nkeep',[2,2]),'a\nkeep\n新增🧪');
  assert.equal(apply('a\nkeep',[2,2],'a\nkeep\n新增🧪',[2,3]),'a\nkeep');
  assert.equal(apply('a\n',[1,2],'a',[1,1]),'a\n');
  assert.equal(apply('a',[1,1],'a\n',[1,2]),'a');
  assert.equal(apply('头😀\n新内容\n末尾',[1,2],'头😀\n旧内容\n末尾',[1,2]),'头😀\n新内容\n末尾');
});

test('line-block edits agree with an independent line-array splice for all small ranges', () => {
  const samples=['','a','a\n','\n','a\n\nb','甲🧪\n乙\n','one\ntwo\nthree'];
  for(const source of samples) for(const target of samples) {
    const a=source.split('\n'),b=target.split('\n');
    for(let s=0;s<=a.length;s++) for(let e=s;e<=a.length;e++) {
      for(let t=0;t<=b.length;t++) for(let u=t;u<=b.length;u++) {
        const expected=[...b.slice(0,t),...a.slice(s,e),...b.slice(u)].join('\n');
        assert.equal(apply(source,[s,e],target,[t,u]),expected,JSON.stringify({source,target,s,e,t,u}));
      }
    }
  }
});

test('invalid block coordinates are rejected before an edit can be generated', () => {
  assert.throws(()=>lineBlockEdit(text('a'),[0,2],text('b'),[0,1]),RangeError);
  assert.throws(()=>lineBlockEdit(text('a'),[0,1],text('b'),[-1,0]),RangeError);
});
