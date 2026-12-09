//! Pug and Jade stream grammar (CodeMirror legacy mode, MIT).

use super::{Cursor, Kind, ascii_word, js_space, whitespace};
use std::cell::RefCell;

mod javascript;

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct State {
    javascript: javascript::State,
    javascript_line: bool,
    stop_at_colon: bool,
    arguments: Option<usize>,
    interpolation: Option<usize>,
    mixin_call: bool,
    each: bool,
    rest_of_line: Option<Kind>,
    attributes: Option<Attributes>,
}

#[derive(Clone, PartialEq, Eq)]
struct Attributes {
    brackets: Vec<char>,
    reading_name: bool,
    value: String,
}

impl Default for Attributes {
    fn default() -> Self {
        Self {
            brackets: Vec::new(),
            reading_name: true,
            value: String::new(),
        }
    }
}

impl State {
    pub(super) fn checkpointable(&self) -> bool {
        self.javascript.checkpointable()
            && self
                .attributes
                .as_ref()
                .is_none_or(|attrs| attrs.brackets.len() <= 64 && attrs.value.len() <= 4096)
    }

    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        let start = c.pos;
        loop {
            let style = self.next(c);
            if c.pos > start {
                return style;
            }
            // A speculative JavaScript token can start the next attribute.
        }
    }

    fn next(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if c.pos == 0 {
            self.rest_of_line = None;
        }
        if let Some(style) = self.rest_of_line.take() {
            c.end();
            return Some(style);
        }
        if let Some(depth) = &mut self.interpolation {
            match c.peek() {
                Some('}') if *depth == 0 => {
                    c.next();
                    self.interpolation = None;
                    return Some(Kind::Punctuation);
                }
                Some('}') => *depth -= 1,
                Some('{') => *depth += 1,
                _ => {}
            }
            return self.javascript.token(c);
        }
        if self.each {
            if keyword(c, " in") {
                self.javascript_line = true;
                self.each = false;
                return Some(Kind::Global);
            }
            if c.pos == 0 {
                self.each = false;
            } else {
                c.next();
                while c.peek().is_some() && !has_keyword(c.rest(), " in") {
                    c.next();
                }
                return Some(Kind::Word);
            }
        }
        if self.attributes.is_some() {
            return self.attribute(c);
        }
        if c.pos == 0 || self.stop_at_colon && c.peek() == Some(':') {
            self.javascript_line = false;
            self.stop_at_colon = false;
        }
        if self.javascript_line {
            let style = self.javascript.token(c);
            if c.rest().is_empty() {
                self.javascript_line = false;
            }
            return style;
        }
        if let Some(depth) = &mut self.arguments {
            match c.peek() {
                Some('(') => *depth += 1,
                Some(')') if *depth > 0 => *depth -= 1,
                _ => {}
            }
            if *depth > 0 {
                return self.javascript.token(c);
            }
            self.arguments = None;
        }
        if std::mem::take(&mut self.mixin_call) {
            self.start_call(c);
            return None;
        }
        self.markup(c)
    }

    fn markup(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if keyword(c, "yield") {
            return Some(Kind::Global);
        }
        if c.rest().starts_with("doctype") {
            c.end();
            return Some(Kind::Directive);
        }
        if c.eat("#{") {
            self.interpolation = Some(0);
            return Some(Kind::Punctuation);
        }
        if keyword(c, "case") {
            self.javascript_line = true;
            return Some(Kind::Global);
        }
        if keyword(c, "when") {
            self.javascript_line = true;
            self.stop_at_colon = true;
            return Some(Kind::Global);
        }
        if keyword(c, "default") {
            return Some(Kind::Global);
        }
        if ["extends", "extend"]
            .into_iter()
            .any(|name| keyword(c, name))
        {
            self.rest_of_line = Some(Kind::String);
            return Some(Kind::Global);
        }
        if ["append", "prepend", "block"]
            .into_iter()
            .any(|name| keyword(c, name))
        {
            if c.line[..c.pos].ends_with("block") {
                c.take(|ch| ch == ' ');
                let _ = ["prepend", "append"]
                    .into_iter()
                    .any(|name| keyword(c, name));
            }
            self.rest_of_line = Some(Kind::Word);
            return Some(Kind::Global);
        }
        if keyword(c, "include") {
            self.rest_of_line = Some(Kind::String);
            return Some(Kind::Global);
        }
        if keyword(c, "mixin") {
            self.javascript_line = true;
            return Some(Kind::Global);
        }
        if c.rest()
            .strip_prefix('+')
            .is_some_and(|rest| rest.starts_with(dashed))
        {
            c.next();
            c.take(dashed);
            self.start_call(c);
            return Some(Kind::Word);
        }
        if c.eat("+#{") {
            self.mixin_call = true;
            self.interpolation = Some(0);
            return Some(Kind::Punctuation);
        }
        if ["if", "unless", "else if", "else"]
            .into_iter()
            .any(|name| keyword(c, name))
        {
            self.javascript_line = true;
            return Some(Kind::Global);
        }
        if each_keyword(c) {
            self.each = true;
            return Some(Kind::Global);
        }
        if keyword(c, "while") {
            self.javascript_line = true;
            return Some(Kind::Global);
        }
        if c.peek().is_some_and(ascii_word) {
            let start = c.pos;
            c.take(|ch| dashed(ch) || ch == ':');
            c.pos = start + c.line[start..c.pos].trim_end_matches(['-', ':']).len();
            c.eat("/");
            return Some(Kind::Tag);
        }
        if marker(c, ':') {
            return Some(Kind::Atom);
        }
        if c.eat("!=") || c.eat("=") || c.eat("-") {
            self.javascript_line = true;
            return Some(Kind::Punctuation);
        }
        if marker(c, '#') {
            return Some(Kind::Meta);
        }
        if marker(c, '.') {
            return Some(Kind::ClassName);
        }
        if c.eat("(") {
            self.attributes = Some(Attributes::default());
            return Some(Kind::Punctuation);
        }
        if keyword(c, "&attributes") {
            self.arguments = Some(0);
            return Some(Kind::Global);
        }
        if c.pos == 0 && whitespace(c) {
            return Some(Kind::Unnamed);
        }
        if c.rest()
            .strip_prefix(['|', ' '])
            .is_some_and(|text| !text.is_empty())
            || c.rest().starts_with('<')
        {
            c.end();
            return Some(Kind::String);
        }
        if c.rest().trim_start_matches(' ').starts_with("//") {
            c.end();
            return Some(Kind::Comment);
        }
        if c.eat(":") {
            c.take(|ch| ch == ' ');
            return Some(Kind::Unnamed);
        }
        if c.eat(".") {
            return Some(Kind::Unnamed);
        }
        c.next();
        None
    }

    fn start_call(&mut self, c: &Cursor<'_>) {
        let is_named_attribute = c.rest().strip_prefix('(').is_some_and(|rest| {
            let rest = rest.trim_start_matches(' ');
            let len = rest
                .bytes()
                .take_while(|&byte| dashed(byte as char))
                .count();
            len > 0 && rest[len..].trim_start_matches(' ').starts_with('=')
        });
        if !is_named_attribute {
            self.arguments = Some(0);
        }
    }

    fn attribute(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        let attrs = self.attributes.as_mut().expect("attribute mode");
        let start = c.pos;
        let head = c.peek().expect("nonempty attribute token");
        match head {
            '{' => attrs.brackets.push('}'),
            '[' => attrs.brackets.push(']'),
            '(' => attrs.brackets.push(')'),
            _ => {}
        }
        if attrs.brackets.last() == Some(&head) {
            attrs.brackets.pop();
        } else if c.eat(")") {
            self.attributes = None;
            return Some(Kind::Punctuation);
        }
        if attrs.reading_name {
            c.take(|ch| !"=,)!".contains(ch));
            if c.pos > start {
                if matches!(c.peek(), Some('=' | '!')) {
                    attrs.reading_name = false;
                    self.javascript = javascript::State::default();
                }
                return Some(Kind::Attribute);
            }
        }
        let style = self.javascript.token(c);
        if attrs.brackets.is_empty()
            && matches!(style, Some(Kind::String | Kind::Word | Kind::Global))
            && !"=,)!".contains(head)
            && complete_attribute(&attrs.value)
        {
            attrs.reading_name = true;
            attrs.value.clear();
            c.pos = start;
            return None;
        }
        attrs.value.push_str(&c.line[start..c.pos]);
        style
    }
}

fn keyword(c: &mut Cursor<'_>, key: &str) -> bool {
    has_keyword(c.rest(), key) && c.eat(key)
}

fn has_keyword(text: &str, key: &str) -> bool {
    text.strip_prefix(key)
        .is_some_and(|rest| !rest.starts_with(ascii_word))
}

fn dashed(ch: char) -> bool {
    ch == '-' || ascii_word(ch)
}

fn marker(c: &mut Cursor<'_>, marker: char) -> bool {
    if c.rest()
        .strip_prefix(marker)
        .is_some_and(|rest| rest.starts_with(dashed))
    {
        c.next();
        c.take(dashed);
        true
    } else {
        false
    }
}

fn each_keyword(c: &mut Cursor<'_>) -> bool {
    let rest = c.rest();
    let tail = rest
        .strip_prefix('-')
        .map_or(rest, |tail| tail.trim_start_matches(' '));
    for term in ["each", "for"] {
        if has_keyword(tail, term) {
            c.pos += rest.len() - tail.len() + term.len();
            return true;
        }
    }
    false
}

thread_local! {
    static ATTRIBUTE_PARSER: RefCell<tree_sitter::Parser> = {
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&tree_sitter_javascript::LANGUAGE.into()).expect("JavaScript grammar");
        RefCell::new(parser)
    };
}

fn complete_attribute(text: &str) -> bool {
    let tail = text.trim_end_matches(js_space);
    let text = tail.strip_suffix(',').unwrap_or(text);
    let text = text.strip_prefix('!').unwrap_or(text);
    // The reference attempts to parse a variable declaration to detect the
    // boundary. Reuse the native JavaScript grammar for the same check.
    ATTRIBUTE_PARSER.with_borrow_mut(|parser| {
        let prefix: &[u8] = b"var x ";
        parser
            .parse_with_options(
                &mut |offset, _| {
                    if offset < prefix.len() {
                        &prefix[offset..]
                    } else {
                        text.as_bytes()
                            .get(offset - prefix.len()..)
                            .unwrap_or_default()
                    }
                },
                None,
                None,
            )
            .is_some_and(|tree| {
                let root = tree.root_node();
                !root.has_error() && !missing_await_operand(root, prefix.len(), text)
            })
    })
}

fn missing_await_operand(root: tree_sitter::Node<'_>, prefix: usize, text: &str) -> bool {
    let tail = text.trim_end_matches(js_space);
    let Some(before) = tail.strip_suffix("await") else {
        return false;
    };
    let Some(mut node) = root.descendant_for_byte_range(prefix + before.len(), prefix + tail.len())
    else {
        return false;
    };
    if node.kind() != "identifier"
        || node.start_byte() != prefix + before.len()
        || node.end_byte() != prefix + tail.len()
    {
        return false;
    }
    // The JavaScript grammar can recover a trailing await as an identifier.
    // In an async function it still needs an operand before the attribute ends.
    while let Some(parent) = node.parent() {
        if matches!(
            parent.kind(),
            "arrow_function"
                | "function_expression"
                | "function_declaration"
                | "generator_function"
                | "generator_function_declaration"
                | "method_definition"
        ) {
            return (0..parent.child_count()).any(|i| {
                parent
                    .child(i as u32)
                    .is_some_and(|child| child.kind() == "async")
            });
        }
        node = parent;
    }
    false
}
