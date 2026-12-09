use std::ops::Range;

use super::{Command, Grammar, Rope, Selection, contains, matching_end, token_motion};
use tree_sitter::Node;

fn before_semicolon(n: Node<'_>) -> Range<usize> {
    let end = n
        .child_count()
        .checked_sub(1)
        .and_then(|i| n.child(i as u32))
        .filter(|c| c.kind() == ";")
        .and_then(|c| c.prev_sibling());
    n.start_byte()..end.map_or(n.end_byte(), |value| value.end_byte())
}

// In the Sass language a prefix immediately followed by #{...} belongs
// to the interpolation's opening token, even inside a class selector.
fn scss_interpolated_name(n: Node<'_>) -> Option<Node<'_>> {
    let selectors = if n.kind() == "rule_set" {
        n.named_child(0)?
    } else {
        n
    };
    let class = if selectors.kind() == "selectors" {
        selectors.named_child(0)?
    } else {
        selectors
    };
    if class.kind() != "class_selector" {
        return None;
    }
    let name = class.named_child(0)?;
    (name.kind() == "class_name"
        && [0, 1]
            .into_iter()
            .filter_map(|i| name.named_child(i))
            .any(|part| part.kind() == "interpolation" && name.start_byte() < part.start_byte()))
    .then_some(name)
}

// LESS exposes a computed class with no literal name as a recovered class
// selector, ending where the next token starts.
fn less_computed_class(n: Node<'_>) -> Option<Range<usize>> {
    if !matches!(n.kind(), "selectors" | "class_selector") {
        return None;
    }
    let class = if n.kind() == "selectors" {
        n.named_child(0)?
    } else {
        n
    };
    if class.kind() != "class_selector" {
        return None;
    }
    let name = class.named_child(0)?;
    if name.kind() != "class_name"
        || name.named_child(0)?.kind() != "interpolation"
        || name.byte_range() != name.named_child(0)?.byte_range()
    {
        return None;
    }
    let selectors = class.parent()?;
    if selectors.kind() != "selectors" || selectors.named_child_count() != 1 {
        return None;
    }
    let next = selectors.next_sibling()?;
    (next.kind() == "block").then(|| class.start_byte()..next.start_byte())
}

fn span(n: Node<'_>, grammar: Grammar) -> Range<usize> {
    match n.kind() {
        "declaration" => before_semicolon(n),
        "mixin_statement" if grammar == Grammar::Less => before_semicolon(n),
        "selectors" | "class_selector" if grammar == Grammar::Less => {
            less_computed_class(n).unwrap_or_else(|| n.byte_range())
        }
        "rule_set" | "selectors" | "class_selector"
            if matches!(grammar, Grammar::Sass | Grammar::Scss) =>
        {
            scss_interpolated_name(n)
                .map_or_else(|| n.byte_range(), |name| name.start_byte()..n.end_byte())
        }
        "interpolation"
            if matches!(grammar, Grammar::Sass | Grammar::Scss)
                && n.parent().is_some_and(|p| p.kind() == "class_name") =>
        {
            n.parent().unwrap().byte_range()
        }
        "#{" if matches!(grammar, Grammar::Sass | Grammar::Scss) => {
            let start = n.parent().and_then(|i| i.prev_sibling()).filter(|prefix| {
                prefix.kind() == "identifier" && prefix.end_byte() == n.start_byte()
            });
            let name = n
                .parent()
                .and_then(|i| i.parent())
                .filter(|p| grammar == Grammar::Sass && p.kind() == "class_name");
            start
                .or(name)
                .map_or(n.start_byte(), |prefix| prefix.start_byte())..n.end_byte()
        }
        _ => n.byte_range(),
    }
}

fn visible(n: Node<'_>, grammar: Grammar) -> bool {
    n.parent().is_none_or(|parent| {
        parent.kind() != "string_value"
            && !(grammar == Grammar::Sass && parent.kind() == "color_value")
            && !(grammar == Grammar::Less && parent.kind() == "interpolation")
    })
}

pub(super) fn step(
    grammar: Grammar,
    root: Node<'_>,
    text: &Rope,
    selection: Selection,
    command: Command,
    stop: &impl Fn() -> bool,
) -> Selection {
    if command != Command::Parent {
        // Tree-sitter excludes the whitespace after an interpolated class.
        // At that physical end it would already enter the following block.
        let pos = selection.head;
        let forward = matches!(command, Command::Right | Command::SelectRight);
        if grammar == Grammar::Sass
            && forward
            && pos < text.len()
            && let Some(dot) = root.descendant_for_byte_range(pos, pos + 1)
            && dot.kind() == "."
            && dot.parent().and_then(scss_interpolated_name).is_some()
        {
            let head = dot.end_byte();
            return Selection {
                head,
                anchor: if command == Command::SelectRight {
                    selection.anchor
                } else {
                    head
                },
            };
        }
        if grammar == Grammar::Less
            && matches!(command, Command::Right | Command::SelectRight)
            && let Some(left) = pos
                .checked_sub(1)
                .and_then(|start| root.descendant_for_byte_range(start, pos))
            && left.kind() == "}"
            && let Some(class) = left
                .parent()
                .and_then(|n| n.parent())
                .and_then(|n| n.parent())
            && let Some(range) = less_computed_class(class)
            && pos < range.end
        {
            return Selection {
                anchor: if command == Command::Right {
                    range.end
                } else {
                    selection.anchor
                },
                head: range.end,
            };
        }
        return token_motion(
            root,
            selection,
            command,
            stop,
            |n| visible(n, grammar),
            |n, forward| {
                if grammar == Grammar::Sass
                    && !forward
                    && n.kind() == "}"
                    && let Some(interpolation) = n.parent().filter(|p| p.kind() == "interpolation")
                {
                    return interpolation.parent().filter(|p| p.kind() == "class_name");
                }
                matching_end(n, forward, stop)
            },
            |n| {
                if n == root {
                    0..text.len()
                } else {
                    span(n, grammar)
                }
            },
        );
    }
    let range = selection.range();
    // The line break introducing a Sass body belongs to the block on its
    // right. Tree-sitter's zero-width lookup can return the selector on its left.
    if grammar == Grammar::Sass
        && range.is_empty()
        && range.start < text.len()
        && let Some(block) = root.descendant_for_byte_range(range.start, range.start + 1)
        && block.kind() == "block"
        && block.start_byte() == range.start
    {
        return Selection::forward(block.byte_range());
    }
    let mut node = root
        .descendant_for_byte_range(range.start, range.end)
        .unwrap_or(root);
    if range.is_empty()
        && let Some(left) = range
            .start
            .checked_sub(1)
            .and_then(|start| root.descendant_for_byte_range(start, range.start))
        && contains(node, &left.byte_range())
    {
        node = left;
    }
    let expands = |s: &Range<usize>| s != &range && s.start <= range.start && range.end <= s.end;
    while node != root && !stop() {
        let kind = node.kind();
        if grammar == Grammar::Sass
            && kind == "class_name"
            && let Some(part) = [0, 1]
                .into_iter()
                .filter_map(|i| node.named_child(i))
                .find(|part| part.kind() == "interpolation")
            && let Some(open) = part.child(0)
        {
            let prefix = node.start_byte()..open.end_byte();
            if expands(&prefix) {
                return Selection::forward(prefix);
            }
        }
        if matches!(grammar, Grammar::Sass | Grammar::Scss)
            && matches!(
                kind,
                "include_statement" | "mixin_statement" | "function_statement"
            )
            && let Some(first) = node.named_child(0)
            && let Some(name) = if matches!(first.kind(), "shorthand_include" | "shorthand_mixin") {
                first.next_named_sibling()
            } else {
                Some(first)
            }
            && let Some(args) = name
                .next_named_sibling()
                .filter(|p| matches!(p.kind(), "arguments" | "parameters"))
        {
            let call = name.start_byte()..args.end_byte();
            if expands(&call) {
                return Selection::forward(call);
            }
        }
        let hidden_group = matches!(kind, "parameter" | "argument")
            || (grammar == Grammar::Less
                && matches!(kind, "arguments" | "parameters")
                && node
                    .parent()
                    .is_some_and(|p| matches!(p.kind(), "mixin_definition" | "mixin_statement")));
        if visible(node, grammar) && !hidden_group && !node.is_missing() && !node.is_error() {
            let candidate = span(node, grammar);
            if expands(&candidate) {
                return Selection::forward(candidate);
            }
        }
        node = node.parent().unwrap_or(root);
    }
    selection
}
