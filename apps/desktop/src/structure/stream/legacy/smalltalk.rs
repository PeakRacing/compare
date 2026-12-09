//! Smalltalk stream grammar (CodeMirror legacy mode, MIT).

use super::{Cursor, Kind, ascii_word, js_space, whitespace};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Code,
    Comment,
    String,
    Symbol,
    Temporaries,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct State {
    mode: Mode,
    expect_variable: bool,
    blocks: i32,
    indent_reference: Option<(i32, i32)>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            mode: Mode::Code,
            expect_variable: true,
            blocks: 0,
            indent_reference: None,
        }
    }
}

impl State {
    pub(super) fn blank_line(&mut self) {
        self.indent_reference = None;
    }

    pub(super) fn token(&mut self, c: &mut Cursor<'_>, indent: Option<usize>) -> Option<Kind> {
        if let Some(indent) = indent {
            self.indent_reference = (indent > 0).then_some((self.blocks, indent as i32));
        }
        if whitespace(c) {
            return None;
        }
        let (style, variable) = match self.mode {
            Mode::Code => self.code(c),
            Mode::Comment => (Some(self.quoted(c, Mode::Comment)), true),
            Mode::String => (Some(self.quoted(c, Mode::String)), false),
            Mode::Symbol => (Some(self.quoted(c, Mode::Symbol)), false),
            Mode::Temporaries if c.eat("|") => {
                self.mode = Mode::Code;
                (None, true)
            }
            Mode::Temporaries => {
                c.take(|ch| ch != '|');
                (Some(Kind::Word), false)
            }
        };
        self.expect_variable = variable;
        style
    }

    fn code(&mut self, c: &mut Cursor<'_>) -> (Option<Kind>, bool) {
        let start = c.pos;
        let Some(ch) = c.next() else {
            return (None, false);
        };
        match ch {
            '"' => (Some(self.quoted(c, Mode::Comment)), true),
            '\'' => (Some(self.quoted(c, Mode::String)), false),
            '#' if c.eat("'") => (Some(self.quoted(c, Mode::Symbol)), false),
            '#' => {
                let start = c.pos;
                c.take(|ch| !js_space(ch) && !".{}[]()".contains(ch));
                let style = if c.pos > start {
                    Kind::Value
                } else {
                    Kind::Directive
                };
                (Some(style), false)
            }
            '$' => {
                if c.eat("<") {
                    c.take(|ch| !js_space(ch) && ch != '>');
                    c.next();
                } else if c.peek().is_some_and(|ch| ch.len_utf16() == 1) {
                    c.next();
                }
                (Some(Kind::Value), false)
            }
            '|' if self.expect_variable => {
                self.mode = Mode::Temporaries;
                (None, false)
            }
            '[' | ']' | '{' | '}' | '(' | ')' => {
                if ch == '[' {
                    self.blocks += 1;
                } else if ch == ']' {
                    self.blocks = (self.blocks - 1).max(0);
                }
                (Some(Kind::Bracket), matches!(ch, '[' | '{' | '('))
            }
            ch if special(ch) => {
                c.take(special);
                (Some(Kind::Operator), ch != ';')
            }
            ch if ch.is_ascii_digit() => {
                c.take(ascii_word);
                (Some(Kind::Number), false)
            }
            ch if ascii_word(ch) => {
                c.take(ascii_word);
                let value = &c.line[start..c.pos];
                let style = self.expect_variable.then(|| {
                    if ["true", "false", "nil", "self", "super", "thisContext"]
                        .into_iter()
                        .any(|word| value.contains(word))
                    {
                        Kind::Global
                    } else {
                        Kind::Word
                    }
                });
                (style, false)
            }
            _ => (None, self.expect_variable),
        }
    }

    fn quoted(&mut self, c: &mut Cursor<'_>, mode: Mode) -> Kind {
        let delimiter = if mode == Mode::Comment { '"' } else { '\'' };
        if let Some(end) = c.rest().find(delimiter) {
            c.pos += end + 1;
            self.mode = Mode::Code;
        } else {
            c.end();
            self.mode = mode;
        }
        match mode {
            Mode::Comment => Kind::Comment,
            Mode::Symbol => Kind::Value,
            _ => Kind::String,
        }
    }

    pub(super) fn indent(&self, after: &str, unit: i32) -> i32 {
        if self.mode == Mode::Code && after.starts_with(']') {
            return (self.blocks - 1) * unit;
        }
        self.indent_reference
            .map_or(self.blocks * unit, |(depth, indent)| {
                (self.blocks - depth) * unit + indent
            })
    }
}

fn special(ch: char) -> bool {
    "+-/\\*~<>=@%|&?!.,:;^".contains(ch)
}
