//! Swift stream grammar, following the pinned CodeMirror legacy mode (MIT).

use super::{Cursor, Kind, js_space, whitespace};
use regex::Regex;
use std::{collections::HashSet, sync::LazyLock};

static DEFINING: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "var let actor class enum extension import protocol struct func typealias associatedtype for"
        .split_ascii_whitespace()
        .collect()
});
static KEYWORDS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "open public internal fileprivate private deinit init new override subscript convenience
     dynamic final indirect lazy required static unowned weak as is break case continue default
     else fallthrough guard if in repeat switch where while defer return inout mutating nonmutating
     isolated nonisolated catch do rethrows throw throws async await try didSet get set willSet
     assignment associativity infix left none operator postfix precedence precedencegroup prefix
     right Any AnyObject Type dynamicType Self Protocol __COLUMN__ __FILE__ __FUNCTION__ __LINE__"
        .split_ascii_whitespace()
        .collect()
});
static TYPES: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "Array Bool Character Dictionary Double Float Int Int8 Int16 Int32 Int64 Never Optional Set
     String UInt8 UInt16 UInt32 UInt64 Void"
        .split_ascii_whitespace()
        .collect()
});
static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^-?(?:0b[01][01_]*|0o[0-7][0-7_]*|",
        r"0x[0-9A-Fa-f][0-9A-Fa-f_]*(?:(?:\.[0-9A-Fa-f][0-9A-Fa-f_]*)?[Pp]-?[0-9][0-9_]*)?|",
        r"[0-9][0-9_]*(?:\.[0-9][0-9_]*)?(?:[Ee]-?[0-9][0-9_]*)?)"
    ))
    .expect("Swift number grammar")
});

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Comment(usize),
    String(&'static str),
    Interpolation(usize),
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct State {
    modes: Vec<Mode>,
    define_next: bool,
}

impl State {
    pub(super) fn checkpointable(&self) -> bool {
        self.modes.len() <= 64
    }

    fn at_base(&self) -> bool {
        matches!(self.modes.last(), None | Some(Mode::Interpolation(_)))
    }

    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        let start = c.pos;
        let kind = match self.modes.last().copied() {
            Some(Mode::Comment(depth)) => Some(self.comment(c, depth)),
            Some(Mode::String(quote)) => Some(self.string(c, quote)),
            Some(Mode::Interpolation(depth)) => {
                let kind = self.code(c);
                if kind == Some(Kind::Punctuation) {
                    match &c.line[start..c.pos] {
                        "(" => *self.modes.last_mut().unwrap() = Mode::Interpolation(depth + 1),
                        ")" if depth > 0 => {
                            *self.modes.last_mut().unwrap() = Mode::Interpolation(depth - 1);
                        }
                        ")" => {
                            self.modes.pop();
                            c.pos = start;
                            let Some(Mode::String(quote)) = self.modes.last().copied() else {
                                unreachable!("interpolation returns to its string");
                            };
                            self.define_next = false;
                            return Some(self.string(c, quote));
                        }
                        _ => {}
                    }
                }
                kind
            }
            None => self.code(c),
        };
        if !matches!(kind, None | Some(Kind::Comment)) {
            self.define_next =
                kind == Some(Kind::Global) && DEFINING.contains(&c.line[start..c.pos]);
        }
        kind
    }

    fn code(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if whitespace(c) {
            return None;
        }
        if c.eat("//") {
            c.end();
            return Some(Kind::Comment);
        }
        if c.eat("/*") {
            self.modes.push(Mode::Comment(1));
            return Some(self.comment(c, 1));
        }
        let start = c.pos;
        let ch = c.peek()?;
        if ch == '#'
            && c.rest()
                .as_bytes()
                .get(1)
                .is_some_and(u8::is_ascii_alphabetic)
        {
            c.next();
            c.take(|ch| ch.is_ascii_alphabetic());
            return Some(Kind::Meta);
        }
        if matches!(ch, '@' | '.') {
            c.next();
            if identifier(c) {
                return Some(if ch == '@' {
                    Kind::Attribute
                } else {
                    Kind::Member
                });
            }
            c.pos = start;
        }
        if (ch.is_ascii_digit() || ch == '-') && c.regex(&NUMBER) {
            return Some(Kind::Number);
        }
        if "+-/*%=|&<>~^?!".contains(ch) {
            c.next();
            return Some(Kind::Operator);
        }
        if ":;,.(){}[]".contains(ch) {
            c.next();
            c.eat("..");
            return Some(Kind::Punctuation);
        }
        for quote in ["\"\"\"", "\"", "'"] {
            if c.eat(quote) {
                self.modes.push(Mode::String(quote));
                return Some(self.string(c, quote));
            }
        }
        if identifier(c) {
            let ident = &c.line[start..c.pos];
            return Some(if TYPES.contains(ident) {
                Kind::Type
            } else if matches!(ident, "true" | "false" | "nil" | "self" | "super" | "_") {
                Kind::Atom
            } else if DEFINING.contains(ident) || KEYWORDS.contains(ident) {
                Kind::Global
            } else if self.define_next {
                Kind::Definition
            } else {
                Kind::Word
            });
        }
        c.next();
        None
    }

    fn string(&mut self, c: &mut Cursor<'_>, quote: &'static str) -> Kind {
        while c.peek().is_some() {
            if c.eat(quote) {
                self.modes.pop();
                return Kind::String;
            }
            if c.eat("\\(") {
                self.modes.push(Mode::Interpolation(0));
                return Kind::String;
            }
            if c.next() == Some('\\') {
                c.next();
            }
        }
        if quote.len() == 1 {
            self.modes.pop();
        }
        Kind::String
    }

    fn comment(&mut self, c: &mut Cursor<'_>, mut depth: usize) -> Kind {
        while let Some(ch) = c.next() {
            if ch == '/' && c.eat("*") {
                depth += 1;
            } else if ch == '*' && c.eat("/") {
                depth -= 1;
                break;
            }
        }
        if depth == 0 {
            self.modes.pop();
        } else {
            *self.modes.last_mut().unwrap() = Mode::Comment(depth);
        }
        Kind::Comment
    }
}

fn identifier(c: &mut Cursor<'_>) -> bool {
    let start = c.pos;
    if c.eat("$") {
        let digits = c.pos;
        c.take(|ch| ch.is_ascii_digit());
        if c.pos > digits {
            return true;
        }
    } else {
        let escaped = c.eat("`");
        if c.peek()
            .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
        {
            c.next();
            c.take(|ch| super::ascii_word(ch) || ch == '$');
            if !escaped || c.eat("`") {
                return true;
            }
        }
    }
    c.pos = start;
    false
}

#[derive(Clone, Copy)]
struct Frame {
    align: Option<usize>,
    indent: usize,
}

#[derive(Clone, Default)]
pub(in super::super) struct Indentation {
    lexer: State,
    frames: Vec<Frame>,
    indent: usize,
}

impl Indentation {
    pub(in super::super) fn checkpointable(&self) -> bool {
        self.lexer.checkpointable() && self.frames.len() <= 64
    }

    pub(in super::super) fn token(&mut self, c: &mut Cursor<'_>, column: usize, indent: usize) {
        let start = c.pos;
        if start == 0 && self.lexer.at_base() {
            self.indent = indent;
        }
        if self.lexer.token(c) != Some(Kind::Punctuation) {
            return;
        }
        match c.line.as_bytes()[start] {
            b'(' | b'{' | b'[' => {
                let suffix = c.rest().trim_start_matches(js_space);
                let align = !suffix.starts_with([')', '}', ']'])
                    && !suffix.starts_with("//")
                    && !suffix.starts_with("/*")
                    && !suffix.is_empty();
                self.frames.push(Frame {
                    align: align.then_some(column + 1),
                    indent: self.indent,
                });
            }
            b')' | b'}' | b']' => {
                if let Some(frame) = self.frames.pop() {
                    self.indent = frame.indent;
                }
            }
            _ => {}
        }
    }

    pub(in super::super) fn column(&self, after: &str, unit: usize) -> usize {
        let Some(frame) = self.frames.last() else {
            return 0;
        };
        let closing = after.starts_with([')', '}', ']']);
        match frame.align {
            Some(col) => col - usize::from(closing),
            None => frame.indent + if closing { 0 } else { unit },
        }
    }
}
