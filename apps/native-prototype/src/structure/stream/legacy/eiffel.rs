//! Eiffel stream grammar (CodeMirror legacy mode, MIT).

use super::{Cursor, Kind, ascii_word, whitespace};
use regex::Regex;
use std::sync::LazyLock;

static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^0[bB][01]+$|^0[cC][0-7]+$|^0[xX][0-9a-fA-F]+$|^[0-9]+\.[0-9]*|[0-9]*\.[0-9]+$|^[0-9]+$",
    )
    .unwrap()
});

pub(super) fn token(c: &mut Cursor<'_>, quote: &mut Option<char>) -> Option<Kind> {
    if let Some(delimiter) = *quote {
        return Some(string(c, quote, delimiter));
    }
    if whitespace(c) {
        return None;
    }
    let from = c.pos;
    Some(match c.next()? {
        delimiter @ ('"' | '\'') => string(c, quote, delimiter),
        '-' if c.eat("-") => {
            c.end();
            Kind::Comment
        }
        ':' if c.eat("=") => Kind::Operator,
        ch if ascii_word(ch) => {
            if ch.is_ascii_digit() {
                c.take(|ch| ch.is_ascii_digit() || "xXbBCc.".contains(ch));
            } else {
                c.take(ascii_word);
            }
            let _ = c.eat("?") || c.eat("!");
            let word = &c.line[from..c.pos];
            if matches!(
                word,
                "note"
                    | "across"
                    | "when"
                    | "variant"
                    | "until"
                    | "unique"
                    | "undefine"
                    | "then"
                    | "strip"
                    | "select"
                    | "retry"
                    | "rescue"
                    | "require"
                    | "rename"
                    | "reference"
                    | "redefine"
                    | "prefix"
                    | "once"
                    | "old"
                    | "obsolete"
                    | "loop"
                    | "local"
                    | "like"
                    | "is"
                    | "inspect"
                    | "infix"
                    | "include"
                    | "if"
                    | "frozen"
                    | "from"
                    | "external"
                    | "export"
                    | "ensure"
                    | "end"
                    | "elseif"
                    | "else"
                    | "do"
                    | "creation"
                    | "create"
                    | "check"
                    | "alias"
                    | "agent"
                    | "separate"
                    | "invariant"
                    | "inherit"
                    | "indexing"
                    | "feature"
                    | "expanded"
                    | "deferred"
                    | "class"
                    | "Void"
                    | "True"
                    | "Result"
                    | "Precursor"
                    | "False"
                    | "Current"
                    | "attached"
                    | "detachable"
                    | "as"
                    | "and"
                    | "implies"
                    | "not"
                    | "or"
            ) {
                Kind::Global
            } else if ch.is_ascii_uppercase()
                && word
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
            {
                Kind::Tag
            } else if ch.is_ascii_digit() && NUMBER.is_match(word) {
                Kind::Number
            } else {
                Kind::Word
            }
        }
        ch if operator(ch) => {
            c.take(operator);
            Kind::Operator
        }
        _ => return None,
    })
}

fn operator(ch: char) -> bool {
    "=+-/*^%<>~".contains(ch)
}

fn string(c: &mut Cursor<'_>, quote: &mut Option<char>, delimiter: char) -> Kind {
    let mut escaped = false;
    while let Some(ch) = c.next() {
        if ch == delimiter && !escaped {
            *quote = None;
            return Kind::String;
        }
        escaped = !escaped && ch == '%';
    }
    *quote = Some(delimiter);
    Kind::String
}
