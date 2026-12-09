// Generate the native compatibility fixture using the installed Tauri editor.
import { createRequire } from "node:module";

const require = createRequire(new URL("../../apps/desktop/package.json", import.meta.url));
const { EditorState, EditorSelection } = require("@codemirror/state");
const { EditorView } = require("@codemirror/view");
const commands = require("@codemirror/commands");

const text = "  \t起点🧪\n    第二行\n\t  \n\u00a0\u3000甲乙🧪\n" + " ".repeat(120) + "x\n末尾🧪";
const initial = EditorState.create({ doc: text });
const offset = (line, column) => initial.doc.line(line).from + column;
const bindings = {
  home: commands.cursorLineBoundaryBackward,
  "shift-home": commands.selectLineBoundaryBackward,
  end: commands.cursorLineBoundaryForward,
  "shift-end": commands.selectLineBoundaryForward,
  up: commands.cursorLineUp,
  down: commands.cursorLineDown,
};

function run(key, anchor, head = anchor) {
  const view = {
    state: initial.update({ selection: EditorSelection.single(anchor, head) }).state,
    // Exercise the real boundary command for an unwrapped text block.
    lineWrapping: false,
    lineBlockAt(position) {
      const { from, to, length } = this.state.doc.lineAt(position);
      return { from, to, length, type: 0 };
    },
    moveToLineBoundary: EditorView.prototype.moveToLineBoundary,
    // Vertical movement is relevant here only at a document edge where
    // there is no target row. Selection collapse never calls this method.
    moveVertically(range, forward) {
      const position = this.state.doc.lineAt(range.head).number;
      if (position !== (forward ? this.state.doc.lines : 1)) {
        throw new Error("The fixture would require a rendered editor");
      }
      return range;
    },
    dispatch: transaction => { view.state = transaction.state; },
  };
  bindings[key](view);
  const result = view.state.selection.main;
  return [key, [anchor, head], [result.anchor, result.head]];
}

const cases = [
  run("home", offset(1, 7)), run("home", offset(1, 3)), run("home", offset(1, 0)),
  run("home", offset(3, 1)), run("home", offset(3, 3)),
  run("home", offset(4, 6)), run("home", offset(4, 2)),
  run("home", offset(5, 120)), run("home", offset(5, 100)),
  run("shift-home", offset(4, 6)), run("shift-home", offset(4, 6), offset(4, 2)),
  run("shift-home", offset(4, 1), offset(4, 6)), run("home", offset(4, 6), offset(2, 5)),
  run("up", offset(1, 5)), run("down", offset(6, 1)),
  run("up", offset(1, 5), offset(4, 2)), run("up", offset(4, 2), offset(1, 5)),
  run("down", offset(1, 5), offset(4, 2)), run("down", offset(4, 2), offset(1, 5)),
  run("end", offset(4, 1)), run("shift-end", offset(4, 6), offset(4, 3)),
];
process.stdout.write(`{\n  "text": ${JSON.stringify(text)},\n  "cases": [\n${cases.map(item => `    ${JSON.stringify(item)}`).join(",\n")}\n  ]\n}\n`);
