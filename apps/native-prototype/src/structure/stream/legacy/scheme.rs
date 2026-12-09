//! Scheme stream grammar, following the pinned CodeMirror legacy mode (MIT).

use super::{Cursor, JS_SPACE_CLASS, Kind, ascii_word, js_space, quoted, whitespace};
use regex::Regex;
use std::{collections::HashSet, sync::LazyLock};

static BUILTINS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "λ case-lambda call/cc class cond-expand define-class define-values exit-handler field import
     inherit init-field interface let*-values let-values let/ec mixin opt-lambda override protect
     provide public rename require require-for-syntax syntax syntax-case syntax-error unit/sig
     unless when with-syntax and begin call-with-current-continuation call-with-input-file
     call-with-output-file case cond define define-syntax define-macro defmacro delay do
     dynamic-wind else for-each if lambda let let* let-syntax letrec letrec-syntax map or
     syntax-rules abs acos angle append apply asin assoc assq assv atan boolean? caar cadr
     call-with-values car cdddar cddddr cdr ceiling char->integer char-alphabetic? char-ci<=?
     char-ci<? char-ci=? char-ci>=? char-ci>? char-downcase char-lower-case? char-numeric?
     char-ready? char-upcase char-upper-case? char-whitespace? char<=? char<? char=? char>=? char>?
     char? close-input-port close-output-port complex? cons cos current-input-port
     current-output-port denominator display eof-object? eq? equal? eqv? eval even? exact->inexact
     exact? exp expt #f floor force gcd imag-part inexact->exact inexact? input-port? integer->char
     integer? interaction-environment lcm length list list->string list->vector list-ref list-tail
     list? load log magnitude make-polar make-rectangular make-string make-vector max member memq
     memv min modulo negative? newline not null-environment null? number->string number? numerator
     odd? open-input-file open-output-file output-port? pair? peek-char port? positive? procedure?
     quasiquote quote quotient rational? rationalize read read-char real-part real? remainder
     reverse round scheme-report-environment set! set-car! set-cdr! sin sqrt string string->list
     string->number string->symbol string-append string-ci<=? string-ci<? string-ci=? string-ci>=?
     string-ci>? string-copy string-fill! string-length string-ref string-set! string<=? string<?
     string=? string>=? string>? string? substring symbol->string symbol? #t tan transcript-off
     transcript-on truncate values vector vector->list vector-fill! vector-length vector-ref
     vector-set! with-input-from-file with-output-to-file write write-char zero?"
        .split_ascii_whitespace()
        .collect()
});

#[derive(Clone, Copy, PartialEq, Eq)]
enum Radix {
    Binary,
    Octal,
    Hex,
    Decimal,
}

static NUMBERS: LazyLock<[Regex; 4]> = LazyLock::new(|| {
    ["[01]", "[0-7]", "[0-9a-f]", "[0-9]"].map(|digit| {
        let unsigned = format!("{digit}+");
        let rational = format!("{unsigned}#*/{unsigned}#*");
        let decimal = digit == "[0-9]";
        let real = if decimal {
            format!(
                r"(?:{rational}|(?:{unsigned}#+\.?#*|{unsigned}\.[0-9]*#*|\.[0-9]+#*|{unsigned})(?:[esfdl][-+]?{unsigned})?)"
            )
        } else {
            format!("(?:{rational}|{unsigned}#*)")
        };
        let last = if decimal { real.clone() } else { format!("[-+]?{real}") };
        Regex::new(&format!(
            r#"^((?i-u:[-+]i|[-+]{real}i|[-+]?{real}@[-+]?{real}|[-+]?{real}[-+](?:{real})?i|{last}))(?:[();"{JS_SPACE_CLASS}]|$)"#
        ))
        .expect("Scheme numeric grammar")
    })
});

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Code,
    String,
    EscapedSymbol,
    BlockComment,
    CommentNext,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Frame {
    close: char,
    indent: usize,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(in super::super) struct State {
    mode: Mode,
    frames: Vec<Frame>,
    indent: usize,
    commented: Option<usize>,
    quoted: Option<usize>,
}

impl State {
    pub(in super::super) fn checkpointable(&self) -> bool {
        self.frames.len() <= 64
    }

    pub(in super::super) fn column(&self) -> usize {
        self.frames.last().map_or(self.indent, |frame| frame.indent)
    }

    pub(in super::super) fn token(
        &mut self,
        c: &mut Cursor<'_>,
        position: Option<(usize, usize)>,
    ) -> Option<Kind> {
        if c.pos == 0 && self.frames.is_empty() {
            self.indent = position.map_or(0, |(_, indent)| indent);
        }
        if whitespace(c) {
            return None;
        }
        let style = match self.mode {
            Mode::Code => self.code(c, position),
            Mode::String | Mode::EscapedSymbol => {
                let string = self.mode == Mode::String;
                if quoted(c, if string { '"' } else { '|' }) {
                    self.mode = Mode::Code;
                }
                // The symbol style is uncolored but still emits a syntax node.
                Some(if string { Kind::String } else { Kind::Unnamed })
            }
            Mode::BlockComment => {
                if let Some(end) = c.rest().find("|#") {
                    c.pos += end + 2;
                    self.mode = Mode::Code;
                } else {
                    c.end();
                }
                Some(Kind::Comment)
            }
            Mode::CommentNext => {
                self.mode = Mode::Code;
                if c.rest().starts_with(['(', '[']) {
                    self.commented = Some(0);
                    self.code(c, position)
                } else {
                    let start = c.pos;
                    c.take(|ch| !js_space(ch) && !"()[]".contains(ch));
                    if c.pos == start {
                        self.code(c, position)
                    } else {
                        Some(Kind::Comment)
                    }
                }
            }
        };
        if self.commented.is_some() {
            Some(Kind::Comment)
        } else if self.quoted.is_some() {
            Some(Kind::Atom)
        } else {
            style
        }
    }

    fn code(&mut self, c: &mut Cursor<'_>, position: Option<(usize, usize)>) -> Option<Kind> {
        let start = c.pos;
        let ch = c.next()?;
        Some(match ch {
            '"' => {
                self.mode = Mode::String;
                Kind::String
            }
            '\'' => {
                if c.rest().starts_with(['(', '[']) {
                    self.quoted.get_or_insert(0);
                } else {
                    c.take(symbol_char);
                }
                Kind::Atom
            }
            '|' => {
                self.mode = Mode::EscapedSymbol;
                Kind::Unnamed
            }
            '#' => return self.hash(c, start),
            ';' => {
                c.end();
                Kind::Comment
            }
            '(' | '[' => {
                let indent = position.map_or(0, |(column, _)| bracket_indent(c.rest(), column));
                let close = if ch == '(' { ')' } else { ']' };
                self.frames.push(Frame { close, indent });
                if let Some(depth) = &mut self.commented {
                    *depth += 1;
                }
                if let Some(depth) = &mut self.quoted {
                    *depth += 1;
                }
                Kind::Bracket
            }
            ')' | ']' => {
                let mut kind = Kind::Bracket;
                if self.frames.last().is_some_and(|frame| frame.close == ch) {
                    self.frames.pop();
                    if close_expr(&mut self.commented) {
                        kind = Kind::Comment;
                    }
                    if close_expr(&mut self.quoted) {
                        kind = Kind::Atom;
                    }
                }
                kind
            }
            _ => {
                if number_start(ch) {
                    c.pos = start;
                    if number(c, Radix::Decimal) {
                        return Some(Kind::Number);
                    }
                    c.pos = start + ch.len_utf8();
                }
                c.take(symbol_char);
                if BUILTINS.contains(&c.line[start..c.pos]) {
                    Kind::Meta
                } else {
                    Kind::Word
                }
            }
        })
    }

    fn hash(&mut self, c: &mut Cursor<'_>, start: usize) -> Option<Kind> {
        if c.eat("|") {
            self.mode = Mode::BlockComment;
            return Some(Kind::Comment);
        }
        if c.eat(";") {
            self.mode = Mode::CommentNext;
            return Some(Kind::Comment);
        }
        if c.peek()
            .is_some_and(|ch| matches!(ch, 't' | 'T' | 'f' | 'F'))
        {
            c.next();
            return Some(Kind::Atom);
        }

        let exactness = take_exactness(c);
        if !exactness {
            c.pos = start;
        }
        let radix = match c.rest().as_bytes() {
            [b'#', b'b' | b'B', ..] => Some(Radix::Binary),
            [b'#', b'o' | b'O', ..] => Some(Radix::Octal),
            [b'#', b'x' | b'X', ..] => Some(Radix::Hex),
            [b'#', b'd' | b'D', ..] => Some(Radix::Decimal),
            _ => None,
        };
        if let Some(radix) = radix {
            c.pos += 2;
            if !exactness && c.eat("#") && !take_exactness(c) {
                c.pos -= 1;
            }
            return number(c, radix).then_some(Kind::Number);
        }
        if c.peek().is_some_and(number_start) {
            return number(c, Radix::Decimal).then_some(Kind::Number);
        }
        if !exactness {
            c.pos = start + 1;
        }
        None
    }
}

fn number(c: &mut Cursor<'_>, radix: Radix) -> bool {
    let Some(end) = NUMBERS[radix as usize]
        .captures(c.rest())
        .and_then(|caps| caps.get(1))
        .map(|matched| matched.end())
    else {
        return false;
    };
    c.pos += end;
    true
}

fn take_exactness(c: &mut Cursor<'_>) -> bool {
    if c.peek()
        .is_some_and(|ch| matches!(ch, 'e' | 'E' | 'i' | 'I'))
    {
        c.next();
        true
    } else {
        false
    }
}

fn number_start(ch: char) -> bool {
    ch.is_ascii_digit() || matches!(ch, '+' | '-' | '.')
}

fn symbol_char(ch: char) -> bool {
    ascii_word(ch) || "-!$%&*+./:<=>?@^~".contains(ch)
}

fn close_expr(level: &mut Option<usize>) -> bool {
    let Some(depth) = *level else { return false };
    *level = depth.checked_sub(1).filter(|&n| n != 0);
    level.is_none()
}

fn bracket_indent(after: &str, column: usize) -> usize {
    let word_end = after
        .find(|ch| js_space(ch) || "()[];".contains(ch))
        .unwrap_or(after.len());
    if matches!(
        &after[..word_end],
        "define"
            | "let"
            | "letrec"
            | "let*"
            | "lambda"
            | "define-macro"
            | "defmacro"
            | "let-syntax"
            | "letrec-syntax"
            | "let-values"
            | "let*-values"
            | "define-syntax"
            | "syntax-rules"
            | "define-values"
            | "when"
            | "unless"
    ) {
        return column + 2;
    }
    let tail = after[word_end..].trim_start_matches(js_space);
    if tail.is_empty() || tail.starts_with(';') {
        column + 1
    } else {
        column + 1 + after[..after.len() - tail.len()].encode_utf16().count()
    }
}
