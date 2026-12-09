//! Shared lexical rules for GSS and Stylus.

use super::{Cursor, js_space};

pub(super) mod words;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Code,
    Comment,
    Literal(char),
    Url,
}

impl Mode {
    pub(super) fn comment(&mut self, c: &mut Cursor<'_>) {
        if let Some(end) = c.rest().find("*/") {
            c.pos += end + 2;
            *self = Self::Code;
        } else {
            c.end();
            *self = Self::Comment;
        }
    }

    pub(super) fn literal(&mut self, c: &mut Cursor<'_>, quote: char) {
        let mut escaped = false;
        *self = Self::Literal(quote);
        while let Some(ch) = c.peek() {
            if ch == quote && !escaped {
                if quote != ')' {
                    c.next();
                }
                *self = Self::Code;
                break;
            }
            c.next();
            escaped = !escaped && ch == '\\';
        }
        if !escaped && quote != ')' {
            *self = Self::Code;
        }
    }

    pub(super) fn url(&mut self, c: &mut Cursor<'_>) {
        c.next();
        *self = if c
            .rest()
            .trim_start_matches(js_space)
            .starts_with(['"', '\'', ')'])
        {
            Self::Code
        } else {
            Self::Literal(')')
        };
    }
}
