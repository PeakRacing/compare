//! Embedded HTML bodies have their own indentation rules and literal ranges.

use std::ops::Range;

use gpui_kit::component::input::Rope;
use tree_sitter::{Node, Tree};

use super::super::html::body_grammar;
use super::{Grammar, Indentation, UNIT};

#[derive(Default)]
pub(super) struct BodyCache {
    span: Range<usize>,
    body: Option<Body>,
}

struct Body {
    grammar: Grammar,
    tree: Tree,
}

impl BodyCache {
    pub(super) fn prepare(&mut self, text: &Rope, raw: Node<'_>, stop: &impl Fn() -> bool) {
        self.span = raw.byte_range();
        self.body = body_grammar(text, raw, stop).and_then(|grammar| {
            crate::structure::parse_ranges(grammar, text, &[raw.range()], stop)
                .map(|tree| Body { grammar, tree })
        });
    }

    pub(super) fn indent(
        &mut self,
        context: &mut Indentation<'_>,
        raw: Node<'_>,
        element: Node<'_>,
        range: Range<usize>,
        row: usize,
        stop: &impl Fn() -> bool,
    ) -> Option<usize> {
        if self.span != raw.byte_range() {
            self.prepare(context.text, raw, stop);
        }
        let body = self.body.as_ref()?;
        let root = body.tree.root_node();
        let mut node = root
            .descendant_for_byte_range(range.start, range.end)
            .unwrap_or(root);
        let mut path = Vec::new();
        loop {
            if stop() || node.is_error() {
                return None;
            }
            path.push(node);
            let Some(parent) = node.parent() else {
                break;
            };
            node = parent;
        }
        path.reverse();
        let start = element.start_position().row;
        let initial = context.indent(start) + UNIT;
        let html = std::mem::replace(&mut context.grammar, body.grammar);
        let result = context.level(&path, range.start, row, initial, stop);
        context.grammar = html;
        result
    }
}
