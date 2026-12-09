import { insertBlankLine } from "@codemirror/commands";
import { EditorSelection, type StateCommand } from "@codemirror/state";

/** Compute indentation on the final selected line, preserving the original
 * selection as the undo target. CodeMirror 6.11.1 can trim from the first
 * line of a multi-line selection even after it moves the insertion to its end.
 */
export const blankBelowSelection: StateCommand = (target) => {
  const { state } = target;
  const { ranges, mainIndex } = state.selection;
  if (state.readOnly) return false;
  const crossesLine = (range: typeof ranges[number]) =>
    !range.empty && range.to > state.doc.lineAt(range.from).to;
  if (!ranges.some(crossesLine)) return insertBlankLine(target);

  const selection = EditorSelection.create(ranges.map(range =>
    crossesLine(range) ? EditorSelection.cursor(range.to) : range
  ), mainIndex);
  const calculation = state.update({ selection, filter: false }).state;
  return insertBlankLine({
    state: calculation,
    dispatch(transaction) {
      target.dispatch(state.update({
        changes: transaction.changes,
        selection: transaction.newSelection,
        userEvent: "input",
        scrollIntoView: true,
      }));
    },
  });
};
