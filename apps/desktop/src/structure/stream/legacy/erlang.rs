//! Erlang stream grammar (CodeMirror legacy mode, MIT).

use super::{Cursor, Kind, ascii_word, quoted, whitespace};
use regex::Regex;
use std::{collections::HashSet, sync::LazyLock};

static BUILTINS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "abs adler32 adler32_combine alive apply atom_to_binary atom_to_list binary_to_atom
     binary_to_existing_atom binary_to_list binary_to_term bit_size bitstring_to_list byte_size
     check_process_code contact_binary crc32 crc32_combine date decode_packet delete_module
     disconnect_node element erase exit float float_to_list garbage_collect get get_keys
     group_leader halt hd integer_to_list internal_bif iolist_size iolist_to_binary is_alive
     is_atom is_binary is_bitstring is_boolean is_float is_function is_integer is_list is_number
     is_pid is_port is_process_alive is_record is_reference is_tuple length link list_to_atom
     list_to_binary list_to_bitstring list_to_existing_atom list_to_float list_to_integer
     list_to_pid list_to_tuple load_module make_ref module_loaded monitor_node node node_link
     node_unlink nodes notalive now open_port pid_to_list port_close port_command port_connect
     port_control pre_loaded process_flag process_info processes purge_module put register
     registered round self setelement size spawn spawn_link spawn_monitor spawn_opt split_binary
     statistics term_to_binary time throw tl trunc tuple_size tuple_to_list unlink unregister
     whereis"
        .split_ascii_whitespace()
        .collect()
});
static GUARDS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "is_atom is_binary is_bitstring is_boolean is_float is_function is_integer is_list is_number
     is_pid is_port is_record is_reference is_tuple atom binary bitstring boolean function integer
     list number pid port record reference tuple"
        .split_ascii_whitespace()
        .collect()
});
static ATTRIBUTE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^-[{}]*[a-zß-öø-ÿ][a-zA-Z0-9_Ø-ÞÀ-Öß-öø-ÿ]*",
        super::JS_SPACE_CLASS,
    ))
    .unwrap()
});
static ARITY: LazyLock<Regex> = LazyLock::new(|| {
    let spaces = super::JS_SPACE_CLASS;
    Regex::new(&format!(r"^[{spaces}]*/[{spaces}]*[0-9]")).unwrap()
});
static ESCAPE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^(?:[0-7]{1,3}|[bdefnrstv\\"']|\^[a-zA-Z]|x[0-9a-zA-Z]{2}|x\{[0-9a-zA-Z]+\})"#)
        .unwrap()
});

#[derive(Clone, Copy, PartialEq, Eq)]
enum Symbol {
    Other,
    Group,
    Colon,
    Dot,
    OpenParen,
    OpenSquare,
    OpenBrace,
    OpenBinary,
    CloseParen,
    CloseSquare,
    CloseBrace,
    CloseBinary,
    Comma,
    Arrow,
    Semicolon,
    Bar,
    DoubleBar,
    After,
    Begin,
    Case,
    Catch,
    End,
    Erlang,
    Fun,
    If,
    Of,
    Receive,
    Try,
    When,
}

use Symbol::{
    After, Arrow, Bar, Begin, Case, Catch, CloseBinary, CloseBrace, CloseParen, CloseSquare, Colon,
    Comma, Dot, DoubleBar, End, Erlang, Fun, Group, If, Of, OpenBinary, OpenBrace, OpenParen,
    OpenSquare, Other, Receive, Semicolon, Try, When,
};

const BLOCKS: &[Symbol] = &[Begin, Case, Fun, If, Receive, Try];
const OPENING: &[Symbol] = &[OpenParen, OpenSquare, OpenBrace, OpenBinary];

impl Symbol {
    fn from_text(value: &str) -> Self {
        match value {
            ":" => Colon,
            "." => Dot,
            "(" => OpenParen,
            "[" => OpenSquare,
            "{" => OpenBrace,
            "<<" => OpenBinary,
            ")" => CloseParen,
            "]" => CloseSquare,
            "}" => CloseBrace,
            ">>" => CloseBinary,
            "," => Comma,
            "->" => Arrow,
            ";" => Semicolon,
            "|" => Bar,
            "||" => DoubleBar,
            "after" => After,
            "begin" => Begin,
            "case" => Case,
            "catch" => Catch,
            "end" => End,
            "erlang" => Erlang,
            "fun" => Fun,
            "if" => If,
            "of" => Of,
            "receive" => Receive,
            "try" => Try,
            "when" => When,
            _ => Other,
        }
    }

    fn width(self) -> i32 {
        if self == OpenBinary { 2 } else { 1 }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Ordinary,
    Group,
    Record,
    Fun,
    Function,
    Open,
    Keyword,
    Separator,
    Operator,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Token {
    symbol: Symbol,
    role: Role,
    column: i32,
    indent: i32,
}

enum Reduction {
    RemovePair,
    SubstituteGroup,
    KeepMatch,
    KeepMatchAndLast,
    KeepLast,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct State {
    quote: Option<char>,
    stack: Vec<Token>,
}

impl State {
    pub(super) fn checkpointable(&self) -> bool {
        self.stack.len() <= 64
    }

    pub(super) fn token(
        &mut self,
        c: &mut Cursor<'_>,
        position: Option<(usize, usize)>,
    ) -> Option<Kind> {
        let from = c.pos;
        let style = if let Some(delimiter) = self.quote {
            self.read_quote(c, delimiter);
            Some(if delimiter == '"' {
                Kind::String
            } else {
                Kind::Atom
            })
        } else if whitespace(c) {
            return None;
        } else {
            self.code(c, from)
        };
        if style != Some(Kind::Comment) {
            let symbol = Symbol::from_text(&c.line[from..c.pos]);
            let role = match style {
                Some(Kind::Bracket) => Role::Record,
                Some(Kind::Directive) => Role::Fun,
                Some(Kind::Tag) => Role::Function,
                Some(Kind::Global) => Role::Keyword,
                Some(Kind::Operator) => Role::Operator,
                None if OPENING.contains(&symbol) => Role::Open,
                None if matches!(symbol, Comma | Arrow | Semicolon) => Role::Separator,
                _ => Role::Ordinary,
            };
            let (column, indent) = position.unwrap_or_default();
            self.push(Token {
                symbol,
                role,
                column: column as i32,
                indent: indent as i32,
            });
        }
        style
    }

    fn code(&mut self, c: &mut Cursor<'_>, from: usize) -> Option<Kind> {
        if self.stack.is_empty() && c.peek() == Some('-') && c.regex(&ATTRIBUTE) {
            let attribute = &c.line[from..c.pos];
            return Some(
                if matches!(attribute, "-type" | "-spec" | "-export_type" | "-opaque") {
                    Kind::Definition
                } else {
                    Kind::Attribute
                },
            );
        }
        let ch = c.next()?;
        Some(match ch {
            '%' => {
                c.end();
                Kind::Comment
            }
            ':' | '.' | ',' | ';' | '(' | ')' | '[' | ']' | '{' | '}' => return None,
            '-' if c.eat(">") => return None,
            '<' if c.eat("<") => return None,
            '>' if c.eat(">") => return None,
            '?' | '#' => {
                whitespace(c);
                c.take(alphanumeric);
                if ch == '?' {
                    Kind::MacroName
                } else {
                    Kind::Bracket
                }
            }
            '$' => {
                if c.eat("\\") {
                    if !c.regex(&ESCAPE) {
                        return Some(Kind::Error);
                    }
                } else if c.peek().is_some_and(|ch| ch.len_utf16() == 1) {
                    c.next();
                }
                Kind::Number
            }
            '\'' => {
                if !self.read_quote(c, '\'') {
                    Kind::Atom
                } else if c.regex(&ARITY) {
                    Kind::Directive
                } else if c
                    .rest()
                    .trim_start_matches(super::js_space)
                    .starts_with(['(', ':'])
                {
                    Kind::Tag
                } else {
                    Kind::Atom
                }
            }
            '"' => {
                self.read_quote(c, '"');
                Kind::String
            }
            ch if upper(ch) || ch == '_' => {
                c.take(alphanumeric);
                Kind::Word
            }
            ch if lower(ch) => {
                c.take(alphanumeric);
                if c.regex(&ARITY) {
                    Kind::Directive
                } else {
                    self.word(
                        &c.line[from..c.pos],
                        c.rest().trim_start_matches(super::js_space),
                    )
                }
            }
            ch if ch.is_ascii_digit() => {
                numeric_tail(c);
                Kind::Number
            }
            ch if "=+-*/<>!".contains(ch) || ch == '|' => {
                c.pos = from;
                if [
                    "=:=", "=/=", ">=", "=<", "==", "/=", "||", "<-", "=", "+", "-", "*", "/", ">",
                    "<", "!",
                ]
                .into_iter()
                .any(|operator| c.eat(operator))
                {
                    Kind::Operator
                } else {
                    c.next();
                    return None;
                }
            }
            _ => return None,
        })
    }

    fn read_quote(&mut self, c: &mut Cursor<'_>, delimiter: char) -> bool {
        let closed = quoted(c, delimiter);
        self.quote = (!closed).then_some(delimiter);
        closed
    }

    fn word(&self, word: &str, after: &str) -> Kind {
        if matches!(
            word,
            "after"
                | "begin"
                | "catch"
                | "case"
                | "cond"
                | "end"
                | "fun"
                | "if"
                | "let"
                | "of"
                | "query"
                | "receive"
                | "try"
                | "when"
        ) {
            Kind::Global
        } else if matches!(
            word,
            "and"
                | "andalso"
                | "band"
                | "bnot"
                | "bor"
                | "bsl"
                | "bsr"
                | "bxor"
                | "div"
                | "not"
                | "or"
                | "orelse"
                | "rem"
                | "xor"
        ) {
            Kind::Operator
        } else if after.starts_with('(') {
            let mut tail = self.stack.iter().rev();
            let qualified = tail.next().is_some_and(|token| token.symbol == Colon);
            if BUILTINS.contains(word)
                && (!qualified || tail.next().is_some_and(|token| token.symbol == Erlang))
            {
                Kind::Meta
            } else if GUARDS.contains(word) {
                Kind::Member
            } else {
                Kind::Tag
            }
        } else if after.starts_with(':') {
            if word == "erlang" {
                Kind::Meta
            } else {
                Kind::Tag
            }
        } else {
            Kind::Atom
        }
    }

    fn push(&mut self, token: Token) {
        if self.stack.len() > 1
            && self.stack.last().is_some_and(|t| t.role == Role::Record)
            && token.symbol == Dot
        {
            self.stack.pop();
        } else {
            if self.stack.len() > 1 && self.stack.last().is_some_and(|t| t.role == Role::Group) {
                self.stack.pop();
            }
            self.stack.push(token);
        }

        let Some(last) = self.stack.last().copied() else {
            return;
        };
        let len = self.stack.len();
        if last.role == Role::Fun && len >= 3 && self.stack[len - 2].symbol == Fun {
            self.stack.truncate(len - 2);
            return;
        }
        use Reduction::*;
        match last.symbol {
            Dot => self.stack.clear(),
            CloseBrace => {
                self.reduce(&[OpenBrace], SubstituteGroup);
            }
            CloseParen => {
                self.reduce(&[OpenParen], RemovePair);
            }
            CloseSquare => {
                self.reduce(&[OpenSquare], RemovePair);
            }
            CloseBinary => {
                self.reduce(&[OpenBinary], RemovePair);
            }
            End => {
                self.reduce(BLOCKS, RemovePair);
            }
            Comma => {
                self.reduce(
                    &[
                        Begin, Try, When, Arrow, Comma, OpenParen, OpenSquare, OpenBrace,
                        OpenBinary,
                    ],
                    KeepMatch,
                );
            }
            Arrow => {
                if !self.reduce(&[When], KeepLast) {
                    self.reduce(&[Try, If, Case, Receive], KeepMatchAndLast);
                }
            }
            Semicolon => {
                if !self.reduce(&[Case, Fun, If, Receive, Try, When], KeepMatch) {
                    self.stack.clear();
                }
            }
            Catch => {
                self.reduce(&[Try], KeepMatch);
            }
            Of => {
                self.reduce(&[Case], KeepMatch);
            }
            After => {
                self.reduce(&[Receive, Try], KeepMatch);
            }
            _ => {}
        }
    }

    fn reduce(&mut self, until: &[Symbol], reduction: Reduction) -> bool {
        let Some((last, before)) = self.stack.split_last() else {
            return false;
        };
        let Some(i) = before.iter().rposition(|t| until.contains(&t.symbol)) else {
            return false;
        };
        let last = *last;
        let preserve = matches!(
            reduction,
            Reduction::KeepMatch | Reduction::KeepMatchAndLast
        );
        self.stack.truncate(i + usize::from(preserve));
        match reduction {
            Reduction::SubstituteGroup => self.stack.push(Token {
                symbol: Group,
                role: Role::Group,
                column: 0,
                indent: 0,
            }),
            Reduction::KeepMatchAndLast | Reduction::KeepLast => self.stack.push(last),
            _ => {}
        }
        true
    }

    pub(super) fn indent(&self, after: &str, unit: i32) -> Option<i32> {
        if self.quote.is_some() {
            return None;
        }
        let [.., previous, current] = self.stack.as_slice() else {
            return Some(0);
        };
        let after = following_symbol(after);
        let find = |valid: &[Symbol]| self.stack.iter().rev().find(|t| valid.contains(&t.symbol));
        Some(if current.symbol == When {
            current.column + unit
        } else if after == When && previous.role == Role::Function {
            previous.indent + unit
        } else if after == OpenParen && current.symbol == Fun {
            current.column + 3
        } else if after == Catch
            && let Some(token) = find(&[Try])
        {
            token.column
        } else if matches!(after, End | After | Of) {
            find(BLOCKS)?.column
        } else if matches!(after, CloseBrace | CloseSquare | CloseParen | CloseBinary) {
            find(OPENING)?.column
        } else if matches!(after, Comma | Bar | DoubleBar)
            || matches!(current.symbol, Comma | Bar | DoubleBar)
        {
            let before = &self.stack[..self.stack.len() - 1];
            before
                .iter()
                .rev()
                .find(|t| t.role == Role::Open)
                .map_or(unit, |t| t.column + t.symbol.width())
        } else if current.symbol == Arrow {
            previous.column
                + if matches!(previous.symbol, Case | If | Receive | Try) {
                    2 * unit
                } else {
                    unit
                }
        } else if OPENING.contains(&current.symbol) {
            current.column + current.symbol.width()
        } else if let Some(stop) = self
            .stack
            .iter()
            .rposition(|t| matches!(t.role, Role::Open | Role::Separator | Role::Keyword))
        {
            let next = self.stack[stop + 1..]
                .iter()
                .any(|t| t.role == Role::Operator);
            self.stack[stop + usize::from(next)].column + unit
        } else {
            0
        })
    }
}

fn following_symbol(after: &str) -> Symbol {
    if after.starts_with(">>") {
        return CloseBinary;
    }
    let end = after.bytes().take_while(u8::is_ascii_lowercase).count();
    if end > 0 {
        return Symbol::from_text(&after[..end]);
    }
    if after.starts_with('|') {
        let bars = after.bytes().take_while(|b| *b == b'|').count();
        return if bars == 1 {
            Bar
        } else if bars == 2 {
            DoubleBar
        } else {
            Other
        };
    }
    after.get(..1).map_or(Other, Symbol::from_text)
}

fn upper(ch: char) -> bool {
    matches!(ch, 'A'..='Z' | 'À'..='Ö' | 'Ø'..='Þ')
}

fn lower(ch: char) -> bool {
    matches!(ch, 'a'..='z' | 'ß'..='ö' | 'ø'..='ÿ')
}

fn alphanumeric(ch: char) -> bool {
    ascii_word(ch) || ch == '@' || upper(ch) || lower(ch)
}

fn numeric_tail(c: &mut Cursor<'_>) {
    let digit = |ch: char| ch.is_ascii_digit();
    c.take(digit);
    let integral = c.pos;
    if c.eat("#") {
        let from = c.pos;
        c.take(|ch| ch.is_ascii_alphanumeric());
        if c.pos == from {
            c.pos = integral;
        }
    } else if c.eat(".") {
        let from = c.pos;
        c.take(digit);
        if c.pos == from {
            c.pos = integral;
            return;
        }
        let fractional = c.pos;
        if c.eat("e") || c.eat("E") {
            let _ = c.eat("+") || c.eat("-");
            let from = c.pos;
            c.take(digit);
            if c.pos == from {
                c.pos = fractional;
            }
        }
    }
}
