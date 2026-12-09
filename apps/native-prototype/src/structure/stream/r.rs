use super::{Cursor, Kind, js_space};
use regex::Regex;
use std::sync::LazyLock;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Lexer {
    quote: Option<char>,
    pub(super) split_escape: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Delimiter {
    Block,
    Close(char),
}

#[derive(Clone, Copy)]
pub(super) enum Action {
    None,
    Block,
    Punctuation(char),
}

impl Lexer {
    fn escape(c: &mut Cursor<'_>) {
        let Some(ch) = c.next() else { return };
        if matches!(ch, 'u' | 'U')
            && c.eat("{")
            && let Some(end) = c.rest().find('}')
        {
            c.pos += end + 1;
            return;
        }
        let digits = match ch {
            'x' => 2,
            'u' => 4,
            'U' => 8,
            '0'..='7' => {
                c.pos += c
                    .rest()
                    .bytes()
                    .take(2)
                    .take_while(|d| matches!(d, b'0'..=b'7'))
                    .count();
                return;
            }
            _ => return,
        };
        if c.rest()
            .as_bytes()
            .get(..digits)
            .is_some_and(|s| s.iter().all(u8::is_ascii_hexdigit))
        {
            c.pos += digits;
        }
    }

    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> (Option<Kind>, Action) {
        let start = c.pos;
        self.split_escape = false;
        let ch = c.next().unwrap();
        let mut action = Action::None;
        let kind = if js_space(ch) {
            c.take(js_space);
            None
        } else if let Some(quote) = self.quote {
            if ch == '\\' {
                // The reference consumes one UTF-16 code unit after a slash.
                // Place the boundary before an astral scalar in the UTF-8 rope.
                self.split_escape = c.peek().is_some_and(|s| s.len_utf16() == 2);
                if !self.split_escape {
                    Self::escape(c);
                }
                Some(Kind::Value)
            } else {
                if ch == quote {
                    self.quote = None;
                } else {
                    c.take(|s| s != quote && s != '\\');
                    if c.peek() == Some(quote) {
                        c.next();
                        self.quote = None;
                    }
                }
                Some(Kind::String)
            }
        } else if ch == '#' {
            c.end();
            Some(Kind::Comment)
        } else if ch == '0' && c.eat("x") {
            c.take(|s| s.is_ascii_hexdigit());
            Some(Kind::Number)
        } else if ch == '.' && c.peek().is_some_and(|s| s.is_ascii_digit()) {
            static NUMBER: LazyLock<Regex> =
                LazyLock::new(|| Regex::new(r"^[0-9]+(?:e[+-]?[0-9]+)?").unwrap());
            c.regex(&NUMBER);
            Some(Kind::Number)
        } else if ch.is_ascii_digit() {
            static NUMBER: LazyLock<Regex> =
                LazyLock::new(|| Regex::new(r"^[0-9]*(?:\.[0-9]+)?(?:e[+-][0-9]+)?L?").unwrap());
            c.regex(&NUMBER);
            Some(Kind::Number)
        } else if matches!(ch, '\'' | '"') {
            self.quote = Some(ch);
            Some(Kind::String)
        } else if ch == '`' {
            if let Some(end) = c.rest().find('`').filter(|n| *n != 0) {
                c.pos += end + 1;
            }
            Some(Kind::Value)
        } else if ch == '.' || ch.is_ascii_alphabetic() {
            if ch == '.' {
                let mut tail = c.rest().chars();
                if let (Some(first), Some(second)) = (tail.next(), tail.next())
                    && first.len_utf16() == 1
                    && !matches!(first, '\r' | '\n' | '\u{2028}' | '\u{2029}')
                    && (second == '.' || second.is_ascii_digit())
                {
                    c.pos += first.len_utf8() + 1;
                    if second.is_ascii_digit() {
                        c.take(|s| s.is_ascii_digit());
                    }
                    return (Some(Kind::Global), action);
                }
            }
            c.take(|s| s.is_ascii_alphanumeric() || matches!(s, '_' | '.'));
            match &c.line[start..c.pos] {
                "NULL" | "NA" | "Inf" | "NaN" | "NA_integer_" | "NA_real_" | "NA_complex_"
                | "NA_character_" | "TRUE" | "FALSE" => Some(Kind::Atom),
                "list" | "quote" | "bquote" | "eval" | "return" | "call" | "parse" | "deparse" => {
                    Some(Kind::Property)
                }
                "if" | "else" | "repeat" | "while" | "function" | "for" => {
                    let followed_by_if = c
                        .rest()
                        .trim_start_matches(js_space)
                        .strip_prefix("if")
                        .is_some_and(|tail| tail.is_empty() || tail.starts_with(js_space));
                    if !followed_by_if {
                        action = Action::Block;
                    }
                    Some(Kind::Global)
                }
                "next" | "break" | "in" => Some(Kind::Global),
                _ => Some(Kind::Word),
            }
        } else if ch == '%' {
            if let Some(end) = c.rest().find('%') {
                c.pos += end + 1;
            }
            Some(Kind::Regex)
        } else if "+-*/^<>=!&|~$:".contains(ch) {
            // Assignment, member access and other adjacent operators all merge
            // into one operator node in the stream syntax tree.
            c.take(|s| "+-*/^<>=!&|~$:".contains(s));
            Some(Kind::Operator)
        } else {
            if "()[]{};".contains(ch) {
                action = Action::Punctuation(ch);
            }
            (ch == ';').then_some(Kind::Meta)
        };
        (kind, action)
    }
}

#[derive(Clone)]
struct Frame {
    until: Delimiter,
    indent: usize,
    column: usize,
    aligned: Option<bool>,
    braceless: bool,
}

#[derive(Clone, Default)]
pub(super) struct Indentation {
    lexer: Lexer,
    frames: Vec<Frame>,
    line_indent: usize,
}

impl Indentation {
    pub(super) fn checkpointable(&self) -> bool {
        self.frames.len() <= 64
    }

    pub(super) fn token(&mut self, c: &mut Cursor<'_>, column: usize, indent: usize) {
        if c.pos == 0 {
            if let Some(frame) = self.frames.last_mut() {
                frame.aligned.get_or_insert(false);
                if frame.braceless {
                    self.frames.pop();
                }
            }
            self.line_indent = indent;
        }
        let space = c.peek().is_some_and(js_space);
        let (kind, action) = self.lexer.token(c);
        if space {
            return;
        }
        if let Some(frame) = self.frames.last_mut() {
            if kind != Some(Kind::Comment) {
                frame.aligned.get_or_insert(true);
            }
            if matches!(action, Action::Punctuation(';' | '{' | '}'))
                && frame.until == Delimiter::Block
            {
                self.line_indent = self.frames.pop().unwrap().indent;
            }
        }
        let opener = match action {
            Action::Block => Some(Delimiter::Block),
            Action::Punctuation('(') => Some(Delimiter::Close(')')),
            Action::Punctuation('[') => Some(Delimiter::Close(']')),
            Action::Punctuation('{') => Some(Delimiter::Close('}')),
            _ => None,
        };
        if let Some(until) = opener {
            self.frames.push(Frame {
                until,
                indent: self.line_indent,
                column,
                aligned: None,
                braceless: false,
            });
        } else if let Some(frame) = self.frames.last_mut() {
            if matches!(action, Action::Punctuation(c) if frame.until == Delimiter::Close(c)) {
                self.line_indent = self.frames.pop().unwrap().indent;
            } else if frame.until == Delimiter::Block && kind != Some(Kind::Comment) {
                frame.braceless = true;
            }
        }
    }

    pub(super) fn column(&self, first: Option<char>, unit: usize) -> usize {
        if self.lexer.quote.is_some() {
            return 0;
        }
        let mut frames = self.frames.iter().rev();
        let Some(mut frame) = frames.next() else {
            return 0;
        };
        let closing = matches!(frame.until, Delimiter::Close(c) if first == Some(c));
        if frame.braceless {
            let Some(parent) = frames.next() else {
                return 0;
            };
            frame = parent;
        }
        if frame.until == Delimiter::Block {
            frame.indent + if first == Some('{') { 0 } else { unit }
        } else if frame.aligned == Some(true) {
            frame.column + usize::from(!closing)
        } else {
            frame.indent + if closing { 0 } else { unit }
        }
    }
}
