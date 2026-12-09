//! Factor stream grammar, following the pinned CodeMirror legacy mode (MIT).

use super::{Cursor, Kind, js_space, line_end, whitespace};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Code,
    Vocabulary,
    String,
    MultilineString,
    TripleString,
    Stack,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct State {
    mode: Mode,
    fields: Vec<(usize, Option<Kind>)>,
}

impl State {
    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if c.pos == 0 {
            self.fields.clear();
        }
        if let Some((len, kind)) = self.fields.pop() {
            c.pos += len;
            return kind;
        }
        match self.mode {
            Mode::Code => self.code(c),
            Mode::String => Some(self.string(c, "\"")),
            Mode::TripleString => Some(self.string(c, "\"\"\"")),
            Mode::MultilineString => {
                if c.eat(";") {
                    self.mode = Mode::Code;
                    Some(Kind::Global)
                } else {
                    rest_of_text(c);
                    Some(Kind::String)
                }
            }
            Mode::Stack if c.eat(")") => {
                self.mode = Mode::Code;
                Some(Kind::Bracket)
            }
            Mode::Stack if c.eat("--") => Some(Kind::Bracket),
            Mode::Vocabulary if c.eat(";") => {
                self.mode = Mode::Code;
                Some(Kind::Global)
            }
            Mode::Stack | Mode::Vocabulary => {
                if whitespace(c) {
                    return None;
                }
                c.take(|ch| !js_space(ch));
                Some(if self.mode == Mode::Stack {
                    Kind::Directive
                } else {
                    Kind::Tag
                })
            }
        }
    }

    fn code(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if whitespace(c) {
            return None;
        }
        if c.rest().starts_with('!') || c.rest().starts_with("#!") {
            rest_of_text(c);
            return Some(Kind::Comment);
        }
        if c.eat("\"\"\"") {
            self.mode = Mode::TripleString;
            return Some(Kind::String);
        }
        if let Some(space) = c
            .rest()
            .strip_prefix("STRING:")
            .and_then(|after| after.chars().next())
            && js_space(space)
        {
            c.pos += "STRING:".len();
            self.fields.push((space.len_utf8(), None));
            self.mode = Mode::MultilineString;
            return Some(Kind::Global);
        }

        let rest = c.rest();
        let end = rest
            .find(|ch| ch == '"' || js_space(ch))
            .unwrap_or(rest.len());
        if rest.as_bytes().get(end) == Some(&b'"') {
            c.pos += end + 1;
            self.mode = Mode::String;
            return Some(Kind::String);
        }
        let word = &rest[..end];
        if number(c) {
            return Some(Kind::Number);
        }
        let after = &c.rest()[word.len()..];
        if let Some((space, name, suffix)) = field(after) {
            let tail = suffix.trim_start_matches(js_space);
            let between = suffix.len() - tail.len();
            if matches!(word, ":" | "::" | "GENERIC") && between != 0 && tail.starts_with('(') {
                self.fields.extend([
                    (1, Some(Kind::Bracket)),
                    (between, None),
                    (name.len(), Some(Kind::Definition)),
                    (space, None),
                ]);
                self.mode = Mode::Stack;
                c.pos += word.len();
                return Some(Kind::Global);
            }
            if word == "M:" && between != 0 && !tail.is_empty() {
                self.fields.extend([
                    (word_at(tail).len(), Some(Kind::Tag)),
                    (between, None),
                    (name.len(), Some(Kind::Definition)),
                    (space, None),
                ]);
                c.pos += word.len();
                return Some(Kind::Global);
            }
        }
        if c.eat("USING:") {
            self.mode = Mode::Vocabulary;
            return Some(Kind::Global);
        }
        if word.len() > 1
            && word.ends_with(':')
            && let Some((space, name, _)) = field(after)
        {
            let style = if matches!(word, "USE:" | "IN:") {
                Kind::Tag
            } else {
                Kind::Definition
            };
            self.fields
                .extend([(name.len(), Some(style)), (space, None)]);
            c.pos += word.len();
            return Some(Kind::Global);
        }
        c.pos += word.len();
        Some(
            if word.ends_with(['[', '{'])
                || matches!(
                    word,
                    ";" | "\\"
                        | "t"
                        | "f"
                        | "if"
                        | "loop"
                        | "while"
                        | "until"
                        | "do"
                        | "PRIVATE>"
                        | "<PRIVATE"
                        | "."
                        | "]"
                        | "}"
                        | "+"
                        | "-"
                        | "="
                        | "/"
                        | "*"
                        | "<"
                        | ">"
                )
            {
                Kind::Global
            } else if word.len() > 1
                && (word.ends_with([')', '>', '.', '*', '?']) || word.starts_with([')', '>', '<']))
            {
                Kind::Meta
            } else {
                Kind::Word
            },
        )
    }

    fn string(&mut self, c: &mut Cursor<'_>, close: &str) -> Kind {
        let start = c.pos;
        while c.peek().is_some() {
            if c.eat(close) {
                self.mode = Mode::Code;
                return Kind::String;
            }
            if c.next() == Some('\\') {
                if c.peek().is_none_or(line_end) {
                    break;
                }
                c.next();
            }
        }
        c.pos = start;
        rest_of_text(c);
        Kind::String
    }
}

fn word_at(input: &str) -> &str {
    &input[..input.find(js_space).unwrap_or(input.len())]
}

fn field(after: &str) -> Option<(usize, &str, &str)> {
    let text = after.trim_start_matches(js_space);
    let space = after.len() - text.len();
    let item = word_at(text);
    (space != 0 && !item.is_empty()).then(|| (space, item, &text[item.len()..]))
}

fn rest_of_text(c: &mut Cursor<'_>) {
    let start = c.pos;
    c.take(|ch| !line_end(ch));
    if c.pos == start {
        c.next();
    }
}

fn number(c: &mut Cursor<'_>) -> bool {
    let start = c.pos;
    for (prefix, digits) in [
        ("0x", "0123456789,abcdef"),
        ("0o", "01234567"),
        ("0b", "0,1"),
    ] {
        if c.eat(prefix) {
            let at = c.pos;
            c.take(|ch| digits.contains(ch));
            if c.pos != at {
                return true;
            }
            c.pos = start;
        }
    }
    c.eat("-");
    let digits = c.pos;
    c.take(|ch| ch.is_ascii_digit());
    if c.pos != digits {
        let stop = c.pos;
        if c.peek()
            .is_some_and(|ch| !line_end(ch) && ch.len_utf16() == 1)
        {
            c.next();
            c.take(|ch| ch.is_ascii_digit());
            if c.peek().is_some_and(js_space) {
                return true;
            }
            c.pos = stop;
        }
        if c.peek().is_some_and(js_space) {
            return true;
        }
    }
    c.pos = start;
    false
}
