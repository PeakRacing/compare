//! Navigation and indentation for NSIS and its standard macro headers.
//! Keyword rules and their precedence follow CodeMirror legacy modes (MIT).
use super::{Cursor, Kind, js_space};
use regex_automata::meta::Regex;
use std::sync::LazyLock;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Indent {
    Keep,
    Push,
    Pop,
}

struct Rules {
    tokens: Regex,
    dedents: Regex,
    actions: Vec<(Kind, Indent)>,
}

static RULES: LazyLock<Rules> = LazyLock::new(|| {
    let mut patterns = Vec::new();
    let mut closing = Vec::new();
    let mut actions = Vec::new();
    for line in include_str!("nsis.rules").lines() {
        let mut fields = line.splitn(3, ' ');
        let kind = match fields.next().unwrap() {
            "keyword" => Kind::Global,
            "atom" => Kind::Atom,
            "builtin" => Kind::Property,
            "variable" => Kind::Word,
            "variable-2" => Kind::Meta,
            _ => unreachable!("unknown NSIS token class"),
        };
        let indent = match fields.next().unwrap() {
            "push" => Indent::Push,
            "pop" => Indent::Pop,
            "keep" => Indent::Keep,
            _ => unreachable!("unknown NSIS indentation action"),
        };
        let pattern = fields.next().expect("NSIS token rule");
        patterns.push(pattern);
        actions.push((kind, indent));
        if indent == Indent::Pop {
            closing.push(pattern);
        }
    }
    Rules {
        tokens: Regex::new_many(&patterns).expect("NSIS token patterns"),
        dedents: Regex::new_many(&closing).expect("NSIS closing patterns"),
        actions,
    }
});

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct State {
    in_comment: bool,
}

impl State {
    pub(super) fn dedents(self, mut after: &str, depth: usize) -> usize {
        let mut n = 0;
        if !self.in_comment {
            while n < depth
                && let Some(m) = RULES.dedents.find(after)
            {
                after = &after[m.end()..];
                n += 1;
            }
        }
        n
    }

    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> (Option<Kind>, Indent) {
        if self.in_comment {
            if let Some(end) = c.rest().find("*/") {
                c.pos += end + 2;
                self.in_comment = false;
            } else {
                c.end();
            }
            return (Some(Kind::Comment), Indent::Keep);
        }
        let ch = c.peek().expect("nonempty input");
        if matches!(ch, '0'..='9' | '+' | '-') && number(c) {
            return (Some(Kind::Number), Indent::Keep);
        }
        if ch.is_ascii_alphabetic() || js_space(ch) || matches!(ch, '!' | '$') {
            if let Some(m) = RULES.tokens.find(c.rest()) {
                c.pos += m.end();
                let (kind, indent) = RULES.actions[m.pattern().as_usize()];
                return (Some(kind), indent);
            }
            if js_space(ch) {
                c.take(js_space);
                return (None, Indent::Keep);
            }
        }
        c.next();
        let kind = match ch {
            '"' | '\'' | '\x60' => {
                while let Some(next) = c.peek() {
                    if next == '\\' {
                        let mut chars = c.rest().chars();
                        chars.next();
                        if !chars.next().is_some_and(js_dot) {
                            break;
                        }
                        c.next();
                        c.next();
                    } else {
                        c.next();
                        if next == ch {
                            break;
                        }
                    }
                }
                Some(Kind::String)
            }
            '#' | ';' => {
                c.take(js_dot);
                Some(Kind::Comment)
            }
            '/' if c.eat("*") => {
                self.in_comment = true;
                Some(Kind::Comment)
            }
            '$' => variable(c),
            _ if "-+/*=<>!".contains(ch) => {
                c.take(|v| "-+/*=<>!".contains(v));
                Some(Kind::Operator)
            }
            _ => None,
        };
        (kind, Indent::Keep)
    }
}

fn js_dot(ch: char) -> bool {
    !matches!(ch, '\r' | '\n' | '\u{2028}' | '\u{2029}')
}

fn variable(c: &mut Cursor<'_>) -> Option<Kind> {
    let word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    if c.peek().is_some_and(word) {
        c.take(|ch| ch == '.' || word(ch));
        return Some(Kind::Word);
    }
    let (close, kind) = match c.peek()? {
        '{' => ('}', Kind::Value),
        '(' => (')', Kind::Atom),
        _ => return None,
    };
    let start = c.pos;
    c.next();
    c.take(|ch| word(ch) || "!.:-".contains(ch));
    if c.pos > start + 1 && c.next() == Some(close) {
        return Some(kind);
    }
    c.pos = start;
    None
}

fn number(c: &mut Cursor<'_>) -> bool {
    let start = c.pos;
    let signed = c.eat("+") || c.eat("-");
    let radix = if c.eat("0x") {
        16
    } else if !signed && c.eat("0o") {
        8
    } else if !signed && c.eat("0b") {
        2
    } else {
        0
    };
    if radix != 0 {
        let digits = c.pos;
        c.take(|ch| match radix {
            16 => ch.is_ascii_digit() || matches!(ch, 'a'..='f' | ','),
            8 => matches!(ch, '0'..='7'),
            _ => matches!(ch, '0' | '1' | ','),
        });
        if c.pos > digits {
            return true;
        }
    }
    c.pos = start;
    if signed {
        return false;
    }
    c.take(|ch| ch.is_ascii_digit());
    // The reference decimal rule has an optional wildcard after the digits.
    // A match ending inside a surrogate pair projects before that scalar.
    if c.peek().is_some_and(|ch| js_dot(ch) && ch.len_utf16() == 1) {
        c.next();
        c.take(|ch| ch.is_ascii_digit());
    }
    true
}
