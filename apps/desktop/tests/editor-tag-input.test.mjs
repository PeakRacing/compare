import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { EditorState } from '@codemirror/state';
import { EditorView } from '@codemirror/view';
import { forceParsing } from '@codemirror/language';
import { loadLanguageFor } from '../src/editorLanguage.ts';

test('Typed markup delimiters match the shared editor fixtures', async () => {
  const samples = JSON.parse(readFileSync(new URL('../../../tests/fixtures/editor-tag-input.json', import.meta.url)));
  for (const [file, source, typed, expected] of samples) {
    const [prefix, selection = '', suffix] = source.split('¦');
    const anchor = prefix.length;
    const head = suffix === undefined ? anchor : anchor + selection.length;
    const doc = source.replaceAll('¦', '');
    const language = await loadLanguageFor(file);
    let state = EditorState.create({
      doc,
      selection: { anchor, head },
      extensions: language ?? [],
    });
    const view = {
      get state() { return state; },
      composing: false,
      compositionStarted: false,
      dispatch(first, ...rest) {
        if (Array.isArray(first)) {
          for (const transaction of first) state = transaction.state;
        } else {
          state = first.state ?? state.update(first, ...rest).state;
        }
      },
    };
    if (language) assert.ok(forceParsing(view, doc.length, 1000), file);
    const defaultInsert = () => state.update(state.replaceSelection(typed), { userEvent: 'input.type' });
    const handled = state.facet(EditorView.inputHandler)
      .some(handler => handler(view, anchor, head, typed, defaultInsert));
    if (!handled) view.dispatch(defaultInsert());
    const caret = state.selection.main.head;
    assert.equal(state.doc.sliceString(0, caret) + '¦' + state.doc.sliceString(caret), expected,
      `${file} ${source} ${typed}`);
  }
});
