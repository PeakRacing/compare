//! CodeMirror's Crystal stream mode (MIT).

use super::{Cursor, Kind, ascii_word, ascii_word_prefix, js_space, whitespace};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Name {
    Method,
    Type,
    Macro,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Delimiter {
    Macro,
    Expression,
    Interpolation,
}

impl Delimiter {
    fn opener(self) -> &'static str {
        match self {
            Self::Macro => "{%",
            Self::Expression => "{{",
            Self::Interpolation => "#{",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Frame {
    Name(Name),
    Pending(Delimiter),
    Macro(&'static str),
    Nest(char, Option<Kind>),
    Literal(Option<char>, Kind, bool),
    Here(Arc<str>, bool),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Last {
    #[default]
    Other,
    Dot,
    Backslash,
    Abstract,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct State {
    frames: Vec<Frame>,
    libraries: Vec<bool>,
    indent: i32,
    last: Last,
    last_style: Option<Kind>,
    split_scalar: bool,
    inside_scalar: bool,
}

impl State {
    pub(super) fn checkpointable(&self) -> bool {
        self.frames.len() <= 64 && self.libraries.len() <= 64
    }

    pub(super) fn starts_inside_scalar(&self) -> bool {
        self.inside_scalar
    }

    pub(super) fn indent(&self, text_after: &str, unit: i32) -> i32 {
        let tail = text_after.trim_matches(js_space);
        let tail = tail
            .strip_prefix("{%")
            .unwrap_or(tail)
            .trim_start_matches(js_space);
        let tail = tail
            .strip_suffix("%}")
            .unwrap_or(tail)
            .trim_end_matches(js_space);
        let closes = matches!(
            ascii_word_prefix(tail),
            "end" | "else" | "elsif" | "rescue" | "ensure"
        ) || matches!(tail, ")" | "}" | "]");
        (self.indent - i32::from(closes)) * unit
    }

    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        let start = c.pos;
        self.inside_scalar = std::mem::take(&mut self.split_scalar) && start != 0;
        loop {
            let style = match self.frames.last().cloned() {
                Some(Frame::Name(name)) => self.name(c, name),
                Some(Frame::Pending(delimiter)) => {
                    self.frames.pop();
                    self.open(c, delimiter)
                }
                Some(Frame::Macro(close)) if c.eat(close) => {
                    self.close();
                    Some(Kind::Directive)
                }
                Some(Frame::Nest(close, style)) => {
                    let token = self.code(c);
                    if c.line[start..c.pos].starts_with(close) && c.pos - start == close.len_utf8()
                    {
                        self.close();
                        style
                    } else {
                        token
                    }
                }
                Some(Frame::Literal(end, style, embed)) => {
                    self.literal(c, end, embed);
                    Some(style)
                }
                Some(Frame::Here(tag, embed)) => {
                    if c.pos == 0 {
                        c.take(js_space);
                        if c.eat(&tag) {
                            self.frames.pop();
                            self.remember(&c.line[start..c.pos], Kind::String);
                            return Some(Kind::String);
                        }
                    }
                    self.literal(c, None, embed);
                    Some(Kind::String)
                }
                Some(Frame::Macro(_)) | None => self.code(c),
            };

            if let Some(style) = style.filter(|style| *style != Kind::Comment) {
                self.remember(&c.line[start..c.pos], style);
            }
            if c.pos > start {
                return style;
            }
            // A string can hand off directly to an interpolation, and an
            // incomplete declaration can fall back to ordinary code.
        }
    }

    fn remember(&mut self, token: &str, style: Kind) {
        self.last = match token {
            "." => Last::Dot,
            "\\" if !self.split_scalar => Last::Backslash,
            "abstract" => Last::Abstract,
            _ => Last::Other,
        };
        self.last_style = Some(style);
    }

    fn close(&mut self) {
        self.frames.pop();
        self.indent -= 1;
    }

    fn open(&mut self, c: &mut Cursor<'_>, delimiter: Delimiter) -> Option<Kind> {
        c.eat(delimiter.opener());
        self.frames.push(match delimiter {
            Delimiter::Macro => Frame::Macro("%}"),
            Delimiter::Expression => Frame::Macro("}}"),
            Delimiter::Interpolation => Frame::Nest('}', Some(Kind::Directive)),
        });
        self.indent += 1;
        Some(Kind::Directive)
    }

    fn nest(&mut self, end: char, style: Option<Kind>) -> Option<Kind> {
        self.frames.push(Frame::Nest(end, style));
        self.indent += 1;
        style
    }

    fn name(&mut self, c: &mut Cursor<'_>, name: Name) -> Option<Kind> {
        if whitespace(c) {
            return None;
        }
        let start = c.pos;
        match name {
            Name::Type => {
                identifier(c, |ch| ch.is_ascii_uppercase());
            }
            Name::Method => {
                if identifier(c, |ch| ch.is_ascii_lowercase()) {
                    predicate_suffix(c);
                } else if !operator(c) {
                    c.regex(&INDEXING);
                }
            }
            Name::Macro => {
                if identifier(c, |ch| ch.is_ascii_lowercase()) {
                    if &c.line[start..c.pos] == "def" {
                        return Some(Kind::Global);
                    }
                    predicate_suffix(c);
                }
            }
        }
        self.frames.pop();
        Some(Kind::Definition)
    }

    fn keyword(&mut self, token: &str, word: &str) {
        if matches!(
            word,
            "def"
                | "fun"
                | "macro"
                | "class"
                | "module"
                | "struct"
                | "lib"
                | "enum"
                | "union"
                | "do"
                | "for"
        ) {
            if !(token == "fun" && self.libraries.contains(&true)
                || token == "def" && self.last == Last::Abstract)
            {
                self.libraries.push(token == "lib");
                self.indent += 1;
            }
        } else if matches!(
            word,
            "if" | "unless" | "case" | "while" | "until" | "begin" | "then"
        ) && matches!(self.last_style, Some(Kind::Operator) | None)
        {
            self.libraries.push(false);
            self.indent += 1;
        } else if token == "end" {
            self.libraries.pop();
            self.indent -= 1;
        }
        let name = match token {
            "def" | "fun" => Name::Method,
            "macro" => Name::Macro,
            "class" | "module" | "struct" | "lib" | "enum" | "union" => Name::Type,
            _ => return,
        };
        self.frames.push(Frame::Name(name));
    }

    fn code(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if whitespace(c) {
            return None;
        }
        if self.last != Last::Backslash {
            if let Some(delimiter) = delimiter(c.rest(), false) {
                return self.open(c, delimiter);
            }
        }
        if c.rest().starts_with('#') {
            c.end();
            return Some(Kind::Comment);
        }
        let start = c.pos;
        if identifier(c, |ch| ch.is_ascii_lowercase()) {
            predicate_suffix(c);
            let token = &c.line[start..c.pos];
            let word = ascii_word_prefix(token);
            return Some(if c.eat(":") {
                Kind::Atom
            } else if self.last == Last::Dot {
                Kind::Member
            } else if KEYWORDS.contains(&word) {
                self.keyword(token, word);
                Kind::Global
            } else if matches!(word, "true" | "false" | "nil" | "self") {
                Kind::Atom
            } else {
                Kind::Word
            });
        }
        if c.eat("@") {
            if c.eat("[") {
                return self.nest(']', Some(Kind::Directive));
            }
            c.eat("@");
            identifier(c, |ch| ch.is_ascii_alphabetic());
            return Some(Kind::Member);
        }
        if identifier(c, |ch| ch.is_ascii_uppercase()) {
            return Some(Kind::Tag);
        }
        if c.eat(":") {
            if c.eat("\"") {
                return self.quote(c, Some('"'), Kind::Atom, false);
            }
            if identifier(c, |ch| ch.is_ascii_alphabetic()) || operator(c) || c.regex(&INDEXING) {
                return Some(Kind::Atom);
            }
            c.eat(":");
            return Some(Kind::Operator);
        }
        if c.eat("\"") {
            return self.quote(c, Some('"'), Kind::String, true);
        }
        if c.eat("%") {
            let (style, embed, end) = match c.peek() {
                Some('r' | 'w' | 'q') => {
                    let mode = c.next();
                    let style = if mode == Some('r') {
                        Kind::Value
                    } else {
                        Kind::String
                    };
                    (style, mode == Some('r'), c.next().map(closer))
                }
                Some(ch) if !ascii_word(ch) && !js_space(ch) && ch != '=' => {
                    c.next();
                    (Kind::String, true, Some(closer(ch)))
                }
                _ => {
                    return Some(if identifier(c, |ch| ch.is_ascii_alphabetic()) {
                        Kind::Directive
                    } else {
                        Kind::Operator
                    });
                }
            };
            return self.quote(c, end, style, embed);
        }
        if let Some((tag_len, embed, len)) = heredoc(c.rest()) {
            let tag_start = start + if embed { 3 } else { 4 };
            let tag = Arc::from(&c.line[tag_start..tag_start + tag_len]);
            c.pos += len;
            self.frames.push(Frame::Here(tag, embed));
            self.literal(c, None, embed);
            return Some(Kind::String);
        }
        if c.eat("'") {
            if c.peek() != Some('\'') {
                self.one_code_unit(c);
            }
            c.eat("'");
            return Some(Kind::Atom);
        }
        if number(c) {
            return Some(Kind::Number);
        }
        if c.regex(&BASIC) {
            c.eat("=");
            return Some(Kind::Operator);
        }
        if c.regex(&CONDITIONAL) || c.regex(&OTHER) {
            return Some(Kind::Operator);
        }
        match c.next() {
            Some(ch @ ('(' | '[' | '{')) => self.nest(closer(ch), None),
            Some('\\') => {
                self.one_code_unit(c);
                Some(Kind::Directive)
            }
            _ => None,
        }
    }

    fn one_code_unit(&mut self, c: &mut Cursor<'_>) {
        if c.peek().is_some_and(|ch| ch.len_utf16() == 2) {
            self.split_scalar = true;
        } else {
            c.next();
        }
    }

    fn quote(
        &mut self,
        c: &mut Cursor<'_>,
        end: Option<char>,
        style: Kind,
        embed: bool,
    ) -> Option<Kind> {
        self.frames.push(Frame::Literal(end, style, embed));
        self.literal(c, end, embed);
        Some(style)
    }

    fn literal(&mut self, c: &mut Cursor<'_>, end: Option<char>, embed: bool) {
        while c.peek().is_some() {
            if let Some(next) = delimiter(c.rest(), embed) {
                self.frames.push(Frame::Pending(next));
                return;
            }
            let ch = c.next();
            if end.is_some() && ch == end {
                self.frames.pop();
                return;
            }
            if embed && ch == Some('\\') {
                c.next();
            }
        }
    }
}

fn identifier(c: &mut Cursor<'_>, initial: impl Fn(char) -> bool) -> bool {
    if c.peek()
        .is_some_and(|ch| initial(ch) || ch == '_' || ch >= '\u{009f}')
    {
        c.next();
        c.take(|ch| ascii_word(ch) || ch >= '\u{009f}');
        true
    } else {
        false
    }
}

fn predicate_suffix(c: &mut Cursor<'_>) {
    if matches!(c.peek(), Some('?' | '!')) {
        c.next();
    }
}

fn delimiter(text: &str, embed: bool) -> Option<Delimiter> {
    if text.starts_with("{%") {
        Some(Delimiter::Macro)
    } else if text.starts_with("{{") {
        Some(Delimiter::Expression)
    } else if embed && text.starts_with("#{") {
        Some(Delimiter::Interpolation)
    } else {
        None
    }
}

fn closer(ch: char) -> char {
    match ch {
        '[' => ']',
        '(' => ')',
        '{' => '}',
        '<' => '>',
        _ => ch,
    }
}

fn heredoc(text: &str) -> Option<(usize, bool, usize)> {
    let rest = text.strip_prefix("<<-")?;
    let embed = !rest.starts_with('\'');
    let name = if embed { rest } else { &rest[1..] };
    if !name.as_bytes().first().is_some_and(u8::is_ascii_uppercase) {
        return None;
    }
    let len = ascii_word_prefix(name).len();
    if !embed && !name[len..].starts_with('\'') {
        return None;
    }
    Some((len, embed, 3 + len + if embed { 0 } else { 2 }))
}

fn operator(c: &mut Cursor<'_>) -> bool {
    c.regex(&BASIC) || c.regex(&CONDITIONAL)
}

fn number(c: &mut Cursor<'_>) -> bool {
    if c.eat("0") {
        if c.eat("x") {
            c.take(|ch| ch.is_ascii_hexdigit() || ch == '_');
        } else if c.eat("o") {
            c.take(|ch| matches!(ch, '0'..='7' | '_'));
        } else if c.eat("b") {
            c.take(|ch| matches!(ch, '0' | '1' | '_'));
        }
        return true;
    }
    c.peek().is_some_and(|ch| ch.is_ascii_digit()) && c.regex(&DECIMAL)
}

static BASIC: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"^(?:[-+/%|&^]|\*\*?|[<>]{2})").unwrap());
static CONDITIONAL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"^(?:[=!]~|===|<=>|[<>=!]=?|[|&]{2}|~)").unwrap()
});
static INDEXING: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"^\[\][?=]?").unwrap());
static OTHER: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"^(?:\.(?:\.{2})?|->|[?:])").unwrap());
static DECIMAL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"^[0-9][0-9_]*(?:\.[0-9_]+)?(?:[eE][+-]?[0-9]+)?").unwrap()
});

const KEYWORDS: &[&str] = &[
    "abstract",
    "alias",
    "as",
    "asm",
    "begin",
    "break",
    "case",
    "class",
    "def",
    "do",
    "else",
    "elsif",
    "end",
    "ensure",
    "enum",
    "extend",
    "for",
    "fun",
    "if",
    "include",
    "instance_sizeof",
    "lib",
    "macro",
    "module",
    "next",
    "of",
    "out",
    "pointerof",
    "private",
    "protected",
    "rescue",
    "return",
    "require",
    "select",
    "sizeof",
    "struct",
    "super",
    "then",
    "type",
    "typeof",
    "uninitialized",
    "union",
    "unless",
    "until",
    "when",
    "while",
    "with",
    "yield",
    "__DIR__",
    "__END_LINE__",
    "__FILE__",
    "__LINE__",
];
