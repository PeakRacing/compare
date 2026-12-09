import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { EditorState } from '@codemirror/state';
import { forceParsing } from '@codemirror/language';
import { pasteURLAsLink } from '@codemirror/lang-markdown';
import { loadLanguageFor } from '../src/editorLanguage.ts';

test('Markdown URL pasting matches the shared text and selection fixtures', async () => {
  const samples = JSON.parse(readFileSync(new URL('../../../tests/fixtures/editor-markdown-paste.json', import.meta.url)));
  const includesPaste = extension => extension === pasteURLAsLink ||
    (Array.isArray(extension) && extension.some(includesPaste));
  for (const file of ['guide.md', 'guide.markdown', 'guide.MKD']) {
    const language = await loadLanguageFor(file);
    assert.ok(includesPaste(language.support), file);
    for (const row of samples) {
      const [prefix, label, suffix] = row.source.split('¦');
      const start = prefix.length;
      const end = suffix === undefined ? start : start + label.length;
      const doc = row.source.replaceAll('¦', '');
      let state = EditorState.create({
        doc,
        selection: row.reverse ? { anchor: end, head: start } : { anchor: start, head: end },
        extensions: language,
      });
      const view = {
        get state() { return state; },
        dispatch(...specs) { state = state.update(...specs).state; },
      };
      assert.ok(forceParsing(view, doc.length, 1000), row.source);
      const handled = pasteURLAsLink.domEventHandlers.paste({
        clipboardData: { getData: type => type === 'text/plain' ? row.link : '' },
      }, view);
      if (!handled) view.dispatch(state.replaceSelection(row.link), { userEvent: 'input.paste' });
      assert.deepEqual(
        [handled, state.doc.toString(), state.selection.main.anchor, state.selection.main.head],
        [row.handled, row.text, row.anchor, row.head],
        `${file} ${row.source} ${row.link}`,
      );
    }
  }
});
