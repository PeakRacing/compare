use super::{Cursor, Kind, js_space, quoted, whitespace};
use regex::Regex;
use std::sync::LazyLock;

static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^(?:[+-]?(?:[0-9]+|[0-9]*\.[0-9]+)(?:[efd][+-]?[0-9]+)?|",
        r"[+-]?[0-9]+(?:/[+-]?[0-9]+)?|#b[+-]?[01]+|#o[+-]?[0-7]+|#x[+-]?[0-9a-f]+)"
    ))
    .unwrap()
});

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Base,
    String,
    Comment,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Role {
    Space,
    Open,
    Close,
    Symbol,
    Other,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct State {
    mode: Mode,
    after_open: bool,
}

impl State {
    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> (Option<Kind>, Role) {
        let (kind, role) = self.read(c);
        if role != Role::Space {
            self.after_open = role == Role::Open;
        }
        (kind, role)
    }

    fn read(&mut self, c: &mut Cursor<'_>) -> (Option<Kind>, Role) {
        use Role::*;
        match self.mode {
            Mode::String => return (self.string(c), Other),
            Mode::Comment => return (self.comment(c), Space),
            Mode::Base => {}
        }
        if whitespace(c) {
            return (None, Space);
        }
        if c.peek()
            .is_some_and(|v| v.is_ascii_digit() || "+-.#".contains(v))
            && c.regex(&NUMBER)
        {
            return (Some(Kind::Number), Other);
        }
        let start = c.pos;
        let mut ch = c.next();
        if ch == Some('\\') {
            ch = c.next();
        }
        match ch {
            Some('"') => (self.string(c), Other),
            Some('(') => (Some(Kind::Bracket), Open),
            Some(')') => (Some(Kind::Bracket), Close),
            Some(';') => {
                c.end();
                (Some(Kind::Comment), Space)
            }
            Some('\'' | '`' | ',' | '@') => (None, Other),
            Some('|') => {
                c.take(|v| v != '|');
                (
                    Some(if c.next().is_some() {
                        Kind::Word
                    } else {
                        Kind::Error
                    }),
                    Other,
                )
            }
            Some('#') => self.dispatch(c),
            _ => {
                read_symbol(c);
                let name = &c.line[start..c.pos];
                if name == "." {
                    return (None, Other);
                }
                let kind = if matches!(name, "nil" | "t") || name.starts_with(':') {
                    Kind::Atom
                } else if self.after_open && (special_form(name) || assumes_body(name)) {
                    Kind::Global
                } else if name.starts_with('&') {
                    Kind::Property
                } else {
                    Kind::Word
                };
                (Some(kind), Symbol)
            }
        }
    }

    fn dispatch(&mut self, c: &mut Cursor<'_>) -> (Option<Kind>, Role) {
        use Role::*;
        match c.next() {
            Some('(') => (Some(Kind::Bracket), Open),
            Some('+' | '-' | '=' | '.' | '\'') => (None, Other),
            Some('|') => (self.comment(c), Space),
            Some(':') => {
                read_symbol(c);
                (Some(Kind::Directive), Other)
            }
            Some('\\') => {
                c.next();
                read_symbol(c);
                (Some(Kind::Value), Other)
            }
            Some(ch) if ch.is_ascii_digit() => {
                let digits = c.rest().bytes().take_while(u8::is_ascii_digit).count();
                if c.rest().as_bytes().get(digits) == Some(&b'#') {
                    c.pos += digits + 1;
                    (None, Other)
                } else {
                    (Some(Kind::Error), Other)
                }
            }
            _ => (Some(Kind::Error), Other),
        }
    }

    fn string(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        self.mode = if quoted(c, '"') {
            Mode::Base
        } else {
            Mode::String
        };
        Some(Kind::String)
    }

    fn comment(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if let Some(end) = c.rest().find("|#") {
            c.pos += end + 2;
            self.mode = Mode::Base;
        } else {
            c.end();
            self.mode = Mode::Comment;
        }
        Some(Kind::Comment)
    }
}

fn read_symbol(c: &mut Cursor<'_>) {
    while let Some(ch) = c.peek() {
        if js_space(ch) || "'`,@()[]\";".contains(ch) {
            break;
        }
        c.next();
        if ch == '\\' {
            c.next();
        }
    }
}

fn special_form(name: &str) -> bool {
    matches!(
        name,
        "block"
            | "return-from"
            | "catch"
            | "load-time-value"
            | "setq"
            | "eval-when"
            | "locally"
            | "symbol-macrolet"
            | "flet"
            | "macrolet"
            | "tagbody"
            | "function"
            | "multiple-value-call"
            | "the"
            | "go"
            | "multiple-value-prog1"
            | "throw"
            | "if"
            | "progn"
            | "unwind-protect"
            | "labels"
            | "progv"
            | "quote"
    ) || name
        .strip_prefix("le")
        .is_some_and(|tail| tail.bytes().all(|b| b == b't'))
}

fn assumes_body(name: &str) -> bool {
    name.starts_with("with")
        || name.starts_with("def")
        || name.starts_with("do")
        || name.starts_with("prog")
        || ["case", "cond", "bind", "when", "unless"]
            .iter()
            .any(|s| name.ends_with(s))
}

#[derive(Clone, Copy)]
enum Align {
    Unset,
    Next,
    Column(usize),
}

#[derive(Clone, Copy)]
struct Frame {
    start: usize,
    align: Align,
}

#[derive(Clone)]
pub(in super::super) struct Indentation {
    state: State,
    frames: Vec<Frame>,
}

impl Default for Indentation {
    fn default() -> Self {
        Self {
            state: State::default(),
            frames: vec![Frame {
                start: 0,
                align: Align::Column(0),
            }],
        }
    }
}

impl Indentation {
    pub(in super::super) fn checkpointable(&self) -> bool {
        self.frames.len() <= 64
    }

    pub(in super::super) fn token(&mut self, c: &mut Cursor<'_>, column: usize, unit: usize) {
        let start = c.pos;
        let frame = self.frames.last_mut().expect("root frame");
        if start == 0 && !matches!(frame.align, Align::Column(_)) {
            frame.align = Align::Column(frame.start + 1);
        }
        let (_, role) = self.state.token(c);
        if role != Role::Space {
            frame.align = match frame.align {
                Align::Unset if role == Role::Symbol && assumes_body(&c.line[start..c.pos]) => {
                    Align::Column(frame.start + unit)
                }
                Align::Unset => Align::Next,
                Align::Next => Align::Column(column),
                align => align,
            };
        }
        if role == Role::Open {
            self.frames.push(Frame {
                start: column,
                align: Align::Unset,
            });
        } else if role == Role::Close && self.frames.len() > 1 {
            self.frames.pop();
        }
    }

    pub(in super::super) fn column(&self) -> usize {
        let frame = self.frames.last().expect("root frame");
        match frame.align {
            Align::Column(column) => column,
            _ => frame.start + 1,
        }
    }
}
