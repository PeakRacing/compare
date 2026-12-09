use super::{Cursor, Kind, word};
use regex::Regex;
use std::sync::LazyLock;

#[derive(Clone, Copy, Default)]
pub(super) enum State {
    #[default]
    Code,
    Comment,
    Verbatim,
    Quoted(char),
}

pub(super) static CS_NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^(?:0x[a-f0-9]+|0b[01]+|(?:[0-9]+\.?[0-9]*|\.[0-9]+)(?:e[-+]?[0-9]+)?)(?:u|ll?|f)?",
    )
    .unwrap()
});
pub(super) fn token(c: &mut Cursor<'_>, state: &mut State) -> Option<Kind> {
    if c.peek()?.is_whitespace() {
        c.take(char::is_whitespace);
        return None;
    }
    if matches!(state, State::Code) {
        let start = c.pos;
        let ch = c.next()?;
        match ch {
            '/' if c.eat("/") => {
                c.end();
                return Some(Kind::Comment);
            }
            '/' if c.eat("*") => *state = State::Comment,
            '@' if c.eat("\"") => *state = State::Verbatim,
            '@' => {
                c.take(|x| x.is_ascii_alphanumeric() || "_$".contains(x));
                return Some(Kind::Meta);
            }
            '"' | '\'' => *state = State::Quoted(ch),
            _ => {
                if ch.is_ascii_digit() || ch == '.' {
                    c.pos = start;
                    if c.regex(&CS_NUMBER) {
                        return Some(Kind::Number);
                    }
                    c.next();
                }
                if "[]{}(),;:.".contains(ch) {
                    return None;
                }
                let op = |x| "+-*&%=<>!?|/".contains(x);
                if op(ch) {
                    while c.peek().is_some_and(op)
                        && !c.rest().starts_with("//")
                        && !c.rest().starts_with("/*")
                    {
                        c.next();
                    }
                    return Some(Kind::Operator);
                }
                c.take(|x| word(x) || x == '$');
                return Some(Kind::Word);
            }
        }
    }
    match *state {
        State::Comment => {
            if let Some(n) = c.rest().find("*/") {
                c.pos += n + 2;
                *state = State::Code
            } else {
                c.end();
            }
            Some(Kind::Comment)
        }
        State::Verbatim => {
            while let Some(ch) = c.next() {
                if ch == '"' && !c.eat("\"") {
                    *state = State::Code;
                    break;
                }
            }
            Some(Kind::String)
        }
        State::Quoted(q) => {
            let mut escaped = false;
            while let Some(ch) = c.next() {
                if ch == q && !escaped {
                    break;
                }
                escaped = ch == '\\' && !escaped;
            }
            if !escaped {
                *state = State::Code;
            }
            Some(Kind::String)
        }
        State::Code => unreachable!(),
    }
}
