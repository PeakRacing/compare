//! Velocity Template Language (CodeMirror legacy mode, MIT).

use super::{Cursor, Kind, ascii_word};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Code,
    String(char),
    Comment,
    Unparsed,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct State {
    mode: Mode,
    before_params: bool,
    in_params: bool,
    in_string: bool,
    was_builtin: bool,
}

impl State {
    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if super::whitespace(c) {
            return None;
        }
        match self.mode {
            Mode::Code => self.code(c),
            Mode::String(quote) => Some(self.string(c, quote)),
            Mode::Comment => Some(self.comment(c)),
            Mode::Unparsed => Some(self.unparsed(c)),
        }
    }

    fn code(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        let before_params = std::mem::take(&mut self.before_params);
        let start = c.pos;
        let ch = c.next()?;
        Some(match ch {
            '\'' if !self.in_string && self.in_params => {
                self.was_builtin = false;
                self.string(c, ch)
            }
            '"' => {
                self.was_builtin = false;
                if self.in_string {
                    self.in_string = false;
                    Kind::String
                } else if self.in_params {
                    self.string(c, ch)
                } else {
                    return None;
                }
            }
            '(' if before_params => {
                self.in_params = true;
                return None;
            }
            ')' => {
                self.in_params = false;
                self.was_builtin = true;
                return None;
            }
            '[' | ']' | '{' | '}' | '(' | ',' | ';' | '.' => return None,
            '0'..='9' => {
                self.was_builtin = false;
                c.take(|ch| ascii_word(ch) || ch == '.');
                Kind::Number
            }
            '#' if c.eat("*") => {
                self.was_builtin = false;
                self.comment(c)
            }
            '#' if raw_start(c) => {
                self.was_builtin = false;
                self.unparsed(c)
            }
            '#' if c.eat("#") => {
                self.was_builtin = false;
                c.end();
                Kind::Comment
            }
            '$' => {
                c.eat("!");
                c.take(|ch| ascii_word(ch) || "$_.{}-".contains(ch));
                if specials(&c.line[start..c.pos]) {
                    Kind::Global
                } else {
                    self.was_builtin = true;
                    self.before_params = true;
                    Kind::Meta
                }
            }
            ch if operator(ch) => {
                self.was_builtin = false;
                c.take(operator);
                Kind::Operator
            }
            _ => {
                c.take(|ch| ascii_word(ch) || "$_{}@".contains(ch));
                let word = &c.line[start..c.pos];
                if matches!(
                    word,
                    "#end"
                        | "#else"
                        | "#break"
                        | "#stop"
                        | "#[["
                        | "#]]"
                        | "#{end}"
                        | "#{else}"
                        | "#{break}"
                        | "#{stop}"
                ) {
                    Kind::Global
                } else if function(word) || custom_macro(word, c.peek()) {
                    self.before_params = true;
                    self.was_builtin = false;
                    Kind::Global
                } else if self.in_string {
                    self.was_builtin = false;
                    Kind::String
                } else if start > 0 && c.line.as_bytes()[start - 1] == b'.' && self.was_builtin {
                    Kind::Meta
                } else {
                    self.was_builtin = false;
                    return None;
                }
            }
        })
    }

    fn string(&mut self, c: &mut Cursor<'_>, quote: char) -> Kind {
        let mut escaped = false;
        while let Some(ch) = c.next() {
            if escaped {
                escaped = false;
                continue;
            }
            if ch == quote {
                self.mode = Mode::Code;
                return Kind::String;
            }
            if quote == '"' && c.peek() == Some('$') {
                self.in_string = true;
                self.mode = Mode::Code;
                return Kind::String;
            }
            escaped = ch == '\\';
        }
        self.mode = Mode::String(quote);
        Kind::String
    }

    fn comment(&mut self, c: &mut Cursor<'_>) -> Kind {
        if let Some(end) = c.rest().find("*#") {
            c.pos += end + 2;
            self.mode = Mode::Code;
        } else {
            c.end();
            self.mode = Mode::Comment;
        }
        Kind::Comment
    }

    fn unparsed(&mut self, c: &mut Cursor<'_>) -> Kind {
        let mut closed_brackets = 0;
        while let Some(ch) = c.next() {
            match ch {
                '#' if closed_brackets == 2 => {
                    self.mode = Mode::Code;
                    return Kind::Directive;
                }
                ']' => closed_brackets = (closed_brackets + 1).min(3),
                ' ' => {}
                _ => closed_brackets = 0,
            }
        }
        self.mode = Mode::Unparsed;
        Kind::Directive
    }
}

fn raw_start(c: &mut Cursor<'_>) -> bool {
    let after = c.rest().trim_start_matches(' ');
    if let Some(tail) = after
        .strip_prefix('[')
        .map(|tail| tail.trim_start_matches(' '))
        && let Some(rest) = tail.strip_prefix('[')
    {
        c.pos = c.line.len() - rest.len();
        true
    } else {
        false
    }
}

fn function(word: &str) -> bool {
    let Some(name) = word.strip_prefix('#') else {
        return false;
    };
    let name = name
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .unwrap_or(name);
    matches!(
        name,
        "if" | "elseif" | "foreach" | "set" | "include" | "parse" | "macro" | "define" | "evaluate"
    )
}

fn custom_macro(word: &str, next: Option<char>) -> bool {
    if next != Some('(') || !word.starts_with('#') {
        return false;
    }
    let name = word[1..].strip_prefix('@').unwrap_or(&word[1..]);
    !name.is_empty() && name.chars().all(ascii_word) && !function(super::ascii_lower(word).as_ref())
}

fn specials(word: &str) -> bool {
    if let Some(name) = word.strip_prefix("$foreach.") {
        return matches!(
            name,
            "count"
                | "hasNext"
                | "first"
                | "last"
                | "topmost"
                | "parent"
                | "parent.count"
                | "parent.hasNext"
                | "parent.first"
                | "parent.last"
        );
    }
    matches!(word, "$velocityCount" | "$!bodyContent" | "$bodyContent")
}

fn operator(ch: char) -> bool {
    "+-*&%=<>!?:/|".contains(ch)
}
