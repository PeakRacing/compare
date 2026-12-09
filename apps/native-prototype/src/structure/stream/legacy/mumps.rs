//! MUMPS stream grammar (CodeMirror legacy mode, MIT).

use super::{Cursor, Kind, ascii_lower, ascii_word};
use regex::Regex;
use std::sync::LazyLock;

static NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[-+]?[0-9]+(?:\.[0-9]+)?(?:[eE][-+]?[0-9]+)?").unwrap());

const COMMANDS: &str = "break close do else for goto halt hang if job kill lock merge new open
     quit read set tcommit trollback tstart use view write xecute
     b c d e f g h i j k l m n o q r s tc tro ts u v w x";

const BUILTINS: &str = "ascii char data ecode estack etrap extract find fnumber get horolog io
     increment job justify length name next order piece qlength qsubscript query quit random
     reverse select stack test text translate view x y a c d e ec es et f fn g h i j l n na
     o p q ql qs r re s st t tr v z";

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Argument,
    BeforeCommand,
    Command,
    Postcondition,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct State {
    mode: Mode,
    label: bool,
}

impl State {
    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if c.pos == 0 {
            self.label = true;
            self.mode = Mode::Argument;
        }
        let ch = c.peek()?;
        if matches!(ch, ' ' | '\t') {
            self.label = false;
            self.mode = match self.mode {
                Mode::Argument => Mode::BeforeCommand,
                Mode::Command | Mode::Postcondition => Mode::Argument,
                Mode::BeforeCommand => Mode::BeforeCommand,
            };
        } else if ch != '.' && matches!(self.mode, Mode::BeforeCommand | Mode::Command) {
            self.mode = if ch == ':' {
                Mode::Postcondition
            } else {
                Mode::Command
            };
        }
        if ch == '(' {
            self.label = false;
        }
        let style = self.code(c, ch);
        if self.label { Some(Kind::Tag) } else { style }
    }

    fn code(&self, c: &mut Cursor<'_>, ch: char) -> Option<Kind> {
        if ch == ';' {
            c.end();
            return Some(Kind::Comment);
        }
        if (ch.is_ascii_digit() || matches!(ch, '+' | '-')) && c.regex(&NUMBER) {
            return Some(Kind::Number);
        }
        if ch == '"' {
            // The reference starts its delimiter search at the current quote.
            c.next();
            return Some(Kind::String);
        }
        for op in ["'=", "<=", ">=", "'>", "'<", "[[", "]]"] {
            if c.eat(op) {
                return Some(Kind::Operator);
            }
        }
        Some(match ch {
            ch if "+-*/&#!_?\\<>='[]".contains(ch) => {
                c.next();
                Kind::Operator
            }
            '.' | ',' | ':' => {
                c.next();
                return None;
            }
            '(' | ')' => {
                c.next();
                Kind::Bracket
            }
            ch if matches!(self.mode, Mode::Command | Mode::BeforeCommand)
                && ch.is_ascii_alphabetic()
                && vocabulary(c, COMMANDS, 0) =>
            {
                Kind::ControlKeyword
            }
            '$' if vocabulary(c, BUILTINS, 1) => Kind::Meta,
            ch if ch.is_ascii_alphabetic() || ch == '%' => {
                c.next();
                c.take(|ch| ch.is_ascii_alphanumeric());
                Kind::Word
            }
            '$' | '^' => {
                c.next();
                Kind::Meta
            }
            '@' => {
                c.next();
                Kind::Value
            }
            ch if ascii_word(ch) => {
                c.take(|ch| ascii_word(ch) || ch == '%');
                Kind::Word
            }
            _ => {
                c.next();
                Kind::Error
            }
        })
    }
}

fn vocabulary(c: &mut Cursor<'_>, words: &str, prefix: usize) -> bool {
    let rest = &c.rest()[prefix..];
    let len = rest.bytes().take_while(|&b| ascii_word(b as char)).count();
    let name = ascii_lower(&rest[..len]);
    if !name.is_empty()
        && words
            .split_ascii_whitespace()
            .any(|word| word == name.as_ref())
    {
        c.pos += prefix + len;
        true
    } else {
        false
    }
}
