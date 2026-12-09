//! Complete a typed markup delimiter while keeping the editing transaction in GPUI.

use std::time::{Duration, Instant};

use ccmp_service::{DocMeta, Utf8Edit};
use gpui_kit::{
    App, Context, Entity, Focusable, WeakEntity, Window,
    component::input::{EditorState, Rope, RopeExt},
};
use tree_sitter::Node;

use super::{Grammar, Side, Workspace, geometry, parse, php, same_snapshot, template};
use crate::display_workspace::fast_view;

const PARSE_BUDGET: Duration = Duration::from_millis(5);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Markup {
    Html,
    Vue,
    Xml,
    Jsx,
    Tsx,
    Jinja,
    Liquid,
    Php,
    Markdown,
}

impl Markup {
    fn for_file(doc: &DocMeta) -> Option<Self> {
        if doc.lossy || fast_view(doc) {
            return None;
        }
        Self::for_name(&doc.name)
    }

    fn for_name(name: &str) -> Option<Self> {
        let (_, ext) = name.rsplit_once('.')?;
        let lowercase;
        let ext = if ext.bytes().any(|b| b.is_ascii_uppercase()) {
            lowercase = ext.to_ascii_lowercase();
            &lowercase
        } else {
            ext
        };
        Some(match ext {
            "html" | "htm" | "hbs" | "handlebars" => Self::Html,
            "vue" => Self::Vue,
            "xml" | "xsd" | "xsl" | "svg" => Self::Xml,
            "jsx" => Self::Jsx,
            "tsx" => Self::Tsx,
            "j2" | "jinja" | "jinja2" => Self::Jinja,
            "liquid" => Self::Liquid,
            "php" | "php3" | "php4" | "php5" | "php7" | "phtml" => Self::Php,
            "md" | "markdown" | "mkd" => Self::Markdown,
            _ => return None,
        })
    }

    fn grammar(self) -> Grammar {
        match self {
            Self::Html | Self::Vue => Grammar::Html,
            Self::Xml => Grammar::Xml,
            Self::Jsx => Grammar::JavaScript,
            Self::Tsx => Grammar::Tsx,
            Self::Jinja => Grammar::Jinja,
            Self::Liquid => Grammar::Liquid,
            Self::Php => Grammar::Php,
            Self::Markdown => Grammar::Markdown,
        }
    }

    fn jsx(self) -> bool {
        matches!(self, Self::Jsx | Self::Tsx)
    }

    fn html(self) -> bool {
        self != Self::Xml && !self.jsx()
    }

    fn start_tag(self, node: Node<'_>) -> bool {
        match self {
            Self::Xml => node.kind() == "STag",
            Self::Jsx | Self::Tsx => node.kind() == "jsx_opening_element",
            // Plain HTML allows the slash spelling in an ordinary element,
            // whereas the Vue dialect treats it as explicitly self-closing.
            Self::Vue => node.kind() == "start_tag",
            _ => matches!(node.kind(), "start_tag" | "self_closing_tag"),
        }
    }

    fn name(self, tag: Node<'_>, text: &Rope) -> Option<String> {
        if self.html() {
            return html_name(text, tag.start_byte() + 1);
        }
        let mut children = tag.walk();
        let name = if self.jsx() {
            tag.child_by_field_name("name")
        } else {
            tag.named_children(&mut children)
                .find(|n| n.kind() == "Name")
        };
        match name {
            Some(name) if name.byte_range().len() <= 1024 => {
                Some(text.slice(name.byte_range()).to_string())
            }
            None if self.jsx() && tag.byte_range().len() == 2 => Some(String::new()),
            _ => None,
        }
    }
}

#[derive(Clone)]
pub(crate) struct MarkupInput {
    workspace: WeakEntity<Workspace>,
    side: Side,
    markup: Markup,
}

impl MarkupInput {
    pub(crate) fn complete(
        &self,
        editor: &Entity<EditorState>,
        typed: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        if !matches!(typed, ">" | "/" | "%") {
            return false;
        }
        self.workspace
            .update(cx, |workspace, cx| {
                workspace.complete_tag(self.side, editor, typed, window, cx)
            })
            .unwrap_or(false)
    }

    pub(crate) fn paste_link(
        &self,
        editor: &Entity<EditorState>,
        text: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        if self.markup != Markup::Markdown {
            return false;
        }
        let Some(destination) = super::LinkDestination::from_clipboard(text) else {
            return false;
        };
        self.workspace
            .update(cx, |workspace, cx| {
                let markup = workspace
                    .pane(self.side)
                    .doc
                    .as_ref()
                    .and_then(Markup::for_file);
                markup == Some(Markup::Markdown)
                    && workspace.paste_markdown_link(self.side, editor, destination, window, cx)
            })
            .unwrap_or(false)
    }
}

impl Workspace {
    pub(crate) fn markup_input(&self, side: Side, cx: &Context<Self>) -> Option<MarkupInput> {
        let markup = Markup::for_file(self.pane(side).doc.as_ref()?)?;
        Some(MarkupInput {
            workspace: cx.weak_entity(),
            side,
            markup,
        })
    }

    fn complete_tag(
        &mut self,
        side: Side,
        editor: &Entity<EditorState>,
        typed: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let pane = self.pane(side);
        if pane.editor != *editor
            || !self.visible
            || pane.readonly()
            || pane.cursors.may_have_more
            || !editor.read(cx).focus_handle(cx).is_focused(window)
            || geometry::composing(editor, window, cx)
        {
            return false;
        }
        let state = editor.read(cx);
        let selection = state.selected_range();
        if !selection.is_empty() || !same_snapshot(state.text(), &pane.committed) {
            return false;
        }
        let Some(markup) = pane.doc.as_ref().and_then(Markup::for_file) else {
            return false;
        };
        let Some((edit, caret)) = plan(
            markup,
            &pane.committed,
            selection.start,
            typed,
            Instant::now() + PARSE_BUDGET,
        ) else {
            return false;
        };
        self.apply_caret_edit(side, edit, caret, window, cx);
        true
    }
}

fn plan(
    markup: Markup,
    text: &Rope,
    at: usize,
    typed: &str,
    deadline: Instant,
) -> Option<(Utf8Edit, usize)> {
    let prev = text.get_byte(at.checked_sub(1)?);
    let next = text.get_byte(at);
    if typed == "%" {
        return (matches!(markup, Markup::Jinja | Markup::Liquid)
            && prev == Some(b'{')
            && next == Some(b'}'))
        .then(|| completion(at, at, "%%".into(), at + 1));
    }
    // Slashes occur frequently in code. Only the start of a closing tag
    // needs a syntax tree. The opening-tag trigger is bounded by the parser
    // deadline and reads the original Rope in chunks.
    if typed == "/" && prev != Some(b'<') {
        return None;
    }
    let stop = || Instant::now() >= deadline;
    let mut candidate = text.clone();
    candidate.replace(at..at, typed);
    let grammar = markup.grammar();
    let tree = parse(grammar, &candidate, stop)?;
    let root = tree.root_node();
    let head = at + 1;
    let mut php = None;
    let mut template = None;
    let block;
    let root = match markup {
        Markup::Php => {
            php = php::Template::parse(root, &candidate, &stop);
            php.as_ref()?.html_at(head)?
        }
        Markup::Jinja | Markup::Liquid => {
            template = template::Template::parse(root, &candidate, grammar, &stop);
            template.as_ref()?.html_at(head)?
        }
        Markup::Markdown => {
            let mut node = root.descendant_for_byte_range(at, head)?;
            while node.kind() != "html_block" {
                node = node.parent()?;
            }
            block = super::parse_ranges(Grammar::Html, &candidate, &[node.range()], stop)?;
            block.root_node()
        }
        _ => root,
    };
    if stop() {
        return None;
    }
    if typed == ">" {
        let tag = opening_tag_at(markup, root, at)?;
        let name = markup.name(tag, &candidate)?;
        if markup.jsx() {
            let following = candidate.get_byte(head + 1);
            if !name.is_empty()
                && (next == Some(b'>')
                    || (next == Some(b'/') && following == Some(b'>'))
                    || (next == Some(b'<') && following == Some(b'/')))
            {
                return None;
            }
        } else if (markup.html()
            && (void_html(&name)
                || raw_html(&name)
                || (tag.kind() == "self_closing_tag" && foreign_element(tag, &candidate, &stop))))
            || already_closed(markup, tag, &candidate, &name, &stop)
        {
            return None;
        }
        let end = at + usize::from(!markup.jsx() && next == Some(b'>'));
        Some(completion(at, end, format!("></{name}>"), head))
    } else {
        if !markup.jsx()
            && next.is_some_and(|b| b.is_ascii_alphabetic() || !b.is_ascii() || b == b'_')
        {
            return None;
        }
        let token = root.descendant_for_byte_range(at - 1, head)?;
        if token.kind() != "</" || token.byte_range() != (at - 1..head) {
            return None;
        }
        let (tag, name) = closing_tag_for(markup, token, &candidate, &stop)?;
        if !markup.jsx() && already_closed(markup, tag, &candidate, &name, &stop) {
            return None;
        }
        let end = at + usize::from(!markup.jsx() && next == Some(b'>'));
        let insert = format!("/{name}>");
        let caret = at + insert.len();
        Some(completion(at, end, insert, caret))
    }
    .filter(|_| {
        let in_markup = |offset| {
            php.as_ref().is_none_or(|p| p.html_at(offset).is_some())
                && template
                    .as_ref()
                    .is_none_or(|t| t.html_at(offset).is_some())
        };
        (markup.jsx() || !verbatim_at(root, &candidate, at, markup.html(), &in_markup, &stop))
            && !stop()
    })
}

fn completion(at: usize, to: usize, insert: String, caret: usize) -> (Utf8Edit, usize) {
    (
        Utf8Edit {
            from: at,
            to,
            insert,
        },
        caret,
    )
}

fn opening_tag_at(markup: Markup, root: Node<'_>, at: usize) -> Option<Node<'_>> {
    let node = root.descendant_for_byte_range(at, at + 1)?;
    if !matches!(node.kind(), ">" | "/>") {
        return None;
    }
    let tag = node.parent()?;
    if !markup.start_tag(tag) || tag.end_byte() != at + 1 || (markup.jsx() && tag.has_error()) {
        return None;
    }
    // The JSX input handler stops at the end of a JavaScript expression
    // inside a tag. A following space allows completion of the actual tag.
    if markup.jsx()
        && node
            .prev_named_sibling()
            .filter(|attr| attr.end_byte() == at)
            .and_then(|attr| attr.named_child(attr.named_child_count().checked_sub(1)? as u32))
            .is_some_and(|value| value.kind() == "jsx_expression")
    {
        return None;
    }
    Some(tag)
}

fn matching_close(element: Node<'_>, name: &str, text: &Rope) -> bool {
    let Some(last) = element.named_child(element.named_child_count().saturating_sub(1) as u32)
    else {
        return false;
    };
    let Some(tag) = last.named_child(0) else {
        return false;
    };
    match last.kind() {
        "end_tag" => html_name(text, last.start_byte() + 2)
            .is_some_and(|close| close.eq_ignore_ascii_case(name)),
        "ETag" => text.slice(tag.byte_range()).bytes().eq(name.bytes()),
        _ => false,
    }
}

fn already_closed(
    markup: Markup,
    tag: Node<'_>,
    text: &Rope,
    name: &str,
    stop: &impl Fn() -> bool,
) -> bool {
    let Some(mut element) = tag.parent().filter(|n| n.kind() == "element") else {
        return false;
    };
    if !matching_close(element, name, text) {
        return false;
    }
    // With nested HTML tags of the same spelling, the existing closer may
    // belong to the outermost element rather than to the newly typed one.
    if markup.html() {
        while let Some(parent) = element.parent().filter(|n| n.kind() == "element") {
            if stop() {
                return false;
            }
            if !parent
                .named_child(0)
                .and_then(|open| markup.name(open, text))
                .is_some_and(|parent_name| parent_name == name)
            {
                break;
            }
            if !matching_close(parent, name, text) {
                return false;
            }
            element = parent;
        }
    }
    true
}

fn closing_tag_for<'tree>(
    markup: Markup,
    mut current: Node<'tree>,
    text: &Rope,
    stop: &impl Fn() -> bool,
) -> Option<(Node<'tree>, String)> {
    let mut after_hr = false;
    let mut paragraph_still_open = true;
    while let Some(parent) = current.parent() {
        let mut previous = current.prev_named_sibling();
        while let Some(node) = previous {
            if stop() {
                return None;
            }
            let start = match (markup.html(), node.kind()) {
                (true, "element") => node.named_child(0),
                _ => Some(node),
            };
            if let Some(start) = start.filter(|n| markup.start_tag(*n))
                && let Some(name) = markup.name(start, text)
            {
                if !markup.html() {
                    return Some((start, name));
                }
                let folded = name.to_ascii_lowercase();
                if void_html(&folded) {
                    after_hr |= folded == "hr";
                } else if !raw_html(&name) {
                    // The HTML editor treats a slash on a non-void tag as
                    // a regular opening tag. Its void <hr> also does not
                    // close a paragraph in the incremental edit context.
                    let self_closed = start.kind() == "self_closing_tag";
                    if (self_closed && !foreign_element(start, text, stop))
                        || (!self_closed && start == node)
                        || (!self_closed
                            && !matching_close(node, &name, text)
                            && foreign_element(start, text, stop))
                        || (after_hr
                            && paragraph_still_open
                            && folded == "p"
                            && !matching_close(node, &name, text))
                    {
                        return Some((start, name));
                    }
                    paragraph_still_open &= !closes_paragraph(&folded);
                }
            }
            previous = node.prev_named_sibling();
        }
        if matches!(
            parent.kind(),
            "jsx_expression" | "jsx_opening_element" | "jsx_attribute"
        ) {
            return None;
        }
        current = parent;
    }
    None
}

fn raw_html(name: &str) -> bool {
    name.eq_ignore_ascii_case("script") || name.eq_ignore_ascii_case("style")
}

fn foreign_element(mut node: Node<'_>, text: &Rope, stop: &impl Fn() -> bool) -> bool {
    let opens_foreign = |n: Node<'_>| {
        matches!(n.kind(), "start_tag" | "self_closing_tag")
            && html_name(text, n.start_byte() + 1).is_some_and(|name| {
                name.eq_ignore_ascii_case("svg") || name.eq_ignore_ascii_case("math")
            })
    };
    if opens_foreign(node) {
        return true;
    }
    while let Some(parent) = node.parent() {
        if parent.kind() == "element" && parent.named_child(0).is_some_and(opens_foreign) {
            return true;
        }
        if parent.is_error() {
            let mut sibling = node.prev_named_sibling();
            while let Some(previous) = sibling {
                if stop() || opens_foreign(previous) {
                    return true;
                }
                sibling = previous.prev_named_sibling();
            }
        }
        node = parent;
    }
    false
}

fn closes_paragraph(name: &str) -> bool {
    matches!(
        name,
        "address"
            | "article"
            | "aside"
            | "blockquote"
            | "dir"
            | "div"
            | "dl"
            | "fieldset"
            | "footer"
            | "form"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "hgroup"
            | "menu"
            | "nav"
            | "ol"
            | "p"
            | "pre"
            | "section"
            | "table"
            | "ul"
    )
}

fn html_name(text: &Rope, start: usize) -> Option<String> {
    let letter =
        |c: char| c.is_ascii_alphabetic() || matches!(c, '-' | '.' | ':' | '_') || c >= '\u{a1}';
    let mut chars = text.slice(start..).chars();
    let first = chars.next().filter(|ch| letter(*ch))?;
    let mut name = String::new();
    name.push(first);
    for ch in chars.take_while(|ch| letter(*ch) || ch.is_ascii_digit()) {
        if name.len() >= 1024 {
            return None;
        }
        name.push(ch);
    }
    Some(name)
}

fn verbatim_at(
    root: Node<'_>,
    text: &Rope,
    at: usize,
    html: bool,
    in_markup: &impl Fn(usize) -> bool,
    stop: &impl Fn() -> bool,
) -> bool {
    let start = root.start_byte();
    if start >= at {
        return false;
    }
    let equals_bytes = |offset, bytes: &[u8]| {
        bytes
            .iter()
            .enumerate()
            .all(|(i, b)| text.get_byte(offset + i) == Some(*b))
    };
    let mut closer: Option<&[u8]> = None;
    let mut textarea_body = None;
    let mut offset = start;
    for chunk in text.slice(start..at).chunks() {
        if stop() {
            return true;
        }
        for (local, &byte) in chunk.as_bytes().iter().enumerate() {
            let pos = offset + local;
            if let Some(body) = textarea_body {
                if pos >= body
                    && byte == b'<'
                    && html_tag_prefix(text, pos, b"</textarea")
                    && in_markup(pos + 1)
                {
                    textarea_body = None;
                }
                continue;
            }
            if let Some(end) = closer {
                if byte == b'>' && equals_bytes(pos + 1 - end.len(), end) && in_markup(pos + 1) {
                    closer = None;
                }
                continue;
            }
            if byte != b'<' {
                continue;
            }
            let end: &[u8] = if equals_bytes(pos, b"<!--") {
                b"-->"
            } else if equals_bytes(pos, b"<?") {
                if !has_pi_end(text, pos + 2, in_markup, stop) {
                    continue;
                }
                b"?>"
            } else if equals_bytes(pos, b"<![CDATA[") {
                b"]]>"
            } else if html && html_tag_prefix(text, pos, b"<textarea") {
                // HTML treats textarea contents as text, while the syntax
                // tree can expose apparent tags inside the body.
                textarea_body = root
                    .descendant_for_byte_range(pos, pos + 1)
                    .and_then(|n| n.parent())
                    .filter(|n| n.kind() == "start_tag" && n.end_byte() <= at && in_markup(pos + 1))
                    .map(|n| n.end_byte());
                continue;
            } else {
                continue;
            };
            if in_markup(pos + 1) && declaration_can_start(root, pos) {
                closer = Some(end);
            }
        }
        offset += chunk.len();
    }
    closer.is_some() || textarea_body.is_some()
}

fn html_tag_prefix(text: &Rope, at: usize, prefix: &[u8]) -> bool {
    prefix.iter().enumerate().all(|(i, b)| {
        text.get_byte(at + i)
            .is_some_and(|c| c.eq_ignore_ascii_case(b))
    }) && text
        .get_byte(at + prefix.len())
        .is_some_and(|c| c.is_ascii_whitespace() || matches!(c, b'>' | b'/'))
}

fn has_pi_end(
    text: &Rope,
    start: usize,
    in_markup: &impl Fn(usize) -> bool,
    stop: &impl Fn() -> bool,
) -> bool {
    let mut offset = start;
    for chunk in text.slice(start..).chunks() {
        if stop() {
            return false;
        }
        for (i, _) in chunk.bytes().enumerate().filter(|&(_, b)| b == b'>') {
            let pos = offset + i;
            if text.get_byte(pos - 1) == Some(b'?') && in_markup(pos + 1) {
                return true;
            }
        }
        offset += chunk.len();
    }
    false
}

fn declaration_can_start(root: Node<'_>, at: usize) -> bool {
    let mut node = root.descendant_for_byte_range(at, at + 1);
    while let Some(parent) = node {
        if matches!(
            parent.kind(),
            "raw_text" | "quoted_attribute_value" | "AttValue"
        ) {
            return false;
        }
        node = parent.parent();
    }
    true
}

fn void_html(name: &str) -> bool {
    matches!(
        name,
        "area"
            | "base"
            | "br"
            | "col"
            | "command"
            | "embed"
            | "frame"
            | "hr"
            | "img"
            | "input"
            | "keygen"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
            | "menuitem"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_input_uses_the_desktop_fixtures() {
        let rows: Vec<[String; 4]> = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/editor-tag-input.json"
        ))
        .unwrap();
        let mut differences = Vec::new();
        for [file, source, typed, expected] in rows {
            let (prefix, rest) = source.split_once('¦').unwrap();
            let start = prefix.len();
            let selection = start..start + rest.find('¦').unwrap_or(0);
            let mut text = Rope::from(source.replace('¦', "").as_str());
            let edit = Markup::for_name(&file)
                .filter(|_| selection.is_empty())
                .and_then(|markup| {
                    plan(
                        markup,
                        &text,
                        selection.start,
                        &typed,
                        Instant::now() + Duration::from_secs(1),
                    )
                });
            let (edit, caret) = edit.unwrap_or_else(|| {
                completion(
                    selection.start,
                    selection.end,
                    typed.clone(),
                    selection.start + 1,
                )
            });
            text.replace(edit.from..edit.to, &edit.insert);
            text.replace(caret..caret, "¦");
            if text != expected.as_str() {
                differences.push(format!(
                    "{file} {source:?} {typed:?}: {text:?} vs {expected:?}"
                ));
            }
        }
        assert!(differences.is_empty(), "{}", differences.join("\n"));
    }

    #[test]
    fn expired_parse_keeps_literal_input() {
        let text = Rope::from("<div");
        assert!(plan(Markup::Html, &text, text.len(), ">", Instant::now()).is_none());
    }
}
