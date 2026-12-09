//! Z80 assembly column, instruction and operand rules from CodeMirror.

use super::{Cursor, Kind, ascii_word, whitespace};
use regex::Regex;
use std::{collections::HashSet, sync::LazyLock};

static DATA: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "ex exx ld ldd lddr ldi ldir cp cpd cpdr cpi cpir in ind indr ini inir pop push adc add cpl daa dec
     inc neg sbc sub and bit ccf scf or xor res set rl rlc rla rlca rr rrc rra rrca rld rrd sla sra
     srl djnz nop rst di ei halt im otdr otir out outd outi"
        .split_ascii_whitespace()
        .collect()
});
static NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(?:[0-9a-f]+h|[0-7]+o|[01]+b|[0-9]+d?)(?-u:\b)").unwrap());

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum State {
    #[default]
    Label,
    Operand,
    Condition,
    Immediate,
    Directive,
}

impl State {
    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if c.pos == 0 {
            *self = Self::Label;
        }
        if whitespace(c) {
            return None;
        }
        let start = c.pos;
        c.take(ascii_word);
        if c.pos != start {
            let word = &c.line[start..c.pos];
            if !c.line.starts_with(super::js_space) {
                return c.regex(&NUMBER).then_some(Kind::Number);
            }
            let lower = super::ascii_lower(word);
            let word = lower.as_ref();
            return Some(match word {
                "a" | "af" | "b" | "bc" | "c" | "d" | "de" | "e" | "h" | "hl" | "l" | "i"
                | "ix" | "iy" | "r" | "sp"
                    if matches!(*self, Self::Operand | Self::Immediate) =>
                {
                    *self = Self::Immediate;
                    Kind::Word
                }
                "z" | "nz" | "c" | "nc" | "p" | "po" | "pe" | "m" if *self == Self::Condition => {
                    *self = Self::Immediate;
                    Kind::Property
                }
                _ if DATA.contains(word) => {
                    *self = Self::Operand;
                    Kind::Global
                }
                "call" | "jp" | "jr" | "ret" | "reti" | "retn" | "bcall" | "b_call" | "bjump"
                | "b_jump" => {
                    *self = Self::Condition;
                    Kind::Global
                }
                _ if *self == Self::Immediate && NUMBER.is_match(word) => Kind::Number,
                "hx" | "hy" | "lx" | "ly" | "ixh" | "ixl" | "iyh" | "iyl" | "slia" | "sll" => {
                    Kind::Error
                }
                _ => return None,
            });
        }
        match c.next()? {
            ';' => {
                c.end();
                Some(Kind::Comment)
            }
            '"' => {
                super::quoted(c, '"');
                Some(Kind::String)
            }
            '\'' => {
                let mark = c.pos;
                c.eat("\\");
                if c.peek()
                    .is_some_and(|ch| !super::line_end(ch) && ch.len_utf16() == 1)
                {
                    c.next();
                    if c.eat("'") {
                        return Some(Kind::Number);
                    }
                }
                c.pos = mark;
                if c.eat("\\'") {
                    return Some(Kind::Number);
                }
                c.pos = mark;
                None
            }
            '.' | '#' if start == 0 || c.line.as_bytes()[start] == b'.' => {
                *self = Self::Directive;
                let after = c.pos;
                c.take(ascii_word);
                (after != c.pos).then_some(Kind::Definition)
            }
            '$' | '%' => {
                let from = c.pos;
                let hex = c.line.as_bytes()[start] == b'$';
                c.take(|ch| {
                    if hex {
                        ch.is_ascii_hexdigit()
                    } else {
                        matches!(ch, '0' | '1')
                    }
                });
                (from != c.pos).then_some(Kind::Number)
            }
            _ => None,
        }
    }
}
