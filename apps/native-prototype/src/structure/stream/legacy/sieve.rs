//! Sieve stream grammar, following the pinned CodeMirror legacy mode (MIT).

use super::{Cursor, Kind, ascii_word, whitespace};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Code,
    BlockComment,
    String,
    Text,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(in super::super) struct State {
    mode: Mode,
    depth: usize,
}

impl State {
    pub(in super::super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if whitespace(c) {
            return None;
        }
        match self.mode {
            Mode::Code => self.code(c),
            Mode::BlockComment => Some(self.comment(c)),
            Mode::String => Some(self.string(c)),
            Mode::Text if c.pos == 0 => {
                if c.next() == Some('.') && c.rest().is_empty() {
                    self.mode = Mode::Code;
                }
                Some(Kind::String)
            }
            Mode::Text => {
                let comment = c.peek() == Some('#');
                c.end();
                Some(if comment { Kind::Comment } else { Kind::String })
            }
        }
    }

    fn code(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        let start = c.pos;
        match c.next()? {
            '/' if c.eat("*") => Some(self.comment(c)),
            '#' => {
                c.end();
                Some(Kind::Comment)
            }
            '"' => Some(self.string(c)),
            '(' => {
                self.depth += 2;
                None
            }
            '{' => {
                self.depth += 1;
                None
            }
            ')' => {
                self.depth = self.depth.saturating_sub(2);
                None
            }
            '}' => {
                self.depth = self.depth.saturating_sub(1);
                None
            }
            ',' | ';' => None,
            '0'..='9' => {
                c.take(|ch| ch.is_ascii_digit());
                if c.peek().is_some_and(|ch| "KkMmGg".contains(ch)) {
                    c.next();
                }
                Some(Kind::Number)
            }
            ':' => {
                c.take(ascii_word);
                Some(Kind::Operator)
            }
            _ => {
                c.take(ascii_word);
                match &c.line[start..c.pos] {
                    "if" | "elsif" | "else" | "stop" | "require" => Some(Kind::Global),
                    "true" | "false" | "not" => Some(Kind::Atom),
                    "text" if c.eat(":") => {
                        self.mode = Mode::Text;
                        Some(Kind::String)
                    }
                    _ => None,
                }
            }
        }
    }

    fn comment(&mut self, c: &mut Cursor<'_>) -> Kind {
        if let Some(end) = c.rest().find("*/") {
            c.pos += end + 2;
            self.mode = Mode::Code;
        } else {
            c.end();
            self.mode = Mode::BlockComment;
        }
        Kind::Comment
    }

    fn string(&mut self, c: &mut Cursor<'_>) -> Kind {
        let mut escaped = false;
        while let Some(ch) = c.next() {
            if ch == '"' && !escaped {
                break;
            }
            escaped = !escaped && ch == '\\';
        }
        self.mode = if escaped { Mode::String } else { Mode::Code };
        Kind::String
    }

    pub(in super::super) fn column(&self, first: Option<char>, unit: usize) -> usize {
        self.depth.saturating_sub(usize::from(first == Some('}'))) * unit
    }
}
