import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { history, toggleBlockComment, toggleComment, undo } from '@codemirror/commands';
import { languages } from '@codemirror/language-data';
import { EditorSelection, EditorState } from '@codemirror/state';
import { loadLanguageFor } from '../src/editorLanguage.ts';

const fixtures = JSON.parse(readFileSync(new URL('../../../tests/fixtures/editor-comments.json', import.meta.url)));

test('language-specific comment shortcuts and undo agree on the shared editor fixtures', async () => {
  for (const { file, block, before, selection, after, result } of fixtures) {
    const doc = before + selection + after;
    const language = await loadLanguageFor(file);
    assert.ok(language, file);
    let state = EditorState.create({
      doc, selection: EditorSelection.single(before.length, before.length + selection.length), extensions: [language, history()],
    });
    const target = { get state() { return state; }, dispatch(tr) { state = tr.state; } };
    assert.equal((block ? toggleBlockComment : toggleComment)(target), result !== doc);
    assert.equal(state.doc.toString(), result, file + ' ' + selection);
    assert.equal(undo(target), result !== doc);
    assert.equal(state.doc.toString(), doc);
    assert.deepEqual([state.selection.main.anchor, state.selection.main.head],
      [before.length, before.length + selection.length]);
  }
});

test('both default comment shortcuts work across the installed file associations', async () => {
  const groups = JSON.parse(readFileSync(new URL('../../../tests/fixtures/editor-language-defaults.json', import.meta.url)));
  const covered = new Set();
  for (const { line, block, files } of groups) {
    for (const file of files) {
      assert.ok(!covered.has(file), file);
      covered.add(file);
      const language = await loadLanguageFor(file);
      assert.ok(language, file);
      const doc = 'abc\ndef';
      const state = EditorState.create({ doc, selection: { anchor: 0, head: 3 }, extensions: [language] });
      for (const [command, expected] of [[toggleComment, line], [toggleBlockComment, block]]) {
        let updated = state;
        assert.equal(command({ state, dispatch(tr) { updated = tr.state; } }), expected !== doc, file);
        assert.equal(updated.doc.toString(), expected, file);
      }
    }
  }
  for (const lang of languages) {
    for (const ext of lang.extensions) assert.ok(covered.has('sample.' + ext), lang.name + ': ' + ext);
    if (lang.filename) {
      assert.ok([...covered].some(file => lang.filename.test(file)), lang.name + ': filename');
    }
  }
});

test('embedded template comment languages at Unicode scalar boundaries match the native fixtures', async () => {
  const cases = JSON.parse(readFileSync(new URL('../../../tests/fixtures/editor-template-contexts.json', import.meta.url)));
  for (const { file, doc, runs } of cases) {
    const state = EditorState.create({ doc, extensions: [await loadLanguageFor(file)] });
    let offset = 0;
    let byte = 0;
    const actual = [];
    for (const char of [...doc, '']) {
      const tokens = state.languageDataAt('commentTokens', offset, 1)[0];
      const kind = tokens?.line === '#' ? 'hash' : tokens?.line === '//' ? 'script'
        : tokens?.block?.open === '<!--' ? 'html' : tokens?.block?.open === '/*' ? 'style' : 'none';
      if (actual.at(-1)?.[1] !== kind) actual.push([byte, kind]);
      offset += char.length;
      byte += Buffer.byteLength(char);
    }
    assert.deepEqual(actual, runs, file + ' ' + doc);
  }
});
