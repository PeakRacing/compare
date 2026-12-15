//! Indent a selection from the parsed document, without rewriting its tokens.

use std::{collections::HashMap, ops::Range};

use ccmp_service::Utf8Edit;
use gpui_kit::component::input::{Rope, RopeExt};
use tree_sitter::{Node, TreeCursor};
use unicode_segmentation::UnicodeSegmentation;

use super::{Grammar, Selection, is_literal};

mod html;

// Tauri sets the visual tab width separately from CodeMirror's indent unit.
const UNIT: usize = 2;
const MAX_INDENT: usize = 1024;
const MAX_GROWTH: usize = 4 * 1024 * 1024;
const MAX_COLUMN_LOOKBACK: usize = 4 * 1024;

pub(super) struct Edit {
    pub(super) replacement: Utf8Edit,
    pub(super) selection: Selection,
}

pub(super) fn supported(grammar: Grammar) -> bool {
    !matches!(grammar, Grammar::Bash | Grammar::Markdown | Grammar::Toml)
}

/// Find the indentation of a new line from a bounded tree of the *original*
/// text. Only containers still open at the split can control the new line.
pub(super) fn at_break(
    grammar: Grammar,
    text: &Rope,
    mut node: Node<'_>,
    split: usize,
    first: usize,
    tab_width: usize,
    stop: &impl Fn() -> bool,
) -> Option<usize> {
    if !supported(grammar) || grammar == Grammar::Yaml {
        return None;
    }
    let context = Indentation {
        text,
        grammar,
        tab_width: tab_width.max(1),
        changed: &HashMap::new(),
    };
    let row = context.row(split) + 1;
    if grammar == Grammar::Sass {
        while !stop() {
            let starts_on = context.row(node.start_byte());
            let applies = match node.kind() {
                "selectors" => true,
                "block" | "declaration" => node.start_byte() < split && split < node.end_byte(),
                _ => false,
            };
            if applies {
                return Some(context.indent(starts_on) + UNIT);
            }
            let Some(parent) = node.parent() else {
                return Some(0);
            };
            node = parent;
        }
        return None;
    }
    if matches!(grammar, Grammar::Sql(_)) {
        while !stop() {
            if node.kind() == "statement" && split < node.end_byte() {
                return Some(context.indent(context.row(node.start_byte())) + UNIT);
            }
            let Some(parent) = node.parent() else {
                return Some(0);
            };
            node = parent;
        }
        return None;
    }
    while !stop() {
        let parent = node.parent();
        if node.end_byte() > split {
            let want = context
                .delimited(node, parent, first, Some(split), stop)
                .or_else(|| context.rule(node, parent, first, row, context.row(node.start_byte())));
            if let Some(want) = want {
                return (want <= MAX_INDENT).then_some(want);
            }
        }
        node = parent?;
    }
    None
}

pub(super) fn prepare(
    root: Node<'_>,
    template: Option<&super::template::Template>,
    grammar: Grammar,
    text: &Rope,
    selection: Selection,
    additional: &mut [Selection],
    tab_width: usize,
    stop: &impl Fn() -> bool,
) -> Option<Edit> {
    if !supported(grammar) {
        return None;
    }
    let mut embedded = html::BodyCache::default();
    let mut cursor = ForwardPaths::new(root);
    let mut markup = template.and_then(|t| t.html_root()).map(ForwardPaths::new);
    prepare_rows(
        text,
        selection,
        additional,
        stop,
        |row, to, end, changed| {
            let mut context = Indentation {
                text,
                grammar,
                tab_width: tab_width.max(1),
                changed,
            };
            let path = cursor.at(to, end, stop)?;
            let want = if matches!(grammar, Grammar::Jinja | Grammar::Liquid) {
                template?;
                let html_path = match &mut markup {
                    Some(cursor) => cursor.at(to, end, stop)?,
                    None => &[],
                };
                context.template_indent(path, html_path, to, row)
            } else if matches!(grammar, Grammar::Html | Grammar::Vue)
                && let [.., element, raw] = path
                && raw.kind() == "raw_text"
            {
                embedded.indent(&mut context, *raw, *element, to..end, row, stop)
            } else {
                context.level(path, to, row, 0, stop)
            };
            Some(want)
        },
    )
}

pub(super) fn prepare_rows(
    text: &Rope,
    selection: Selection,
    additional: &mut [Selection],
    stop: &impl Fn() -> bool,
    mut level: impl FnMut(usize, usize, usize, &HashMap<usize, usize>) -> Option<Option<usize>>,
) -> Option<Edit> {
    let mut ranges: smallvec::SmallVec<[Range<usize>; 1]> = smallvec::smallvec![selection.range()];
    ranges.extend(additional.iter().map(|s| s.range()));
    ranges.sort_unstable_by_key(|range| range.start);
    let mut changed = HashMap::new();
    let mut prefixes = Vec::new();
    let mut inserted = 0usize;
    let rows = ranges.iter().flat_map(|range| {
        let lines = crate::line_commands::Lines::at(text, range);
        (lines.first..=lines.last).map(move |row| (row, range.start))
    });
    let mut previous = None;
    for (row, start) in rows {
        if previous == Some(row) {
            continue;
        }
        previous = Some(row);
        if stop() {
            return None;
        }
        let line = text.slice_line(row);
        let from = text.line_start_offset(row);
        let bytes: usize = line
            .chars()
            .take_while(|&c| indent_space(c))
            .map(char::len_utf8)
            .sum();
        let to = from + bytes;
        let blank = bytes == line.len();
        let end = if blank {
            to
        } else {
            to + text.char(to).len_utf8()
        };
        let Some(mut want) = level(row, to, end, &changed)? else {
            continue;
        };
        if bytes == line.len() {
            want = 0;
        }
        if want > MAX_INDENT {
            return None;
        }
        let equal = bytes == want && line.slice(..bytes).bytes().all(|b| b == b' ');
        if !equal || start < to {
            changed.insert(row, want);
            // Keep a same-text prefix for CodeMirror-style caret mapping.
            // Only actual differences are copied into the edit below.
            prefixes.push(Prefix {
                old: from..to,
                len: want,
                changed: !equal,
            });
            inserted += want;
            if inserted > MAX_GROWTH {
                return None;
            }
        }
    }
    let edit = assemble(text, selection, &prefixes, stop)?;
    for other in additional {
        if stop() {
            return None;
        }
        other.anchor = relocate(other.anchor, &prefixes);
        other.head = relocate(other.head, &prefixes);
    }
    Some(edit)
}

/// Indent by the editing unit, which is independent of the display tab
/// width. Format only prefixes, so the original order of line endings stays
/// available to the document service during this single editor replacement.
pub(crate) fn manual(
    text: &Rope,
    range: Range<usize>,
    outdent: bool,
    tab_width: usize,
) -> Result<Option<crate::line_commands::LineEdit>, String> {
    let lines = crate::line_commands::Lines::at(text, &range);
    let mut prefixes = Vec::new();
    let mut start = lines.start;
    let mut growth = 0;
    let tab_width = tab_width.max(1);
    for line in text
        .lines_at(lines.first, editor_rope::LineType::LF)
        .take(lines.last - lines.first + 1)
    {
        let mut bytes = 0;
        let mut columns = 0;
        let mut literal_spaces = 0;
        if outdent {
            for c in line
                .chars()
                .take_while(|&c| indent_space(c) && !matches!(c, '\n' | '\r'))
            {
                if c == ' ' && bytes == literal_spaces {
                    literal_spaces += 1;
                }
                bytes += c.len_utf8();
                columns += if c == '\t' {
                    tab_width - columns % tab_width
                } else {
                    1
                };
            }
        }
        if !outdent || bytes != 0 {
            let desired = if outdent {
                columns.saturating_sub(UNIT)
            } else {
                UNIT
            };
            let keep = literal_spaces.min(desired);
            growth += desired.saturating_sub(bytes);
            if growth > MAX_GROWTH {
                return Err(tr!(
                    "缩进会生成过多空白，请缩小选区。",
                    "This edit would add too much indentation. Select fewer lines."
                )
                .into());
            }
            // Keep the shared leading spaces so a caret inside the
            // untouched part of the indent stays at its original column.
            prefixes.push(Prefix {
                old: start + keep..start + bytes,
                len: desired - keep,
                changed: true,
            });
        }
        start += line.len();
    }
    Ok(assemble(
        text,
        Selection {
            anchor: range.start,
            head: range.end,
        },
        &prefixes,
        &|| false,
    )
    .map(|change| crate::line_commands::LineEdit {
        edit: change.replacement,
        selection: change.selection.range(),
        endings: None,
    }))
}

fn assemble(
    text: &Rope,
    selection: Selection,
    prefixes: &[Prefix],
    stop: &impl Fn() -> bool,
) -> Option<Edit> {
    let first = prefixes.iter().find(|p| p.changed)?.old.start;
    let last = prefixes.iter().rfind(|p| p.changed)?.old.end;
    let mut cursor = first;
    let mut insert = String::with_capacity(last - first);
    for prefix in prefixes.iter().filter(|p| p.changed) {
        if stop() {
            return None;
        }
        // Copy across the intervening line ends byte for byte. The service
        // preserves the same number and order of original line endings.
        insert.extend(text.slice(cursor..prefix.old.start).chunks());
        insert.extend(std::iter::repeat_n(' ', prefix.len));
        cursor = prefix.old.end;
    }
    Some(Edit {
        selection: Selection {
            anchor: relocate(selection.anchor, prefixes),
            head: relocate(selection.head, prefixes),
        },
        replacement: Utf8Edit {
            from: first,
            to: last,
            insert,
        },
    })
}

struct Prefix {
    old: Range<usize>,
    len: usize,
    changed: bool,
}

/// Selected rows arrive in increasing byte order. Keep the current path
/// instead of searching the root's preceding siblings for every line.
struct ForwardPaths<'tree> {
    cursor: TreeCursor<'tree>,
    path: Vec<Node<'tree>>,
    seek: bool,
}

impl<'tree> ForwardPaths<'tree> {
    fn new(root: Node<'tree>) -> Self {
        Self {
            cursor: root.walk(),
            path: vec![root],
            seek: true,
        }
    }

    fn at(&mut self, start: usize, end: usize, stop: &impl Fn() -> bool) -> Option<&[Node<'tree>]> {
        let past = |node: Node<'_>| {
            node.end_byte() < end || (node.end_byte() <= start && !node.byte_range().is_empty())
        };
        let seek = std::mem::take(&mut self.seek);
        while self.path.len() > 1 && past(self.cursor.node()) {
            if stop() {
                return None;
            }
            if self.cursor.goto_next_sibling() {
                *self.path.last_mut().unwrap() = self.cursor.node();
            } else {
                self.cursor.goto_parent();
                self.path.pop();
                if !past(self.cursor.node()) {
                    return Some(&self.path);
                }
            }
        }
        if self.path.len() > 1 && self.cursor.node().start_byte() > start {
            // The cursor is already at the next sibling. Keep it there
            // while reporting its parent for intervening whitespace.
            return Some(&self.path[..self.path.len() - 1]);
        }
        while !stop() {
            let found = if seek {
                self.cursor.goto_first_child_for_byte(start).is_some()
            } else {
                self.cursor.goto_first_child()
            };
            if !found {
                return Some(&self.path);
            }
            while !seek && past(self.cursor.node()) {
                if stop() {
                    return None;
                }
                if !self.cursor.goto_next_sibling() {
                    self.cursor.goto_parent();
                    return Some(&self.path);
                }
            }
            let child = self.cursor.node();
            if child.start_byte() > start || child.end_byte() < end {
                if child.end_byte() >= end {
                    self.path.push(child);
                    return Some(&self.path[..self.path.len() - 1]);
                }
                self.cursor.goto_parent();
                return Some(&self.path);
            }
            self.path.push(child);
        }
        None
    }
}

fn relocate(offset: usize, prefixes: &[Prefix]) -> usize {
    let mut shift = 0isize;
    for p in prefixes {
        if offset < p.old.start {
            break;
        }
        if offset < p.old.end {
            return p
                .old
                .start
                .checked_add_signed(shift)
                .expect("mapped prefix")
                + if offset == p.old.start { 0 } else { p.len };
        }
        shift += p.len as isize - p.old.len() as isize;
    }
    offset.checked_add_signed(shift).expect("mapped selection")
}

fn indent_space(c: char) -> bool {
    c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}')
}

struct Indentation<'a> {
    text: &'a Rope,
    grammar: Grammar,
    tab_width: usize,
    changed: &'a HashMap<usize, usize>,
}

impl Indentation<'_> {
    fn row(&self, offset: usize) -> usize {
        self.text.offset_to_point(offset).row
    }

    fn advance(&self, column: usize, tab: bool) -> usize {
        column
            + if tab {
                self.tab_width - column % self.tab_width
            } else {
                1
            }
    }

    fn old_indent(&self, row: usize) -> usize {
        self.text
            .slice_line(row)
            .chars()
            .take_while(|&c| indent_space(c))
            .fold(0, |column, c| self.advance(column, c == '\t'))
    }

    fn indent(&self, row: usize) -> usize {
        self.changed
            .get(&row)
            .copied()
            .unwrap_or_else(|| self.old_indent(row))
    }

    fn column(&self, offset: usize) -> usize {
        let row = self.row(offset);
        let line = self.text.line_start_offset(row);
        if offset - line > MAX_COLUMN_LOOKBACK {
            // An alignment beyond the edit budget should never create a
            // massive run of spaces on every selected row.
            return MAX_INDENT + 1;
        }
        let slice = self.text.slice(line..offset);
        let column = |text: &str| {
            if text.is_ascii() {
                return text
                    .bytes()
                    .fold(0, |column, b| self.advance(column, b == b'\t'));
            }
            text.graphemes(true)
                .fold(0, |column, g| self.advance(column, g == "\t"))
        };
        let original = match slice.as_str() {
            Some(line) => column(line),
            None => column(&slice.to_string()),
        };
        match self.changed.get(&row) {
            Some(&indent) => original
                .saturating_add(indent)
                .saturating_sub(self.old_indent(row)),
            None => original,
        }
    }

    fn template_indent(
        &self,
        path: &[Node<'_>],
        markup: &[Node<'_>],
        first: usize,
        row: usize,
    ) -> Option<usize> {
        if path.iter().any(|n| {
            matches!(
                n.kind(),
                "raw_body" | "raw_content" | "comment" | "string" | "string_literal"
            ) && n.start_byte() < first
                && first < n.end_byte()
        }) {
            return None;
        }
        let block = path.iter().rev().find(|n| {
            self.row(n.start_byte()) < row
                && matches!(
                    n.kind(),
                    "if_block"
                        | "for_block"
                        | "autoescape_block"
                        | "block_block"
                        | "call_block"
                        | "filter_block"
                        | "macro_block"
                        | "set_block"
                        | "trans_block"
                        | "with_block"
                        | "capture_statement"
                        | "case_statement"
                        | "for_loop_statement"
                        | "if_statement"
                        | "tablerow_statement"
                        | "unless_statement"
                )
        });
        let directive = self.starts_with(first, b"{%");
        // The two trees have original byte positions. The innermost HTML
        // element controls text and output tags, while directives use their
        // enclosing template block even when HTML spans the whole block.
        if !directive
            && let Some(element) = markup.iter().rev().find(|n| {
                self.row(n.start_byte()) < row
                    && matches!(n.kind(), "element" | "script_element" | "style_element")
            })
            && block.is_none_or(|b| b.start_byte() < element.start_byte())
        {
            return Some(
                self.indent(self.row(element.start_byte()))
                    + if self.starts_with(first, b"</") {
                        0
                    } else {
                        UNIT
                    },
            );
        }
        let Some(block) = block else { return Some(0) };
        let mut word = first;
        if directive {
            word += 2;
            if matches!(self.text.get_byte(word), Some(b'-' | b'+')) {
                word += 1;
            }
            word += self
                .text
                .slice(word..)
                .bytes()
                .take_while(|b| matches!(b, b' ' | b'\t'))
                .count();
        }
        let closing = directive
            && (self.starts_with(word, b"end")
                || match block.kind() {
                    "if_statement" | "if_block" | "for_block" => {
                        [b"else".as_slice(), b"elsif", b"elif"]
                            .iter()
                            .any(|w| self.word_at(word, w))
                    }
                    "case_statement" => self.word_at(word, b"when"),
                    _ => false,
                });
        Some(self.indent(self.row(block.start_byte())) + if closing { 0 } else { UNIT })
    }

    fn level(
        &self,
        path: &[Node<'_>],
        first: usize,
        row: usize,
        initial: usize,
        stop: &impl Fn() -> bool,
    ) -> Option<usize> {
        if self.grammar == Grammar::Php
            && path.iter().any(|node| {
                matches!(node.kind(), "text" | "text_interpolation" | "php_tag")
                    || matches!(node.kind(), "heredoc" | "nowdoc" | "encapsed_string")
                        && self.row(node.start_byte()) < row
            })
        {
            return None;
        }
        if matches!(self.grammar, Grammar::Sql(_)) {
            for &node in path.iter().rev() {
                if stop() {
                    return None;
                }
                let start = self.row(node.start_byte());
                if start < row {
                    match node.kind() {
                        "string" | "quoted_identifier" | "block_comment" => return None,
                        "statement" => return Some(self.indent(start) + UNIT),
                        _ => {}
                    }
                }
            }
            return Some(0);
        }
        if self.grammar == Grammar::Yaml {
            // Whitespace is part of YAML's tree and scalar payload. Preserve
            // the existing block hierarchy and content; flow brackets can be
            // indented using the same safe delimiter rules as other languages.
            return self.flow_or_preserve(path, first, row, stop);
        }
        for (index, &node) in path.iter().enumerate().rev() {
            if stop() {
                return None;
            }
            let parent = index.checked_sub(1).map(|previous| path[previous]);
            let start = self.row(node.start_byte());
            if start < row {
                let kind = node.kind();
                // Leading spaces on these lines are part of the token, not
                // code indent. Including the closing row avoids changing the
                // value of multiline strings whose delimiters strip indent.
                if is_literal(node)
                    || matches!(
                        kind,
                        "template_string"
                            | "interpreted_string_literal"
                            | "quoted_attribute_value"
                            | "AttValue"
                            | "string_value"
                            | "raw_string"
                    )
                    || (kind.contains("comment") && !matches!(kind, "line_comment" | "doc_comment"))
                    || matches!(kind, "CData" | "CDSect")
                {
                    return None;
                }
                if let Some(want) = self.delimited(node, parent, first, None, stop) {
                    return Some(want);
                }
            }
            if let Some(want) = self.rule(node, parent, first, row, start) {
                return Some(want);
            }
        }
        Some(initial)
    }

    fn flow_or_preserve(
        &self,
        path: &[Node<'_>],
        first: usize,
        row: usize,
        stop: &impl Fn() -> bool,
    ) -> Option<usize> {
        for &node in path.iter().rev() {
            if stop() {
                return None;
            }
            if matches!(
                node.kind(),
                "single_quote_scalar" | "double_quote_scalar" | "block_scalar"
            ) {
                return None;
            }
            if matches!(node.kind(), "flow_sequence" | "flow_mapping")
                && self.row(node.start_byte()) < row
            {
                return self.delimited(node, None, first, None, stop);
            }
        }
        // Leave block YAML, scalar rows and whitespace-only separators alone.
        None
    }

    fn delimited(
        &self,
        node: Node<'_>,
        parent: Option<Node<'_>>,
        first: usize,
        split: Option<usize>,
        stop: &impl Fn() -> bool,
    ) -> Option<usize> {
        let mut cursor = node.walk();
        if !cursor.goto_first_child() {
            return None;
        }
        let open = cursor.node();
        let closer = match open.kind() {
            "(" => ")",
            "[" => "]",
            "{" | "${" => "}",
            "<" if matches!(
                node.kind(),
                "type_arguments"
                    | "type_parameters"
                    | "template_argument_list"
                    | "template_parameter_list"
            ) =>
            {
                ">"
            }
            _ => return None,
        };
        if open.is_named() || open.is_missing() || open.end_byte() > split.unwrap_or(first) {
            return None;
        }
        let base = self.indent(self.row(open.start_byte()));
        // Avoid walking all children of a large block on every body row.
        let closing = self.starts_with(first, closer.as_bytes()) && {
            let mut end = node.walk();
            end.goto_last_child();
            let end = end.node();
            end.kind() == closer && end.start_byte() == first && !end.is_missing()
        };
        let switch = match node.kind() {
            "switch_body" if self.grammar.is_javascript() => Some((1, 2)),
            "switch_block" if self.grammar == Grammar::Java => Some((1, 2)),
            "compound_statement"
                if matches!(self.grammar, Grammar::COrCpp | Grammar::Cpp)
                    && parent.is_some_and(|p| p.kind() == "switch_statement") =>
            {
                Some((1, 2))
            }
            _ => None,
        };
        if let Some((label, body)) = switch {
            let is_label = [b"case".as_slice(), b"default".as_slice()]
                .into_iter()
                .any(|word| self.word_at(first, word));
            return Some(
                base + UNIT
                    * if closing {
                        0
                    } else if is_label {
                        label
                    } else {
                        body
                    },
            );
        }
        if !matches!(
            self.grammar,
            Grammar::Json | Grammar::JsonLd | Grammar::Wast
        ) {
            while !stop() && cursor.goto_next_sibling() {
                let next = cursor.node();
                if next.kind() == closer
                    || next.start_position().row != open.start_position().row
                    || split.is_some_and(|split| next.start_byte() >= split)
                {
                    break;
                }
                if !next.kind().contains("comment") && !next.is_missing() {
                    let spaces = self
                        .text
                        .slice(open.end_byte()..next.start_byte())
                        .bytes()
                        .take_while(|&b| b == b' ')
                        .count();
                    let at = if closing {
                        open.start_byte()
                    } else {
                        open.end_byte() + spaces
                    };
                    return Some(self.column(at));
                }
            }
        }
        Some(base + if closing { 0 } else { UNIT })
    }

    fn rule(
        &self,
        node: Node<'_>,
        parent: Option<Node<'_>>,
        first: usize,
        row: usize,
        start: usize,
    ) -> Option<usize> {
        let kind = node.kind();
        if matches!(self.grammar, Grammar::Python | Grammar::Sass) {
            if kind == "block"
                && let Some(parent) = parent
            {
                let base = self.row(parent.start_byte());
                if base < row {
                    return Some(self.indent(base) + UNIT);
                }
            }
        }
        if self.grammar == Grammar::Lua {
            if kind == "block"
                && let Some(parent) = parent
            {
                let base = self.row(parent.start_byte());
                if base < row {
                    return Some(self.indent(base) + UNIT);
                }
            }
            if start < row
                && matches!(
                    kind,
                    "function_declaration"
                        | "function_definition"
                        | "if_statement"
                        | "for_statement"
                        | "while_statement"
                        | "repeat_statement"
                        | "do_statement"
                )
            {
                return Some(self.indent(start));
            }
        }
        if matches!(
            self.grammar,
            Grammar::Html | Grammar::Vue | Grammar::Xml | Grammar::Tsx | Grammar::JavaScript
        ) && start < row
        {
            if matches!(
                kind,
                "start_tag"
                    | "end_tag"
                    | "self_closing_tag"
                    | "STag"
                    | "ETag"
                    | "EmptyElemTag"
                    | "jsx_opening_element"
                    | "jsx_closing_element"
                    | "jsx_self_closing_element"
            ) {
                return Some(self.column(node.start_byte()) + UNIT);
            }
            if matches!(
                kind,
                "element" | "script_element" | "style_element" | "jsx_element"
            ) {
                return Some(
                    self.indent(start)
                        + if self.starts_with(first, b"</") {
                            0
                        } else {
                            UNIT
                        },
                );
            }
        }
        if self.grammar == Grammar::Go
            && start < row
            && matches!(
                kind,
                "expression_switch_statement" | "type_switch_statement" | "select_statement"
            )
        {
            // Go aligns case labels with the switch, unlike C/Java/JS.
            let outer = self.starts_with(first, b"}")
                || self.word_at(first, b"case")
                || self.word_at(first, b"default");
            return Some(self.indent(start) + if outer { 0 } else { UNIT });
        }
        if self.grammar.is_javascript()
            || matches!(
                self.grammar,
                Grammar::COrCpp | Grammar::Cpp | Grammar::Java | Grammar::Go | Grammar::Rust
            )
        {
            if start < row
                && matches!(
                    kind,
                    "if_statement"
                        | "if_expression"
                        | "for_statement"
                        | "while_statement"
                        | "enhanced_for_statement"
                        | "try_statement"
                )
            {
                let closes = self.starts_with(first, b"{")
                    || self.word_at(first, b"else")
                    || self.word_at(first, b"catch")
                    || self.word_at(first, b"finally");
                return Some(self.indent(start) + if closes { 0 } else { UNIT });
            }
            if start < row && kind == "else_clause" {
                return Some(
                    self.indent(start)
                        + if self.starts_with(first, b"{") {
                            0
                        } else {
                            UNIT
                        },
                );
            }
            if start < row
                && matches!(
                    kind,
                    "lexical_declaration"
                        | "local_variable_declaration"
                        | "variable_declaration"
                        | "let_declaration"
                        | "expression_statement"
                        | "return_statement"
                        | "assignment_statement"
                        | "short_var_declaration"
                        | "arrow_function"
                        | "pair"
                        | "match_arm"
                )
                && !matches!(self.grammar, Grammar::Json | Grammar::JsonLd)
            {
                return Some(self.indent(start) + UNIT);
            }
        }
        if matches!(self.grammar, Grammar::Css | Grammar::Less | Grammar::Scss)
            && start < row
            && kind == "declaration"
        {
            return Some(self.indent(start) + UNIT);
        }
        None
    }

    fn starts_with(&self, offset: usize, bytes: &[u8]) -> bool {
        let Some(end) = offset
            .checked_add(bytes.len())
            .filter(|&end| end <= self.text.len())
        else {
            return false;
        };
        self.text
            .slice(offset..)
            .bytes()
            .take(end - offset)
            .eq(bytes.iter().copied())
    }

    fn word_at(&self, offset: usize, word: &[u8]) -> bool {
        self.starts_with(offset, word)
            && self
                .text
                .slice(offset..)
                .bytes()
                .nth(word.len())
                .is_none_or(|b| !b.is_ascii_alphanumeric() && b != b'_' && b < 0x80)
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, fs, time::Instant};

    use gpui_kit::TestAppContext;

    use super::{Grammar, Rope, Selection, prepare, supported};
    use crate::{
        Side,
        structure::{Command, parse},
        workspace_tests::Harness,
    };

    const KEYS: [&str; 3] = if cfg!(target_os = "macos") {
        ["cmd-alt-\\", "cmd-z", "cmd-shift-z"]
    } else {
        ["ctrl-alt-\\", "ctrl-z", "ctrl-y"]
    };

    fn reindent(grammar: Grammar, source: &str) -> Option<String> {
        let rope = Rope::from(source);
        let tree = parse(grammar, &rope, || false).unwrap();
        let selection = Selection {
            anchor: 0,
            head: rope.len(),
        };
        let edit = prepare(
            tree.root_node(),
            None,
            grammar,
            &rope,
            selection,
            &mut [],
            4,
            &|| false,
        )?;
        let mut result = source.to_owned();
        result.replace_range(
            edit.replacement.from..edit.replacement.to,
            &edit.replacement.insert,
        );
        Some(result)
    }

    #[test]
    fn manual_indentation_matches_codemirror_text_and_selection() {
        fn unmark(marked: &str) -> (String, std::ops::Range<usize>) {
            let start = marked.find('|').unwrap();
            let end = marked.rfind('|').unwrap();
            (
                marked.replace('|', ""),
                start..if start == end { end } else { end - 1 },
            )
        }
        for (input, expected, outdent, tab_width) in [
            ("|", "  |", false, 4),
            ("a\n|", "a\n  |", false, 4),
            ("|甲\n乙", "  |甲\n乙", false, 4),
            ("甲\n|乙\n|末", "甲\n  |乙\n|末", false, 4),
            ("a|\n\n  b\n|c", "  a|\n  \n    b\n|c", false, 4),
            ("\t|甲", "  \t|甲", false, 8),
            ("\t|甲", "  |甲", true, 4),
            ("\t|甲", "      |甲", true, 8),
            (" \t |甲", "   |甲", true, 4),
            ("  |  甲", "  |甲", true, 4),
            ("|    甲", "|  甲", true, 4),
            ("\u{3000}|甲", "|甲", true, 4),
            ("   甲|\n\t乙\n|末", " 甲|\n  乙\n|末", true, 4),
            ("\t  |甲\n\t\t|乙", "    |甲\n      |乙", true, 4),
        ] {
            let (mut src, range) = unmark(input);
            let (dst, selection) = unmark(expected);
            let plan = super::manual(&Rope::from(src.as_str()), range, outdent, tab_width)
                .unwrap()
                .unwrap_or_else(|| panic!("expected a change for {input:?}"));
            src.replace_range(plan.edit.from..plan.edit.to, &plan.edit.insert);
            assert_eq!(src, dst, "{input:?}");
            assert_eq!(plan.selection, selection, "{input:?}");
        }

        assert!(
            super::manual(&Rope::from("甲"), 0..0, true, 4)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn syntax_indentation_matches_tauri_fixtures() {
        for (grammar, src, expected) in [
            (
                Grammar::Wast,
                " (module\n    (func $x\n(result i32)\n i32.const 1\n  )\n )",
                "(module\n  (func $x\n    (result i32)\n    i32.const 1\n  )\n)",
            ),
            (
                Grammar::for_name("query.sql").unwrap(),
                " SELECT (\nfoo,\nbar\n)\nfrom t;\n   SELECT b;",
                "SELECT (\n  foo,\n  bar\n  )\n  from t;\nSELECT b;",
            ),
            (
                Grammar::Json,
                "  {\n \t\"甲\": [\n0,\n          {\"test\": 7},\n 1\n          ],\n    \"x\": 9\n    }",
                "{\n  \"甲\": [\n    0,\n    {\"test\": 7},\n    1\n  ],\n  \"x\": 9\n}",
            ),
            (
                Grammar::Json,
                "{\n    \"x\": [ 1,\n       2,\n 3\n          ]\n  }",
                "{\n  \"x\": [ 1,\n    2,\n    3\n  ]\n}",
            ),
            (
                Grammar::Rust,
                "fn f() {\n       let v = call(1,\n 2,\n    3);\n}",
                "fn f() {\n  let v = call(1,\n               2,\n               3);\n}",
            ),
            (
                Grammar::Rust,
                "fn f() {\n      let v = Some(\n 3,\n  );\n\tif x {\n now();\n        }\n  }",
                "fn f() {\n  let v = Some(\n    3,\n  );\n  if x {\n    now();\n  }\n}",
            ),
            (
                Grammar::COrCpp,
                "int f(int k) {\nswitch (k) {\ncase 1:\nx++;\n        break;\n   default:\nbreak;\n   }\n     return k;\n  }",
                "int f(int k) {\n  switch (k) {\n    case 1:\n      x++;\n      break;\n    default:\n      break;\n  }\n  return k;\n}",
            ),
            (
                Grammar::JavaScript,
                "function f(k) {\nswitch (k) {\ncase 1:\nx++;\n        break;\n   default:\nbreak;\n   }\n     return k;\n  }",
                "function f(k) {\n  switch (k) {\n    case 1:\n      x++;\n      break;\n    default:\n      break;\n  }\n  return k;\n}",
            ),
            (
                Grammar::JavaScript,
                "const sum = 1 +\n       2;\nif (done)\nshow();\nelse\n  hide();\nconst f = (a) =>\n a + 1;",
                "const sum = 1 +\n  2;\nif (done)\n  show();\nelse\n  hide();\nconst f = (a) =>\n  a + 1;",
            ),
            (
                Grammar::JavaScript,
                "function f(){\n      const 甲 = g(\"🧪\", h(\"a\u{301}\", 1,\n  2));\n}",
                "function f(){\n  const 甲 = g(\"🧪\", h(\"a\u{301}\", 1,\n                     2));\n}",
            ),
            (
                Grammar::Python,
                "def f():\n        x = 1\n        if x:\n                  print(x)\n        print('done')\n\nf()",
                "def f():\n  x = 1\n  if x:\n    print(x)\n  print('done')\n\nf()",
            ),
            (
                Grammar::Go,
                "package p\nfunc f(k int){\nswitch k {\ncase 1:\nprintln(k)\n}\n}",
                "package p\nfunc f(k int){\n  switch k {\n  case 1:\n    println(k)\n  }\n}",
            ),
            (
                Grammar::Css,
                "@media screen {\n .a {\n background:\n   red;\n    }\n}",
                "@media screen {\n  .a {\n    background:\n      red;\n  }\n}",
            ),
            (
                Grammar::Xml,
                "<outer>\n<inner a=\"1\"\n   b=\"2\">\n text\n </inner>\n          </outer>",
                "<outer>\n  <inner a=\"1\"\n    b=\"2\">\n    text\n  </inner>\n</outer>",
            ),
            (
                Grammar::Html,
                "  <div\n   class=\"x\">\n<p>\n    foo\n  </p>\n    <script>\nconst x = 1;\n  </script>\n    </div>",
                "<div\n  class=\"x\">\n  <p>\n    foo\n  </p>\n  <script>\n    const x = 1;\n  </script>\n</div>",
            ),
            (
                Grammar::Lua,
                "local function f()\n     if a then\n  print(a)\n     else\n  print(b)\n end\nend",
                "local function f()\n  if a then\n    print(a)\n  else\n    print(b)\n  end\nend",
            ),
            (
                Grammar::Java,
                "class Foo {\n int f(int k) {\n  switch (k) {\ncase 1:\nk++;\nbreak;\ndefault:\nbreak;\n }\nreturn k;\n }\n}",
                "class Foo {\n  int f(int k) {\n    switch (k) {\n      case 1:\n        k++;\n        break;\n      default:\n        break;\n    }\n    return k;\n  }\n}",
            ),
            (
                Grammar::TypeScript,
                "interface X {\nid:string;\n}\nconst f = <T>(a:T) =>\n a;",
                "interface X {\n  id:string;\n}\nconst f = <T>(a:T) =>\n  a;",
            ),
        ] {
            assert_eq!(reindent(grammar, src).as_deref(), Some(expected), "{src}");
            assert!(reindent(grammar, expected).is_none(), "{expected}");
        }
    }

    #[test]
    fn preserves_multiline_literal_data_and_unformatted_markdown_toml() {
        let template = "<?php\nfunction f() {\n      $s = <<<CONTENT\n    text\n    CONTENT;\n      return $s;\n}\n?>\n<pre>\n    keep\n</pre>";
        assert_eq!(
            reindent(Grammar::Php, template).as_deref(),
            Some(
                "<?php\nfunction f() {\n  $s = <<<CONTENT\n    text\n    CONTENT;\n  return $s;\n}\n?>\n<pre>\n    keep\n</pre>"
            )
        );
        let src = "def f():\n    text = '''looks\n  like data\n  \n    '''\n    return text\n";
        assert_eq!(
            reindent(Grammar::Python, src).as_deref(),
            Some("def f():\n  text = '''looks\n  like data\n  \n    '''\n  return text\n")
        );
        let src = "function f() {\n      const s = \x60🧪\n  \x60;\n      /* first\n \tkeep\n         */\n}";
        assert_eq!(
            reindent(Grammar::JavaScript, src).as_deref(),
            Some(
                "function f() {\n  const s = \x60🧪\n  \x60;\n  /* first\n \tkeep\n         */\n}"
            )
        );
        assert!(
            reindent(
                Grammar::Yaml,
                "a:\n   b: |\n      foo\n         bar\n   c: z\n"
            )
            .is_none()
        );
        assert!(!supported(Grammar::Toml));
        assert!(!supported(Grammar::Markdown));
        assert!(!supported(Grammar::Bash));
    }

    #[test]
    fn html_indents_embedded_code_but_preserves_unknown_payloads_and_literals() {
        let source = "<div>\n<script>\n let s = \x60one\n   two\n   \x60;\nfunction f() {\n  run(s);\n   }\n</script>\n\
            <script type=\"application/ld+json\">\n  {\n    \"s\": 1\n     }\n</script>\n\
            <style>\n h1 {\n color: red;\n }\n</style>\n\
            <script type=\"application/octet-stream\">\n     remain\n raw\n</script>\n</div>";
        let expected = concat!(
            "<div>\n  <script>\n    let s = \x60one\n   two\n   \x60;\n    function f() {\n      run(s);\n    }\n  </script>\n",
            "  <script type=\"application/ld+json\">\n    {\n      \"s\": 1\n    }\n  </script>\n",
            "  <style>\n    h1 {\n      color: red;\n    }\n  </style>\n",
            "  <script type=\"application/octet-stream\">\n     remain\n raw\n  </script>\n</div>",
        );
        assert_eq!(reindent(Grammar::Html, source).as_deref(), Some(expected));
        assert!(reindent(Grammar::Html, expected).is_none());
    }

    #[test]
    fn long_selection_reaches_the_last_declaration_and_can_be_canceled() {
        let pattern = "fn f() {\n      run();\n}\n";
        let source = pattern.repeat(10_000);
        let rope = Rope::from(source.as_str());
        let tree = parse(Grammar::Rust, &rope, || false).unwrap();
        let selection = Selection {
            anchor: 0,
            head: rope.len(),
        };
        let calls = Cell::new(0);
        assert!(
            prepare(
                tree.root_node(),
                None,
                Grammar::Rust,
                &rope,
                selection,
                &mut [],
                4,
                &|| {
                    calls.set(calls.get() + 1);
                    calls.get() > 1000
                }
            )
            .is_none()
        );
        let output = reindent(Grammar::Rust, &source).unwrap();
        assert_eq!(output, "fn f() {\n  run();\n}\n".repeat(10_000));

        // The same bound matters when all statements share one parent.
        let source = format!("fn big() {{\n{}}}", "      run();\n".repeat(20_000));
        let output = reindent(Grammar::Rust, &source).unwrap();
        assert_eq!(
            output,
            format!("fn big() {{\n{}}}", "  run();\n".repeat(20_000))
        );
    }

    #[test]
    #[ignore = "manual batch-indent timing; no GPUI paint or file I/O"]
    fn benchmark_30k_line_syntax_indent() {
        let source = "fn f() {\n      run();\n}\n".repeat(10_000);
        let rope = Rope::from(source.as_str());
        let selection = Selection {
            anchor: 0,
            head: rope.len(),
        };
        for run in 0..20 {
            let start = Instant::now();
            let tree = parse(Grammar::Rust, &rope, || false).unwrap();
            let parsed = start.elapsed();
            let edit = prepare(
                tree.root_node(),
                None,
                Grammar::Rust,
                &rope,
                selection,
                &mut [],
                4,
                &|| false,
            )
            .expect("the sample requires indentation");
            let finished = start.elapsed();
            std::hint::black_box(edit);
            println!(
                "sample={run} parse_ms={:.3} prepare_ms={:.3} total_ms={:.3}",
                parsed.as_secs_f64() * 1_000.,
                (finished - parsed).as_secs_f64() * 1_000.,
                finished.as_secs_f64() * 1_000.
            );
        }
    }

    #[gpui_test_core::test]
    fn indent_key_excludes_the_next_row_and_preserves_bom_mixed_endings_on_undo(
        cx: &mut TestAppContext,
    ) {
        let original = "\u{feff}fn f() {\r\n   let 甲 = \"🧪\";\r\tcall(甲);\n      }\r\n";
        let before = "fn f() {\n   let 甲 = \"🧪\";\n\tcall(甲);\n      }\n";
        let after = "fn f() {\n  let 甲 = \"🧪\";\n  call(甲);\n      }\n";
        let bytes = "\u{feff}fn f() {\r\n  let 甲 = \"🧪\";\r  call(甲);\n      }\r\n";
        let h = Harness::open_named(
            cx,
            ["left.rs", "right.txt"],
            [original.as_bytes(), b"other"],
        );
        h.update(cx, |view, window, cx| {
            let pane = view.pane(Side::Left);
            pane.editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                editor.set_selected_range_with_direction(
                    before.find("let").unwrap()..before.find("      }").unwrap(),
                    true,
                    cx,
                );
            });
        });
        h.press(cx, KEYS[0]);
        h.assert_text(cx, Side::Left, after);
        h.assert_text(cx, Side::Right, "other");
        assert_eq!(fs::read(&h.paths[0]).unwrap(), original.as_bytes());
        h.update(cx, |view, window, cx| {
            let pane = view.pane(Side::Left);
            let editor = pane.editor.read(cx);
            assert_eq!(
                editor.selected_range(),
                after.find("let").unwrap()..after.find("      }").unwrap()
            );
            assert!(editor.is_selection_reversed());
            view.save(Side::Left, false, false, window, cx);
        });
        cx.run_until_parked();
        assert_eq!(fs::read(&h.paths[0]).unwrap(), bytes.as_bytes());

        h.press(cx, KEYS[1]);
        h.assert_text(cx, Side::Left, before);
        h.update(cx, |view, window, cx| {
            let editor = view.pane(Side::Left).editor.read(cx);
            assert_eq!(
                editor.selected_range(),
                before.find("let").unwrap()..before.find("      }").unwrap()
            );
            assert!(editor.is_selection_reversed());
            view.save(Side::Left, false, false, window, cx);
        });
        cx.run_until_parked();
        assert_eq!(fs::read(&h.paths[0]).unwrap(), original.as_bytes());

        h.press(cx, KEYS[2]);
        h.assert_text(cx, Side::Left, after);
        h.update(cx, |view, window, cx| {
            view.save(Side::Left, false, false, window, cx)
        });
        cx.run_until_parked();
        assert_eq!(fs::read(&h.paths[0]).unwrap(), bytes.as_bytes());
    }

    #[gpui_test_core::test]
    fn indentation_does_not_rewrite_dirty_input_or_a_pane_locked_while_waiting(
        cx: &mut TestAppContext,
    ) {
        let before = "fn f() {\n      work();\n}";
        let edited = "fn f() {\n      甲work();\n}";
        let h = Harness::open_named(cx, ["left.rs", "right.txt"], [before.as_bytes(), b"other"]);
        let caret = before.find("work").unwrap();
        h.update(cx, |view, window, cx| {
            let editor = view.pane(Side::Left).editor.clone();
            editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                editor.set_selected_range(caret..caret, cx);
            });
            view.structure_command(Command::Indent, window, cx);
            view.toggle_lock(Side::Left, window, cx);
        });
        cx.run_until_parked();
        h.assert_text(cx, Side::Left, before);
        h.update(cx, |view, window, cx| {
            view.toggle_lock(Side::Left, window, cx);
            view.structure_command(Command::Indent, window, cx);
            view.pane(Side::Left)
                .editor
                .update(cx, |editor, cx| editor.replace("甲", window, cx));
        });
        cx.run_until_parked();
        h.assert_text(cx, Side::Left, edited);
        h.press(cx, KEYS[0]);
        h.assert_text(cx, Side::Left, "fn f() {\n  甲work();\n}");
        h.press(cx, KEYS[1]);
        h.assert_text(cx, Side::Left, edited);
        h.press(cx, KEYS[1]);
        h.assert_text(cx, Side::Left, before);
    }
}
