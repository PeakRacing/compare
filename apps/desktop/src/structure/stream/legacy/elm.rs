//! Elm stream grammar (CodeMirror legacy mode, MIT).

use super::{Cursor, Kind, ascii_word};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum State {
    #[default]
    Code,
    Comment(usize),
    TripleString,
    Shader,
}

impl State {
    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        let from = c.pos;
        let style = match *self {
            Self::Code => self.code(c),
            Self::Comment(depth) => Some(self.comment(c, depth)),
            Self::TripleString => Some(self.until(c, "\"\"\"")),
            Self::Shader => Some(self.until(c, "|]")),
        };
        if matches!(
            &c.line[from..c.pos],
            "case"
                | "of"
                | "as"
                | "if"
                | "then"
                | "else"
                | "let"
                | "in"
                | "type"
                | "alias"
                | "module"
                | "where"
                | "import"
                | "exposing"
                | "port"
        ) {
            Some(Kind::Global)
        } else {
            style
        }
    }

    fn code(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        let from = c.pos;
        c.take(|ch| matches!(ch, ' ' | '\u{b}' | '\u{c}'));
        if c.pos > from {
            return None;
        }
        Some(match c.next()? {
            '{' if c.eat("-") => self.comment(c, 1),
            '[' if c.eat("glsl|") => {
                *self = Self::Shader;
                self.until(c, "|]")
            }
            '(' | ')' | ',' | '[' | ']' | '{' | '}' => Kind::Meta,
            '\'' => quoted_on_line(c, "\\'", '\''),
            '"' if c.eat("\"\"") => {
                *self = Self::TripleString;
                self.until(c, "\"\"\"")
            }
            '"' if c.eat("\"") => Kind::String,
            '"' => quoted_on_line(c, "\\\"", '"'),
            'A'..='Z' => {
                c.take(ascii_word);
                Kind::Type
            }
            'a'..='z' => {
                c.take(ascii_word);
                if from == 0 {
                    Kind::Definition
                } else {
                    Kind::Word
                }
            }
            '0' if c.eat("x") || c.eat("X") => {
                c.take(|ch| ch.is_ascii_hexdigit());
                Kind::Number
            }
            ch if ch.is_ascii_digit() => {
                if ch != '0' {
                    c.take(|ch| ch.is_ascii_digit());
                }
                if c.eat(".") {
                    c.take(|ch| ch.is_ascii_digit());
                }
                if c.eat("e") || c.eat("E") {
                    let _ = c.eat("-") || c.eat("+");
                    c.take(|ch| ch.is_ascii_digit());
                }
                Kind::Number
            }
            '-' if c.eat("-") => {
                c.end();
                Kind::Comment
            }
            ch if symbol(ch) => {
                c.take(symbol);
                Kind::Global
            }
            '_' => Kind::Global,
            _ => Kind::Error,
        })
    }

    fn comment(&mut self, c: &mut Cursor<'_>, mut depth: usize) -> Kind {
        while !c.rest().is_empty() {
            if c.eat("{-") {
                depth += 1;
            } else if c.eat("-}") {
                depth -= 1;
                if depth == 0 {
                    *self = Self::Code;
                    return Kind::Comment;
                }
            } else {
                c.next();
            }
        }
        *self = Self::Comment(depth);
        Kind::Comment
    }

    fn until(&mut self, c: &mut Cursor<'_>, delimiter: &str) -> Kind {
        if let Some(end) = c.rest().find(delimiter) {
            c.pos += end + delimiter.len();
            *self = Self::Code;
        } else {
            c.end();
        }
        Kind::String
    }
}

fn quoted_on_line(c: &mut Cursor<'_>, escape: &str, delimiter: char) -> Kind {
    // In this mode an escaped delimiter is skipped even when an earlier
    // unescaped one precedes it on the same line.
    if let Some(last_escape) = c.rest().rfind(escape) {
        c.pos += last_escape + escape.len();
    }
    if let Some(end) = c.rest().find(delimiter) {
        c.pos += end + 1;
        Kind::String
    } else {
        c.end();
        Kind::Error
    }
}

fn symbol(ch: char) -> bool {
    "-&*+.\\/<>=?^|:".contains(ch)
}
