//! LaTeX command arguments and math modes selected by CodeMirror (MIT).

use super::{Cursor, Kind, ascii_word, whitespace};
use regex::Regex;
use std::sync::LazyLock;

static NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:[0-9]+\.[0-9]*|\.[0-9]+|[0-9]+)").unwrap());

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Text,
    Arguments,
    Math(&'static str),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Command {
    #[default]
    General,
    Class,
    Module,
    Name,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Frame {
    command: Command,
    arg: u8,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct State {
    mode: Mode,
    commands: Vec<(usize, Frame)>,
    depth: usize,
}

impl State {
    pub(super) fn blank_line(&mut self) {
        self.mode = Mode::Text;
        self.commands.clear();
        self.depth = 0;
    }

    pub(super) fn checkpointable(&self) -> bool {
        self.commands.len() <= 64
    }

    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        match self.mode {
            Mode::Text => self.text(c),
            Mode::Math(end) => self.math(c, end),
            Mode::Arguments => {
                let ch = c.peek()?;
                if ch == '{' || ch == '[' {
                    if let Some((_, frame)) = self
                        .commands
                        .last_mut()
                        .filter(|(depth, _)| *depth == self.depth)
                    {
                        frame.arg = frame.arg.saturating_add(1);
                    }
                    c.next();
                    self.mode = Mode::Text;
                    return Some(Kind::Bracket);
                }
                if matches!(ch, ' ' | '\t' | '\r') {
                    c.next();
                    return None;
                }
                if self
                    .commands
                    .last()
                    .is_some_and(|(depth, _)| *depth == self.depth)
                {
                    self.commands.pop();
                }
                self.depth -= 1;
                self.mode = Mode::Text;
                self.text(c)
            }
        }
    }

    fn text(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if c.peek() == Some('\\') {
            let start = c.pos;
            c.next();
            if c.peek().is_some_and(command_char) {
                let from = c.pos;
                c.take(command_char);
                let command = match &c.line[from..c.pos] {
                    "documentclass" => Command::Class,
                    "importmodule" => Command::Module,
                    "usepackage" | "begin" | "end" | "label" | "ref" | "eqref" | "cite"
                    | "bibitem" | "Bibitem" | "RBibitem" => Command::Name,
                    _ => Command::General,
                };
                self.push(command);
                self.mode = Mode::Arguments;
                return Some(Kind::Tag);
            }
            if c.peek().is_some_and(|v| "$&%#{}_,;!/\\".contains(v)) {
                c.next();
                return Some(Kind::Tag);
            }
            c.pos = start;
        }
        for (open, close) in [("\\[", "\\]"), ("\\(", "\\)"), ("$$", "$$"), ("$", "$")] {
            if c.eat(open) {
                self.mode = Mode::Math(close);
                return Some(Kind::Global);
            }
        }
        Some(match c.next()? {
            '%' => {
                c.end();
                Kind::Comment
            }
            ']' | '}' if self.depth > 0 => {
                self.mode = Mode::Arguments;
                Kind::Bracket
            }
            ']' | '}' => Kind::Error,
            '[' | '{' => {
                self.push(Command::General);
                Kind::Bracket
            }
            '0'..='9' => {
                c.take(|v| ascii_word(v) || v == '.' || v == '%');
                Kind::Atom
            }
            _ => {
                c.take(|v| ascii_word(v) || v == '-');
                return self.commands.last().and_then(|(_, frame)| {
                    match (frame.command, frame.arg) {
                        (Command::Class, 2) | (Command::Name, 1) => Some(Kind::Atom),
                        (Command::Module, 1) => Some(Kind::String),
                        (Command::Module, 2) => Some(Kind::Meta),
                        _ => None,
                    }
                });
            }
        })
    }

    fn push(&mut self, command: Command) {
        self.depth += 1;
        if command != Command::General {
            self.commands.push((self.depth, Frame { command, arg: 0 }));
        }
    }

    fn math(&mut self, c: &mut Cursor<'_>, end: &str) -> Option<Kind> {
        if whitespace(c) {
            return None;
        }
        if c.eat(end) {
            self.mode = Mode::Text;
            return Some(Kind::Global);
        }
        if c.peek().is_some_and(|ch| ch == '.' || ch.is_ascii_digit()) && c.regex(&NUMBER) {
            return Some(Kind::Number);
        }
        Some(match c.next()? {
            '\\' if c
                .peek()
                .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '@') =>
            {
                c.take(|ch| ch.is_ascii_alphabetic() || ch == '@');
                Kind::Tag
            }
            '\\' if c.peek().is_some_and(|ch| "$&%#{}_,;!/".contains(ch)) => {
                c.next();
                Kind::Tag
            }
            'a'..='z' | 'A'..='Z' => {
                c.take(|ch| ch.is_ascii_alphabetic());
                Kind::Property
            }
            '^' | '_' | '&' => Kind::Tag,
            '[' | ']' | '(' | ')' | '{' | '}' => Kind::Bracket,
            '%' => {
                c.end();
                Kind::Comment
            }
            ch if "+-<>|=,/@!*:;'\"\u{60}~#?".contains(ch) => return None,
            _ => Kind::Error,
        })
    }
}

fn command_char(ch: char) -> bool {
    ch.is_ascii_alphabetic() || matches!(ch, '@' | '\u{c0}'..='\u{1fff}' | '\u{2060}'..)
}
