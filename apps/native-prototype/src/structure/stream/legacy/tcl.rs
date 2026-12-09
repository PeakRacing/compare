//! Tcl stream grammar, following the pinned CodeMirror legacy mode (MIT).

use super::{Cursor, Kind, ascii_lower, ascii_word, quoted, whitespace};
use std::{borrow::Cow, collections::HashSet, sync::LazyLock};

static KEYWORDS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "Tcl safe after append array auto_execok auto_import auto_load auto_mkindex auto_mkindex_old
     auto_qualify auto_reset bgerror binary break catch cd close concat continue dde eof encoding
     error eval exec exit expr fblocked fconfigure fcopy file fileevent filename flush for foreach
     format gets glob global history http if incr info interp join lappend lindex linsert list
     llength load lrange lreplace lsearch lset lsort memory msgcat namespace open package parray
     pid pkg::create pkg_mkIndex proc puts pwd re_syntax read regex regexp registry regsub rename
     resource return scan seek set socket source split string subst switch tcl_endOfWord
     tcl_findLibrary tcl_startOfNextWord tcl_wordBreakAfter tcl_startOfPreviousWord
     tcl_wordBreakBefore tcltest tclvars tell time trace unknown unset update uplevel upvar
     variable vwait"
        .split_ascii_whitespace()
        .collect()
});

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
}

impl State {
    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if whitespace(c) {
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
        let from = c.pos;
        let ch = c.next()?;
        Some(match ch {
            quote @ ('"' | '\'') if self.in_params => self.string(c, quote),
            '(' if before_params => {
                self.in_params = true;
                return None;
            }
            ')' => {
                self.in_params = false;
                return None;
            }
            '[' | ']' | '{' | '}' | '(' | ',' | ';' | '.' => return None,
            '0'..='9' => {
                c.take(|ch| ascii_word(ch) || ch == '.');
                Kind::Number
            }
            '#' if c.eat("*") => self.comment(c),
            '#' => {
                let after = c.rest().trim_start_matches(' ');
                if let Some(tail) = after.strip_prefix('[').map(|s| s.trim_start_matches(' '))
                    && let Some(rest) = tail.strip_prefix('[')
                {
                    c.pos = c.line.len() - rest.len();
                    self.unparsed(c)
                } else {
                    c.end();
                    Kind::Comment
                }
            }
            '"' => {
                // StringStream's skipTo coerces the reference regexp to text.
                if let Some(end) = c.rest().find("/\"/") {
                    c.pos += end;
                }
                Kind::Comment
            }
            '$' => {
                c.take(|ch| ascii_word(ch) || "$.{:".contains(ch));
                c.take(|ch| ch == '}');
                self.before_params = true;
                Kind::Meta
            }
            ch if operator(ch) => {
                c.take(operator);
                Kind::Comment
            }
            _ => {
                c.take(|ch| super::super::word(ch) || matches!(ch, '$' | '{' | '}'));
                let source = &c.line[from..c.pos];
                let word = if source.is_ascii() {
                    ascii_lower(source)
                } else {
                    Cow::Owned(source.to_lowercase())
                };
                if KEYWORDS.contains(word.as_ref()) {
                    Kind::Global
                } else if matches!(
                    word.as_ref(),
                    "if" | "elseif"
                        | "else"
                        | "and"
                        | "not"
                        | "or"
                        | "eq"
                        | "ne"
                        | "in"
                        | "ni"
                        | "for"
                        | "foreach"
                        | "while"
                        | "switch"
                ) {
                    self.before_params = true;
                    Kind::Global
                } else {
                    return None;
                }
            }
        })
    }

    fn string(&mut self, c: &mut Cursor<'_>, quote: char) -> Kind {
        self.mode = if quoted(c, quote) {
            Mode::Code
        } else {
            Mode::String(quote)
        };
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
        let mut brackets = 0;
        while let Some(ch) = c.next() {
            match ch {
                '#' if brackets == 2 => {
                    self.mode = Mode::Code;
                    return Kind::Directive;
                }
                ']' => brackets = (brackets + 1).min(3),
                ' ' => {}
                _ => brackets = 0,
            }
        }
        self.mode = Mode::Unparsed;
        Kind::Directive
    }
}

fn operator(ch: char) -> bool {
    "+-*&%=<>!?^/|".contains(ch)
}
