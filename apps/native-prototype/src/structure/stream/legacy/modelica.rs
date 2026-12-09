//! Modelica stream grammar, following the pinned CodeMirror legacy mode (MIT).

use super::{Cursor, Kind, whitespace};
use std::{collections::HashSet, sync::LazyLock};

static KEYWORDS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "algorithm and annotation assert block break class connect connector constant constrainedby der
     discrete each else elseif elsewhen encapsulated end enumeration equation expandable extends
     external false final flow for function if import impure in initial inner input loop model not
     operator or outer output package parameter partial protected public pure record redeclare
     replaceable return stream then true type when while within"
        .split_ascii_whitespace()
        .collect()
});
static BUILTINS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "abs acos actualStream asin atan atan2 cardinality ceil cos cosh delay div edge exp floor
     getInstanceName homotopy inStream integer log log10 mod pre reinit rem semiLinear sign sin sinh
     spatialDistribution sqrt tan tanh"
        .split_ascii_whitespace()
        .collect()
});

#[derive(Clone, Default, PartialEq, Eq)]
pub(in super::super) struct State {
    mode: Mode,
    level: usize,
    line_start: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Code,
    Comment,
    String,
}

impl State {
    pub(in super::super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        match self.mode {
            Mode::Comment => return Some(self.comment(c)),
            Mode::String => return Some(self.string(c)),
            Mode::Code => {}
        }
        if c.pos == 0 {
            self.line_start = true;
        }
        if whitespace(c) {
            return None;
        }
        let start = c.pos;
        let ch = c.next()?;
        Some(match ch {
            '/' if c.eat("/") => {
                c.end();
                Kind::Comment
            }
            '/' if c.eat("*") => self.comment(c),
            ':' | '<' | '>' | '=' | '.' => {
                let pair = match ch {
                    '<' => "=>",
                    '.' => "+-*/^",
                    _ => "=",
                };
                if c.peek().is_some_and(|v| pair.contains(v)) {
                    c.next();
                }
                Kind::Operator
            }
            ';' | '(' | ')' | ',' | '{' | '}' | '*' | '+' | '-' | '/' | '^' | '[' | ']' => {
                Kind::Operator
            }
            'a'..='z' | 'A'..='Z' | '_' => {
                c.take(super::ascii_word);
                let word = &c.line[start..c.pos];
                if self.line_start {
                    match word {
                        "package" | "model" | "when" | "connector" => self.level += 1,
                        "end" => self.level = self.level.saturating_sub(1),
                        _ => {}
                    }
                }
                self.line_start = false;
                if KEYWORDS.contains(word) {
                    Kind::Global
                } else if BUILTINS.contains(word) {
                    Kind::Meta
                } else if matches!(word, "Real" | "Boolean" | "Integer" | "String") {
                    Kind::Atom
                } else {
                    Kind::Word
                }
            }
            '\'' if c.peek().is_some_and(|v| v != '\'') => {
                c.take(|v| v != '\'');
                self.line_start = false;
                if c.eat("'") { Kind::Word } else { Kind::Error }
            }
            '"' => self.string(c),
            '0'..='9' => {
                c.take(|v| v.is_ascii_digit());
                if c.eat(".") {
                    c.take(|v| v.is_ascii_digit());
                }
                if c.eat("e") || c.eat("E") {
                    if !c.eat("-") {
                        c.eat("+");
                    }
                    c.take(|v| v.is_ascii_digit());
                }
                self.line_start = false;
                Kind::Number
            }
            _ => Kind::Error,
        })
    }

    fn comment(&mut self, c: &mut Cursor<'_>) -> Kind {
        if let Some(at) = c.rest().find("*/") {
            c.pos += at + 2;
            self.mode = Mode::Code;
        } else {
            c.end();
            self.mode = Mode::Comment;
        }
        Kind::Comment
    }

    fn string(&mut self, c: &mut Cursor<'_>) -> Kind {
        if super::quoted(c, '"') {
            self.line_start = false;
            self.mode = Mode::Code;
        } else {
            self.mode = Mode::String;
        }
        Kind::String
    }

    pub(in super::super) fn column(&self, after: &str, unit: usize) -> Option<usize> {
        if self.mode != Mode::Code {
            return None;
        }
        let dedents = [
            "algorithm",
            "equation",
            "initial algorithm",
            "initial equation",
            "end",
        ]
        .into_iter()
        .filter(|word| after.contains(word))
        .count();
        Some(self.level.saturating_sub(dedents) * unit)
    }
}
