// Run the Tauri editor's real commands and print the UTF-8 byte positions
// used in the GPUI regression. No browser or native window is required.
import { createRequire } from "node:module";

const require = createRequire(new URL("../../apps/desktop/package.json", import.meta.url));
const { EditorState, EditorSelection } = require("@codemirror/state");
const { Direction } = require("@codemirror/view");
const { json } = require("@codemirror/lang-json");
const { vue } = require("@codemirror/lang-vue");
const commands = require("@codemirror/commands");

function trace(doc, selections, sequence, main = 1, language = json()) {
  const view = {
    state: EditorState.create({
      doc,
      selection: EditorSelection.create(selections.map(pos => Array.isArray(pos)
        ? EditorSelection.range(...pos)
        : EditorSelection.cursor(pos)), main),
      extensions: selections.length === 1 ? [language] : [language, EditorState.allowMultipleSelections.of(true)],
    }),
    textDirectionAt: () => Direction.LTR,
    dispatch: transaction => { view.state = transaction.state; },
  };
  return sequence.map(command => {
    commands[command](view);
    const text = view.state.doc.toString();
    const bytes = index => Buffer.byteLength(text.slice(0, index));
    const selection = view.state.selection;
    return { command, text, main: selection.mainIndex,
      ranges: selection.ranges.map(range => [bytes(range.anchor), bytes(range.head)]) };
  });
}

const arrays = '{"甲":[123,456],"🧪":[789,234]}';
const cursors = [arrays.indexOf("2"), arrays.indexOf("8")];
const lines = '{\n"甲":1,\n"skip":2,\n"🧪":3\n}\n';
const nested = '[\n [1,"甲]"],\n 0,\n\n ["🧪",2]\n]';
const zero = nested.indexOf("0");
const rows = "首\nalpha\nβ\nkeep\n😀x\nlast";
const rowHeads = [rows.indexOf("lpha"), rows.indexOf("β"), rows.indexOf("x")];
const template = '<template><p :title="user.name" @click="save(item)" v-if="shown">甲 {{ format(user.name) }} 乙 {{ next }}</p></template>';
const results = [
  trace(arrays, cursors, Array(4).fill("selectParentSyntax")),
  trace(arrays, cursors, ["selectSyntaxLeft", "selectSyntaxLeft", "selectSyntaxRight", "cursorSyntaxRight"]),
  trace(lines, [lines.indexOf("1"), lines.indexOf("3")], ["indentSelection"]),
  trace(nested, [nested.indexOf("[1"), [zero, zero + 1], nested.indexOf('["🧪"')],
    ["cursorMatchingBracket", "selectLine"], 2),
  ...["copyLineUp", "copyLineDown", "moveLineUp", "moveLineDown"].map(command =>
    trace(rows, rowHeads, [command], 2)),
  ...["user.name", "item", "shown", "format", "next"].map(marker =>
    trace(template, [template.indexOf(marker) + 1], Array(5).fill("selectParentSyntax"), 0, vue())),
];
console.log(JSON.stringify(results, null, 2));
