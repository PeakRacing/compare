//! Navigation inside HTML projected over discontiguous regions of a template.
use super::{Command, Rope, Selection, html, token_motion};
use std::ops::Range;
use tree_sitter::Node;

pub(super) fn move_head(
    html: Node<'_>,
    regions: &[Range<usize>],
    selection: Selection,
    command: Command,
    stop: &impl Fn() -> bool,
) -> Selection {
    token_motion(
        html,
        selection,
        command,
        stop,
        |n| {
            n.parent()
                .is_none_or(|p| p.kind() != "quoted_attribute_value")
        },
        |n, forward| {
            let tag = n.parent()?;
            if forward && matches!(n.kind(), "<" | "</") {
                tag.child(tag.child_count().checked_sub(1)? as u32)
                    .filter(|last| matches!(last.kind(), ">" | "/>") && !last.is_missing())
            } else if !forward && matches!(n.kind(), ">" | "/>") {
                tag.child(0)
                    .filter(|first| matches!(first.kind(), "<" | "</"))
            } else {
                None
            }
        },
        |n| {
            if n.kind() == "text" {
                text_span(n, regions)
            } else {
                n.byte_range()
            }
        },
    )
}

pub(super) fn parents(
    embedded: &mut html::Navigation,
    html: Node<'_>,
    regions: &[Range<usize>],
    text: &Rope,
    selection: Selection,
    stop: &impl Fn() -> bool,
    mut consider: impl FnMut(Range<usize>),
) {
    let range = selection.range();
    let nested = embedded.step(html, text, selection, Command::Parent, stop);
    if nested != selection {
        let span = nested.range();
        if let Some(n) = html.descendant_for_byte_range(span.start, span.end) {
            if (n.kind() == "attribute_value"
                || !regions.is_empty() && matches!(n.kind(), "\"" | "'"))
                && let Some(quoted) = n.parent()
                && quoted.kind() == "quoted_attribute_value"
            {
                if range.is_empty()
                    && range.start == quoted.start_byte()
                    && let Some(region) =
                        regions.get(regions.partition_point(|r| r.end <= range.start))
                    && region.end < quoted.end_byte()
                    && let Some(eq) = quoted
                        .prev_sibling()
                        .filter(|n| n.kind() == "=" && n.end_byte() == range.start)
                {
                    consider(eq.byte_range());
                }
                consider(quoted.byte_range());
            } else if n.kind() != "text" {
                consider(span);
            }
        }
    }
    // HTML text may span a template tag, or include whitespace
    // omitted by Tree-sitter's text node. Its two neighbouring
    // tags define the display range in the original document.
    let mut n = html
        .descendant_for_byte_range(range.start, range.start)
        .unwrap_or(html);
    loop {
        if stop() {
            return;
        }
        if n.kind() == "text" {
            consider(text_span(n, regions));
        } else if matches!(n.kind(), "element" | "document") {
            let mut c = n.walk();
            if c.goto_first_child_for_byte(range.start).is_some() {
                if let Some(prev) = c.node().prev_sibling().filter(|s| s.kind() == "text") {
                    consider(text_span(prev, regions));
                }
                if c.node().kind() == "text" {
                    consider(text_span(c.node(), regions));
                }
            }
        }
        if n == html {
            break;
        }
        n = n.parent().unwrap_or(html);
    }
}

fn text_span(n: Node<'_>, regions: &[Range<usize>]) -> Range<usize> {
    let start = n.prev_sibling().map_or(n.start_byte(), |s| s.end_byte());
    let end = n.next_sibling().map_or(n.end_byte(), |s| s.start_byte());
    // Include whitespace inside markup, but not a neighbouring template
    // directive. A single text node can still span several HTML regions.
    let first = regions.partition_point(|r| r.end <= n.start_byte());
    let past = regions.partition_point(|r| r.start < n.end_byte());
    if first < past {
        start.max(regions[first].start)..end.min(regions[past - 1].end)
    } else {
        start..end
    }
}
