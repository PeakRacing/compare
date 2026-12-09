//! Julia stream grammar (CodeMirror legacy mode, MIT).

use super::{Cursor, Kind, ascii_word, js_space, line_end, whitespace};
use regex::Regex;
use std::sync::LazyLock;

static OPERATORS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:[<>]:|[<>=]=|[!=]==|<<=?|>>>?=?|=>?|--?>|<--[-\x3e]?|//|[\\%*+\-<>!/^|&÷⊻]=?|[?$~:]|[×∈∉∋∌∘√∛∩∪≠≤≥⊆⊈⊊⋅])").unwrap()
});
static ASCII_OPERATORS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:[<>]:|[<>=]=|<<=?|>>>?=?|=>|--?>|<--[-\x3e]?|//|\.{2,3}|[.\\%*+\-<>!/^|&]=?|[?$~:])",
    )
    .unwrap()
});
static RADIX_PREFIXES: LazyLock<[Regex; 4]> = LazyLock::new(|| {
    [
        r"(?i)^0x\.[0-9a-f_]+p[+-]?[_0-9]+",
        r"(?i)^0x[0-9a-f_]+",
        r"(?i)^0b[01_]+",
        r"(?i)^0o[0-7_]+",
    ]
    .map(|pattern| Regex::new(pattern).unwrap())
});
static ESCAPED_CHAR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^\\(?:[0-7]{1,3}|x[0-9A-Fa-f]{1,2}|[abefnrtv0%?'"\\])'"#).unwrap()
});

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Code,
    Comment,
    Annotation,
    Character,
    String(&'static str),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Last {
    #[default]
    Other,
    End,
    Definition,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct State {
    mode: Mode,
    scopes: Vec<char>,
    arrays: usize,
    generators: usize,
    comments: usize,
    parameters: usize,
    last: Last,
    leaving_expression: bool,
    defining: bool,
}

impl State {
    pub(super) fn checkpointable(&self) -> bool {
        self.scopes.len() <= 64
    }

    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        let start = c.pos;
        while !c.rest().is_empty() {
            let style = match self.mode {
                Mode::Code => self.code(c),
                Mode::Comment => Some(self.comment(c)),
                Mode::Annotation => Some(self.annotation(c)),
                Mode::Character => Some(self.character(c)),
                Mode::String(delimiter) => Some(self.string(c, delimiter)),
            };
            if c.pos > start {
                if style.is_some() {
                    self.last = match &c.line[start..c.pos] {
                        "end" => Last::End,
                        "function" | "macro" | "type" | "struct" | "immutable" => Last::Definition,
                        _ => Last::Other,
                    };
                }
                return style;
            }
        }
        None
    }

    fn code(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if c.rest().starts_with("#=") {
            self.mode = Mode::Comment;
            return Some(self.comment(c));
        }

        let leaving = std::mem::take(&mut self.leaving_expression) && c.pos > 0;
        if leaving && c.eat("'") {
            c.take(|ch| ch == '\'');
            return Some(Kind::Operator);
        }
        if c.eat(".") {
            if c.eat("...") {
                c.take(|ch| ch == '.');
                return Some(Kind::Error);
            }
            let _ = c.eat("..") || c.eat(".");
            return Some(Kind::Operator);
        }
        if whitespace(c) {
            return None;
        }
        let ch = c.peek()?;
        if ch == '#' {
            c.end();
            return Some(Kind::Comment);
        }

        self.track_delimiter(ch);
        if self.arrays > 0 {
            if self.last == Last::End && c.eat(":") {
                return Some(Kind::Operator);
            }
            if c.eat("end") {
                return Some(Kind::Number);
            }
        }

        let word = word_at(c.rest());
        if matches!(
            word,
            "begin"
                | "function"
                | "type"
                | "struct"
                | "immutable"
                | "let"
                | "macro"
                | "for"
                | "while"
                | "quote"
                | "if"
                | "else"
                | "elseif"
                | "try"
                | "finally"
                | "catch"
                | "do"
        ) {
            self.scopes.push(' ');
        }
        if matches!(word, "end" | "else" | "elseif" | "catch" | "finally") {
            self.scopes.pop();
        }

        if c.rest()
            .strip_prefix("::")
            .is_some_and(|tail| !tail.starts_with([':', '$']))
        {
            c.pos += 2;
            self.mode = Mode::Annotation;
            return Some(self.annotation(c));
        }
        if ch == ':' && !leaving && prefixed_atom(c, ':') {
            return Some(Kind::Meta);
        }
        if c.regex(&OPERATORS) || matches!(word, "in" | "isa") && text_operator(c, word.len()) {
            return Some(Kind::Operator);
        }
        if ch.is_ascii_digit() {
            number(c);
            self.leaving_expression = true;
            return Some(Kind::Number);
        }
        if c.eat("'") {
            self.mode = Mode::Character;
            return Some(self.character(c));
        }
        if let Some(delimiter) = string_prefix(c, ch) {
            self.mode = Mode::String(delimiter);
            return Some(self.string(c, delimiter));
        }
        if ch == '@' && prefixed_atom(c, '@') {
            return Some(Kind::Directive);
        }
        if ";,()[]{}".contains(ch) {
            c.next();
            return None;
        }
        if matches!(
            word,
            "if" | "else"
                | "elseif"
                | "while"
                | "for"
                | "begin"
                | "let"
                | "end"
                | "do"
                | "try"
                | "catch"
                | "finally"
                | "return"
                | "break"
                | "continue"
                | "global"
                | "local"
                | "const"
                | "export"
                | "import"
                | "importall"
                | "using"
                | "function"
                | "where"
                | "macro"
                | "module"
                | "baremodule"
                | "struct"
                | "type"
                | "mutable"
                | "immutable"
                | "quote"
                | "typealias"
                | "abstract"
                | "primitive"
                | "bitstype"
        ) {
            c.pos += word.len();
            return Some(Kind::Global);
        }
        if matches!(word, "true" | "false" | "nothing" | "NaN" | "Inf") {
            c.pos += word.len();
            return Some(Kind::Meta);
        }
        c.next();
        if identifier_start(ch) {
            c.take(|ch| (ascii_word(ch) || ch >= '\u{a1}') && ch != '∘');
            c.take(|ch| ch == '!');
            if self.defining || self.last == Last::Definition {
                self.defining = c.peek() == Some('.');
                return Some(if self.defining {
                    Kind::Word
                } else {
                    Kind::Definition
                });
            }
            self.leaving_expression = true;
            Some(Kind::Word)
        } else {
            Some(Kind::Error)
        }
    }

    fn track_delimiter(&mut self, ch: char) {
        match ch {
            '[' => {
                self.scopes.push('[');
                self.arrays += 1;
            }
            '(' => {
                self.scopes.push('(');
                self.generators += 1;
            }
            ']' if self.arrays > 0 => {
                self.arrays -= 1;
                self.close('[');
            }
            ')' if self.generators > 0 => {
                self.generators -= 1;
                self.close('(');
            }
            _ => {}
        }
    }

    fn close(&mut self, opener: char) {
        let end = self
            .scopes
            .iter()
            .rposition(|&ch| ch == opener)
            .unwrap_or(0);
        self.scopes.truncate(end);
        self.leaving_expression = true;
    }

    fn annotation(&mut self, c: &mut Cursor<'_>) -> Kind {
        c.take(|ch| !js_space(ch) && !",;{}()=".contains(ch));
        if c.eat("{") {
            self.parameters += 1;
        } else if c.eat("}") {
            self.parameters = self.parameters.saturating_sub(1);
        }
        if self.parameters == 0 {
            self.mode = Mode::Code;
        } else {
            let before_break = c.rest().split(line_end).next().unwrap_or_default();
            if let Some(end) = before_break.find(['{', '}']) {
                c.pos += end;
            } else {
                c.next();
            }
        }
        Kind::Meta
    }

    fn comment(&mut self, c: &mut Cursor<'_>) -> Kind {
        if c.eat("#=") {
            self.comments += 1;
        }
        let before_break = c.rest().split(line_end).next().unwrap_or_default();
        let marker = match (before_break.find("#="), before_break.find("=#")) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        if let Some(marker) = marker {
            c.pos += marker;
        } else {
            c.end();
        }
        if c.eat("=#") {
            self.comments -= 1;
            if self.comments == 0 {
                self.mode = Mode::Code;
            }
        }
        Kind::Comment
    }

    fn character(&mut self, c: &mut Cursor<'_>) -> Kind {
        let plain = c
            .peek()
            .filter(|&ch| ch != '\'' && ch != '\\')
            .map(char::len_utf8);
        let valid = if c.regex(&ESCAPED_CHAR) {
            true
        } else if let Some(size) = plain.filter(|&n| c.rest()[n..].starts_with('\'')) {
            c.pos += size + 1;
            true
        } else if let Some((size, value)) = unicode_escape(c.rest(), 1, 4, true) {
            c.pos += size;
            (value <= 0xd7ff || value >= 0xe000) && c.eat("'")
        } else if let Some((size, value)) = unicode_escape(c.rest(), 5, 8, false) {
            c.pos += size;
            value <= 0x10ffff && c.eat("'")
        } else {
            false
        };
        if valid {
            self.leaving_expression = true;
            self.mode = Mode::Code;
            return Kind::String;
        }
        if let Some(end) = c.rest().find('\'').filter(|&end| end > 0) {
            c.pos += end + 1;
            self.mode = Mode::Code;
        } else {
            c.end();
        }
        Kind::Error
    }

    fn string(&mut self, c: &mut Cursor<'_>, delimiter: &str) -> Kind {
        if c.eat("\\") {
            c.next();
        } else if c.eat(delimiter) {
            self.mode = Mode::Code;
            self.leaving_expression = true;
            return Kind::String;
        } else if matches!(c.peek(), Some('"' | '\u{60}')) {
            c.next();
        }
        c.take(|ch| !matches!(ch, '\\' | '"' | '\u{60}'));
        Kind::String
    }

    pub(super) fn indent(&self, after: &str, unit: i32) -> i32 {
        let closing = matches!(after, "]" | ")")
            || matches!(word_at(after), "end" | "catch")
            || after.starts_with("else")
            || after.starts_with("finally");
        (self.scopes.len() as i32 - i32::from(closing)) * unit
    }
}

fn word_at(text: &str) -> &str {
    let len = text
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
        .count();
    &text[..len]
}

fn text_operator(c: &mut Cursor<'_>, len: usize) -> bool {
    let rest = &c.rest()[len..];
    if rest.starts_with('(') || rest.starts_with(".(") {
        false
    } else {
        c.pos += len;
        true
    }
}

fn identifier_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_' || (ch >= '\u{a1}' && ch != '∘')
}

fn prefixed_atom(c: &mut Cursor<'_>, prefix: char) -> bool {
    let rest = &c.rest()[prefix.len_utf8()..];
    if rest.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_' || ch >= '\u{a1}') {
        c.next();
        c.take(|ch| ascii_word(ch) || ch >= '\u{a1}');
        c.take(|ch| ch == '!');
        return true;
    }
    let start = c.pos;
    c.next();
    if c.regex(&ASCII_OPERATORS) {
        true
    } else {
        c.pos = start;
        false
    }
}

fn string_prefix(c: &mut Cursor<'_>, ch: char) -> Option<&'static str> {
    if ch == '\u{60}' {
        c.next();
        return Some("\u{60}");
    }
    let prefix = c
        .rest()
        .trim_start_matches(|ch: char| ch.is_ascii_alphabetic() || ch == '_' || ch >= '\u{a1}');
    if !prefix.starts_with('"') {
        return None;
    }
    c.pos = c.line.len() - prefix.len();
    if c.eat("\"\"\"") {
        Some("\"\"\"")
    } else {
        c.next();
        Some("\"")
    }
}

fn unicode_escape(tail: &str, min: usize, max: usize, ignore_case: bool) -> Option<(usize, u32)> {
    let hex = if ignore_case {
        tail.strip_prefix("\\u")
            .or_else(|| tail.strip_prefix("\\U"))?
    } else {
        tail.strip_prefix("\\U")?
    };
    let len = hex
        .bytes()
        .take(max)
        .take_while(u8::is_ascii_hexdigit)
        .count();
    (len >= min && hex[len..].starts_with('\''))
        .then(|| (len + 2, u32::from_str_radix(&hex[..len], 16).unwrap()))
}

fn digit_or_separator(ch: char) -> bool {
    ch.is_ascii_digit() || ch == '_'
}

fn number(c: &mut Cursor<'_>) {
    if c.peek() == Some('0') {
        for prefix in &*RADIX_PREFIXES {
            c.regex(prefix);
        }
    }

    let start = c.pos;
    if c.peek().is_some_and(|ch| ch.is_ascii_digit()) {
        c.take(digit_or_separator);
    }
    if c.rest().starts_with('.') && !c.rest().starts_with("..") {
        c.next();
        if c.peek().is_some_and(|ch| ch.is_ascii_digit()) {
            c.take(digit_or_separator);
        }
    } else {
        c.pos = start;
    }
    exponent(c, true);
    if c.peek().is_some_and(|ch| ch.is_ascii_digit()) {
        c.take(digit_or_separator);
        exponent(c, false);
    }
    if c.rest().starts_with("im") && !c.rest()[2..].starts_with(ascii_word) {
        c.pos += 2;
    }
}

fn exponent(c: &mut Cursor<'_>, allow_float_suffix: bool) {
    let start = c.pos;
    if c.peek()
        .is_some_and(|ch| matches!(ch, 'e' | 'E') || allow_float_suffix && matches!(ch, 'f' | 'F'))
    {
        c.next();
        let _ = c.eat("-") || c.eat("+");
        let digits = c.pos;
        c.take(|ch| ch.is_ascii_digit() || allow_float_suffix && ch == '_');
        if c.pos == digits {
            c.pos = start;
        }
    }
}
