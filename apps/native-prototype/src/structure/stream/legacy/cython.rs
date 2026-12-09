//! Cython stream grammar, following the pinned CodeMirror legacy mode (MIT).

use super::super::indentation::columns;
use super::{Cursor, Kind, js_space};
use regex::Regex;
use std::{collections::HashSet, sync::LazyLock};

static KEYWORDS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "as assert break class continue def del elif else except finally for from global if import
     lambda pass raise return try while with yield in False True nonlocal None aiter anext async
     await breakpoint match case and or not is by cdef cimport cpdef ctypedef enum extern gil
     include nogil property public readonly struct union DEF IF ELIF ELSE"
        .split_ascii_whitespace()
        .collect()
});
static BUILTINS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "abs all any bin bool bytearray callable chr classmethod compile complex delattr dict dir divmod
     enumerate eval filter float format frozenset getattr globals hasattr hash help hex id input int
     isinstance issubclass iter len list locals map max memoryview min next object oct open ord pow
     range repr reversed round set setattr slice sorted staticmethod str sum super tuple type vars
     zip __import__ NotImplemented Ellipsis __debug__ ascii bytes exec print"
        .split_ascii_whitespace()
        .collect()
});
static FLOAT_PARTS: LazyLock<[Regex; 3]> = LazyLock::new(|| {
    [
        r"(?i)^[0-9_]*\.[0-9]+(e[+-]?[0-9]+)?",
        r"^[0-9_]+\.[0-9]*",
        r"^\.[0-9]+",
    ]
    .map(|pattern| Regex::new(pattern).expect("Cython float grammar"))
});
static BASES: LazyLock<[Regex; 3]> = LazyLock::new(|| {
    [r"(?i)^0x[0-9a-f_]+", r"(?i)^0b[01_]+", r"(?i)^0o[0-7_]+"]
        .map(|pattern| Regex::new(pattern).expect("Cython integer grammar"))
});
static DECIMAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[1-9][0-9_]*(e[+-]?[0-9_]+)?").expect("Cython decimal grammar"));

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    String { quote: &'static str, format: bool },
    Interpolation(usize),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Scope {
    close: Option<char>,
    offset: usize,
    align: Option<usize>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Previous {
    #[default]
    Other,
    Backslash,
    Dot,
    Definition,
    Meta,
}

#[derive(Clone, PartialEq, Eq)]
pub(in super::super) struct State {
    tab_width: usize,
    modes: Vec<Mode>,
    scopes: Vec<Scope>,
    last: Previous,
    beginning: bool,
    dedent: bool,
    lambda: bool,
    indent: usize,
    error_token: bool,
}

impl State {
    pub(in super::super) fn new(tab_width: usize) -> Self {
        Self {
            tab_width: tab_width.max(1),
            modes: Vec::new(),
            scopes: Vec::new(),
            last: Previous::Other,
            beginning: true,
            dedent: false,
            lambda: false,
            indent: 0,
            error_token: false,
        }
    }

    pub(in super::super) fn checkpointable(&self) -> bool {
        self.modes.len() <= 64 && self.scopes.len() <= 64
    }

    pub(in super::super) fn token(
        &mut self,
        c: &mut Cursor<'_>,
        column: Option<usize>,
        line_indent: Option<usize>,
        unit: usize,
    ) -> Option<Kind> {
        let start = c.pos;
        if start == 0 {
            self.beginning = true;
            self.dedent = false;
        }
        let add_error = std::mem::take(&mut self.error_token);
        let kind = match self.modes.last().copied() {
            None => self.base(c, line_indent, unit),
            Some(Mode::String { quote, format }) => Some(self.string(c, start, quote, format)),
            Some(Mode::Interpolation(depth)) => self.interpolation(c, depth),
        };
        let current = &c.line[start..c.pos];
        let kind = self.finish(c, current, kind, column, unit);
        self.last = match (kind, current) {
            (None | Some(Kind::Comment), _) => self.last,
            (Some(Kind::Punctuation), "\\") => Previous::Backslash,
            (Some(Kind::Punctuation), ".") => Previous::Dot,
            (Some(Kind::Global), "class" | "def") => Previous::Definition,
            (Some(Kind::Directive), _) => Previous::Meta,
            _ => Previous::Other,
        };
        if c.rest().is_empty() {
            self.lambda = false;
        }
        if add_error {
            Some(Kind::Error)
        } else {
            kind.filter(|kind| *kind != Kind::Punctuation)
        }
    }

    fn base(
        &mut self,
        c: &mut Cursor<'_>,
        line_indent: Option<usize>,
        unit: usize,
    ) -> Option<Kind> {
        if c.pos == 0 && self.last != Previous::Backslash {
            let end = c.line.len() - c.line.trim_start_matches(js_space).len();
            let observed =
                line_indent.unwrap_or_else(|| columns(&c.line[..end], 0, self.tab_width));
            self.indent = observed;
            if self.top().close.is_none() {
                let previous = self.top().offset;
                if end != 0 {
                    c.pos = end;
                    if observed > previous {
                        self.push_block(unit);
                    } else if observed < previous {
                        self.dedent_to(observed);
                        self.error_token =
                            self.top().offset != observed && !c.rest().starts_with('#');
                    }
                    return None;
                }
                let style = self.code(c, false);
                if previous > 0 {
                    self.dedent_to(observed);
                }
                return style;
            }
        }
        self.code(c, false)
    }

    fn code(&mut self, c: &mut Cursor<'_>, in_format: bool) -> Option<Kind> {
        if super::whitespace(c) {
            return None;
        }
        let ch = c.peek()?;
        if ch == '#' && !in_format {
            c.take(|v| !super::line_end(v));
            return Some(Kind::Comment);
        }
        if (ch.is_ascii_digit() || ch == '.') && number(c) {
            return Some(Kind::Number);
        }
        let start = c.pos;
        if let Some((quote, format)) = string_start(c) {
            self.modes.push(Mode::String { quote, format });
            return Some(self.string(c, start, quote, format));
        }
        if "-+*/%&|^".contains(ch) {
            c.next();
            c.eat("=");
            return Some(Kind::Operator);
        }
        if "<>=".contains(ch) {
            c.take(|v| "<>=".contains(v));
            return Some(Kind::Operator);
        }
        if c.eat("!=") || c.eat("...") {
            return Some(Kind::Operator);
        }
        if "~!@".contains(ch) {
            c.next();
            return Some(Kind::Operator);
        }
        if "()[]{}@,:\x60=;.\\".contains(ch) {
            c.next();
            return Some(Kind::Punctuation);
        }
        if identifier_start(ch) {
            if self.last != Previous::Dot {
                c.take(super::ascii_word);
                let prefix = &c.line[start..c.pos];
                if KEYWORDS.contains(prefix) {
                    return Some(Kind::Global);
                }
                if BUILTINS.contains(prefix) {
                    return Some(Kind::Meta);
                }
                if matches!(prefix, "self" | "cls") {
                    return Some(Kind::SelfRef);
                }
            }
            c.take(super::super::word);
            return Some(match self.last {
                Previous::Dot => Kind::Member,
                Previous::Definition => Kind::Definition,
                _ => Kind::Word,
            });
        }
        c.next();
        (!in_format).then_some(Kind::Error)
    }

    fn string(
        &mut self,
        c: &mut Cursor<'_>,
        start: usize,
        quote: &'static str,
        format: bool,
    ) -> Kind {
        while c.peek().is_some() {
            if c.eat("\\") {
                c.next();
                if c.rest().is_empty() {
                    return Kind::String;
                }
            } else if c.eat(quote) {
                self.modes.pop();
                return Kind::String;
            } else if format {
                if c.eat("{{") || c.eat("}}") {
                    return Kind::String;
                }
                if c.rest().starts_with('{') {
                    self.modes.push(Mode::Interpolation(0));
                    return if c.pos == start {
                        self.interpolation(c, 0).expect("opening format brace")
                    } else {
                        Kind::String
                    };
                }
                if c.eat("}") {
                    return Kind::Error;
                }
                c.next();
            } else {
                c.next();
            }
        }
        if quote.len() == 1 {
            self.modes.pop();
        }
        Kind::String
    }

    fn interpolation(&mut self, c: &mut Cursor<'_>, depth: usize) -> Option<Kind> {
        let start = c.pos;
        let kind = self.code(c, true);
        if kind == Some(Kind::Punctuation) {
            match &c.line[start..c.pos] {
                "{" => *self.modes.last_mut().unwrap() = Mode::Interpolation(depth + 1),
                "}" if depth > 1 => {
                    *self.modes.last_mut().unwrap() = Mode::Interpolation(depth - 1);
                }
                "}" => {
                    self.modes.pop();
                }
                _ => {}
            }
        }
        kind
    }

    fn finish(
        &mut self,
        c: &Cursor<'_>,
        current: &str,
        mut kind: Option<Kind>,
        column: Option<usize>,
        unit: usize,
    ) -> Option<Kind> {
        if self.beginning && current == "@" {
            return Some(if c.peek().is_some_and(identifier_start) {
                Kind::Directive
            } else {
                Kind::Operator
            });
        }
        if current.chars().any(|ch| !js_space(ch)) {
            self.beginning = false;
        }
        if matches!(kind, Some(Kind::Word | Kind::Meta)) && self.last == Previous::Meta {
            kind = Some(Kind::Directive);
        }
        self.dedent |= matches!(current, "pass" | "return");
        self.lambda |= current == "lambda";
        if current == ":" && !self.lambda && self.top().close.is_none() {
            let tail = c.rest().trim_start_matches(js_space);
            if tail.is_empty() || tail.starts_with('#') {
                self.push_block(unit);
            }
        }
        if !matches!(kind, Some(Kind::String | Kind::Comment)) {
            match current {
                "[" => self.push_bracket(c.rest(), ']', column, unit),
                "(" => self.push_bracket(c.rest(), ')', column, unit),
                "{" => self.push_bracket(c.rest(), '}', column, unit),
                "]" | ")" | "}" => {
                    if self.top().close == current.chars().next() {
                        self.indent = self.scopes.pop().unwrap().offset - unit;
                    } else {
                        return Some(Kind::Error);
                    }
                }
                _ => {}
            }
        }
        if self.dedent && c.rest().is_empty() && self.top().close.is_none() {
            self.scopes.pop();
        }
        kind
    }

    fn top(&self) -> Scope {
        self.scopes.last().copied().unwrap_or_default()
    }

    fn push_block(&mut self, unit: usize) {
        self.scopes.push(Scope {
            offset: self.top().offset + unit,
            ..Scope::default()
        });
    }

    fn push_bracket(&mut self, after: &str, close: char, col: Option<usize>, unit: usize) {
        let align = col.and_then(|col| {
            let tail = after.trim_start_matches(|ch| js_space(ch) || "[{(".contains(ch));
            (!tail.is_empty() && !tail.starts_with('#')).then_some(col + 1)
        });
        self.scopes.push(Scope {
            close: Some(close),
            offset: self.indent + unit,
            align,
        });
    }

    fn dedent_to(&mut self, offset: usize) {
        while self.top().offset > offset && self.top().close.is_none() {
            self.scopes.pop();
        }
    }

    pub(in super::super) fn column(&self, after: &str, unit: usize) -> Option<usize> {
        match self.modes.last() {
            Some(Mode::String { .. }) => return None,
            Some(Mode::Interpolation(_)) => return Some(0),
            None => {}
        }
        let scope = self.top();
        let closing = if let Some(ch) = scope.close {
            after.starts_with(ch)
        } else {
            !self.dedent
                && ["else:", "elif ", "except ", "finally:"]
                    .iter()
                    .any(|p| after.starts_with(p))
        };
        Some(if let Some(align) = scope.align {
            align - usize::from(closing)
        } else {
            scope.offset.saturating_sub(if closing { unit } else { 0 })
        })
    }
}

fn identifier_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_' || ch >= '\u{a1}'
}

fn string_start(c: &mut Cursor<'_>) -> Option<(&'static str, bool)> {
    let bytes = c.rest().as_bytes();
    let first = bytes.first()?.to_ascii_lowercase();
    let second = bytes.get(1).map(u8::to_ascii_lowercase);
    let prefix = match (first, second) {
        (b'b' | b'f', Some(b'r')) | (b'r', Some(b'b' | b'f')) => 2,
        (b'r' | b'b' | b'u' | b'f', _) => 1,
        _ => 0,
    };
    let quote = match bytes.get(prefix..)? {
        [b'\'', b'\'', b'\'', ..] => "'''",
        [b'"', b'"', b'"', ..] => "\"\"\"",
        [b'\'', ..] => "'",
        [b'"', ..] => "\"",
        _ => return None,
    };
    let format = bytes[..prefix]
        .iter()
        .any(|v| v.eq_ignore_ascii_case(&b'f'));
    c.pos += prefix + quote.len();
    Some((quote, format))
}

fn number(c: &mut Cursor<'_>) -> bool {
    // The stream mode can consume adjacent numeric parts in a single token.
    let mut float = false;
    for part in FLOAT_PARTS.iter() {
        float |= c.regex(part);
    }
    if float {
        eat_letter(c, b'j');
        return true;
    }
    let mut integer = false;
    for part in BASES.iter() {
        integer |= c.regex(part);
    }
    if c.regex(&DECIMAL) {
        integer = true;
        eat_letter(c, b'j');
    }
    if let [b'0', rest @ ..] = c.rest().as_bytes()
        && !rest
            .first()
            .is_some_and(|v| v.is_ascii_digit() || v.eq_ignore_ascii_case(&b'x'))
    {
        c.pos += 1;
        integer = true;
    }
    if integer {
        eat_letter(c, b'l');
    }
    integer
}

fn eat_letter(c: &mut Cursor<'_>, letter: u8) {
    if c.rest()
        .as_bytes()
        .first()
        .is_some_and(|v| v.eq_ignore_ascii_case(&letter))
    {
        c.pos += 1;
    }
}
