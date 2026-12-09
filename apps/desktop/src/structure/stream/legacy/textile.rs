//! Textile stream grammar (CodeMirror legacy mode, MIT).

use super::{Cursor, JS_SPACE_CLASS, Kind, ascii_word, ascii_word_prefix, js_space, line_end};
use regex::Regex;
use std::sync::LazyLock;

const ADDITION: u16 = 1 << 0;
const BOLD: u16 = 1 << 1;
const CITE: u16 = 1 << 2;
const CODE: u16 = 1 << 3;
const DELETION: u16 = 1 << 4;
const EMPHASIS: u16 = 1 << 5;
const FOOT_CITE: u16 = 1 << 6;
const IMAGE: u16 = 1 << 7;
const ITALIC: u16 = 1 << 8;
const SPAN: u16 = 1 << 9;
const STRONG: u16 = 1 << 10;
const SUB: u16 = 1 << 11;
const SUP: u16 = 1 << 12;
const TABLE_HEADING: u16 = 1 << 13;
const NO_TEXTILE: u16 = 1 << 14;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(in super::super) enum Layout {
    #[default]
    Plain,
    Heading(u8),
    Quote,
    Footnote,
    Raw,
    Pre,
    Div,
    Table,
    DefinitionList,
    List,
    ListSpecial,
    Code,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in super::super) struct Style {
    pub(in super::super) layout: Layout,
    pub(in super::super) phrases: u16,
}

pub(in super::super) enum Paint {
    Plain,
    Heading,
    Strong,
    Emphasis,
    Literal,
    Addition,
    Deletion,
    Keyword,
    Quote,
    Special,
    Atom,
}

impl Style {
    pub(in super::super) fn paint(self) -> Paint {
        if self.phrases & (NO_TEXTILE | CODE) != 0 {
            Paint::Literal
        } else if self.phrases & (BOLD | STRONG) != 0 {
            Paint::Strong
        } else if self.phrases & (EMPHASIS | ITALIC) != 0 {
            Paint::Emphasis
        } else if self.phrases & ADDITION != 0 {
            Paint::Addition
        } else if self.phrases & DELETION != 0 {
            Paint::Deletion
        } else if self.phrases & (CITE | TABLE_HEADING) != 0 {
            Paint::Keyword
        } else if self.phrases & IMAGE != 0 {
            Paint::Atom
        } else if self.phrases & SPAN != 0 {
            Paint::Quote
        } else if self.phrases & FOOT_CITE != 0 {
            Paint::Special
        } else {
            match self.layout {
                Layout::Heading(_) => Paint::Heading,
                Layout::Quote => Paint::Quote,
                Layout::Footnote | Layout::Table | Layout::List | Layout::ListSpecial => {
                    Paint::Special
                }
                _ => Paint::Plain,
            }
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Start,
    Text,
    Attributes,
    LayoutLength,
    TableCell,
    TableAttributes,
    TableText,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct State {
    layout: Layout,
    mode: Mode,
    spanning: bool,
    phrases: u16,
}

impl State {
    pub(super) fn blank_line(&mut self) {
        let layout = if self.spanning {
            match self.layout {
                Layout::Heading(_) => Layout::Heading(0),
                layout => layout,
            }
        } else {
            Layout::Plain
        };
        *self = Self {
            layout,
            spanning: self.spanning,
            ..Self::default()
        };
    }

    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        let start = c.pos;
        if start == 0 {
            self.mode = Mode::Start;
            self.phrases &= !TABLE_HEADING;
            if self.layout == Layout::DefinitionList && self.spanning && definition_end(c.rest()) {
                self.spanning = false;
            }
        }
        loop {
            let kind = match self.mode {
                Mode::Start => self.start(c),
                Mode::Text => self.text(c, false),
                Mode::Attributes => {
                    self.mode = Mode::LayoutLength;
                    if c.regex(&ATTRIBUTES) {
                        Some(Kind::Member)
                    } else {
                        self.style()
                    }
                }
                Mode::LayoutLength => {
                    if c.eat(".") && c.eat(".") {
                        self.spanning = true;
                    }
                    self.mode = Mode::Text;
                    self.style()
                }
                Mode::TableCell => {
                    if c.eat("|_.") {
                        self.phrases |= TABLE_HEADING;
                    } else {
                        c.eat("|");
                    }
                    self.mode = Mode::TableAttributes;
                    self.style()
                }
                Mode::TableAttributes => {
                    self.mode = Mode::TableText;
                    if c.regex(&CELL_ATTRIBUTES) {
                        Some(Kind::Member)
                    } else {
                        self.style()
                    }
                }
                Mode::TableText => self.text(c, true),
            };
            if c.pos > start {
                return kind;
            }
            // Layout detection and optional attributes can hand off
            // to the next mode at the same character.
        }
    }

    fn start(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if TYPE_LAYOUT.is_match(c.rest()) {
            self.spanning = false;
            let start = c.pos;
            c.regex(&TYPE);
            self.layout = match &c.line[start..c.pos] {
                s if s.starts_with('h') => Layout::Heading(s.as_bytes()[1] - b'0'),
                s if s.starts_with("fn") => Layout::Footnote,
                "bq" => Layout::Quote,
                "bc" => Layout::Code,
                "notextile" => Layout::Raw,
                "pre" => Layout::Pre,
                "div" => Layout::Div,
                "table" => Layout::Table,
                _ => Layout::Plain,
            };
            self.mode = Mode::Attributes;
            return self.style();
        }
        if !self.disabled() {
            if LIST_LAYOUT.is_match(c.rest()) {
                let start = c.pos;
                let head = c.peek();
                c.take(|ch| Some(ch) == head);
                self.layout = if (c.pos - start) % 3 == 2 {
                    Layout::ListSpecial
                } else {
                    Layout::List
                };
                self.mode = Mode::Attributes;
                return self.style();
            }
            if c.rest().starts_with('|') && TABLE_LINE.is_match(c.rest()) {
                self.layout = Layout::Table;
                self.mode = Mode::TableCell;
                return self.style();
            }
            if c.rest().starts_with('[') && LINK_DEFINITION.is_match(c.rest()) {
                c.end();
                return Some(Kind::Link);
            }
            if c.rest().starts_with("- ") && c.regex(&DEFINITION) {
                c.regex(&DEFINITION);
                self.layout = Layout::DefinitionList;
                if c.rest().chars().all(js_space) {
                    c.end();
                    self.spanning = true;
                } else {
                    self.mode = Mode::Attributes;
                }
                return self.style();
            }
            if html_line(c.rest()) {
                c.end();
                return Some(Kind::Comment);
            }
        }
        self.mode = Mode::Text;
        self.text(c, false)
    }

    fn text(&mut self, c: &mut Cursor<'_>, table: bool) -> Option<Kind> {
        let markers = if table {
            "\"_*[(?+~^%@|-"
        } else {
            "!\"_=*[(<?+~^%@-"
        };
        let start = c.pos;
        c.take(|ch| !markers.contains(ch));
        if c.pos > start {
            return self.style();
        }
        if table && c.peek() == Some('|') {
            self.mode = Mode::TableCell;
            return self.style();
        }
        let ch = c.next()?;
        if !table && ch == '"' {
            return if link(c) {
                Some(Kind::Link)
            } else {
                self.style()
            };
        }
        if ch == '[' && c.regex(&FOOTNOTE) {
            self.phrases |= FOOT_CITE;
        } else if ch == '(' && ["r)", "tm)", "c)"].into_iter().any(|item| c.eat(item)) {
            return Some(Kind::Character);
        } else if ch == '<'
            && let Some(end) = inline_html(c.rest())
        {
            c.pos += end;
            return Some(Kind::Comment);
        }
        let (phrase, marker) = match ch {
            '_' if c.eat("_") => (ITALIC, "__"),
            '_' => (EMPHASIS, "_"),
            '*' if c.eat("*") => (BOLD, "**"),
            '*' => (STRONG, "*"),
            '?' if c.eat("?") => (CITE, "??"),
            '=' if c.eat("=") => (NO_TEXTILE, "=="),
            '-' if !c.eat("-") => (DELETION, "-"),
            '+' => (ADDITION, "+"),
            '~' => (SUB, "~"),
            '^' => (SUP, "^"),
            '%' => (SPAN, "%"),
            '@' => (CODE, "@"),
            '!' => (IMAGE, "!"),
            _ => return self.style(),
        };
        let style = self.toggle(c, phrase, marker);
        if phrase == IMAGE
            && c.rest()
                .strip_prefix(':')
                .is_some_and(|s| s.starts_with(|ch| !js_space(ch)))
        {
            c.next();
            c.take(|ch| !js_space(ch));
        }
        style
    }

    fn toggle(&mut self, c: &Cursor<'_>, phrase: u16, marker: &str) -> Option<Kind> {
        let before = c.line[..c.pos - marker.len()].chars().next_back();
        let after = c.peek();
        if self.phrases & phrase != 0 {
            if after.is_none_or(|ch| !ascii_word(ch)) && before.is_some_and(|ch| !js_space(ch)) {
                let style = self.style();
                self.phrases &= !phrase;
                return style;
            }
        } else if before.is_none_or(|ch| !ascii_word(ch))
            && after.is_some_and(|ch| !js_space(ch))
            && has_closer(c.rest(), marker)
        {
            self.phrases |= phrase;
            self.mode = Mode::Attributes;
        }
        self.style()
    }

    fn disabled(&self) -> bool {
        matches!(self.layout, Layout::Raw | Layout::Code | Layout::Pre)
            || self.phrases & NO_TEXTILE != 0
    }

    fn style(&self) -> Option<Kind> {
        let (layout, phrases) = match self.layout {
            Layout::Raw => return Some(Kind::Value),
            Layout::Pre => return Some(Kind::Operator),
            Layout::Code => (Layout::Plain, CODE),
            layout => {
                let layout = if layout == Layout::DefinitionList {
                    Layout::List
                } else {
                    layout
                };
                let phrases = if self.phrases & NO_TEXTILE != 0 {
                    NO_TEXTILE
                } else {
                    self.phrases
                };
                (layout, phrases)
            }
        };
        match (layout, phrases) {
            (Layout::Plain, 0) => None,
            // The combined legacy aliases have no style but still form a
            // stream node that word motion and selection can traverse.
            (Layout::Footnote, FOOT_CITE) => Some(Kind::Unnamed),
            (Layout::Plain, NO_TEXTILE) => Some(Kind::Value),
            (Layout::Footnote, 0) => Some(Kind::Word),
            _ => Some(Kind::Textile(Style { layout, phrases })),
        }
    }
}

fn definition_end(text: &str) -> bool {
    text.trim_end_matches(js_space).ends_with("=:")
}

fn has_closer(text: &str, marker: &str) -> bool {
    for (at, ch) in text.char_indices() {
        if line_end(ch) {
            break;
        }
        if ch as u32 == marker.as_bytes()[0] as u32
            && text[at..]
                .strip_prefix(marker)
                .is_some_and(|after| !after.starts_with(ascii_word))
            && text[..at]
                .chars()
                .next_back()
                .is_some_and(|before| !js_space(before))
        {
            return true;
        }
    }
    false
}

fn link(c: &mut Cursor<'_>) -> bool {
    let rest = c.rest();
    let Some(quote) = rest.find('"').filter(|end| *end > 0) else {
        return false;
    };
    if rest[quote + 1..]
        .strip_prefix(':')
        .is_some_and(|s| s.starts_with(|ch| !js_space(ch)))
    {
        c.pos += quote + 2;
        c.take(|ch| !js_space(ch));
        true
    } else {
        false
    }
}

fn opening_tag(text: &str) -> Option<(&str, usize)> {
    let name = ascii_word_prefix(text);
    if name.is_empty() {
        return None;
    }
    text.find('>').map(|end| (name, end + 1))
}

fn inline_html(text: &str) -> Option<usize> {
    let (name, end) = opening_tag(text)?;
    let body = &text[end..];
    let closing = body.find('<').filter(|end| *end > 0)?;
    let close = body[closing..].strip_prefix("</")?;
    let tag = ascii_word_prefix(close);
    (!tag.is_empty()
        && name.starts_with(tag)
        && end > tag.len() + 1
        && close[tag.len()..].starts_with('>'))
    .then_some(end + closing + tag.len() + 3)
}

fn html_line(text: &str) -> bool {
    let mut rest = text;
    let mut first_tag = None;
    while let Some(tag) = rest.trim_start_matches(js_space).strip_prefix('<') {
        let tag = tag.strip_prefix('/').unwrap_or(tag);
        let Some((name, end)) = opening_tag(tag) else {
            return false;
        };
        let name = *first_tag.get_or_insert(name);
        rest = &tag[end..];
        if let Some(at) = rest.find('<').filter(|end| *end > 0)
            && let Some(close) = rest[at..].strip_prefix("</")
            && close
                .strip_prefix(name)
                .is_some_and(|tail| tail.starts_with('>'))
        {
            rest = &close[name.len() + 1..];
        }
        if rest.is_empty() {
            return true;
        }
    }
    false
}

const TYPES: &str = r"(?:div|fn[0-9]+|h[1-6]|bc|bq|notextile|pre|table|p)";
const ATTRIBUTE: &str = r"(?:\([^(][^)]+\)|\{[^}]+\}|\[[^\[\]]+\]|<>|<|>|=|(?:\(+|\)+){1,2})";

static TYPE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("^{TYPES}")).unwrap());
static TYPE_LAYOUT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^{TYPES}{ATTRIBUTE}*\.\.?(?:[{JS_SPACE_CLASS}]+|$)"
    ))
    .unwrap()
});
static ATTRIBUTES: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"^{ATTRIBUTE}+")).unwrap());
static CELL_ATTRIBUTES: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"^(?:[/\\][0-9]+|{ATTRIBUTE})+\.")).unwrap());
static LIST_LAYOUT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"^(?:#+|\*+){ATTRIBUTE}*[{JS_SPACE_CLASS}]+")).unwrap());
static TABLE_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\|[^\r\n\u{2028}\u{2029}]*\|$").unwrap());
static LINK_DEFINITION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^\[[^{JS_SPACE_CLASS}\]]+\][^{JS_SPACE_CLASS}]+$"
    ))
    .unwrap()
});
static DEFINITION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^- [^\r\n\u{2028}\u{2029}]*?:=+").unwrap());
static FOOTNOTE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9]+\]").unwrap());
