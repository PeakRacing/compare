//! Jinja and Liquid interleave a template syntax tree with one HTML document.
//! All ranges use the original bytes, including where markup crosses a tag.
use super::{
    Command, Grammar, Rope, Selection, contains, html, html_overlay, matching_end, parse_ranges,
    token_motion_with_target,
};
use gpui_kit::component::input::RopeExt;
use std::ops::Range;
use tree_sitter::{Node, Point, Tree};

struct Tag {
    start: usize,
    open_end: usize,
    close_start: usize,
    end: usize,
    // Tree-sitter represents a Jinja raw/endraw directive as a single leaf.
    raw_word: Option<Range<usize>>,
}

pub(super) struct Template {
    tags: Vec<Tag>,
    markup: Vec<Range<usize>>,
    comments: Vec<Range<usize>>,
    tree: Option<Tree>,
    embedded: html::Navigation,
    grammar: Grammar,
}

fn cover(ranges: &[Range<usize>], pos: usize) -> Option<&Range<usize>> {
    let i = ranges.partition_point(|r| r.end < pos);
    ranges.get(i).filter(|r| r.start <= pos)
}

fn is_string(n: Node<'_>) -> bool {
    matches!(n.kind(), "string" | "string_literal")
}

// Match a whole directive name without copying a potentially long rope slice.
fn directive_is(text: &Rope, from: usize, to: usize, expected: &[u8]) -> bool {
    text.slice(from..to)
        .bytes()
        .skip_while(u8::is_ascii_whitespace)
        .take_while(u8::is_ascii_alphabetic)
        .eq(expected.iter().copied())
}

// An invalid expression can make the Jinja parser consume the entire tail
// as one ERROR, even after a real closing delimiter. Recover its tag spans
// so the following markup and scripts keep their own editor behavior.
fn recover_jinja_tail(
    text: &Rope,
    root: Node<'_>,
    mut start: usize,
    mut open_end: usize,
    tags: &mut Vec<Tag>,
    stop: &impl Fn() -> bool,
) -> Option<()> {
    let base = open_end;
    let mut input = text
        .slice(base..)
        .bytes()
        .enumerate()
        .map(|(i, b)| (i + base, b))
        .peekable();
    let mut raw = false;
    'tags: loop {
        let kind = text.get_byte(start + 1)?;
        let closer = if kind == b'{' { b'}' } else { kind };
        let mut quote = None;
        let mut braces = 0usize;
        let mut close = None;
        while let Some((i, b)) = input.next() {
            if i % 1024 == 0 && stop() {
                return None;
            }
            if let Some(q) = quote {
                if b == b'\\' {
                    input.next();
                } else if b == q {
                    quote = None;
                }
            } else if kind != b'#' && matches!(b, b'"' | b'\'') {
                quote = Some(b);
            } else if kind != b'#' && b == b'{' {
                braces += 1;
            } else if braces > 0 && b == b'}' {
                braces -= 1;
            } else if b == closer && input.peek().is_some_and(|(_, next)| *next == b'}') {
                input.next();
                close = Some(i);
                break;
            }
        }
        let end = close.map_or_else(
            || {
                // When parsing stopped mid-identifier, the unconsumed name
                // belongs to the trailing text of the incomplete template.
                let mut last = root;
                while let Some(child) = last.child(last.child_count().saturating_sub(1) as u32) {
                    last = child;
                }
                let at = last.end_byte();
                if at >= open_end
                    && matches!(text.get_byte(at), Some(b'$' | b'?'))
                    && text
                        .slice(at + 1..)
                        .chars()
                        .all(|ch| ch.is_alphanumeric() || ch == '_' || ch.is_whitespace())
                {
                    at
                } else {
                    text.len()
                }
            },
            |i| i + 2,
        );
        let trim_end = close.unwrap_or(end);
        let close_start = trim_end
            - usize::from(
                trim_end > open_end && matches!(text.get_byte(trim_end - 1), Some(b'-' | b'+')),
            );
        tags.push(Tag {
            start,
            open_end,
            close_start,
            end,
            raw_word: None,
        });
        if close.is_none() {
            break;
        }
        if kind == b'%' {
            raw = directive_is(text, open_end, close_start, b"raw");
        }
        while let Some((i, byte)) = input.next() {
            if i % 1024 == 0 && stop() {
                return None;
            }
            if byte != b'{' {
                continue;
            }
            let Some(&(_, kind @ (b'%' | b'#' | b'{'))) = input.peek() else {
                continue;
            };
            let body = i + 2 + usize::from(matches!(text.get_byte(i + 2), Some(b'+' | b'-')));
            if raw && (kind != b'%' || !directive_is(text, body, text.len(), b"endraw")) {
                continue;
            }
            input.next();
            if body > i + 2 {
                input.next();
            }
            start = i;
            open_end = body;
            continue 'tags;
        }
        break;
    }
    Some(())
}

impl Template {
    pub(super) fn parse(
        root: Node<'_>,
        text: &Rope,
        grammar: Grammar,
        stop: &impl Fn() -> bool,
    ) -> Option<Self> {
        let mut tags = Vec::new();
        let mut comment_blocks = Vec::new();
        let mut opened = None;
        let mut cursor = root.walk();
        loop {
            if stop() {
                return None;
            }
            let n = cursor.node();
            let start = n.start_byte();
            let end = n.end_byte();
            if grammar == Grammar::Liquid && n.kind() == "comment" && n.child_count() > 0 {
                comment_blocks.push(n.byte_range());
            }
            if !is_string(n) && cursor.goto_first_child() {
                continue;
            }
            if matches!(n.kind(), "raw_start" | "raw_end")
                && end >= start + 4
                && text.get_byte(start) == Some(b'{')
            {
                let open_end =
                    start + 2 + usize::from(matches!(text.get_byte(start + 2), Some(b'-' | b'+')));
                let close_start =
                    end - 2 - usize::from(matches!(text.get_byte(end - 3), Some(b'-' | b'+')));
                let mut word = open_end;
                while word < close_start
                    && text.get_byte(word).is_some_and(|b| b.is_ascii_whitespace())
                {
                    if stop() {
                        return None;
                    }
                    word += 1;
                }
                let word_end = word + if n.kind() == "raw_start" { 3 } else { 6 };
                tags.push(Tag {
                    start,
                    open_end,
                    close_start,
                    end,
                    raw_word: (word_end <= close_start).then_some(word..word_end),
                });
            } else if !n.is_missing()
                && !matches!(
                    n.kind(),
                    "string"
                        | "string_literal"
                        | "raw_body"
                        | "raw_content"
                        | "content"
                        | "template_content"
                )
                && (2..=3).contains(&(end - start))
            {
                let first = text.get_byte(start);
                let second = text.get_byte(start + 1);
                let penultimate = text.get_byte(end - 2);
                if first == Some(b'{') && matches!(second, Some(b'%' | b'{' | b'#')) {
                    if let Some((s, opening)) = opened.replace((start, end)) {
                        tags.push(Tag {
                            start: s,
                            open_end: opening,
                            close_start: start,
                            end: start,
                            raw_word: None,
                        });
                    }
                } else if text.get_byte(end - 1) == Some(b'}')
                    && matches!(penultimate, Some(b'%' | b'}' | b'#'))
                    && let Some((s, opening)) = opened.take()
                {
                    tags.push(Tag {
                        start: s,
                        open_end: opening,
                        close_start: start,
                        end,
                        raw_word: None,
                    });
                }
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    break;
                }
            }
            if cursor.node() == root {
                break;
            }
        }
        if let Some((start, open_end)) = opened {
            if grammar == Grammar::Jinja && root.has_error() {
                recover_jinja_tail(text, root, start, open_end, &mut tags, stop)?;
            } else {
                tags.push(Tag {
                    start,
                    open_end,
                    close_start: text.len(),
                    end: text.len(),
                    raw_word: None,
                });
            }
        }
        let mut markup = Vec::new();
        let mut comments = Vec::new();
        let mut at = 0;
        for (start, end) in tags
            .iter()
            .map(|t| (t.start, t.end))
            .chain(std::iter::once((text.len(), text.len())))
        {
            if stop() {
                return None;
            }
            if at < start {
                let gap = at..start;
                if cover(&comment_blocks, at).is_some_and(|c| gap.end <= c.end) {
                    comments.push(gap);
                } else {
                    markup.push(gap);
                }
            }
            at = end;
        }
        let point = |at| {
            let p = text.offset_to_point(at);
            Point::new(p.row, p.column)
        };
        let ranges: Vec<_> = markup
            .iter()
            .map(|r| tree_sitter::Range {
                start_byte: r.start,
                end_byte: r.end,
                start_point: point(r.start),
                end_point: point(r.end),
            })
            .collect();
        let tree = if ranges.is_empty() {
            None
        } else {
            Some(parse_ranges(Grammar::Html, text, &ranges, stop)?)
        };
        Some(Self {
            tags,
            markup,
            comments,
            tree,
            embedded: html::Navigation::in_template(ranges),
            grammar,
        })
    }

    pub(super) fn html_root(&self) -> Option<Node<'_>> {
        self.tree.as_ref().map(Tree::root_node)
    }

    pub(super) fn html_at(&self, at: usize) -> Option<Node<'_>> {
        let i = self.markup.partition_point(|range| range.end < at);
        self.markup
            .get(i)
            .filter(|range| range.start < at && at <= range.end)?;
        self.html_root()
    }

    fn tag_at(&self, pos: usize, forward: bool) -> Option<&Tag> {
        let i = self
            .tags
            .partition_point(|t| if forward { t.end <= pos } else { t.end < pos });
        self.tags.get(i).filter(|t| t.start <= pos)
    }

    pub(super) fn step(
        &mut self,
        root: Node<'_>,
        text: &Rope,
        selection: Selection,
        command: Command,
        stop: &impl Fn() -> bool,
    ) -> Selection {
        if command != Command::Parent {
            return self.motion(root, text, selection, command, stop);
        }
        let range = selection.range();
        let mut best = None;
        let html_end = self.markup.last().map(|r| r.end);
        let at_html_end = range.is_empty() && html_end == Some(range.start);
        let start_edge = range.is_empty()
            && !at_html_end
            && (self
                .tag_at(range.start, true)
                .is_some_and(|t| t.start == range.start)
                || cover(&self.markup, range.start).is_some_and(|r| r.start == range.start)
                || cover(&self.comments, range.start).is_some_and(|r| r.start == range.start));
        let mut consider = |r: Range<usize>| {
            if r.start <= range.start
                && range.end <= r.end
                && range != r
                && !(start_edge && r.end == range.start)
                && !(at_html_end && r.start == range.start)
                && best
                    .as_ref()
                    .is_none_or(|b: &Range<usize>| r.len() < b.len())
            {
                best = Some(r);
            }
        };
        if let Some(tag) = self
            .tag_at(range.start, true)
            .or_else(|| self.tag_at(range.start, false))
        {
            consider(tag.start..tag.open_end);
            consider(tag.close_start..tag.end);
            if let Some(word) = &tag.raw_word {
                consider(word.clone());
            }
            consider(tag.start..tag.end);
        }
        if let Some(r) = cover(&self.markup, range.start) {
            consider(r.clone());
        }
        if let Some(r) = cover(&self.comments, range.start) {
            consider(r.clone());
        }
        let mut n = root
            .descendant_for_byte_range(range.start, range.end)
            .unwrap_or(root);
        if range.is_empty()
            && let Some(left) = range
                .start
                .checked_sub(1)
                .and_then(|p| root.descendant_for_byte_range(p, range.start))
            && (contains(n, &left.byte_range()) || matches!(n.kind(), "[" | "]") && !visible(n))
        {
            n = left;
        }
        while n != root && !stop() {
            if !n.is_missing()
                && !n.is_error()
                && visible(n)
                && !matches!(
                    n.kind(),
                    "content"
                        | "template_content"
                        | "block"
                        | "else_block"
                        | "elif_block"
                        | "else_clause"
                        | "elsif_clause"
                        | "in_expression"
                )
            {
                let mut span = n.byte_range();
                match n.kind() {
                    "function_call" if self.grammar == Grammar::Jinja => {
                        // The desktop parser exposes the argument list separately
                        // from its callee. Tree-sitter stores both delimiters on the call.
                        if let Some(last) = n.child(n.child_count().saturating_sub(1) as u32)
                            && last.kind() == ")"
                            && !last.is_missing()
                            && let Some(first) = n.child(1).filter(|c| c.kind() == "(")
                        {
                            consider(first.start_byte()..last.end_byte());
                        }
                    }
                    "filter" if self.grammar == Grammar::Liquid => {
                        if let Some(pipe) = n.child(1).filter(|c| c.kind() == "|") {
                            span.start = pipe.start_byte();
                        }
                    }
                    "assignment_statement" => {
                        if let Some(name) = n.child(1) {
                            span.start = name.start_byte();
                        }
                    }
                    k if self.grammar == Grammar::Jinja
                        && k.ends_with("_statement")
                        && n.parent().is_some_and(|p| p.kind().ends_with("_block")) =>
                    {
                        span = 0..0
                    }
                    _ => {}
                }
                consider(span);
            }
            n = n.parent().unwrap_or(root);
        }
        if let Some(tree) = &self.tree {
            let html = tree.root_node();
            html_overlay::parents(
                &mut self.embedded,
                html,
                &self.markup,
                text,
                selection,
                stop,
                &mut consider,
            );
            if let (Some(first), Some(last)) = (self.markup.first(), self.markup.last()) {
                consider(first.start..last.end);
            }
        }
        best.map(Selection::forward).unwrap_or(selection)
    }

    fn motion(
        &mut self,
        root: Node<'_>,
        text: &Rope,
        selection: Selection,
        command: Command,
        stop: &impl Fn() -> bool,
    ) -> Selection {
        let at = selection.head;
        let forward = matches!(command, Command::Right | Command::SelectRight);
        if let Some(tag) = self.tag_at(at, forward)
            && let Some(word) = &tag.raw_word
            && (forward || at > tag.start)
        {
            let head = if forward {
                if tag.open_end <= at && at < word.end {
                    word.end
                } else {
                    tag.end
                }
            } else if word.start < at && at <= tag.close_start {
                word.start
            } else {
                tag.start
            };
            return Selection {
                head,
                anchor: if matches!(command, Command::Left | Command::Right) {
                    head
                } else {
                    selection.anchor
                },
            };
        }
        if let Some(body) = cover(&self.comments, at).or_else(|| {
            cover(&self.markup, at).filter(|r| if forward { r.start == at } else { r.end == at })
        }) && (body.start < at && at < body.end
            || forward && at == body.start
            || !forward && at == body.end)
        {
            let head = if forward { body.end } else { body.start };
            return Selection {
                head,
                anchor: if matches!(command, Command::Left | Command::Right) {
                    head
                } else {
                    selection.anchor
                },
            };
        }
        if let Some(markup) = cover(&self.markup, at)
            && markup.start < at
            && at < markup.end
            && let Some(tree) = &self.tree
        {
            let html = tree.root_node();
            return self
                .embedded
                .move_head(html, text, selection, command, stop)
                .unwrap_or_else(|| {
                    html_overlay::move_head(html, &self.markup, selection, command, stop)
                });
        }
        token_motion_with_target(
            root,
            selection,
            command,
            stop,
            visible,
            |n, forward| {
                if let Some(tag) = self.tag_at(
                    if forward {
                        n.start_byte()
                    } else {
                        n.end_byte()
                    },
                    forward,
                ) && tag.close_start < tag.end
                    && (forward && n.start_byte() == tag.start && n.end_byte() == tag.open_end
                        || !forward && n.start_byte() == tag.close_start && n.end_byte() == tag.end)
                {
                    return if forward { tag.end } else { tag.start };
                }
                let matched = matching_end(n, forward, stop).unwrap_or(n);
                if forward {
                    matched.end_byte()
                } else {
                    matched.start_byte()
                }
            },
            |n| {
                if n == root {
                    0..text.len()
                } else {
                    n.byte_range()
                }
            },
        )
    }
}

fn visible(n: Node<'_>) -> bool {
    n.parent().is_none_or(|p| {
        !is_string(p)
            && !(matches!(n.kind(), "[" | "]")
                && matches!(p.kind(), "primary_expression" | "access"))
    })
}
