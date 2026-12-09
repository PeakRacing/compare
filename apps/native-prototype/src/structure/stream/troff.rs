//! Troff requests and escapes recognized by the CodeMirror stream mode (MIT).
use super::{Cursor, Kind, js_space};

pub(super) fn token(c: &mut Cursor<'_>) -> Option<Kind> {
    let start = c.pos;
    let ch = c.next()?;
    let name = |ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-');
    if js_space(ch) {
        c.take(js_space);
        return None;
    }
    if ch == '\\' {
        if ["fB", "fR", "fI", "u", "d", "%", "&"]
            .iter()
            .any(|s| c.eat(s))
        {
            return Some(Kind::String);
        }
        if c.eat("m[") {
            // skipTo leaves the cursor alone if the closing bracket is absent.
            if let Some(end) = c.rest().find(']') {
                c.pos += end + 1;
            } else if c.peek().is_some_and(|ch| ch.len_utf16() == 1) {
                // The reference advances one UTF-16 unit. A caret between
                // surrogate halves projects to the start of the UTF-8 scalar.
                c.next();
            }
        } else if c.eat("s+") || c.eat("s-") {
            c.take(|ch| ch.is_ascii_digit() || ch == '-');
        } else if c.eat("(") || c.eat("*(") {
            c.take(name);
        }
        return Some(Kind::String);
    }
    if start == 0 && matches!(ch, '.' | '\'') && c.eat("\\") && c.eat("\"") {
        c.end();
        return Some(Kind::Comment);
    }
    if start == 0 && ch == '.' {
        if ["B ", "I ", "R "].iter().any(|s| c.eat(s)) {
            return Some(Kind::Property);
        }
        if ["TH ", "SH ", "SS ", "HP "].iter().any(|s| c.eat(s)) {
            c.end();
            return Some(Kind::Value);
        }
        // A failed second letter still consumes the first in the stream.
        for matches in [char::is_ascii_uppercase, char::is_ascii_lowercase] {
            if c.peek().as_ref().is_some_and(matches) {
                c.next();
                if c.peek().as_ref().is_some_and(matches) {
                    c.next();
                    return Some(Kind::Property);
                }
            }
        }
    }
    c.take(name);
    None
}
