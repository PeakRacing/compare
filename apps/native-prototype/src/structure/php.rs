//! PHP templates have two overlapping trees. Keep HTML in document byte
//! coordinates so a tag opened before PHP can still end after it.
use std::ops::Range;

use gpui_kit::component::input::{Rope, RopeExt};
use tree_sitter::{Node, Point, Tree};

use super::{
    Command, Grammar, Selection, html, html_overlay, matching_end, parse_ranges, token_motion,
};

struct Markup {
    text: Range<usize>,
    // CodeMirror groups the text with its surrounding PHP close/open tags.
    interpolation: Range<usize>,
}

pub(super) struct Template {
    markup: Vec<Markup>,
    tree: Option<Tree>,
    embedded: html::Navigation,
    last_markup_head: Option<usize>,
}

impl Template {
    pub(super) fn html_at(&self, at: usize) -> Option<Node<'_>> {
        let i = self.markup.partition_point(|part| part.text.end < at);
        self.markup
            .get(i)
            .filter(|part| part.text.start < at && at <= part.text.end)?;
        self.tree.as_ref().map(Tree::root_node)
    }

    pub(super) fn parse(root: Node<'_>, text: &Rope, stop: &impl Fn() -> bool) -> Option<Self> {
        let mut markup = Vec::new();
        let mut start = Some((0, 0));
        let mut offset = 0;
        for chunk in text.chunks() {
            if stop() {
                return None;
            }
            for (i, _) in chunk.match_indices('?') {
                if stop() {
                    return None;
                }
                let pos = offset + i;
                let open = pos > 0 && text.get_byte(pos - 1) == Some(b'<');
                let close = text.get_byte(pos + 1) == Some(b'>');
                if !(open || close) {
                    continue;
                }
                // Let the PHP parser resolve ambiguous spellings in strings,
                // heredocs, inline comments, and incomplete source.
                let Some(node) = root.descendant_for_byte_range(pos, pos + 1) else {
                    continue;
                };
                match node.kind() {
                    "php_tag" if open => {
                        if let Some((group, content)) = start.take() {
                            markup.push(Markup {
                                text: content..node.start_byte(),
                                interpolation: group..node.end_byte(),
                            });
                        }
                    }
                    "php_end_tag" if close => start = Some((node.start_byte(), node.end_byte())),
                    _ => {}
                }
            }
            offset += chunk.len();
        }
        if let Some((group, content)) = start {
            markup.push(Markup {
                text: content..text.len(),
                interpolation: group..text.len(),
            });
        }
        let point = |at| {
            let p = text.offset_to_point(at);
            Point::new(p.row, p.column)
        };
        let ranges: Vec<_> = markup
            .iter()
            .filter(|m| !m.text.is_empty())
            .map(|m| tree_sitter::Range {
                start_byte: m.text.start,
                end_byte: m.text.end,
                start_point: point(m.text.start),
                end_point: point(m.text.end),
            })
            .collect();
        // Empty included ranges mean "parse everything" to Tree-sitter.
        let tree = if ranges.is_empty() {
            None
        } else {
            Some(parse_ranges(Grammar::Html, text, &ranges, stop)?)
        };
        Some(Self {
            markup,
            tree,
            embedded: html::Navigation::in_template(ranges),
            last_markup_head: None,
        })
    }

    pub(super) fn step(
        &mut self,
        root: Node<'_>,
        text: &Rope,
        selection: Selection,
        command: Command,
        stop: &impl Fn() -> bool,
    ) -> Selection {
        let range = selection.range();
        let at = if command == Command::Parent {
            range.start
        } else {
            selection.head
        };
        let index = self.markup.partition_point(|m| m.interpolation.end < at);
        let nearby = self
            .markup
            .get(index)
            .filter(|m| m.interpolation.start <= at);
        let markup_for = |node: Node<'_>| {
            let i = self
                .markup
                .partition_point(|m| m.text.end <= node.start_byte());
            self.markup
                .get(i)
                .map(|m| m.text.clone())
                .filter(|r| r.start <= node.start_byte() && node.end_byte() <= r.end)
        };
        if command != Command::Parent {
            if let (Some(html), Some(m)) = (&self.tree, nearby)
                && !m.text.is_empty()
                && (m.text.start < at && at < m.text.end
                    || self.last_markup_head == Some(at) && at == m.text.end)
            {
                let html = html.root_node();
                let forward = matches!(command, Command::Right | Command::SelectRight);
                let mut next = if let Some(mut nested) = self
                    .embedded
                    .move_head(html, text, selection, command, stop)
                {
                    // At a split script the PHP text run owns its leading edge.
                    // The JS parser may resolve a skipped separator to an
                    // opening token on the other side of the interpolation.
                    if !forward && nested.head < m.text.start {
                        nested.head = m.text.start;
                    }
                    nested
                } else {
                    html_overlay::move_head(html, &[], selection, command, stop)
                };
                if matches!(command, Command::Left | Command::Right) {
                    next.anchor = next.head;
                }
                if next.head != at || at != m.text.end {
                    self.last_markup_head = Some(next.head);
                    return next;
                }
            }
            self.last_markup_head = None;
            return token_motion(
                root,
                selection,
                command,
                stop,
                visible,
                |n, forward| matching_end(n, forward, stop),
                |n| {
                    if n == root {
                        0..text.len()
                    } else if n.kind() == "text" {
                        markup_for(n).unwrap_or_else(|| n.byte_range())
                    } else {
                        n.byte_range()
                    }
                },
            );
        }
        self.last_markup_head = None;
        let mut best = None;
        let mut consider = |span: Range<usize>| {
            if span.start <= range.start
                && range.end <= span.end
                && span != range
                && best
                    .as_ref()
                    .is_none_or(|prior: &Range<usize>| span.len() < prior.len())
            {
                best = Some(span);
            }
        };
        if let Some(m) = nearby {
            consider(m.text.clone());
            consider(m.interpolation.clone());
        }
        let mut node = root
            .descendant_for_byte_range(range.start, range.end)
            .unwrap_or(root);
        if range.is_empty()
            && let Some(before) = range.start.checked_sub(1)
            && let Some(left) = root.descendant_for_byte_range(before, range.start)
            && super::contains(node, &left.byte_range())
        {
            node = left;
        }
        while node != root && !stop() {
            if visible(node)
                && !node.is_error()
                && !node.is_missing()
                && !matches!(node.kind(), "text" | "text_interpolation")
            {
                if matches!(
                    node.kind(),
                    "member_call_expression"
                        | "nullsafe_member_call_expression"
                        | "scoped_call_expression"
                ) && let Some(name) = node.child_by_field_name("name")
                {
                    consider(node.start_byte()..name.end_byte());
                }
                // PHP allows markup between an if body and a following
                // elseif/else. The language keeps this interpolation in the
                // conditional even when no further branch follows.
                let mut span = node.byte_range();
                if node.kind() == "if_statement"
                    && let Some(tail) = node
                        .next_named_sibling()
                        .filter(|n| n.kind() == "text_interpolation")
                {
                    span.end = tail.end_byte();
                }
                consider(span);
            }
            node = node.parent().unwrap_or(root);
        }
        if let Some(tree) = &self.tree {
            let html = tree.root_node();
            html_overlay::parents(
                &mut self.embedded,
                html,
                &[],
                text,
                selection,
                stop,
                consider,
            );
        }
        best.map(Selection::forward).unwrap_or(selection)
    }
}

fn visible(node: Node<'_>) -> bool {
    node.parent().is_none_or(|p| match p.kind() {
        "variable_name" | "string" => false,
        "encapsed_string" => !matches!(node.kind(), "string_content" | "escape_sequence" | "\""),
        _ => true,
    })
}
