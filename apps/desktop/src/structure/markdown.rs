//! Markdown blocks and their on-demand inline trees share document offsets.

use std::ops::Range;

use gpui_kit::component::input::{Rope, RopeExt};
use tree_sitter::{Node, Tree};

use super::{
    Command, Grammar, Selection, child_toward, contains, parse_input, parse_language_ranges,
    rope_bytes,
};

pub(crate) mod paste;

pub(super) fn block_bytes(text: &Rope, offset: usize) -> &[u8] {
    // The block grammar requires a final LF to resolve some EOF constructs,
    // such as an empty list item or a setext heading. Supply it only to the parser.
    let len = text.len();
    if offset == len {
        b"\n"
    } else {
        rope_bytes(text, offset, len)
    }
}

pub(super) fn parse_blocks(text: &Rope, stop: &impl Fn() -> bool) -> Option<Tree> {
    parse_input(
        Grammar::Markdown.language(),
        &[],
        |offset, _| block_bytes(text, offset),
        stop,
    )
}

#[derive(Default)]
pub(super) struct Navigation {
    // The owner discards the region when it repairs the block tree for an edit.
    last_inline: Option<(Range<usize>, Tree)>,
}

impl Navigation {
    pub(super) fn step(
        &mut self,
        root: Node<'_>,
        text: &Rope,
        selection: Selection,
        command: Command,
        stop: &impl Fn() -> bool,
    ) -> Selection {
        if command == Command::Parent {
            return self
                .parent(root, text, selection.range(), stop)
                .map(|span| Selection {
                    anchor: span.start,
                    head: span.end,
                })
                .unwrap_or(selection);
        }
        let head = selection.head;
        let forward = matches!(command, Command::Right | Command::SelectRight);
        let extend = matches!(command, Command::SelectLeft | Command::SelectRight);
        let near = probe(root, head, forward);
        let next = ancestors(near, stop)
            .find(|node| inline_region(*node))
            .and_then(|node| self.inline_tree(node, text, stop))
            .and_then(|root| inline_boundary(root, head, forward, stop))
            .or_else(|| block_boundary(root, text, head, forward, stop));
        next.map(|next| Selection {
            anchor: if extend { selection.anchor } else { next },
            head: next,
        })
        .unwrap_or(selection)
    }

    fn parent(
        &mut self,
        root: Node<'_>,
        text: &Rope,
        selection: Range<usize>,
        stop: &impl Fn() -> bool,
    ) -> Option<Range<usize>> {
        let start = selection_node(root, &selection);
        for node in ancestors(start, stop) {
            if inline_region(node)
                && let Some(tree) = self.inline_tree(node, text, stop)
                && let Some(span) = inline_parent(tree, &selection, stop)
            {
                return Some(span);
            }
            if let Some(span) = block_span(node, text, &selection, stop)
                && expands(&span, &selection)
            {
                return Some(span);
            }
        }
        None
    }

    fn inline_tree(
        &mut self,
        node: Node<'_>,
        text: &Rope,
        stop: &impl Fn() -> bool,
    ) -> Option<Node<'_>> {
        let span = node.byte_range();
        if !self.last_inline.as_ref().is_some_and(|(s, _)| *s == span) {
            // Exclude list/quote continuation markers without copying or
            // shifting the content in the parser input.
            let mut remaining = node.range();
            let mut ranges = Vec::new();
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                if stop() {
                    return None;
                }
                if child.kind() != "block_continuation" || child.byte_range().is_empty() {
                    continue;
                }
                if remaining.start_byte < child.start_byte() {
                    ranges.push(tree_sitter::Range {
                        end_byte: child.start_byte(),
                        end_point: child.start_position(),
                        ..remaining
                    });
                }
                remaining.start_byte = child.end_byte();
                remaining.start_point = child.end_position();
            }
            if remaining.start_byte < remaining.end_byte {
                ranges.push(remaining);
            }
            if ranges.is_empty() {
                return None;
            }
            let tree =
                parse_language_ranges(tree_sitter_md::INLINE_LANGUAGE.into(), text, &ranges, stop)?;
            self.last_inline = Some((span, tree));
        }
        self.last_inline.as_ref().map(|(_, tree)| tree.root_node())
    }
}

fn inline_region(node: Node<'_>) -> bool {
    matches!(node.kind(), "inline" | "pipe_table")
}

fn ancestors<'a>(node: Node<'a>, stop: &impl Fn() -> bool) -> impl Iterator<Item = Node<'a>> {
    std::iter::successors(Some(node), Node::parent).take_while(|_| !stop())
}

fn probe(root: Node<'_>, head: usize, forward: bool) -> Node<'_> {
    let (from, to) = if forward {
        (head, head.saturating_add(1))
    } else {
        (head.saturating_sub(1), head)
    };
    root.descendant_for_byte_range(from, to).unwrap_or(root)
}

fn selection_node<'a>(root: Node<'a>, selection: &Range<usize>) -> Node<'a> {
    if selection.is_empty() {
        let right = probe(root, selection.start, true);
        let left = probe(root, selection.start, false);
        // At an exact boundary, prefer the smaller node when it is on the left.
        if contains(right, &left.byte_range()) {
            left
        } else {
            right
        }
    } else {
        root.descendant_for_byte_range(selection.start, selection.end)
            .unwrap_or(root)
    }
}

fn expands(span: &Range<usize>, selection: &Range<usize>) -> bool {
    span.start <= selection.start && selection.end <= span.end && span != selection
}

fn inline_parent(
    root: Node<'_>,
    selection: &Range<usize>,
    stop: &impl Fn() -> bool,
) -> Option<Range<usize>> {
    for node in ancestors(selection_node(root, selection), stop) {
        if let Some(url) = autolink(node)
            && expands(&url, selection)
        {
            return Some(url);
        }
        if let Some(span) = inline_span(node)
            && expands(&span, selection)
        {
            return Some(span);
        }
    }
    None
}

fn autolink(node: Node<'_>) -> Option<Range<usize>> {
    (matches!(node.kind(), "email_autolink" | "uri_autolink") && node.byte_range().len() > 2)
        .then(|| node.start_byte() + 1..node.end_byte() - 1)
}

fn inline_span(node: Node<'_>) -> Option<Range<usize>> {
    let span = node.byte_range();
    if node.is_error() || node.is_missing() || span.is_empty() {
        return None;
    }
    let kind = node.kind();
    if kind == "emphasis_delimiter" {
        if node.parent().is_some_and(|p| p.kind() == "strikethrough") {
            return None;
        }
        // Tree-sitter splits each half of ** into two tokens.
        let same = |other: Node<'_>| other.kind() == kind;
        let from = node
            .prev_sibling()
            .filter(|n| same(*n) && n.end_byte() == span.start)
            .map_or(span.start, |n| n.start_byte());
        let to = node
            .next_sibling()
            .filter(|n| same(*n) && n.start_byte() == span.end)
            .map_or(span.end, |n| n.end_byte());
        return Some(from..to);
    }
    // Link text is transparent. Literal punctuation is only syntax if
    // it introduces a link or image; punctuation inside a URL is data.
    ((!matches!(
        kind,
        "inline" | "link_text" | "image_description" | "strikethrough"
    ) && node.is_named())
        || (!node.is_named()
            && node.parent().is_some_and(|p| {
                matches!(
                    p.kind(),
                    "inline_link"
                        | "full_reference_link"
                        | "collapsed_reference_link"
                        | "shortcut_link"
                        | "image"
                )
            })))
    .then_some(span)
}

fn crosses(edge: usize, head: usize, forward: bool) -> bool {
    if forward { edge > head } else { edge < head }
}

fn edge(span: Range<usize>, forward: bool) -> usize {
    if forward { span.end } else { span.start }
}

fn inline_boundary(
    root: Node<'_>,
    head: usize,
    forward: bool,
    stop: &impl Fn() -> bool,
) -> Option<usize> {
    // Resolve from the direction of travel, then climb out of leaves at
    // their exact boundary. Transparent wrappers (e.g. link text)
    // can still have a meaningful child on the way.
    let start = probe(root, head, forward);
    let at = ancestors(start, stop)
        .find(|node| {
            node.start_byte() < head && head < node.end_byte() && inline_span(*node).is_some()
        })
        .unwrap_or(root);
    let mut cursor = at.walk();
    let mut last = at;
    let mut scan = true;
    while scan && !stop() {
        if let Some(span) = inline_span(cursor.node())
            && crosses(edge(span, forward), head, forward)
        {
            last = cursor.node();
        }
        if let Some(url) = autolink(cursor.node()) {
            // Autolinks have no explicit children in the inline grammar.
            // Expose the two brackets and the URL as separate stops.
            return [url.start, url.end, cursor.node().end_byte()]
                .into_iter()
                .find(|&end| forward && end > head)
                .or_else(|| {
                    [url.end, url.start, cursor.node().start_byte()]
                        .into_iter()
                        .find(|&end| !forward && end < head)
                });
        }
        if child_toward(&mut cursor, head, forward) {
            continue;
        }
        loop {
            if cursor.node() == last || stop() {
                scan = false;
                break;
            }
            if if forward {
                cursor.goto_next_sibling()
            } else {
                cursor.goto_previous_sibling()
            } {
                break;
            }
            if !cursor.goto_parent() {
                scan = false;
                break;
            }
        }
    }
    inline_span(last)
        .map(|span| edge(span, forward))
        .filter(|&end| crosses(end, head, forward))
}

fn block_span(
    node: Node<'_>,
    text: &Rope,
    selection: &Range<usize>,
    stop: &impl Fn() -> bool,
) -> Option<Range<usize>> {
    if node.is_error() || node.is_missing() || !node.is_named() {
        return None;
    }
    match node.kind() {
        "document"
        | "section"
        | "inline"
        | "block_continuation"
        | "language"
        | "pipe_table_header"
        | "pipe_table_row"
        | "pipe_table_cell"
        | "pipe_table_delimiter_row"
        | "pipe_table_delimiter_cell" => return None,
        "paragraph" if node.parent().is_some_and(|p| p.kind() == "setext_heading") => return None,
        "code_fence_content" => return fence_content(node, text, selection, stop),
        _ => {}
    }
    let mut span = node.byte_range();
    if let Some(tail) = node.named_child(node.named_child_count().saturating_sub(1) as u32)
        && tail.kind() == "block_continuation"
        && tail.end_byte() == span.end
    {
        span.end = tail.start_byte();
    }
    let literal_eof = node.kind() == "fenced_code_block"
        && span.end == text.len()
        && closing_fence(node, text, stop).is_none();
    if !literal_eof {
        while span.start < span.end && matches!(text.get_byte(span.end - 1), Some(b'\n' | b'\r')) {
            if stop() {
                return None;
            }
            span.end -= 1;
        }
    }
    while span.start < span.end && matches!(text.get_byte(span.start), Some(b' ' | b'\t')) {
        if stop() {
            return None;
        }
        span.start += 1;
    }
    (!span.is_empty()).then_some(span)
}

fn fence_content(
    node: Node<'_>,
    text: &Rope,
    selection: &Range<usize>,
    stop: &impl Fn() -> bool,
) -> Option<Range<usize>> {
    // The default CodeMirror Markdown configuration treats a fence as
    // unparsed code text. A quoted or listed fence has separate runs
    // of code text between the actual continuation prefixes.
    let close = closing_fence(node.parent()?, text, stop);
    if let Some((_, marker)) = &close
        && marker.start <= selection.start
        && selection.end <= marker.end
    {
        return Some(marker.clone());
    }
    let mut span = node.byte_range();
    let mut ended_at_continuation = false;
    if ancestors(node, stop).any(|p| matches!(p.kind(), "block_quote" | "list_item")) {
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            if stop() {
                return None;
            }
            if child.kind() != "block_continuation" || child.byte_range().is_empty() {
                continue;
            }
            if child.end_byte() <= selection.start {
                span.start = child.end_byte();
            } else {
                span.end = child.start_byte();
                ended_at_continuation = true;
                break;
            }
        }
    }
    let clipped =
        ended_at_continuation || close.as_ref().is_some_and(|(line, _)| *line <= span.end);
    if let Some((line, _)) = close {
        span.end = span.end.min(line);
    }
    if clipped && span.start < span.end && text.get_byte(span.end - 1) == Some(b'\n') {
        span.end -= 1;
    }
    (span.start < span.end).then_some(span)
}

fn closing_fence(
    node: Node<'_>,
    text: &Rope,
    stop: &impl Fn() -> bool,
) -> Option<(usize, Range<usize>)> {
    let first = node.named_child(0)?;
    let last = node.named_child(node.named_child_count().saturating_sub(1) as u32)?;
    if last != first && last.kind() == "fenced_code_block_delimiter" {
        let line = text.line_start_offset(last.start_position().row);
        let from = marker_start(text, last.start_byte(), last.end_byte())?;
        return Some((line, from..last.end_byte()));
    }
    // The block parser treats a closing fence on the final unterminated
    // line as content. Recognize it there without changing the buffer.
    let end = node.end_byte();
    if last.kind() != "code_fence_content" || end != text.len() {
        return None;
    }
    let line = text.line_start_offset(text.offset_to_point(end).row);
    if line <= first.end_byte() || line == end {
        return None;
    }
    let prefix = last
        .named_child(last.named_child_count().saturating_sub(1) as u32)
        .filter(|n| n.kind() == "block_continuation" && n.start_byte() == line);
    let from = marker_start(text, prefix.map_or(line, |n| n.end_byte()), end)?;
    let open = marker_start(text, first.start_byte(), first.end_byte())?;
    let byte = text.get_byte(open)?;
    let mut to = from;
    while to < end && text.get_byte(to) == Some(byte) && !stop() {
        to += 1;
    }
    if to - from < first.end_byte() - open {
        return None;
    }
    let mut tail = to;
    while tail < end && matches!(text.get_byte(tail), Some(b' ' | b'\t')) && !stop() {
        tail += 1;
    }
    (tail == end).then_some((line, from..to))
}

fn marker_start(text: &Rope, from: usize, end: usize) -> Option<usize> {
    (from..end.min(from.saturating_add(4))).find(|&at| text.get_byte(at) != Some(b' '))
}

fn block_boundary(
    root: Node<'_>,
    text: &Rope,
    head: usize,
    forward: bool,
    stop: &impl Fn() -> bool,
) -> Option<usize> {
    for node in ancestors(probe(root, head, forward), stop) {
        let span = block_span(node, text, &(head..head), stop);
        if let Some(span) = span {
            let end = edge(span, forward);
            if crosses(end, head, forward) {
                return Some(end);
            }
        }
    }
    super::boundary(root, head, forward, stop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::structure::{Grammar, parse};

    #[test]
    fn expands_markdown_like_the_installed_codemirror_language() {
        let paragraph = "Before **甲🧪bold** and [label](https://example.com) then `code`.";
        let setext = "Alpha `word`\n---------";
        let fenced = "```rust\nlet x = 12;  \n\nlet y = 9;\n```   ";
        let unclosed = "````rust\nlet v = 12;\n```\n";
        let quoted = "> ```js\n> let x = 12;  \n> \n> let y = 9;\n> ```   \n";
        let table = "| x | y |\n| --- | --- |\n| 1 | **bold** |";
        let cases: &[(&str, &str, &[&str])] = &[
            (paragraph, "bold", &["**甲🧪bold**", paragraph]),
            (
                paragraph,
                "label",
                &["[label](https://example.com)", paragraph],
            ),
            (
                paragraph,
                "example",
                &[
                    "https://example.com",
                    "[label](https://example.com)",
                    paragraph,
                ],
            ),
            (paragraph, "code", &["`code`", paragraph]),
            ("`code`", "code", &["`code`"]),
            (
                "   Before `word` and after.  \n",
                "word",
                &["`word`", "Before `word` and after.  "],
            ),
            (
                "# Heading `word`  ##   \n",
                "word",
                &["`word`", "# Heading `word`  ##   "],
            ),
            (setext, "word", &["`word`", setext]),
            (
                "> **bold\n> and stuff**\n",
                "stuff",
                &["**bold\n> and stuff**", "> **bold\n> and stuff**"],
            ),
            (fenced, "12", &["let x = 12;  \n\nlet y = 9;", fenced]),
            (unclosed, "12", &["let v = 12;\n```\n", unclosed]),
            (
                quoted,
                "y",
                &[
                    "let y = 9;",
                    &quoted[2..quoted.len() - 1],
                    &quoted[..quoted.len() - 1],
                ],
            ),
            (
                "<https://example.com>",
                "example",
                &["https://example.com", "<https://example.com>"],
            ),
            (table, "bold", &["**bold**", table]),
        ];
        for &(src, inside, expected) in cases {
            let text = Rope::from(src);
            let tree = parse(Grammar::Markdown, &text, || false).unwrap();
            let mut nav = Navigation::default();
            let caret = src.find(inside).unwrap() + 1;
            let mut selection = Selection {
                anchor: caret,
                head: caret,
            };
            for expected in expected {
                selection = nav.step(tree.root_node(), &text, selection, Command::Parent, &|| {
                    false
                });
                assert_eq!(&src[selection.range()], *expected, "{src:?}");
            }
            assert_eq!(
                nav.step(tree.root_node(), &text, selection, Command::Parent, &|| {
                    false
                }),
                selection,
                "{src:?}"
            );
        }
    }

    #[test]
    fn markdown_arrows_traverse_delimiters_and_preserve_selection_anchor() {
        let src = "Before **甲🧪bold** and [label](https://example.com) then `code`.";
        let text = Rope::from(src);
        let tree = parse(Grammar::Markdown, &text, || false).unwrap();
        let mut nav = Navigation::default();
        let cases = [
            ("**甲", 0, Command::Right, "**甲", 2),
            ("🧪bold", "🧪".len(), Command::Right, "** and", 2),
            ("** and", 2, Command::SelectLeft, "** and", 0),
            ("label", 1, Command::Right, "](", 1),
            ("example", 1, Command::Right, ") then", 0),
            ("`code", 0, Command::Right, "`code", 1),
            ("code`", 1, Command::SelectRight, "`.", 1),
            ("`.", 1, Command::SelectLeft, "`.", 0),
        ];
        for (from, from_delta, command, to, to_delta) in cases {
            let head = src.find(from).unwrap() + from_delta;
            let expected = src.find(to).unwrap() + to_delta;
            let result = nav.step(
                tree.root_node(),
                &text,
                Selection { anchor: head, head },
                command,
                &|| false,
            );
            assert_eq!(result.head, expected, "{from}:{from_delta}");
            assert_eq!(
                result.anchor,
                if matches!(command, Command::SelectLeft | Command::SelectRight) {
                    head
                } else {
                    expected
                }
            );
        }
    }
}
