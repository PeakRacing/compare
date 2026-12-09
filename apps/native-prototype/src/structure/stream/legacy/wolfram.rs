//! The Mathematica mode selected for .m, .nb, .wl and .wls on the desktop.

use super::{Cursor, Kind, whitespace};
use regex::Regex;
use std::sync::LazyLock;

const ID: &str = r"[A-Za-z$][A-Za-z0-9$]*";
const DIGITS: &str = r"(?:\.[0-9]+|[0-9]+\.[0-9]*|[0-9]+)";
const TICK: &str = r"\x60";
static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^(?:[0-9]+\^\^(?:\.[A-Za-z0-9_]+|[A-Za-z0-9_]+\.[A-Za-z0-9_]*|[A-Za-z0-9_]+)|{DIGITS})(?:{TICK}(?:{TICK}?{DIGITS})?)?(?:\*\^[+-]?[0-9]+)?"
    )).unwrap()
});
static CELL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:In|Out)\[[0-9]*\]").unwrap());
static MESSAGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"^{ID}(?:{TICK}[A-Za-z0-9$]+)*::{ID}:?")).unwrap());
static USAGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"^{ID}(?:{TICK}[A-Za-z0-9$]+)*::usage")).unwrap());
static PATTERN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"^(?:{ID}_+(?:{ID})?|_+{ID})")).unwrap());
static CONTEXT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"^{TICK}?{ID}(?:{TICK}{ID})*{TICK}?")).unwrap());
static CHARACTER: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"^\\\[{ID}\]")).unwrap());
static SLOT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"^(?:#{ID}|#+[0-9]?)")).unwrap());
static NAMED_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^{ID}[\s\uFEFF]*:(?:{ID}|[^:=>~@\^&*)\[\]'?,|])[^\r\n\u2028\u2029]*"
    ))
    .unwrap()
});

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum State {
    #[default]
    Code,
    String,
    Comment(usize),
}

impl State {
    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if whitespace(c) {
            return None;
        }
        Some(match *self {
            Self::Comment(depth) => self.comment(c, depth),
            Self::String => self.string(c),
            Self::Code => self.code(c)?,
        })
    }

    fn code(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if c.eat("\"") {
            return Some(self.string(c));
        }
        if c.eat("(*") {
            return Some(self.comment(c, 1));
        }
        let ch = c.peek()?;
        if (ch.is_ascii_digit() || ch == '.') && c.regex(&NUMBER) {
            return Some(Kind::Number);
        }
        if ch.is_ascii_alphabetic() || ch == '$' {
            if matches!(ch, 'I' | 'O') && c.regex(&CELL) {
                return Some(Kind::Atom);
            }
            let rest = c.rest();
            let head = rest
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || *b == b'$')
                .count();
            let suffix = &rest[head..];
            if suffix.starts_with([':', '\u{60}']) || suffix.starts_with(super::js_space) {
                if c.regex(&USAGE) {
                    return Some(Kind::Directive);
                }
                if c.regex(&MESSAGE) {
                    return Some(Kind::Value);
                }
                if c.regex(&NAMED_PATTERN) {
                    return Some(Kind::Property);
                }
            }
            if suffix.starts_with('_') && c.regex(&PATTERN) {
                return Some(Kind::Property);
            }
            c.regex(&CONTEXT);
            return Some(Kind::Global);
        }
        if ch == '_' && c.regex(&PATTERN) {
            return Some(Kind::Property);
        }
        if ch == '\\' && c.regex(&CHARACTER) {
            return Some(Kind::Character);
        }
        if ch == '#' && c.regex(&SLOT) {
            return Some(Kind::Constant);
        }
        if ch == '\u{60}' && c.regex(&CONTEXT) {
            return Some(Kind::Global);
        }
        c.next();
        Some(match ch {
            '[' | ']' | '{' | '}' | '(' | ')' => Kind::Bracket,
            v if "\\+-*/,;.:@~=><&|_\u{60}'^?!%".contains(v) => Kind::Operator,
            _ => Kind::Error,
        })
    }

    fn string(&mut self, c: &mut Cursor<'_>) -> Kind {
        *self = if super::quoted(c, '"') {
            Self::Code
        } else {
            Self::String
        };
        Kind::String
    }

    fn comment(&mut self, c: &mut Cursor<'_>, mut depth: usize) -> Kind {
        let mut previous = None;
        while let Some(ch) = c.next() {
            match (previous, ch) {
                (Some('('), '*') => depth += 1,
                (Some('*'), ')') => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            previous = Some(ch);
        }
        *self = if depth == 0 {
            Self::Code
        } else {
            Self::Comment(depth)
        };
        Kind::Comment
    }
}
