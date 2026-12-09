//! DTD declarations, quoted values and indentation in the desktop mode.

use super::{Cursor, Kind, ascii_word, quoted, whitespace};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Text,
    Declaration,
    Comment,
    Quoted(char),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Form {
    #[default]
    Text,
    Rule,
    Tag,
    Comment,
    Other,
    Punctuation(char),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct State {
    mode: Mode,
    previous: Form,
}

impl State {
    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        self.read(c).0
    }

    fn read(&mut self, c: &mut Cursor<'_>) -> (Option<Kind>, Option<Form>) {
        if whitespace(c) {
            return (None, None);
        }
        let result = match self.mode {
            Mode::Text => self.text(c),
            Mode::Declaration => {
                self.until(c, "?>");
                (Some(Kind::Directive), self.previous)
            }
            Mode::Comment => {
                self.until(c, "-->");
                (Some(Kind::Comment), Form::Comment)
            }
            Mode::Quoted(q) => (Some(self.string(c, q)), Form::Tag),
        };
        self.previous = result.1;
        (result.0, Some(result.1))
    }

    fn text(&mut self, c: &mut Cursor<'_>) -> (Option<Kind>, Form) {
        let ch = c.next().expect("nonempty token");
        match ch {
            '<' if c.eat("!") => {
                if c.eat("-") {
                    c.take(|ch| ch == '-');
                    self.mode = Mode::Comment;
                    self.until(c, "-->");
                    return (Some(Kind::Comment), Form::Comment);
                }
                let from = c.pos;
                c.take(ascii_word);
                if c.pos != from {
                    return (Some(Kind::Global), Form::Rule);
                }
            }
            '<' if c.eat("?") => {
                self.mode = Mode::Declaration;
                return (Some(Kind::Directive), Form::Punctuation('<'));
            }
            '#' => {
                let from = c.pos;
                c.take(ascii_word);
                if c.pos != from {
                    return (Some(Kind::Atom), Form::Tag);
                }
            }
            '|' => return (Some(Kind::Global), Form::Other),
            '(' | ')' | '[' | ']' | '-' | '.' | ',' | '+' | '?' | '>' => {
                return (None, Form::Punctuation(ch));
            }
            '"' | '\'' => return (Some(self.string(c, ch)), Form::Tag),
            _ => {}
        }
        let from = c.pos;
        c.take(|ch| ch.is_ascii_alphanumeric() || ch == '?' || ch == '+');
        if c.pos != from {
            if matches!(c.line.as_bytes()[c.pos - 1], b'?' | b'+') {
                c.pos -= 1;
            }
            return (Some(Kind::Tag), Form::Tag);
        }
        if ch == '%' || ch == '*' {
            return (Some(Kind::Number), Form::Other);
        }
        c.take(|ch| ascii_word(ch) || "\\-%.{,".contains(ch));
        (None, Form::Text)
    }

    fn string(&mut self, c: &mut Cursor<'_>, quote: char) -> Kind {
        self.mode = if quoted(c, quote) {
            Mode::Text
        } else {
            Mode::Quoted(quote)
        };
        Kind::String
    }

    fn until(&mut self, c: &mut Cursor<'_>, end: &str) {
        if let Some(at) = c.rest().find(end) {
            c.pos += at + end.len();
            self.mode = Mode::Text;
        } else {
            c.end();
        }
    }
}

#[derive(Clone, Default)]
pub(in super::super) struct Indentation {
    lexer: State,
    depth: usize,
}

impl Indentation {
    pub(in super::super) fn token(&mut self, c: &mut Cursor<'_>) {
        let from = c.pos;
        let (_, Some(form)) = self.lexer.read(c) else {
            return;
        };
        let text = &c.line[from..c.pos];
        if text == "[" || matches!(form, Form::Rule | Form::Punctuation('[')) {
            self.depth += 1;
        } else if text == "]" || matches!(form, Form::Punctuation(']' | '>')) {
            self.depth = self.depth.saturating_sub(1);
        }
    }

    pub(in super::super) fn column(&self, after: &str, unit: i32) -> i32 {
        let after = after.split(super::line_end).next().unwrap_or("");
        let mut level = self.depth as i32;
        if after.starts_with(']') {
            level -= 1;
        } else if after.ends_with('>') {
            let previous = self.lexer.previous;
            let closing_tag = after == ">";
            if !after.starts_with('<') {
                level += match (previous, closing_tag, self.depth) {
                    (Form::Tag, true, 0) => 1,
                    (Form::Tag | Form::Rule | Form::Punctuation('>'), false, _) => 0,
                    (Form::Rule | Form::Tag, true, _) | (Form::Punctuation('>'), true, 1..) => -1,
                    (_, true, _) => 0,
                    _ => -1,
                };
            }
            if matches!(previous, Form::Text | Form::Punctuation(']')) {
                level -= 1;
            }
        }
        level * unit
    }
}
