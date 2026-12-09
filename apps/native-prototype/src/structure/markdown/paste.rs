//! Decide whether a paste can turn selected Markdown text into a link.

use std::{borrow::Cow, cell::Cell, ops::Range, time::Instant};

use gpui_kit::component::input::Rope;
use tree_sitter::Node;

use super::{Navigation, inline_region, parse_blocks};
use crate::structure::rope_bytes;

const SHORT_DOCUMENT_BYTES: usize = 1024;
const SHORT_DOCUMENT_PARSE_CHECKS: usize = 4096;

pub(crate) struct LinkDestination<'a> {
    text: &'a str,
    scheme: &'static str,
}

impl<'a> LinkDestination<'a> {
    pub(crate) fn from_clipboard(text: &'a str) -> Option<Self> {
        let scheme = if text.starts_with("www.") {
            "https://"
        } else if ["https://", "http://", "mailto:", "xmpp:"]
            .iter()
            .any(|scheme| text.starts_with(scheme))
        {
            ""
        } else {
            return None;
        };
        Some(Self { text, scheme })
    }

    pub(crate) fn has_line_breaks(&self) -> bool {
        self.text.contains(['\r', '\n'])
    }

    pub(crate) fn wrap(
        &self,
        text: &Rope,
        range: &Range<usize>,
        deadline: Instant,
    ) -> Option<String> {
        // Keep short pastes independent of thread scheduling. The same
        // callback bounds parser progress and traversal of syntax nodes.
        let short = text.len() <= SHORT_DOCUMENT_BYTES;
        let remaining = Cell::new(SHORT_DOCUMENT_PARSE_CHECKS);
        let stop = || {
            if !short {
                return Instant::now() >= deadline;
            }
            let checks = remaining.get();
            remaining.set(checks.saturating_sub(1));
            checks == 0
        };
        if range.is_empty() || !plain_selection(text, range, &stop) {
            return None;
        }
        let link = if self.text.contains('\r') {
            Cow::Owned(self.text.replace("\r\n", "\n").replace('\r', "\n"))
        } else {
            Cow::Borrowed(self.text)
        };
        let mut result = String::with_capacity(range.len() + self.scheme.len() + link.len() + 4);
        result.push('[');
        result.extend(text.slice(range.clone()).chunks());
        result.push_str("](");
        result.push_str(self.scheme);
        result.push_str(&link);
        result.push(')');
        Some(result)
    }
}

fn touches(span: &Range<usize>, selection: &Range<usize>) -> bool {
    span.start <= selection.end && selection.start <= span.end
}

fn covers(span: &Range<usize>, selection: &Range<usize>) -> bool {
    span.start <= selection.start && selection.end <= span.end
}

fn visit_selection(
    root: Node<'_>,
    selection: &Range<usize>,
    stop: &impl Fn() -> bool,
    mut visit: impl FnMut(Node<'_>) -> bool,
) -> bool {
    let mut cursor = root.walk();
    loop {
        if stop() {
            return false;
        }
        let node = cursor.node();
        if node.start_byte() > selection.end {
            return true;
        }
        if touches(&node.byte_range(), selection) {
            if !visit(node) {
                return false;
            }
            // The syntax on either boundary is relevant, too.
            if cursor
                .goto_first_child_for_byte(selection.start.saturating_sub(1))
                .is_some()
            {
                continue;
            }
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return true;
            }
        }
    }
}

fn plain_selection(text: &Rope, selection: &Range<usize>, stop: &impl Fn() -> bool) -> bool {
    let Some(tree) = parse_blocks(text, stop) else {
        return false;
    };
    let mut inline = Navigation::default();
    visit_selection(tree.root_node(), selection, stop, |node| {
        let kind = node.kind();
        let mut span = node.start_byte()..node.end_byte().min(text.len());
        match kind {
            "document" | "section" => return true,
            "block_continuation" => {
                return !span
                    .filter(|&at| text.get_byte(at) == Some(b'>'))
                    .any(|at| touches(&(at..at + 1), selection));
            }
            "task_list_marker_unchecked" => return true,
            _ if kind.starts_with("pipe_table_") => return true,
            _ => {}
        }
        if node.is_missing() {
            return true;
        }
        if !node.is_named() {
            return true;
        }
        if matches!(
            kind,
            "block_quote_marker"
                | "task_list_marker_checked"
                | "thematic_break"
                | "html_block"
                | "link_reference_definition"
                | "fenced_code_block"
                | "indented_code_block"
        ) || kind.starts_with("list_marker_")
            || kind.starts_with("atx_h") && kind != "atx_heading"
            || kind.starts_with("setext_h") && kind != "setext_heading"
        {
            while span.end > span.start
                && matches!(text.get_byte(span.end - 1), Some(b' ' | b'\t' | b'\n'))
            {
                span.end -= 1;
            }
            return !touches(&span, selection);
        }
        if kind == "inline" {
            return inline
                .inline_tree(node, text, stop)
                .is_some_and(|root| plain_inline(root, text, selection, stop));
        }
        while span.end > span.start && text.get_byte(span.end - 1) == Some(b'\n') {
            span.end -= 1;
        }
        while span.start < span.end && matches!(text.get_byte(span.start), Some(b' ' | b'\t')) {
            span.start += 1;
        }
        if touches(&span, selection) && (!covers(&span, selection) || node.is_error()) {
            return false;
        }
        if kind == "atx_heading" && closing_heading_marker(text, span.clone(), selection) {
            return false;
        }
        if inline_region(node) {
            return inline
                .inline_tree(node, text, stop)
                .is_some_and(|root| plain_inline(root, text, selection, stop));
        }
        true
    })
}

fn closing_heading_marker(text: &Rope, span: Range<usize>, selection: &Range<usize>) -> bool {
    let mut end = span.end;
    while end > span.start && matches!(text.get_byte(end - 1), Some(b' ' | b'\t')) {
        end -= 1;
    }
    let mut from = end;
    while from > span.start && text.get_byte(from - 1) == Some(b'#') {
        from -= 1;
    }
    from > span.start
        && from < end
        && matches!(text.get_byte(from - 1), Some(b' ' | b'\t'))
        && touches(&(from..end), selection)
}

fn plain_inline(
    root: Node<'_>,
    text: &Rope,
    selection: &Range<usize>,
    stop: &impl Fn() -> bool,
) -> bool {
    if !visit_selection(root, selection, stop, |node| {
        match node.kind() {
            // The desktop uses CommonMark without optional strike or math nodes.
            "inline" | "strikethrough" | "latex_block" | "latex_span_delimiter" => true,
            "emphasis_delimiter"
                if node
                    .parent()
                    .is_some_and(|parent| parent.kind() == "strikethrough") =>
            {
                true
            }
            "emphasis" | "strong_emphasis" | "hard_line_break" => {
                covers(&node.byte_range(), selection)
            }
            _ => !node.is_named(),
        }
    }) {
        return false;
    }
    // The desktop recognizes entity-shaped text even for unknown names.
    // The inline grammar above only reports standard entities.
    let mut from = selection.start.saturating_sub(31).max(root.start_byte());
    let to = (selection.end + 1).min(root.end_byte()).min(text.len());
    while from < to {
        if stop() {
            return false;
        }
        let bytes = rope_bytes(text, from, to);
        for (index, _) in bytes.iter().enumerate().filter(|(_, byte)| **byte == b'&') {
            let at = from + index;
            if entity_end(text, at + 1, root.end_byte()).is_some_and(|end| end >= selection.start)
                && escaped(text, at, stop) != Some(true)
            {
                return false;
            }
        }
        from += bytes.len();
    }
    !stop()
}

fn escaped(text: &Rope, mut at: usize, stop: &impl Fn() -> bool) -> Option<bool> {
    let mut odd = false;
    while at > 0 && text.get_byte(at - 1) == Some(b'\\') {
        if stop() {
            return None;
        }
        odd = !odd;
        at -= 1;
    }
    Some(odd)
}

fn entity_end(text: &Rope, start: usize, limit: usize) -> Option<usize> {
    let (body, allowed): (usize, fn(u8) -> bool) = if text.get_byte(start) != Some(b'#') {
        (start, |b| b.is_ascii_alphanumeric() || b == b'_')
    } else if matches!(text.get_byte(start + 1), Some(b'x' | b'X')) {
        (start + 2, |b| b.is_ascii_hexdigit())
    } else {
        (start + 1, |b| b.is_ascii_digit())
    };
    let end = (body..limit.min(start + 30)).find(|&at| !text.get_byte(at).is_some_and(allowed))?;
    (end > body && text.get_byte(end) == Some(b';')).then_some(end + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn markdown_link_paste_matches_the_desktop_text_and_selection() {
        let samples: Vec<Value> = serde_json::from_str(include_str!(
            "../../../../../tests/fixtures/editor-markdown-paste.json"
        ))
        .unwrap();
        let mut failures = Vec::new();
        for sample in samples {
            let source = sample["source"].as_str().unwrap();
            let link = sample["link"].as_str().unwrap();
            let (prefix, rest) = source.split_once('¦').unwrap();
            let (selected, suffix) = rest.split_once('¦').unwrap_or(("", rest));
            let mut doc = format!("{prefix}{selected}{suffix}");
            let range = prefix.len()..prefix.len() + selected.len();
            assert!(doc.len() <= SHORT_DOCUMENT_BYTES);
            let insert = LinkDestination::from_clipboard(link)
                .and_then(|url| url.wrap(&Rope::from(doc.as_str()), &range, Instant::now()));
            let handled = insert.is_some();
            let insert = insert.unwrap_or_else(|| link.replace("\r\n", "\n").replace('\r', "\n"));
            let (anchor, head) = if handled {
                let start = range.start + 1;
                let end = range.end + 1;
                if sample["reverse"].as_bool().unwrap() {
                    (end, start)
                } else {
                    (start, end)
                }
            } else {
                let caret = range.start + insert.len();
                (caret, caret)
            };
            doc.replace_range(range, &insert);
            let anchor = doc[..anchor].encode_utf16().count();
            let head = doc[..head].encode_utf16().count();
            let expected = (
                sample["handled"].as_bool().unwrap(),
                sample["text"].as_str().unwrap(),
                sample["anchor"].as_u64().unwrap() as usize,
                sample["head"].as_u64().unwrap() as usize,
            );
            let actual = (handled, doc.as_str(), anchor, head);
            if actual != expected {
                failures.push(format!(
                    "{source:?}, {link:?}: expected {expected:?}, got {actual:?}"
                ));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn markdown_link_paste_leaves_literal_paste_available_after_the_deadline_on_long_documents() {
        let url = LinkDestination::from_clipboard("https://example.org").unwrap();
        let text = Rope::from("a".repeat(SHORT_DOCUMENT_BYTES + 1).as_str());
        assert!(url.wrap(&text, &(0..4), Instant::now()).is_none());
    }
}
