import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { cursorMatchingBracket, cursorSyntaxLeft, cursorSyntaxRight, deleteCharBackward, deleteCharForward, deleteGroupBackward, deleteGroupForward, history, indentSelection, insertNewlineAndIndent, redo, selectParentSyntax, selectSyntaxLeft, selectSyntaxRight, undo } from '@codemirror/commands';
import { Direction, EditorView } from '@codemirror/view';
import { EditorSelection, EditorState } from '@codemirror/state';
import { forceParsing } from '@codemirror/language';
import { loadLanguageFor } from '../src/editorLanguage.ts';
import { performanceMode } from '../src/editorOptions.ts';
import { blankBelowSelection } from '../src/editorNewline.ts';

test('Blank below preserves text across blank first lines, multiple selections, and undo', () => {
  const doc = '  \n\t保留🧪正文\n末行';
  const original = EditorSelection.create([
    EditorSelection.range(doc.indexOf('正'), 1), EditorSelection.cursor(doc.length),
  ], 1);
  let state = EditorState.create({ doc, selection: original, extensions: [history(), EditorState.allowMultipleSelections.of(true)] });
  const target = { get state() { return state; }, dispatch(transaction) { state = transaction.state; } };
  assert.ok(blankBelowSelection(target));
  const after = '  \n\t保留🧪正文\n    \n末行\n';
  assert.equal(state.doc.toString(), after);
  assert.equal(state.selection.main.head, after.length);
  assert.equal(state.selection.ranges[0].head, after.indexOf('末') - 1);
  assert.ok(undo(target));
  assert.equal(state.doc.toString(), doc);
  assert.ok(state.selection.eq(original));
  assert.ok(redo(target));
  assert.equal(state.doc.toString(), after);
  const locked = EditorState.create({doc, selection: original, extensions: [EditorState.readOnly.of(true)]});
  assert.equal(blankBelowSelection({state: locked, dispatch() { assert.fail('read-only edit'); }}), false);
});

test('Large-file Enter and blank-below use the shared plain-text editing fixtures', () => {
  const rows = JSON.parse(readFileSync(new URL('../../../tests/fixtures/editor-large-newline.json', import.meta.url)));
  for (const { doc, anchor, head, tabSize, blank, after, caret } of rows) {
    let state = EditorState.create({ doc, selection: { anchor, head }, extensions: [EditorState.tabSize.of(tabSize)] });
    const command = blank ? blankBelowSelection : insertNewlineAndIndent;
    assert.ok(command({ state, dispatch(transaction) { state = transaction.state; } }));
    assert.equal(state.doc.toString(), after, doc);
    assert.equal(state.selection.main.head, caret, doc);
  }
  for (const prefix of ['x\n'.repeat(99_999), 'x'.repeat(4 * 1024 * 1024)]) {
    const doc = prefix + '{}';
    assert.ok(performanceMode({ byteLength: doc.length, lineCount: doc.split('\n').length }));
    let state = EditorState.create({ doc, selection: { anchor: doc.length - 1 } });
    insertNewlineAndIndent({ state, dispatch(transaction) { state = transaction.state; } });
    assert.equal(state.doc.sliceString(prefix.length), '{\n\n}');
    assert.equal(state.selection.main.head, doc.length);
  }
});

function syntaxView(doc, anchor, language, file) {
  let state = EditorState.create({ doc, selection: { anchor }, extensions: [language] });
  const view = {
    get state() { return state; },
    dispatch(tr) { state = tr.state ?? state.update(tr).state; },
    textDirectionAt() { return Direction.LTR; },
  };
  // These tests have no EditorView idle worker to finish a time-sliced parse.
  assert.ok(forceParsing(view, doc.length, 1000), file);
  return view;
}

test('Enter uses the start of a multi-line selection for syntax indentation', async () => {
  const cases = JSON.parse(readFileSync(new URL('../../../tests/fixtures/editor-multiline-enter.json', import.meta.url)));
  for (const { file, doc, from, to, after, caret } of cases) {
    const language = await loadLanguageFor(file);
    for (const [anchor, head] of [[from, to], [to, from]]) {
      const view = syntaxView(doc, anchor, language, file);
      view.dispatch({ selection: { anchor, head } });
      assert.ok(insertNewlineAndIndent(view), file);
      assert.equal(view.state.doc.toString(), after, file);
      assert.equal(view.state.selection.main.head, caret, file);
    }
  }
});

test('Character deletion and its undo use the shared Unicode fixtures', () => {
  const fixtures = JSON.parse(readFileSync(new URL('../../../tests/fixtures/editor-character-delete.json', import.meta.url)));
  for (const { key, doc, at, after, head } of fixtures) {
    let state = EditorState.create({ doc, selection: { anchor: at }, extensions: [history()] });
    const target = { get state() { return state; }, dispatch(transaction) { state = transaction.state; } };
    const command = key === 'delete' ? deleteCharForward : deleteCharBackward;
    const description = `${key} at ${at} in ${JSON.stringify(doc)}`;
    assert.ok(command(target), description);
    assert.equal(state.doc.toString(), after, description);
    assert.equal(state.selection.main.head, head, description);
    assert.ok(undo(target), description);
    assert.equal(state.doc.toString(), doc, description);
    assert.equal(state.selection.main.head, at, description);
    assert.ok(redo(target), description);
    assert.equal(state.doc.toString(), after, description);
    assert.equal(state.selection.main.head, head, description);
  }
});

test('Typing opening punctuation and deleting one side of a pair preserve surrounding text', async () => {
  for (const file of ['left.js', 'left.html', 'left.xml', 'left.tsx']) {
    const language = await loadLanguageFor(file);
    const prefix = '中文🧪\ncall';
    const view = syntaxView(prefix + '()\n尾', prefix.length + 1, language, file);
    assert.ok(deleteCharBackward(view));
    assert.equal(view.state.doc.toString(), prefix + ')\n尾', file);
    const empty = syntaxView('', 0, language, file);
    let expected = '';
    for (const ch of ['(', '[', '{', '"', "'"]) {
      const { state } = empty;
      const { from, to } = state.selection.main;
      const insert = () => state.update(state.replaceSelection(ch), { userEvent: 'input.type' });
      if (!state.facet(EditorView.inputHandler).some(handle => handle(empty, from, to, ch, insert))) {
        empty.dispatch(insert());
      }
      expected += ch;
      assert.equal(empty.state.doc.toString(), expected, file);
    }
  }
});

test('Word deletion uses the identifier punctuation of the loaded language', async () => {
  for (const [file, before, forward, after] of [
    ['script.R', 'fit <- data.frame|', false, 'fit <- |'],
    ['script.r', 'fit <- |data.frame', true, 'fit <- |'],
    ['Module.pm', 'my $counter|', false, 'my |'],
    ['run.pl', 'my |$counter', true, 'my |'],
    ['graph.jsonld', '$schema|', false, '|'],
    ['pane.vue', '<custom-panel|>', false, '<|>'],
    ['page.hbs', '<custom-panel|>', false, '<|>'],
    ['page.handlebars', '<custom-panel|>', false, '<|>'],
    ['sheet.gss', 'border-top|', false, 'border-|'],
  ]) {
    const view = syntaxView(before.replace('|', ''), before.indexOf('|'), await loadLanguageFor(file), file);
    assert.ok((forward ? deleteGroupForward : deleteGroupBackward)(view), file);
    assert.equal(view.state.doc.toString(), after.replace('|', ''), file);
    assert.equal(view.state.selection.main.head, after.indexOf('|'), file);
  }
});

test('Mixed-document word rules follow the caret through markup, code and template boundaries', async () => {
  const samples = JSON.parse(readFileSync(new URL('../../../tests/fixtures/editor-mixed-word-context.json', import.meta.url)));
  for (const { doc, cases } of samples) {
    for (const [file, spans] of Object.entries(cases)) {
      const view = syntaxView(doc, 0, await loadLanguageFor(file), file);
      const changes = [];
      for (let pos = 0; pos <= doc.length; pos++) {
        if (pos < doc.length && /[\uDC00-\uDFFF]/.test(doc[pos])) continue;
        const chars = view.state.languageDataAt('wordChars', pos).join('').replaceAll('_', '');
        if (changes.at(-1)?.[1] !== chars) changes.push([pos, chars]);
      }
      assert.deepEqual(changes, spans, file + ' ' + doc);
    }
  }
});

test('R bracket jumps respect backticks and string escapes', async () => {
  for (const file of ['model.R', 'model.r']) {
    const language = await loadLanguageFor(file);
    for (const [doc, pairs] of [
      ['(f(`a)b`, "x)", y))', [[0, 19], [2, 18], [5, 5], [12, 12], [18, 2], [19, 0]]],
      [String.raw`(f("a\)b(", 2))`, [[0, 15], [6, 6], [8, 8], [14, 2]]],
    ]) {
      for (const [start, end] of pairs) {
        const view = syntaxView(doc, start, language, file);
        assert.equal(cursorMatchingBracket(view), start !== end);
        assert.equal(view.state.selection.main.head, end);
      }
    }
  }
});

test('Bracket jumps follow the Clojure token type and the large-file language cutoff', async () => {
  const file = 'sample.clj';
  const language = await loadLanguageFor(file);
  const mixed = String.raw`(str \( "text)" \))`;
  for (const [start, end] of [[0, 19], [6, 18], [13, 13], [17, 7]]) {
    const view = syntaxView(mixed, start, language, file);
    assert.equal(cursorMatchingBracket(view), start !== end);
    assert.equal(view.state.selection.main.head, end);
  }
  for (const prefix of ['', 'x\n'.repeat(99_999), ' '.repeat(10 * 1024 * 1024) + '\n']) {
    const doc = prefix + '(")" x)';
    const large = performanceMode({ byteLength: doc.length, lineCount: doc.split('\n').length });
    const anchor = prefix.length;
    let state = EditorState.create({ doc, selection: { anchor }, extensions: large ? [] : [language] });
    const view = { get state() { return state; }, dispatch(tr) { state = tr.state; } };
    if (!large) assert.ok(forceParsing(view, doc.length, 1000));
    assert.ok(cursorMatchingBracket(view));
    assert.equal(state.selection.main.head, anchor + (prefix ? 3 : 7));
  }
});

test('C-family parent selections match the shared native fixtures', async () => {
  const cases = JSON.parse(readFileSync(new URL('../../../tests/fixtures/editor-c-family.json', import.meta.url)));
  for (const { files, doc, caret, parents } of cases) {
    for (const file of files) {
      const language = await loadLanguageFor(file);
      assert.ok(language, file);
      const pos = doc.indexOf(caret) + 1;
      const view = syntaxView(doc, pos, language, file);
      for (const expected of parents) {
        assert.ok(selectParentSyntax(view), file);
        const { from, to } = view.state.selection.main;
        assert.equal(doc.slice(from, to), expected, file);
      }
    }
  }
});

for (const grammar of ['sql', 'php', 'wast', 'stylesheet', 'sass', 'template-navigation', 'stream-navigation']) {
  test(`${grammar} navigation and extended selections match native UTF-16 fixtures`, () => testNavigation(grammar));
}

async function testNavigation(grammar) {
  const cases = JSON.parse(readFileSync(new URL(`../../../tests/fixtures/editor-${grammar}.json`, import.meta.url)));
  await assertNavigation(cases);
}

async function assertNavigation(cases) {
  for (const { file, doc, start, parents, left, right } of cases) {
    const language = await loadLanguageFor(file);
    assert.ok(language, file);
    for (const [command, expected] of [
      [selectParentSyntax, parents],
      [cursorSyntaxLeft, left.map(pos => [pos, pos])],
      [cursorSyntaxRight, right.map(pos => [pos, pos])],
      [selectSyntaxLeft, left.map(pos => [start, pos])],
      [selectSyntaxRight, right.map(pos => [start, pos])],
    ]) {
      const view = syntaxView(doc, start, language, file);
      for (const pair of expected) {
        assert.ok(command(view), file);
        const { anchor, head } = view.state.selection.main;
        assert.deepEqual([anchor, head], pair, file);
      }
      if (command === selectParentSyntax) assert.equal(command(view), false, file);
    }
  }
}

test('JSON-LD navigation observes the UTF-16 line limit', async () => {
  const language = await loadLanguageFor('long.jsonld');
  assert.ok(language);
  const beyondLimit = ' '.repeat(10_001);
  const cases = [
    ['an unstyled delimiter uses the last token slot', beyondLimit + '["@id","tail"]\n123', [10019]],
    ['only the first token past the limit is emitted', beyondLimit + '"@id""@type"\n123', [10006, 10017]],
    ['astral characters take two columns and adjacent strings merge', '"' + '🧪'.repeat(5000) + '""next"\n123', [10008, 10012]],
    ['the comment state crosses the truncated line', beyondLimit + '/* unterminated\n  comment */"after"', [10016, 10029, 10036]],
  ];
  for (const [label, doc, right] of cases) {
    const view = syntaxView(doc, 0, language, label);
    for (const stop of right) {
      assert.ok(cursorSyntaxRight(view), label);
      assert.deepEqual([view.state.selection.main.anchor, view.state.selection.main.head], [stop, stop], label);
    }
    assert.equal(cursorSyntaxRight(view), false, label);
  }
});

test('mixed template indentation matches the shared native fixtures', async () => {
  const cases = JSON.parse(readFileSync(new URL('../../../tests/fixtures/editor-template-indent.json', import.meta.url)));
  for (const [file, before, after] of cases) {
    const view = syntaxView(before, 0, await loadLanguageFor(file), file);
    view.dispatch({ selection: { anchor: 0, head: before.length } });
    assert.ok(indentSelection(view), file);
    assert.equal(view.state.doc.toString(), after, file);
  }
});

test('indented Sass line edits match the shared native fixtures', async () => {
  const cases = JSON.parse(readFileSync(new URL('../../../tests/fixtures/editor-sass-indent.json', import.meta.url)));
  const language = await loadLanguageFor('theme.sass');
  for (const [before, after] of cases.enter) {
    const view = syntaxView(before.replace('|', ''), before.indexOf('|'), language, 'theme.sass');
    assert.ok(insertNewlineAndIndent(view));
    assert.equal(view.state.doc.toString(), after.replace('|', ''), before);
    assert.equal(view.state.selection.main.head, after.indexOf('|'), before);
  }
  for (const [before, after] of cases.indent) {
    const view = syntaxView(before, 0, language, 'theme.sass');
    view.dispatch({ selection: { anchor: 0, head: before.length } });
    assert.ok(indentSelection(view));
    assert.equal(view.state.doc.toString(), after, before);
  }
});

test('Stream-language indentation matches the native keyboard fixtures', async () => {
  const cases = JSON.parse(readFileSync(new URL('../../../tests/fixtures/editor-stream-indent.json', import.meta.url)));
  await assertStreamIndentation(cases);
});

test('Legacy language navigation and indentation match the native editor', async () => {
  const fixture = JSON.parse(readFileSync(new URL('../../../tests/fixtures/editor-legacy-modes.json', import.meta.url)));
  await assertNavigation(fixture.navigation);
  await assertStreamIndentation(fixture.indentation);
});

async function assertStreamIndentation(cases) {
  for (const [kind, rows] of Object.entries(cases)) {
    for (const [file, before, after] of rows) {
      const doc = before.replace('§', '');
      const view = syntaxView(doc, Math.max(0, before.indexOf('§')), await loadLanguageFor(file), file);
      if (kind === 'enter' || kind === 'blank') {
        const command = kind === 'enter' ? insertNewlineAndIndent : blankBelowSelection;
        assert.ok(command(view));
        assert.equal(view.state.selection.main.head, after.indexOf('§'), before);
      } else {
        view.dispatch({ selection: { anchor: 0, head: doc.length } });
        assert.ok(indentSelection(view));
      }
      assert.equal(view.state.doc.toString(), after.replace('§', ''), before);
    }
  }
}

test('Languages with inherited indentation retain first-line whitespace on Enter', async () => {
  const files = JSON.parse(readFileSync(new URL('../../../tests/fixtures/editor-inherited-indent-files.json', import.meta.url)));
  for (const file of files) {
    const language = await loadLanguageFor(file);
    assert.ok(language, file);
    const view = syntaxView('\t  中文', 0, language, file);
    assert.ok(insertNewlineAndIndent(view), file);
    assert.equal(view.state.doc.toString(), '\n      中文', file);
    assert.equal(view.state.selection.main.head, 7, file);
  }
});
