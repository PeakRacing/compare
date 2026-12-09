//! Mixed-language navigation for HTML, sharing body detection with indentation.

use std::ops::Range;

use gpui_kit::component::input::{Rope, RopeExt};
use tree_sitter::{Node, Point, Tree};

use super::{
    Command, Grammar, Selection, boundary_with_root, enclosing_with, parse_input, parse_ranges,
    rope_bytes, step,
};

fn ascii_eq(text: &Rope, range: Range<usize>, name: &[u8]) -> bool {
    range.len() == name.len()
        && text
            .slice(range)
            .bytes()
            .zip(name)
            .all(|(a, b)| a.eq_ignore_ascii_case(b))
}

pub(super) fn body_grammar(
    text: &Rope,
    raw: Node<'_>,
    stop: &impl Fn() -> bool,
) -> Option<Grammar> {
    let tag = raw.prev_named_sibling()?;
    if tag.kind() != "start_tag" || tag.end_byte() != raw.start_byte() {
        return None;
    }
    tag_body_grammar(text, tag, stop)
}

fn tag_body_grammar(text: &Rope, tag: Node<'_>, stop: &impl Fn() -> bool) -> Option<Grammar> {
    let name = tag.named_child(0)?.byte_range();
    let script = ascii_eq(text, name.clone(), b"script");
    if !script && !ascii_eq(text, name, b"style") {
        return None;
    }
    let mut cursor = tag.walk();
    let mut lang = None;
    let mut mime = None;
    for attribute in tag
        .named_children(&mut cursor)
        .filter(|a| a.kind() == "attribute")
    {
        if stop() {
            return None;
        }
        let range = attribute.named_child(0)?.byte_range();
        if range.len() != 4 {
            continue;
        }
        let destination = if ascii_eq(text, range.clone(), b"lang") {
            &mut lang
        } else if ascii_eq(text, range, b"type") {
            &mut mime
        } else {
            continue;
        };
        if destination.is_some() {
            // Keep the first attribute, as HTML does for duplicates.
            continue;
        }
        let value = if let Some(value) = attribute.named_child(1) {
            if value.byte_range().len() > 128 {
                return None;
            }
            text.slice(value.byte_range())
                .to_string()
                .trim_matches(['\'', '"'])
                .trim()
                .to_ascii_lowercase()
        } else {
            String::new()
        };
        *destination = Some(value);
    }
    let mime = mime.as_deref().unwrap_or("");
    let lang = lang.as_deref().unwrap_or("");
    match script {
        false
            if matches!(lang, "" | "css")
                && matches!(
                    mime,
                    "" | "text/css"
                        | "text/stylesheet"
                        | "text/x-css"
                        | "text/x-stylesheet"
                        | "css"
                        | "stylesheet"
                        | "x-css"
                        | "x-stylesheet"
                ) =>
        {
            Some(Grammar::Css)
        }
        true if lang == "ts" || mime == "text/typescript" => Some(Grammar::TypeScript),
        true if mime == "text/typescript-jsx" => Some(Grammar::Tsx),
        true if mime == "importmap"
            || mime == "speculationrules"
            || mime == "application/json"
            || (mime.starts_with("application/") && mime.ends_with("+json")) =>
        {
            Some(Grammar::Json)
        }
        true if matches!(
            mime,
            "" | "module"
                | "text/javascript"
                | "application/javascript"
                | "text/ecmascript"
                | "application/ecmascript"
                | "text/x-javascript"
                | "application/x-javascript"
                | "text/x-ecmascript"
                | "application/x-ecmascript"
                | "text/jsx"
                | "text/babel"
        ) =>
        {
            Some(Grammar::JavaScript)
        }
        _ => None,
    }
}

#[derive(Clone, Copy)]
enum Site {
    Body,
    Attribute,
    Interpolation,
}

#[derive(Clone, Copy)]
pub(crate) enum HtmlCommentLanguage {
    Markup,
    Script,
    Style,
    None,
}

pub(crate) fn html_comment_languages(
    text: &Rope,
    offsets: [usize; 2],
    vue: bool,
    stop: &impl Fn() -> bool,
) -> Option<[HtmlCommentLanguage; 2]> {
    let tree = super::parse(Grammar::Html, text, stop)?;
    let classify = |at| html_language_at(tree.root_node(), text, at, vue, stop);
    let left = classify(offsets[0]);
    let right = if offsets[0] == offsets[1] {
        left
    } else {
        classify(offsets[1])
    };
    (!stop()).then_some([left, right])
}

pub(super) fn html_language_at(
    root: Node<'_>,
    text: &Rope,
    at: usize,
    vue: bool,
    stop: &impl Fn() -> bool,
) -> HtmlCommentLanguage {
    if at == text.len() {
        return HtmlCommentLanguage::Markup;
    }
    let span = at..at + 1;
    let language = |grammar| match grammar {
        Some(Grammar::Css) => HtmlCommentLanguage::Style,
        Some(_) => HtmlCommentLanguage::Script,
        None => HtmlCommentLanguage::Markup,
    };
    // Vue mounts its own language on HTML text and directive attributes.
    // Whitespace skipped by the HTML grammar belongs to the surrounding
    // text unless it is inside a tag.
    let mut fallback = if vue {
        HtmlCommentLanguage::None
    } else {
        HtmlCommentLanguage::Markup
    };
    let leaf = root.descendant_for_byte_range(span.start, span.end);
    let mut current = leaf;
    while let Some(node) = current {
        if stop() {
            return fallback;
        }
        match node.kind() {
            "end_tag" if at == node.start_byte() => {
                // CodeMirror includes '<' at the end of the embedded
                // script/style input, including an empty body.
                return language(
                    node.parent()
                        .and_then(|p| p.named_child(0))
                        .and_then(|tag| tag_body_grammar(text, tag, stop)),
                );
            }
            "attribute" => {
                let quoted = node
                    .named_child(1)
                    .filter(|v| v.kind() == "quoted_attribute_value");
                let value = quoted.and_then(|v| v.named_child(0));
                if vue
                    && node
                        .named_child(0)
                        .is_some_and(|key| vue_directive(text, key.byte_range()))
                {
                    return if value.is_some_and(|v| v.byte_range().contains(&at)) {
                        HtmlCommentLanguage::Script
                    } else {
                        HtmlCommentLanguage::None
                    };
                }
                if value.is_some_and(|v| v.end_byte() == at && v.start_byte() < at) {
                    return language(
                        Region::at(root, text, &(at - 1..at), vue, stop).map(|r| r.grammar),
                    );
                }
            }
            "element" if vue => {
                let name = node.named_child(0).and_then(|tag| tag.named_child(0));
                if name.is_some_and(|n| ascii_eq(text, n.byte_range(), b"textarea")) {
                    return HtmlCommentLanguage::Markup;
                }
            }
            "start_tag" | "end_tag" | "self_closing_tag" | "comment" | "entity" | "doctype"
            | "raw_text" | "erroneous_end_tag" => fallback = HtmlCommentLanguage::Markup,
            _ => {}
        }
        current = node.parent();
    }
    if vue && matches!(fallback, HtmlCommentLanguage::None) {
        // HTML omits trailing whitespace from text nodes. An unfinished
        // Vue expression owns that whitespace up to the next element.
        let mut node = leaf;
        if node.is_some_and(|n| matches!(n.kind(), "element" | "document")) {
            let mut prior = at;
            for ch in text.chars_at(at).reversed() {
                if stop() {
                    return fallback;
                }
                prior -= ch.len_utf8();
                if !ch.is_ascii_whitespace() {
                    node = root.descendant_for_byte_range(prior, prior + 1);
                    break;
                }
            }
        }
        if let Some(node) = node.filter(|n| n.kind() == "text") {
            let end = if at < node.end_byte() {
                node.end_byte()
            } else {
                at + text.chars_at(at).next().map_or(0, char::len_utf8)
            };
            let range = node.start_byte()..end;
            return if Region::interpolation(text, range, &span, true, stop).is_some() {
                HtmlCommentLanguage::Script
            } else {
                fallback
            };
        }
    }
    if let Some(region) = Region::at(root, text, &span, vue, stop) {
        return language(Some(region.grammar));
    }
    fallback
}

fn vue_directive(text: &Rope, name: Range<usize>) -> bool {
    let name = text.slice(name);
    let mut prefix = name.bytes();
    match prefix.next() {
        Some(b'@' | b':') => true,
        Some(b'v') => prefix.next() == Some(b'-'),
        _ => false,
    }
}

pub(super) fn word_chars_at(
    root: Node<'_>,
    text: &Rope,
    at: usize,
    vue: bool,
    stop: &impl Fn() -> bool,
) -> &'static str {
    if at == 0 {
        return "-";
    }
    let before = at - text.chars_at(at).reversed().next().unwrap().len_utf8();
    let left = root.descendant_for_byte_range(before, at);
    if text.get_byte(at - 1) == Some(b'>') {
        let mut ancestor = left;
        while let Some(node) = ancestor {
            if node.kind() == "start_tag" && node.end_byte() == at {
                if let Some(grammar) = tag_body_grammar(text, node, stop) {
                    return if grammar == Grammar::Css { "-" } else { "$" };
                }
                break;
            }
            ancestor = node.parent();
        }
    }
    // Embedded HTML script bodies and event handlers include their opening
    // offset. Vue's text and directive overlays resolve on the caret's left.
    let query = if at == text.len() { before } else { at };
    let unquoted_value = |offset| {
        root.descendant_for_byte_range(offset, offset + 1)
            .filter(|n| {
                n.kind() == "attribute_value" && n.parent().is_some_and(|p| p.kind() == "attribute")
            })
    };
    let body = if at < text.len() && unquoted_value(at).is_some_and(|v| v.start_byte() == at) {
        HtmlCommentLanguage::Markup
    } else if unquoted_value(before).is_some() {
        html_language_at(root, text, before, false, stop)
    } else {
        html_language_at(root, text, query, false, stop)
    };
    if matches!(body, HtmlCommentLanguage::Script) {
        return "$";
    }
    if !vue || matches!(body, HtmlCommentLanguage::Style) {
        return "-";
    }
    if unquoted_value(before)
        .and_then(|value| value.parent()?.named_child(0))
        .is_some_and(|name| vue_directive(text, name.byte_range()))
    {
        return "$";
    }
    // Leaving a regular HTML script/handler does not enter a Vue expression.
    if matches!(
        html_language_at(root, text, before, false, stop),
        HtmlCommentLanguage::Script
    ) {
        return "-";
    }
    match html_language_at(root, text, before, true, stop) {
        HtmlCommentLanguage::Script => "$",
        HtmlCommentLanguage::None => "",
        _ => "-",
    }
}

// The HTML grammar used for the native tree recovers processing instructions
// as text or error nodes. CodeMirror keeps complete <? ... ?> spans in markup.
pub(super) fn processing_instructions(
    root: Node<'_>,
    text: &Rope,
    stop: &impl Fn() -> bool,
) -> Option<Vec<Range<usize>>> {
    let mut spans = Vec::new();
    let mut open = None;
    let mut prior = 0;
    for (i, byte) in text.bytes().enumerate() {
        if i % 4096 == 0 && stop() {
            return None;
        }
        if prior == b'<' && byte == b'?' && open.is_none() {
            let mut node = root.descendant_for_byte_range(i - 1, i);
            let mut literal = false;
            while let Some(n) = node {
                if matches!(
                    n.kind(),
                    "comment" | "attribute" | "raw_text" | "quoted_attribute_value"
                ) {
                    literal = true;
                    break;
                }
                node = n.parent();
            }
            if !literal {
                open = Some(i - 1);
            }
        } else if prior == b'?'
            && byte == b'>'
            && let Some(start) = open.take()
        {
            spans.push(start..i + 1);
        }
        prior = byte;
    }
    Some(spans)
}

#[derive(Clone, Copy)]
struct Region {
    range: tree_sitter::Range,
    grammar: Grammar,
    site: Site,
}

impl Region {
    fn at(
        root: Node<'_>,
        text: &Rope,
        selection: &Range<usize>,
        vue: bool,
        stop: &impl Fn() -> bool,
    ) -> Option<Self> {
        let mut node = root.descendant_for_byte_range(selection.start, selection.end)?;
        loop {
            if stop() {
                return None;
            }
            match node.kind() {
                "raw_text" => {
                    return Some(Self {
                        range: node.range(),
                        grammar: body_grammar(text, node, stop)?,
                        site: Site::Body,
                    });
                }
                "text" if vue => {
                    return Self::interpolation(text, node.byte_range(), selection, false, stop);
                }
                "attribute_value" => {
                    let mut attr = node.parent()?;
                    if attr.kind() == "quoted_attribute_value" {
                        attr = attr.parent()?;
                    }
                    if attr.kind() != "attribute" {
                        return None;
                    }
                    let name = attr.named_child(0)?.byte_range();
                    let directive = vue && vue_directive(text, name.clone());
                    let grammar = if directive {
                        Grammar::JavaScript
                    } else if name.len() > 32 {
                        return None;
                    } else if ascii_eq(text, name.clone(), b"style") {
                        Grammar::Css
                    } else {
                        let name = text.slice(name).to_string().to_ascii_lowercase();
                        if !name.strip_prefix("on").is_some_and(|n| EVENTS.contains(&n)) {
                            return None;
                        }
                        Grammar::JavaScript
                    };
                    return Some(Self {
                        range: node.range(),
                        grammar,
                        site: Site::Attribute,
                    });
                }
                _ => node = node.parent()?,
            }
        }
    }

    fn interpolation(
        text: &Rope,
        node: Range<usize>,
        selection: &Range<usize>,
        allow_unclosed: bool,
        stop: &impl Fn() -> bool,
    ) -> Option<Self> {
        // Vue's text grammar delimits an expression at the next double closing
        // brace. Scan the HTML text node by rope chunks so split braces work too.
        let mut start = None;
        let mut previous = 0;
        let mut at = node.start;
        let region = |from, to| {
            let point = |offset| {
                let p = text.offset_to_point(offset);
                Point::new(p.row, p.column)
            };
            Self {
                range: tree_sitter::Range {
                    start_byte: from,
                    end_byte: to,
                    start_point: point(from),
                    end_point: point(to),
                },
                grammar: Grammar::JavaScript,
                site: Site::Interpolation,
            }
        };
        for chunk in text.slice(node.clone()).chunks() {
            if stop() {
                return None;
            }
            for byte in chunk.bytes() {
                if start.is_none() && previous == b'{' && byte == b'{' {
                    start = Some(at + 1);
                    previous = 0;
                } else if start.is_some() && previous == b'}' && byte == b'}' {
                    let from = start.take()?;
                    let to = at - 1;
                    if from <= selection.start && selection.end <= to {
                        return Some(region(from, to));
                    }
                    if at >= selection.end {
                        return None;
                    }
                    previous = 0;
                } else {
                    previous = byte;
                }
                at += 1;
            }
        }
        start
            .filter(|&from| allow_unclosed && from <= selection.start && selection.end <= node.end)
            .map(|from| region(from, node.end))
    }

    fn span(self) -> Range<usize> {
        self.range.start_byte..self.range.end_byte
    }

    fn wrapped_css(self) -> bool {
        matches!(self.site, Site::Attribute) && self.grammar == Grammar::Css
    }

    fn parse(
        self,
        text: &Rope,
        markup: &[tree_sitter::Range],
        stop: &impl Fn() -> bool,
    ) -> Option<Tree> {
        if !self.wrapped_css() {
            return parse_ranges(
                self.grammar,
                text,
                &included(self.range, markup, stop)?,
                stop,
            );
        }

        // The CSS grammar only allows a final declaration without a semicolon
        // inside a rule. Insert virtual delimiters in the parser input, with
        // the value anchored at its original document byte offset. This
        // neither copies the value nor alters the editor text.
        let range = self.range;
        let start_column = range.start_point.column.saturating_sub(2);
        let column_shift = if range.start_point.row == range.end_point.row {
            start_column + 2 - range.start_point.column
        } else {
            0
        };
        let wrapped = tree_sitter::Range {
            start_byte: range.start_byte.checked_sub(2)?,
            start_point: Point::new(range.start_point.row, start_column),
            end_byte: range.end_byte + 1,
            end_point: Point::new(
                range.end_point.row,
                range.end_point.column + column_shift + 1,
            ),
        };
        parse_input(
            self.grammar.language(),
            &included(wrapped, markup, stop)?,
            |at, _| match at {
                k if k == wrapped.start_byte => b"x{",
                k if k == wrapped.start_byte + 1 => b"{",
                k if k == range.end_byte => b"}",
                k if k >= range.start_byte => rope_bytes(text, k, range.end_byte),
                _ => &[],
            },
            stop,
        )
    }

    fn root(self, tree: &Tree) -> Node<'_> {
        let root = tree.root_node();
        if self.wrapped_css()
            && let Some(rule) = root.named_child(0)
            && rule.kind() == "rule_set"
            && let Some(block) = rule.named_child(1)
            && block.kind() == "block"
        {
            block
        } else {
            root
        }
    }
}

// The set loaded by the Tauri HTML language. Ordinary attributes such as
// "once" or "onboarding" remain plain HTML text.
const EVENTS: &[&str] = &[
    "beforeunload",
    "copy",
    "cut",
    "dragstart",
    "dragover",
    "dragleave",
    "dragenter",
    "dragend",
    "drag",
    "paste",
    "focus",
    "blur",
    "change",
    "click",
    "load",
    "mousedown",
    "mouseenter",
    "mouseleave",
    "mouseup",
    "keydown",
    "keyup",
    "resize",
    "scroll",
    "unload",
];

// Intersect an embedded JS/CSS region with the PHP template's HTML runs.
// Standalone HTML keeps its single region on the stack.
fn included(
    region: tree_sitter::Range,
    markup: &[tree_sitter::Range],
    stop: &impl Fn() -> bool,
) -> Option<smallvec::SmallVec<[tree_sitter::Range; 1]>> {
    if markup.is_empty() {
        return Some(smallvec::smallvec![region]);
    }
    let start = markup.partition_point(|m| m.end_byte <= region.start_byte);
    let mut result = smallvec::SmallVec::new();
    for m in markup[start..]
        .iter()
        .take_while(|m| m.start_byte < region.end_byte)
    {
        if stop() {
            return None;
        }
        let mut part = region;
        if m.start_byte > part.start_byte {
            part.start_byte = m.start_byte;
            part.start_point = m.start_point;
        }
        if m.end_byte < part.end_byte {
            part.end_byte = m.end_byte;
            part.end_point = m.end_point;
        }
        result.push(part);
    }
    (!result.is_empty()).then_some(result)
}

#[derive(Default)]
pub(super) struct Navigation {
    // The owning cache is already scoped to one editor and document version.
    // Keep just the last region tree, even for pages with many script tags.
    last: Option<(Region, Tree)>,
    vue: bool,
    markup: Vec<tree_sitter::Range>,
}

impl Navigation {
    pub(super) fn new(grammar: Grammar) -> Self {
        Self {
            vue: grammar == Grammar::Vue,
            ..Self::default()
        }
    }

    pub(super) fn in_template(markup: Vec<tree_sitter::Range>) -> Self {
        Self {
            markup,
            ..Self::default()
        }
    }
    pub(super) fn step(
        &mut self,
        root: Node<'_>,
        text: &Rope,
        selection: Selection,
        command: Command,
        stop: &impl Fn() -> bool,
    ) -> Selection {
        let next = if command == Command::Parent {
            self.parent(root, text, selection, stop)
        } else {
            self.move_head(root, text, selection, command, stop)
        };
        next.unwrap_or_else(|| step(root, selection, command, stop))
    }

    fn region(
        &mut self,
        root: Node<'_>,
        text: &Rope,
        selection: &Range<usize>,
        first: bool,
        last: bool,
        stop: &impl Fn() -> bool,
    ) -> Option<(Region, Node<'_>)> {
        if self
            .last
            .as_ref()
            .is_some_and(|(region, _)| inside(&region.span(), selection, first, last))
        {
            let (region, tree) = self.last.as_ref()?;
            return Some((*region, region.root(tree)));
        }
        // Probe the character on the side from which we may enter. Using a
        // nonempty range keeps Tree-sitter from resolving to the adjacent tag.
        let probe = if selection.is_empty() && last {
            selection.start.checked_sub(1)?..selection.start
        } else if selection.is_empty() {
            selection.start..selection.start.checked_add(1)?
        } else {
            selection.clone()
        };
        let region = Region::at(root, text, &probe, self.vue, stop)?;
        if !inside(&region.span(), selection, first, last) {
            return None;
        }
        let tree = region.parse(text, &self.markup, stop)?;
        let (region, tree) = self.last.insert((region, tree));
        Some((*region, region.root(tree)))
    }

    fn parent(
        &mut self,
        root: Node<'_>,
        text: &Rope,
        selection: Selection,
        stop: &impl Fn() -> bool,
    ) -> Option<Selection> {
        let range = selection.range();
        let (region, inner) = self.region(root, text, &range, true, false, stop)?;
        let span = region.span();
        if matches!(region.site, Site::Interpolation) && range == span {
            return Some(Selection::forward(span.start - 2..span.end + 2));
        }
        let target = enclosing_with(
            inner,
            &range,
            |node| selection_span(node, region.grammar),
            stop,
        )
        .or_else(|| {
            // The real HTML body includes its leading and trailing space,
            // which the root of the inner grammar can omit.
            (span != range).then_some(span.clone())
        })?;
        (span.start <= target.start && target.end <= span.end).then_some(Selection {
            anchor: target.start,
            head: target.end,
        })
    }

    pub(super) fn move_head(
        &mut self,
        root: Node<'_>,
        text: &Rope,
        selection: Selection,
        command: Command,
        stop: &impl Fn() -> bool,
    ) -> Option<Selection> {
        let forward = matches!(command, Command::Right | Command::SelectRight);
        let extend = matches!(command, Command::SelectLeft | Command::SelectRight);
        let head = selection.head;
        let at = head..head;
        let (region, inner) = self.region(root, text, &at, forward, !forward, stop)?;
        let span = region.span();
        // A quoted HTML attribute owns its quotes. Inner arrow movement
        // begins after entering the value and ends before leaving the quotes.
        if !matches!(region.site, Site::Body) && (head == span.start || head == span.end) {
            return None;
        }
        let edge = if forward { span.end } else { span.start };
        let on_script_boundary =
            matches!(region.site, Site::Body) && (head == span.start || head == span.end);
        let next = boundary_with_root(inner, head, forward, on_script_boundary, stop)
            .filter(|&next| span.start <= next && next <= span.end)
            .unwrap_or(edge);
        // Backward from trailing space and forward from leading space should
        // see the first/last token, but moving away leads to the body edge.
        let next = if (forward && next <= head) || (!forward && next >= head) {
            edge
        } else {
            next
        };
        Some(Selection {
            anchor: if extend { selection.anchor } else { next },
            head: next,
        })
    }
}

fn inside(span: &Range<usize>, selection: &Range<usize>, first: bool, last: bool) -> bool {
    !span.is_empty()
        && if selection.is_empty() {
            (span.start < selection.start || (first && span.start == selection.start))
                && (selection.end < span.end || (last && selection.end == span.end))
        } else {
            span.start <= selection.start && selection.end <= span.end
        }
}

fn selection_span(node: Node<'_>, grammar: Grammar) -> Range<usize> {
    let span = node.byte_range();
    if grammar == Grammar::Css
        && node.kind() == "declaration"
        && let Some(semicolon) = node.child(node.child_count().saturating_sub(1) as u32)
        && semicolon.kind() == ";"
        && let Some(value) = semicolon.prev_sibling()
    {
        // In the CSS language a semicolon is separate from the declaration.
        return span.start..value.end_byte();
    }
    if grammar.is_javascript()
        && node.kind() == "variable_declarator"
        && let Some(parent) = node.parent()
        && matches!(
            parent.kind(),
            "lexical_declaration" | "variable_declaration"
        )
        && parent.named_child(0) == Some(node)
        && parent.named_child(1).is_none()
    {
        // Tree-sitter's single declarator wrapper would add an extra step
        // between a JS expression and its const/let/var statement.
        return parent.byte_range();
    }
    span
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::input::Rope;

    use super::{Command, Grammar, Navigation, Selection};
    use crate::structure::parse;

    #[test]
    fn parent_selection_agrees_with_codemirror_through_the_html_boundary() {
        // These UTF-8 slices are the outputs from the Tauri workspace's
        // locked HTML support and selectParentSyntax command.
        for (src, token, inside, expected) in [
            (
                "<main>甲🧪<script>\n  const v = call(1, y);\n</script><p>尾</p></main>",
                "call",
                1,
                &[
                    "call",
                    "call(1, y)",
                    "const v = call(1, y);",
                    "\n  const v = call(1, y);\n",
                    "<script>\n  const v = call(1, y);\n</script>",
                ][..],
            ),
            (
                "<main><style>\na { color: red; margin: 0; }\n</style></main>",
                "red",
                1,
                &[
                    "red",
                    "color: red",
                    "{ color: red; margin: 0; }",
                    "a { color: red; margin: 0; }",
                    "\na { color: red; margin: 0; }\n",
                    "<style>\na { color: red; margin: 0; }\n</style>",
                ][..],
            ),
            (
                "<main><script type=\"application/ld+json\">\n  {\"甲\": [\"🧪\", {\"n\": 4}]}\n</script></main>",
                "🧪",
                0,
                &[
                    "\"🧪\"",
                    "[\"🧪\", {\"n\": 4}]",
                    "\"甲\": [\"🧪\", {\"n\": 4}]",
                    "{\"甲\": [\"🧪\", {\"n\": 4}]}",
                    "\n  {\"甲\": [\"🧪\", {\"n\": 4}]}\n",
                    "<script type=\"application/ld+json\">\n  {\"甲\": [\"🧪\", {\"n\": 4}]}\n</script>",
                ][..],
            ),
            (
                "<main><script lang=\"ts\">const v: number = fn(p);</script></main>",
                "number",
                1,
                &[
                    "number",
                    ": number",
                    "const v: number = fn(p);",
                    "<script lang=\"ts\">const v: number = fn(p);</script>",
                ][..],
            ),
            (
                "<script type=\"text/typescript-jsx\">const v: JSX.Element = <b>{x}</b>;</script>",
                "x}",
                0,
                &[
                    "x",
                    "{x}",
                    "<b>{x}</b>",
                    "const v: JSX.Element = <b>{x}</b>;",
                ][..],
            ),
            (
                "<main><script type=\"text/plain\">\n const v = call(1, y);\n</script></main>",
                "call",
                1,
                &[
                    "\n const v = call(1, y);\n",
                    "<script type=\"text/plain\">\n const v = call(1, y);\n</script>",
                ][..],
            ),
            (
                "<main><button onclick=\"f(1, x)\">甲🧪</button></main>",
                "x)",
                0,
                &[
                    "x",
                    "(1, x)",
                    "f(1, x)",
                    "\"f(1, x)\"",
                    "onclick=\"f(1, x)\"",
                    "<button onclick=\"f(1, x)\">",
                    "<button onclick=\"f(1, x)\">甲🧪</button>",
                ][..],
            ),
            (
                "<main><p style=\"color: red; margin: 0\">甲🧪</p></main>",
                "red",
                1,
                &[
                    "red",
                    "color: red",
                    "color: red; margin: 0",
                    "\"color: red; margin: 0\"",
                    "style=\"color: red; margin: 0\"",
                    "<p style=\"color: red; margin: 0\">",
                    "<p style=\"color: red; margin: 0\">甲🧪</p>",
                ][..],
            ),
        ] {
            let text = Rope::from(src);
            let html = parse(Grammar::Html, &text, || false).unwrap();
            let root = html.root_node();
            let mut navigation = Navigation::default();
            let head = src.find(token).unwrap() + inside;
            let mut selection = Selection { anchor: head, head };
            for snippet in expected.iter().copied().chain([src]) {
                selection = navigation.step(root, &text, selection, Command::Parent, &|| false);
                assert_eq!(&src[selection.range()], snippet, "{src}");
            }
            let all = selection;
            assert_eq!(
                navigation.step(root, &text, selection, Command::Parent, &|| false),
                all,
                "{src}"
            );
        }
    }

    #[test]
    fn style_without_final_semicolon_and_unclosed_script_keep_real_offsets() {
        let source =
            "<p style=\n\"color: 🧪;\n margin: 0\">甲</p>\n<script>\n const v = process(1);";
        let text = Rope::from(source);
        let html = parse(Grammar::Html, &text, || false).unwrap();
        let root = html.root_node();
        for (token, expected) in [("0", "0"), ("process", "process")] {
            let at = source.find(token).unwrap();
            let mut nav = Navigation::default();
            let next = nav.step(
                root,
                &text,
                Selection {
                    anchor: at,
                    head: at,
                },
                Command::Parent,
                &|| false,
            );
            assert_eq!(&source[next.range()], expected, "at {token}");
        }
    }
}
