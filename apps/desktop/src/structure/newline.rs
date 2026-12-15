//! Bounded indentation at Enter. GPUI owns the edits and undo, including the
//! fallback for secondary cursors and input that cannot be analyzed in time.

use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
    time::{Duration, Instant},
};

use ccmp_service::Utf8Edit;
use gpui_kit::{
    App, Context, Entity, EntityInputHandler as _, Global, SharedString, Window,
    base::input::{
        EditorState, IndentationRules, LanguageProvider, Rope, RopeExt, SyntaxContext,
        SyntaxContextProvider, TabSize, language_config::LanguageConfig, set_language_provider,
    },
};
use regex::Regex;
use tree_sitter::Node;

use super::{EnterCache, Grammar, is_literal, parse, stream};
use crate::{Side, Workspace, delta::same_snapshot, display_workspace::fast_view_size, geometry};
use stream::indentation::Checkpoints;

const UNIT: usize = 2;
const MAX_LINE_BYTES: usize = 2 * 1024;
const LOOK_BEHIND: usize = 4 * 1024;
const LOOK_AHEAD: usize = 512;
// A batch of cursors shares one budget. If exhausted, GPUI carries the
// existing indent instead of trying to decide if a delimiter opens a block.
const BUDGET: Duration = Duration::from_millis(3);
// Short excerpts in the single-caret path and short documents in the
// multi-caret fallback use a fixed work limit, so preemption alone does
// not change their indentation. Tree-sitter polls every 100 operations.
const SHORT_EXCERPT_BYTES: usize = 256;
const SHORT_WORK_CHECKS: usize = 64;

pub(crate) const PLAIN: &str = "ccmp:plain";
const BASIC: &str = "ccmp:brackets";
const PYTHON: &str = "ccmp:python";
const MARKDOWN: &str = "ccmp:markdown";
const PREFIX: &str = "ccmp:file:";

#[derive(Clone, Default)]
struct EnterBudget(Rc<RefCell<Option<SyntaxBudget>>>);

impl Global for EnterBudget {}

struct SyntaxBudget {
    deadline: Instant,
    short_checks_left: Cell<usize>,
}

impl SyntaxBudget {
    fn new(deadline: Instant) -> Self {
        Self {
            deadline,
            short_checks_left: Cell::new(SHORT_WORK_CHECKS),
        }
    }

    fn exhausted(&self, bytes: usize) -> bool {
        if bytes > SHORT_EXCERPT_BYTES {
            return Instant::now() >= self.deadline;
        }
        let remaining = self.short_checks_left.get();
        self.short_checks_left.set(remaining.saturating_sub(1));
        remaining == 0
    }
}

struct Languages {
    budget: EnterBudget,
    brackets: Rc<LanguageConfig>,
    python: Rc<LanguageConfig>,
}

pub(crate) fn install(cx: &mut App) {
    let budget = EnterBudget::default();
    cx.set_global(budget.clone());
    set_language_provider(
        Rc::new(Languages {
            budget,
            brackets: Rc::new(LanguageConfig::default()),
            python: Rc::new(
                LanguageConfig::default().indentation_rules(IndentationRules::new(
                    Regex::new(r"[{\[(:]$").expect("static Python opening rule"),
                    Regex::new(r"^\s*[}\])]$").expect("static Python closing rule"),
                )),
            ),
        }),
        cx,
    );
}

impl LanguageProvider for Languages {
    fn language_name(&self, name: &str) -> SharedString {
        name.into()
    }

    fn config(&self, name: &str) -> Rc<LanguageConfig> {
        if name == PYTHON {
            self.python.clone()
        } else {
            self.brackets.clone()
        }
    }

    fn syntax_context_provider(&self, name: &str) -> Option<Rc<dyn SyntaxContextProvider>> {
        let grammar = if name == PYTHON {
            Some(Grammar::Python)
        } else if name == MARKDOWN {
            Some(Grammar::Markdown)
        } else {
            name.strip_prefix(PREFIX).and_then(Grammar::for_name)
        };
        if name != BASIC && grammar.is_none() {
            return None;
        }
        Some(Rc::new(EditingContext {
            grammar,
            budget: self.budget.clone(),
        }))
    }
}

struct EditingContext {
    grammar: Option<Grammar>,
    budget: EnterBudget,
}

impl SyntaxContextProvider for EditingContext {
    fn context_at(&self, text: &Rope, offset: usize) -> SyntaxContext {
        // Only the Enter handler installs a synchronous parsing budget.
        let budget = self.budget.0.borrow();
        let Some(budget) = budget.as_ref() else {
            return SyntaxContext::Code;
        };
        context(self.grammar, text, offset, budget).unwrap_or(SyntaxContext::Comment)
    }
}

pub(crate) fn language(name: Option<&str>) -> SharedString {
    let Some(name) = name else {
        return PLAIN.into();
    };
    match Grammar::for_name(name) {
        Some(Grammar::Python) => PYTHON.into(),
        Some(Grammar::Markdown) => MARKDOWN.into(),
        Some(_) => format!("{PREFIX}{name}").into(),
        None => BASIC.into(),
    }
}

pub(super) fn is_markdown(name: &str) -> bool {
    name == MARKDOWN
}

impl Workspace {
    pub(super) fn apply_caret_edit(
        &mut self,
        side: Side,
        edit: Utf8Edit,
        caret: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = &mut self.panes[side.index()];
        let before = pane.committed.clone();
        let stock_caret = edit.from + edit.insert.len();
        let after = pane.editor.update(cx, |editor, cx| {
            let text = editor.text();
            let from = text.byte_to_utf16_idx(edit.from);
            let to = text.byte_to_utf16_idx(edit.to);
            // An explicit input range preserves the pre-edit selection and
            // its direction in the undo entry.
            editor.replace_text_in_range(Some(from..to), &edit.insert, window, cx);
            if caret != stock_caret {
                editor.set_selected_range(caret..caret, cx);
            }
            editor.text().clone()
        });
        if caret != stock_caret {
            pane.selections.remember_edit_selection(
                before,
                after,
                stock_caret,
                caret..caret,
                false,
                cx,
            );
        }
        self.active = side;
        self.reset_occurrences(Some(side));
    }

    pub(crate) fn prepare_newline(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(side) = self.focused_editor(window, cx) else {
            return false;
        };
        let pane = &self.panes[side.index()];
        if pane.readonly() || geometry::composing(&pane.editor, window, cx) {
            return true;
        }
        let plain = pane.editor.read(cx).language_name() == PLAIN;
        if plain && pane.doc.as_ref().is_none_or(|doc| doc.lossy) {
            return false;
        }
        let deadline = Instant::now() + BUDGET;
        let visual_tab_width = usize::from(self.display.tab_width);
        let editor = pane.editor.read(cx);
        // The public selection API exposes just the primary range. Leave
        // every cursor to GPUI when a shortcut or gesture has added others.
        if !pane.cursors.may_have_more
            && same_snapshot(editor.text(), &pane.committed)
            && let Some(edit) = {
                let file = pane.doc.as_ref();
                let language = file
                    .and_then(|doc| stream::Language::for_name(super::document_language_name(doc)))
                    .filter(|l| l.has_indent());
                if plain || file.is_some_and(|doc| inherits_line_indent(&doc.name)) {
                    Some(fallback_newline(
                        &pane.committed,
                        editor.selected_range(),
                        visual_tab_width,
                        false,
                        if plain {
                            InitialIndent::Zero
                        } else {
                            InitialIndent::FromLine
                        },
                    ))
                } else if let (Some(file), Some(language)) = (file, language) {
                    let document = ccmp_service::DocumentVersion::from(file);
                    let id = pane.editor.entity_id();
                    let cached = &mut self.structure.enter;
                    if cached.as_ref().is_none_or(|c| {
                        c.editor != id
                            || c.document != document
                            || c.width != visual_tab_width
                            || c.language != language
                    }) {
                        *cached = Some(EnterCache {
                            editor: id,
                            document,
                            width: visual_tab_width,
                            language,
                            points: Checkpoints::default(),
                        });
                    }
                    stream_plan(
                        &pane.committed,
                        language,
                        editor.selected_range(),
                        visual_tab_width,
                        deadline,
                        &mut cached.as_mut().unwrap().points,
                        true,
                    )
                } else {
                    plan(
                        &pane.committed,
                        file.and_then(|doc| Grammar::for_name(&doc.name)),
                        editor.selected_range(),
                        visual_tab_width,
                        deadline,
                    )
                }
            }
        {
            self.apply_caret_edit(side, edit.replacement, edit.caret, window, cx);
            return true;
        }

        if plain {
            return false;
        }
        let Some(budget) = cx.try_global::<EnterBudget>().cloned() else {
            return false;
        };
        *budget.0.borrow_mut() = Some(SyntaxBudget::new(deadline));
        let editor = pane.editor.clone();
        // GPUI uses the same setting for indentation and the display. Change
        // it only for this stock action, and restore before the next frame so
        // rendered tabs and the separate Tab command keep the user's width.
        if visual_tab_width != UNIT {
            set_width(&editor, UNIT, cx);
        }
        window.defer(cx, move |_, cx| {
            *budget.0.borrow_mut() = None;
            if visual_tab_width != UNIT {
                set_width(&editor, visual_tab_width, cx);
            }
        });
        false
    }
}

fn set_width(editor: &Entity<EditorState>, width: usize, cx: &mut App) {
    editor.update(cx, |state, cx| {
        state.set_tab_size(
            TabSize {
                tab_size: width,
                hard_tabs: false,
            },
            cx,
        );
    });
}

/// Ctrl/Cmd+Enter always starts at the logical end of the selected line.
pub(crate) fn blank_below(
    filename: &str,
    text: &Rope,
    selection: Range<usize>,
    tab_width: usize,
) -> Utf8Edit {
    if fast_view_size(text.len(), text.lines_len()) {
        return fallback_newline(text, selection, tab_width, true, InitialIndent::Zero).replacement;
    }
    if inherits_line_indent(filename) {
        return fallback_newline(text, selection, tab_width, true, InitialIndent::FromLine)
            .replacement;
    }
    let offset = text.line_end_offset(text.offset_to_point(selection.end).row);
    let deadline = Instant::now() + BUDGET;
    let edit =
        if let Some(language) = stream::Language::for_name(filename).filter(|l| l.has_indent()) {
            stream_plan(
                text,
                language,
                offset..offset,
                tab_width,
                deadline,
                &mut Checkpoints::default(),
                false,
            )
        } else {
            plan(
                text,
                Grammar::for_name(filename),
                offset..offset,
                tab_width,
                deadline,
            )
        };
    if let Some(plan) = edit {
        return plan.replacement;
    }
    let start = text.line_start_offset(text.offset_to_point(offset).row);
    let mut insert = String::from("\n");
    insert.extend(
        text.slice(start..offset)
            .chars()
            .take_while(|&c| matches!(c, ' ' | '\t')),
    );
    Utf8Edit {
        from: offset,
        to: offset,
        insert,
    }
}

struct Plan {
    replacement: Utf8Edit,
    caret: usize,
}

// Tab width only controls columns. New indentation uses spaces and a two
// column unit, as in the CodeMirror editor.
fn space(c: char) -> bool {
    (c.is_whitespace() && !matches!(c, '\n' | '\r' | '\u{0085}')) || c == '\u{feff}'
}

enum InitialIndent {
    Zero,
    FromLine,
}

// These desktop stream modes have no indentation callback. Their syntax tree
// returns no column even at byte zero, so Enter uses the original line indent.
fn inherits_line_indent(name: &str) -> bool {
    if matches!(name, "CMakeLists.txt" | "PKGBUILD") || name.eq_ignore_ascii_case("extensions.conf")
    {
        return true;
    }
    let Some((_, ext)) = name.rsplit_once('.') else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "1" | "2"
            | "3"
            | "4"
            | "4th"
            | "5"
            | "6"
            | "7"
            | "8"
            | "9"
            | "apl"
            | "asc"
            | "asn"
            | "asn1"
            | "b"
            | "bash"
            | "bf"
            | "cfg"
            | "cmake"
            | "diff"
            | "dyalog"
            | "dyl"
            | "dylan"
            | "e"
            | "elm"
            | "f"
            | "f77"
            | "f90"
            | "f95"
            | "factor"
            | "feature"
            | "for"
            | "forth"
            | "fs"
            | "fth"
            | "fun"
            | "hs"
            | "hxml"
            | "in"
            | "ini"
            | "intr"
            | "jade"
            | "ksh"
            | "ltx"
            | "m"
            | "mbox"
            | "ml"
            | "mli"
            | "mll"
            | "mly"
            | "mps"
            | "mrc"
            | "msc"
            | "mscgen"
            | "mscin"
            | "msgenny"
            | "nb"
            | "nq"
            | "nt"
            | "p"
            | "pas"
            | "patch"
            | "pgp"
            | "pig"
            | "pl"
            | "pm"
            | "pp"
            | "pro"
            | "properties"
            | "proto"
            | "ps1"
            | "psd1"
            | "psm1"
            | "pug"
            | "s"
            | "sas"
            | "sh"
            | "sig"
            | "smackspec"
            | "sml"
            | "spec"
            | "tcl"
            | "tex"
            | "text"
            | "textile"
            | "toml"
            | "ttcn"
            | "ttcn3"
            | "ttcnpp"
            | "vtl"
            | "webidl"
            | "wl"
            | "wls"
            | "xq"
            | "xqm"
            | "xquery"
            | "xqy"
            | "xu"
            | "xy"
            | "z80"
    )
}

/// CodeMirror retains its plain-text newline command when the large-file
/// language compartment is empty. Inspect whitespace at the split and the
/// line indent directly on the rope, including on a single very long line.
fn fallback_newline(
    text: &Rope,
    selection: Range<usize>,
    tab_width: usize,
    below: bool,
    initial_indent: InitialIndent,
) -> Plan {
    let row = text
        .offset_to_point(if below {
            selection.end
        } else {
            selection.start
        })
        .row;
    let line_start = text.line_start_offset(row);
    let line_end = text.line_end_offset(row);
    let (mut from, mut to) = if below {
        (line_end, line_end)
    } else {
        (selection.start, selection.end)
    };
    // Even with no language loaded, CodeMirror's empty syntax tree supplies
    // a zero indent at document position zero.
    let zero_first_indent = from == 0 && matches!(initial_indent, InitialIndent::Zero);
    let tab_width = tab_width.max(1);
    let mut columns = 0;
    let mut leading_bytes = 0;
    for ch in text
        .slice(line_start..line_end)
        .chars()
        .take_while(|&c| space(c))
    {
        leading_bytes += ch.len_utf8();
        columns += if ch == '\t' {
            tab_width - columns % tab_width
        } else {
            1
        };
    }
    let pair = !below
        && from == to
        && from > line_start
        && to < line_end
        && matches!(
            (text.byte(from - 1), text.byte(to)),
            (b'(', b')') | (b'[', b']') | (b'{', b'}')
        );
    if !pair {
        if to < line_end {
            to += text
                .slice(to..line_end)
                .chars()
                .take_while(|&c| space(c))
                .map(char::len_utf8)
                .sum::<usize>();
        }
        // The desktop command slices the first line at the absolute UTF-16
        // position when testing leading whitespace. Later lines can therefore
        // retain a prefix that would be removed on the very first line.
        if from > line_start && from <= line_start + leading_bytes {
            let start_units = text.byte_to_utf16_idx(line_start);
            let from_units = text.byte_to_utf16_idx(from);
            if from_units - start_units < 100
                && (leading_bytes == line_end - line_start
                    || from_units
                        <= text.byte_to_utf16_idx(line_start + leading_bytes) - start_units)
            {
                from = line_start;
            }
        }
    }
    compose(
        from,
        to,
        if zero_first_indent { 0 } else { columns },
        pair.then_some(columns),
    )
}

fn plan(
    text: &Rope,
    grammar: Option<Grammar>,
    selection: Range<usize>,
    tab_width: usize,
    deadline: Instant,
) -> Option<Plan> {
    let Some(grammar) = grammar else {
        return Some(fallback_newline(
            text,
            selection,
            tab_width,
            false,
            InitialIndent::Zero,
        ));
    };
    if fast_view_size(text.len(), text.lines_len()) {
        return None;
    }
    let row = text.offset_to_point(selection.start).row;
    let start = text.line_start_offset(row);
    let end = text.line_end_offset(row);
    if end - start > MAX_LINE_BYTES {
        return None;
    }
    let slice = text.slice(start..end);
    let line = slice
        .as_str()
        .map(Cow::Borrowed)
        .unwrap_or_else(|| Cow::Owned(slice.to_string()));
    let before = &line[..selection.start - start];
    let after = &line[selection.end.min(end) - start..];
    let prefix = before.trim_end_matches(space);
    let suffix = after.trim_start_matches(space);
    let first_remaining = end - suffix.len();
    // Indent at the lower endpoint, even when the active cursor is at the
    // other end. Whitespace trimming is limited to the starting line.
    let to = first_remaining.max(selection.end);
    // With no preceding token we may be inside a multiline literal or comment.
    let Some((i, c)) = prefix.char_indices().next_back() else {
        return (selection.end > end)
            .then(|| fallback_newline(text, selection, tab_width, false, InitialIndent::FromLine));
    };
    let closer = suffix.chars().next();
    let pair = selection.is_empty()
        && matches!(
            (c, closer),
            ('(', Some(')')) | ('[', Some(']')) | ('{', Some('}'))
        );

    let tab_width = tab_width.max(1);
    let base = line.chars().take_while(|&c| space(c)).fold(0, |col, c| {
        col + if c == '\t' {
            tab_width - col % tab_width
        } else {
            1
        }
    });
    let indent = {
        let (snippet, origin) = excerpt(text, row, start, end);
        let budget = SyntaxBudget::new(deadline);
        let stop = || budget.exhausted(snippet.len());
        let tree = parse(grammar, &snippet, stop)?;
        let at = start + i - origin;
        let previous = tree
            .root_node()
            .descendant_for_byte_range(at, at + c.len_utf8())?;
        let split = selection.start - origin;
        let first = first_remaining - origin;
        let (syntax, block) = token_context(previous, stop)?;
        // After the closing quote an indented Sass statement can already have
        // ended. A split inside its string still belongs to the literal.
        let syntax = if grammar == Grammar::Sass
            && matches!(syntax, SyntaxContext::String)
            && block.end_byte() == split
            && matches!(previous.kind(), "'" | "\"")
            && previous.prev_sibling().is_some()
        {
            SyntaxContext::Code
        } else {
            syntax
        };
        let indent = match syntax {
            SyntaxContext::Code if pair => base + UNIT,
            SyntaxContext::Code => {
                super::indent::at_break(grammar, &snippet, previous, split, first, tab_width, &stop)
                    .unwrap_or_else(|| base + usize::from(opens(grammar, c)) * UNIT)
            }
            SyntaxContext::Comment
                if !pair
                    && first == end - origin
                    && block.end_byte() <= split
                    && block.start_byte() >= start - origin =>
            {
                // '{ // explanation' and 'if condition: # explanation' still
                // open a block, but a delimiter spelled inside the comment does not.
                let comment = block.start_byte() - (start - origin);
                let opener = line[..comment].trim_end_matches(space).chars().next_back();
                base + usize::from(opener.is_some_and(|c| opens(grammar, c))) * UNIT
            }
            _ => return None, // Do not normalize whitespace inside comment or literal content.
        };
        if stop() {
            return None;
        }
        indent
    };

    let from = if pair {
        start + prefix.len()
    } else {
        selection.start
    };
    Some(compose(from, to, indent, pair.then_some(base)))
}

fn compose(from: usize, to: usize, indent: usize, closing: Option<usize>) -> Plan {
    let mut insert = String::with_capacity(1 + indent + closing.map_or(0, |n| n + 1));
    insert.push('\n');
    insert.extend(std::iter::repeat_n(' ', indent));
    let caret = from + insert.len();
    if let Some(base) = closing {
        insert.push('\n');
        insert.extend(std::iter::repeat_n(' ', base));
    }
    Plan {
        replacement: Utf8Edit { from, to, insert },
        caret,
    }
}

fn stream_plan(
    text: &Rope,
    language: stream::Language,
    selection: Range<usize>,
    tab_width: usize,
    deadline: Instant,
    cache: &mut Checkpoints,
    split_pairs: bool,
) -> Option<Plan> {
    if fast_view_size(text.len(), text.lines_len()) {
        return None;
    }
    let row = text.offset_to_point(selection.start).row;
    let start = text.line_start_offset(row);
    let end = text.line_end_offset(row);
    if end - start > MAX_LINE_BYTES {
        return None;
    }
    let slice = text.slice(start..end);
    let line = slice
        .as_str()
        .map(Cow::Borrowed)
        .unwrap_or_else(|| Cow::Owned(slice.to_string()));
    let at = selection.start - start;
    let before = &line[..at];
    let suffix = &line[at..];
    let pair = split_pairs
        && selection.is_empty()
        && matches!(
            (before.as_bytes().last(), suffix.as_bytes().first()),
            (Some(b'('), Some(b')')) | (Some(b'['), Some(b']')) | (Some(b'{'), Some(b'}'))
        );
    let width = tab_width.max(1);
    let base = line.chars().take_while(|&c| space(c)).fold(0, |col, c| {
        col + if c == '\t' { width - col % width } else { 1 }
    });
    let stop = || end > SHORT_EXCERPT_BYTES && Instant::now() >= deadline;
    let want = cache.at_break(
        language,
        text,
        row,
        at,
        if pair {
            ""
        } else {
            suffix.trim_start_matches(space)
        },
        width,
        &stop,
    )?;
    let indent = want.unwrap_or(base);
    if indent > 1024 || pair && base > 1024 {
        return None;
    }
    let to = if selection.end <= end {
        end - line[selection.end - start..]
            .trim_start_matches(space)
            .len()
    } else {
        selection.end
    };
    let from = if !pair
        && before.encode_utf16().count() < 100
        && before.chars().all(space)
        && (start == 0 || line.chars().all(space))
    {
        start
    } else {
        selection.start
    };
    Some(compose(from, to, indent, pair.then_some(base)))
}

fn opens(grammar: Grammar, token: char) -> bool {
    matches!(token, '{' | '[' | '(') || (grammar == Grammar::Python && token == ':')
}

fn last_nonspace(text: &Rope, start: usize, end: usize) -> Option<(usize, char)> {
    let mut offset = end;
    let mut chars = text.slice(start..end).chars_at(end - start);
    while let Some(c) = chars.prev() {
        offset -= c.len_utf8();
        if !c.is_whitespace() {
            return Some((offset, c));
        }
    }
    None
}

fn context(
    grammar: Option<Grammar>,
    text: &Rope,
    offset: usize,
    budget: &SyntaxBudget,
) -> Option<SyntaxContext> {
    let bytes = text.len();
    let stop = || budget.exhausted(bytes);
    if stop() || fast_view_size(bytes, text.lines_len()) {
        return None;
    }
    let row = text.offset_to_point(offset).row;
    let start = text.line_start_offset(row);
    let end = text.line_end_offset(row);
    if end - start > MAX_LINE_BYTES {
        return None;
    }
    let Some(grammar) = grammar else {
        return Some(SyntaxContext::Code);
    };
    let at = if let Some((at, _)) =
        last_nonspace(text, start, offset).filter(|&(_, c)| opens(grammar, c))
    {
        at
    } else if grammar == Grammar::Python {
        let at = offset
            + text
                .slice(offset..end)
                .chars()
                .take_while(|c| c.is_whitespace())
                .map(char::len_utf8)
                .sum::<usize>();
        if at == end || !matches!(text.get_byte(at), Some(b'}' | b')' | b']')) {
            return Some(SyntaxContext::Code);
        }
        at
    } else {
        return Some(SyntaxContext::Code);
    };
    let (excerpt, from) = excerpt(text, row, start, end);
    let tree = parse(grammar, &excerpt, stop)?;
    let at = at - from;
    let node = tree.root_node().descendant_for_byte_range(at, at + 1)?;
    token_context(node, stop).map(|(context, _)| context)
}

fn excerpt(text: &Rope, row: usize, start: usize, end: usize) -> (Rope, usize) {
    let limit = start.saturating_sub(LOOK_BEHIND);
    let from = if limit == 0 {
        0
    } else {
        text.line_start_offset((text.offset_to_point(limit).row + 1).min(row))
    };
    let mut to = (end + LOOK_AHEAD).min(text.len());
    while text.get_byte(to).is_some_and(|b| (b & 0xc0) == 0x80) {
        to -= 1;
    }
    (Rope::from(text.slice(from..to).to_string()), from)
}

fn token_context<'tree>(
    mut node: Node<'tree>,
    stop: impl Fn() -> bool,
) -> Option<(SyntaxContext, Node<'tree>)> {
    loop {
        let kind = node.kind();
        if kind.contains("comment") {
            return Some((SyntaxContext::Comment, node));
        }
        if is_literal(node)
            || kind.contains("string")
            || matches!(
                kind,
                "regex"
                    | "regex_pattern"
                    | "quoted_attribute_value"
                    | "quoted_identifier"
                    | "nowdoc"
                    | "heredoc"
                    | "AttValue"
            )
        {
            return Some((SyntaxContext::String, node));
        }
        if matches!(kind, "template_substitution" | "interpolation") {
            break;
        }
        let Some(parent) = node.parent() else { break };
        if stop() {
            return None;
        }
        node = parent;
    }
    Some((SyntaxContext::Code, node))
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        ops::Range,
        time::{Duration, Instant},
    };

    use gpui_kit::{
        TestAppContext,
        base::input::{Rope, SyntaxContext},
    };

    use super::{Grammar, SHORT_WORK_CHECKS, SyntaxBudget, context, plan};
    use crate::{Side, workspace_tests::Harness};

    const UNDO: &str = if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    };
    const REDO: &str = if cfg!(target_os = "macos") {
        "cmd-shift-z"
    } else {
        "ctrl-y"
    };
    const BLANK: &str = if cfg!(target_os = "macos") {
        "cmd-enter"
    } else {
        "ctrl-enter"
    };

    fn select(
        h: &Harness,
        cx: &mut TestAppContext,
        side: Side,
        range: Range<usize>,
        reversed: bool,
    ) {
        h.update(cx, |view, window, cx| {
            view.pane(side).editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                editor.set_selected_range_with_direction(range, reversed, cx);
            });
        });
    }

    #[gpui_test_core::test]
    fn mixed_template_reindent_and_undo_match_the_desktop_language_loader(cx: &mut TestAppContext) {
        let cases: Vec<[String; 3]> = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/editor-template-indent.json"
        ))
        .unwrap();
        for [file, before, after] in cases {
            let h = Harness::open_named(cx, [file.as_str(), "other.txt"], [before.as_bytes(), b""]);
            select(&h, cx, Side::Left, 0..before.len(), false);
            h.press(
                cx,
                if cfg!(target_os = "macos") {
                    "cmd-alt-\\"
                } else {
                    "ctrl-alt-\\"
                },
            );
            h.assert_text(cx, Side::Left, &after);
            h.press(cx, UNDO);
            h.assert_text(cx, Side::Left, &before);
        }
    }

    #[gpui_test_core::test]
    fn indented_sass_line_edits_match_the_desktop_language_loader(cx: &mut TestAppContext) {
        let cases: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/editor-sass-indent.json"
        ))
        .unwrap();
        for command in ["enter", "indent"] {
            for pair in cases[command].as_array().unwrap() {
                let before = pair[0].as_str().unwrap();
                let after = pair[1].as_str().unwrap();
                check_line_edit(cx, "left.sass", command, before, after, '|');
            }
        }
    }

    #[gpui_test_core::test]
    fn stream_indentation_matches_the_desktop_editor(cx: &mut TestAppContext) {
        let cases: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/editor-stream-indent.json"
        ))
        .unwrap();
        check_stream_indentation(cx, &cases);
    }

    #[gpui_test_core::test]
    fn legacy_indentation_matches_the_desktop_editor(cx: &mut TestAppContext) {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/editor-legacy-modes.json"
        ))
        .unwrap();
        check_stream_indentation(cx, &fixture["indentation"]);
    }

    fn check_stream_indentation(cx: &mut TestAppContext, cases: &serde_json::Value) {
        for command in ["enter", "blank", "indent"] {
            let Some(rows) = cases[command].as_array() else {
                continue;
            };
            for row in rows {
                check_line_edit(
                    cx,
                    row[0].as_str().unwrap(),
                    command,
                    row[1].as_str().unwrap(),
                    row[2].as_str().unwrap(),
                    '§',
                );
            }
        }
    }

    #[test]
    fn inherited_indentation_matches_the_desktop_filename_inventory() {
        use std::collections::BTreeSet;
        let files: Vec<String> = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/editor-inherited-indent-files.json"
        ))
        .unwrap();
        let groups: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/editor-language-defaults.json"
        ))
        .unwrap();
        let actual: BTreeSet<_> = groups
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|group| group["files"].as_array().unwrap())
            .map(|name| name.as_str().unwrap().to_owned())
            .filter(|name| super::inherits_line_indent(name))
            .collect();
        assert_eq!(actual, files.into_iter().collect());
    }

    fn check_line_edit(
        cx: &mut TestAppContext,
        file: &str,
        command: &str,
        before: &str,
        after: &str,
        marker: char,
    ) {
        let input = before.replace(marker, "");
        let h = Harness::open_named(cx, [file, "other.txt"], [input.as_bytes(), b""]);
        let key = if matches!(command, "enter" | "blank") {
            let at = before.find(marker).unwrap();
            select(&h, cx, Side::Left, at..at, false);
            match (command, cfg!(target_os = "macos")) {
                ("blank", true) => "cmd-enter",
                ("blank", false) => "ctrl-enter",
                _ => "enter",
            }
        } else {
            select(&h, cx, Side::Left, 0..input.len(), false);
            if cfg!(target_os = "macos") {
                "cmd-alt-\\"
            } else {
                "ctrl-alt-\\"
            }
        };
        h.press(cx, key);
        h.assert_text(cx, Side::Left, &after.replace(marker, ""));
        if let Some(at) = after.find(marker) {
            h.update(cx, |view, _, cx| {
                assert_eq!(
                    view.pane(Side::Left).editor.read(cx).selected_range(),
                    at..at
                )
            });
        }
        h.press(cx, UNDO);
        h.assert_text(cx, Side::Left, &input);
    }

    #[gpui_test_core::test]
    fn bracket_enter_keeps_unicode_caret_bom_and_mixed_eol(cx: &mut TestAppContext) {
        let source = "\u{feff}// 甲🧪\r\nfn test() { \t  }\r// 尾\n";
        let original = "// 甲🧪\nfn test() { \t  }\n// 尾\n";
        let h = Harness::open_named(cx, ["left.RS", "right.rs"], [source.as_bytes(), b""]);
        let at = original.find('\t').unwrap() + 1;
        let changed = "// 甲🧪\nfn test() {\n  \n}\n// 尾\n";
        let caret = original.find('{').unwrap() + 1 + "\n  ".len();
        h.update(cx, |view, window, cx| {
            let mut display = view.display.clone();
            display.syntax_highlight = false;
            display.tab_width = 8;
            view.apply_display(display, window, cx);
        });
        select(&h, cx, Side::Left, at..at, false);
        h.press(cx, "enter");
        h.assert_text(cx, Side::Left, changed);
        h.update(cx, |view, _, cx| {
            assert_eq!(
                view.pane(Side::Left).editor.read(cx).selected_range(),
                caret..caret
            );
        });
        h.press(cx, "tab");
        h.assert_text(cx, Side::Left, &changed.replace("\n  \n", "\n          \n"));
        h.press(cx, UNDO);
        h.assert_text(cx, Side::Left, changed);
        h.press(cx, UNDO);
        h.assert_text(cx, Side::Left, original);
        h.press(cx, REDO);
        h.assert_text(cx, Side::Left, changed);
        h.update(cx, |view, _, cx| {
            assert_eq!(
                view.pane(Side::Left).editor.read(cx).selected_range(),
                caret..caret
            );
        });
        let save = |cx: &mut TestAppContext| {
            h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
            h.frame(cx);
            fs::read_to_string(&h.paths[0]).unwrap()
        };
        let saved = save(cx);
        assert!(
            saved.starts_with("\u{feff}// 甲🧪\r\nfn test() {"),
            "{saved:?}"
        );
        assert!(saved.ends_with("}\r// 尾\n"), "{saved:?}");
        h.press(cx, UNDO);
        assert_eq!(save(cx), source);
        assert_eq!(fs::read(&h.paths[1]).unwrap(), b"");
    }

    #[gpui_test_core::test]
    fn python_newline_is_per_cursor_and_language_tracks_the_document(cx: &mut TestAppContext) {
        let left = "if True:\n  if False:\n  pass";
        let right = "if True:";
        let h = Harness::open_named(
            cx,
            ["left.PY", "right.txt"],
            [left.as_bytes(), right.as_bytes()],
        );
        let at = "if True:".len();
        select(&h, cx, Side::Left, at..at, false);
        // A caret added by the editor's real shortcut must still take the
        // stock multi-cursor path and compute its own indent.
        h.press(
            cx,
            if cfg!(target_os = "macos") {
                "cmd-alt-down"
            } else {
                "ctrl-alt-down"
            },
        );
        // Vertical cursor placement follows the preferred column: use a
        // second explicit selection at the end of the longer line.
        h.update(cx, |view, _, cx| {
            let pane = &mut view.panes[Side::Left.index()];
            assert!(pane.cursors.may_have_more);
            pane.editor.update(cx, |editor, cx| {
                editor.set_selected_range(at..at, cx);
                let next = "if True:\n  if False:".len();
                editor.add_selection(next..next, cx);
            });
        });
        h.press(cx, "shift-enter");
        h.assert_text(cx, Side::Left, "if True:\n  \n  if False:\n    \n  pass");
        h.press(cx, UNDO);
        h.assert_text(cx, Side::Left, left);
        h.press(cx, "shift-enter");
        h.assert_text(cx, Side::Left, "if True:\n  \n  if False:\n    \n  pass");
        select(&h, cx, Side::Right, 0..0, false);
        h.press(cx, BLANK);
        h.assert_text(cx, Side::Right, "if True:\n");
        select(&h, cx, Side::Left, 0..0, false);
        h.press(cx, BLANK);
        h.assert_text(
            cx,
            Side::Left,
            "if True:\n  \n  \n  if False:\n    \n  pass",
        );
    }

    #[gpui_test_core::test]
    fn enter_respects_comments_and_active_input_composition(cx: &mut TestAppContext) {
        let left = "  // 甲🧪()";
        let right = "pass # note:";
        let h = Harness::open_named(
            cx,
            ["left.js", "right.py"],
            [left.as_bytes(), right.as_bytes()],
        );
        let at = left.find(')').unwrap();
        select(&h, cx, Side::Left, at..at, false);
        h.press(cx, "enter");
        h.assert_text(cx, Side::Left, "  // 甲🧪(\n  )");
        select(&h, cx, Side::Right, right.len()..right.len(), false);
        h.press(cx, "enter");
        h.assert_text(cx, Side::Right, "pass # note:\n");
        h.update(cx, |view, window, cx| {
            view.toggle_lock(Side::Right, window, cx);
        });
        h.press(cx, "shift-enter");
        h.assert_text(cx, Side::Right, "pass # note:\n");

        select(&h, cx, Side::Left, 0..0, false);
        h.input(cx, Side::Left, |input, window, cx| {
            input.replace_and_mark_text_in_range(None, "中", Some(1..1), window, cx);
        });
        h.press(cx, "enter");
        h.press(cx, "shift-enter");
        h.press(cx, BLANK);
        h.input(cx, Side::Left, |input, window, cx| {
            assert_eq!(input.marked_text_range(window, cx), Some(0..1));
            input.replace_text_in_range(None, "中文", window, cx);
        });
        h.assert_text(cx, Side::Left, "中文  // 甲🧪(\n  )");

        let template = "const x = `\n \t  甲🧪\n`;";
        let nested =
            Harness::open_named(cx, ["literal.js", "other.txt"], [template.as_bytes(), b""]);
        let at = template.find('\t').unwrap() + 1;
        select(&nested, cx, Side::Left, at..at, false);
        nested.press(cx, "enter");
        // The editor adds a newline with indentation; the bytes on either
        // side of the caret still belong to the literal.
        let mut expected = template.to_owned();
        expected.insert_str(at, "\n \t  ");
        nested.assert_text(cx, Side::Left, &expected);
        nested.press(cx, UNDO);
        nested.assert_text(cx, Side::Left, template);
    }

    #[gpui_test_core::test]
    fn enter_replaces_reversed_unicode_selection_and_splits_brackets_in_large_files(
        cx: &mut TestAppContext,
    ) {
        let left = "  a甲🧪";
        let mut right = "// filler\n".repeat(100_000);
        right.push_str("  fn test() {}");
        let h = Harness::open_named(
            cx,
            ["left.txt", "right.rs"],
            [left.as_bytes(), right.as_bytes()],
        );
        let from = "  a".len();
        select(&h, cx, Side::Left, from..left.len(), true);
        h.press(cx, "enter");
        h.assert_text(cx, Side::Left, "  a\n  ");
        h.press(cx, UNDO);
        h.assert_text(cx, Side::Left, left);
        h.update(cx, |view, _, cx| {
            let editor = view.pane(Side::Left).editor.read(cx);
            assert_eq!(editor.selected_range(), from..left.len());
            assert!(editor.is_selection_reversed());
        });
        let at = right.len() - 1;
        select(&h, cx, Side::Right, at..at, false);
        h.press(cx, "enter");
        right.insert_str(at, "\n  \n  ");
        h.assert_text(cx, Side::Right, &right);
        h.update(cx, |view, _, cx| {
            assert_eq!(view.pane(Side::Right).editor.read(cx).cursor(), at + 3);
            assert!(view.pane(Side::Right).syntax_view.is_none());
        });
        h.press(cx, UNDO);
        right.replace_range(at..at + 6, "");
        h.assert_text(cx, Side::Right, &right);
        h.press(cx, REDO);
        right.insert_str(at, "\n  \n  ");
        h.frame(cx);
        h.assert_text(cx, Side::Right, &right);
        h.update(cx, |view, _, cx| {
            assert_eq!(view.pane(Side::Right).editor.read(cx).cursor(), at + 3);
        });
    }

    #[test]
    fn plain_newlines_match_desktop_with_tabs_unicode_and_multiline_selections() {
        let cases: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/editor-large-newline.json"
        ))
        .unwrap();
        for row in cases.as_array().unwrap() {
            let doc = row["doc"].as_str().unwrap();
            let text = Rope::from(doc);
            let anchor = text.utf16_to_byte_idx(row["anchor"].as_u64().unwrap() as usize);
            let head = text.utf16_to_byte_idx(row["head"].as_u64().unwrap() as usize);
            let plan = super::fallback_newline(
                &text,
                anchor.min(head)..anchor.max(head),
                row["tabSize"].as_u64().unwrap() as usize,
                row["blank"].as_bool().unwrap(),
                super::InitialIndent::Zero,
            );
            let mut result = doc.to_owned();
            result.replace_range(
                plan.replacement.from..plan.replacement.to,
                &plan.replacement.insert,
            );
            assert_eq!(result, row["after"].as_str().unwrap(), "{row}");
            assert_eq!(
                result[..plan.caret].encode_utf16().count(),
                row["caret"].as_u64().unwrap() as usize,
                "{row}"
            );
        }
        // A split on a 4 MiB single line must not require flattening its body.
        let body = "x".repeat(4 * 1024 * 1024);
        let text = Rope::from(format!("\t{body}[]").as_str());
        let at = text.len() - 1;
        let edit = super::fallback_newline(&text, at..at, 4, false, super::InitialIndent::Zero);
        assert_eq!(
            (edit.replacement.from, edit.replacement.to, edit.caret),
            (at, at, at + 5)
        );
        assert_eq!(edit.replacement.insert, "\n    \n    ");
    }

    #[gpui_test_core::test]
    fn blank_below_a_multiline_selection_keeps_the_body_and_undo_selection(
        cx: &mut TestAppContext,
    ) {
        let disk = "\u{feff}  \r\n\t保留🧪正文\r末行";
        let original = "  \n\t保留🧪正文\n末行";
        let h = Harness::open_named(cx, ["before.txt", "after.txt"], [disk.as_bytes(), b""]);
        let selected = 1..original.find('正').unwrap();
        select(&h, cx, Side::Left, selected.clone(), true);
        h.press(cx, BLANK);
        h.assert_text(cx, Side::Left, "  \n\t保留🧪正文\n    \n末行");
        h.press(cx, UNDO);
        h.assert_text(cx, Side::Left, original);
        h.update(cx, |view, _, cx| {
            let editor = view.pane(Side::Left).editor.read(cx);
            assert_eq!(editor.selected_range(), selected);
            assert!(editor.is_selection_reversed());
        });
        assert_eq!(fs::read(&h.paths[0]).unwrap(), disk.as_bytes());
    }

    #[gpui_test_core::test]
    fn multiline_syntax_enter_uses_the_first_selection_line_and_preserves_endings(
        cx: &mut TestAppContext,
    ) {
        let cases: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/editor-multiline-enter.json"
        ))
        .unwrap();
        for (number, row) in cases.as_array().unwrap().iter().enumerate() {
            let file = row["file"].as_str().unwrap();
            let original = row["doc"].as_str().unwrap();
            let after = row["after"].as_str().unwrap();
            let (disk, after_disk) = if number == 0 {
                (
                    "\u{feff}// lead\rfunction sample() {\r\n  // 中文🧪\n}\r\nother();\n// end",
                    "\u{feff}// lead\rfunction sample() {\r\n  \r\nother();\n// end",
                )
            } else {
                (original, after)
            };
            let text = Rope::from(original);
            let offset = |name: &str| text.utf16_to_byte_idx(row[name].as_u64().unwrap() as usize);
            let selected = offset("from")..offset("to");
            let caret =
                Rope::from(after).utf16_to_byte_idx(row["caret"].as_u64().unwrap() as usize);
            let h = Harness::open_named(cx, [file, "other.txt"], [disk.as_bytes(), b""]);
            for reverse in [false, true] {
                select(&h, cx, Side::Left, selected.clone(), reverse);
                h.press(cx, if reverse { "shift-enter" } else { "enter" });
                h.assert_text(cx, Side::Left, after);
                h.update(cx, |view, _, cx| {
                    assert_eq!(view.pane(Side::Left).editor.read(cx).cursor(), caret);
                });
                h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
                cx.run_until_parked();
                assert_eq!(fs::read(&h.paths[0]).unwrap(), after_disk.as_bytes());

                h.press(cx, UNDO);
                h.assert_text(cx, Side::Left, original);
                h.update(cx, |view, _, cx| {
                    let editor = view.pane(Side::Left).editor.read(cx);
                    assert_eq!(editor.selected_range(), selected);
                    assert_eq!(editor.is_selection_reversed(), reverse);
                });
                h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
                cx.run_until_parked();
                assert_eq!(fs::read(&h.paths[0]).unwrap(), disk.as_bytes());
            }
        }
    }

    #[gpui_test_core::test]
    fn contextual_newline_and_blank_below_match_installed_codemirror_fixtures(
        cx: &mut TestAppContext,
    ) {
        let left = "    log(first, second);\n";
        let right = "if cond:  # comment";
        let h = Harness::open_named(
            cx,
            ["left.cpp", "right.py"],
            [left.as_bytes(), right.as_bytes()],
        );
        let at = left.find(',').unwrap() + 1;
        select(&h, cx, Side::Left, at..at, false);
        h.press(cx, "shift-enter");
        let expected = "    log(first,\n        second);\n";
        h.assert_text(cx, Side::Left, expected);
        h.update(cx, |view, _, cx| {
            let caret = expected.find("second").unwrap();
            assert_eq!(
                view.pane(Side::Left).editor.read(cx).selected_range(),
                caret..caret
            );
        });
        h.press(cx, UNDO);
        h.assert_text(cx, Side::Left, left);

        let at = right.find(':').unwrap() + 1;
        select(&h, cx, Side::Right, at..at, false);
        h.press(cx, BLANK);
        h.assert_text(cx, Side::Right, "if cond:  # comment\n  ");
        h.press(cx, UNDO);
        h.assert_text(cx, Side::Right, right);
        select(&h, cx, Side::Right, right.len()..right.len(), false);
        h.press(cx, "enter");
        h.assert_text(cx, Side::Right, "if cond:  # comment\n  ");
    }

    #[gpui_test_core::test]
    fn plain_newline_moves_only_the_leading_indent_and_trims_the_split(cx: &mut TestAppContext) {
        let original = "\t  中文🧪  尾\n";
        let h = Harness::open_named(cx, ["left.txt", "right.txt"], [original.as_bytes(), b""]);
        select(&h, cx, Side::Left, 1..1, false);
        h.press(cx, "enter");
        h.assert_text(cx, Side::Left, "\n      中文🧪  尾\n");
        h.press(cx, UNDO);
        h.assert_text(cx, Side::Left, original);
        let from = original.find('文').unwrap();
        let to = original.find("  尾").unwrap();
        select(&h, cx, Side::Left, from..to, true);
        h.press(cx, "shift-enter");
        h.assert_text(cx, Side::Left, "\t  中\n      尾\n");
        h.press(cx, UNDO);
        h.assert_text(cx, Side::Left, original);
        h.update(cx, |view, _, cx| {
            let editor = view.pane(Side::Left).editor.read(cx);
            assert_eq!(editor.selected_range(), from..to);
            assert!(editor.is_selection_reversed());
        });
    }

    #[test]
    fn short_parameter_indent_survives_thread_preemption_but_long_context_stays_bounded() {
        let line = "    log(first, second);\n";
        let at = line.find(',').unwrap() + 1;
        let indent = plan(
            &Rope::from(line),
            Some(Grammar::Cpp),
            at..at,
            4,
            Instant::now(),
        )
        .expect("short context should still compute indent after preemption");
        assert_eq!(indent.replacement.insert, "\n        ");
        assert_eq!(indent.replacement.to, line.find("second").unwrap());

        let long = format!("{line}/* {} */\n", "context ".repeat(40));
        assert!(
            plan(
                &Rope::from(long),
                Some(Grammar::Cpp),
                at..at,
                4,
                Instant::now()
            )
            .is_none()
        );
    }

    #[test]
    fn short_python_contexts_share_a_work_limit_even_after_the_deadline() {
        let outer = "if True:";
        let inner = "if True:\n  if False:";
        let source = "if True:\n  if False:\n    pass\n# 中文 🧪:";
        let text = Rope::from(source);
        let grammar = Some(Grammar::Python);
        let budget = SyntaxBudget::new(Instant::now());
        for (offset, expected) in [
            (outer.len(), SyntaxContext::Code),
            (inner.len(), SyntaxContext::Code),
            (source.len(), SyntaxContext::Comment),
        ] {
            assert_eq!(context(grammar, &text, offset, &budget), Some(expected));
        }
        assert!(
            (0..=SHORT_WORK_CHECKS)
                .any(|_| context(grammar, &text, outer.len(), &budget).is_none())
        );
        assert_eq!(context(grammar, &text, inner.len(), &budget), None);
    }

    #[test]
    fn exhausted_context_budget_falls_back_and_unicode_excerpt_boundaries_are_safe() {
        let mut source = "丙🧪".repeat(730);
        source.push_str("\nconst value = [");
        let at = source.len();
        source.push_str("]\n");
        source.push_str(&"🧪".repeat(180));
        // The caret is after "[", with a cutoff within multibyte text.
        let text = Rope::from(source.as_str());
        assert_eq!(
            context(
                Some(Grammar::JavaScript),
                &text,
                at,
                &SyntaxBudget::new(Instant::now())
            ),
            None
        );
        assert_eq!(
            context(
                Some(Grammar::JavaScript),
                &text,
                at,
                &SyntaxBudget::new(Instant::now() + Duration::from_secs(1))
            ),
            Some(SyntaxContext::Code)
        );
    }
}
