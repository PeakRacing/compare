//! JavaScript tokens used by the CodeMirror Pug mode (MIT).

use super::super::{Cursor, Kind, ascii_word, js_space, whitespace};
use regex::Regex;
use std::sync::LazyLock;

mod parser;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Tag {
    #[default]
    Start,
    Character(char),
    Word,
    Atom,
    Number,
    String,
    Regex,
    Quasi,
    Spread,
    Operator,
    IncDec,
    Arrow,
    Comment,
    Meta,
    KeywordA,
    KeywordB,
    KeywordC,
    KeywordD,
    If,
    New,
    Debugger,
    Var,
    Function,
    Catch,
    For,
    Switch,
    Case,
    Default,
    This,
    Class,
    Import,
    Export,
    Async,
}

#[derive(Clone, Copy)]
struct Lexeme<'a> {
    tag: Tag,
    text: &'a str,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Code,
    String(char),
    Comment,
    Quasi,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct State {
    parser: parser::State,
    mode: Mode,
    previous: Tag,
    previous_raw: Tag,
    arrow_at: Option<usize>,
}

impl State {
    pub(super) fn checkpointable(&self) -> bool {
        self.parser.checkpointable()
    }

    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        let start = c.pos;
        if start == 0 {
            self.arrow_at = arrow_argument(c.line, start);
        }
        if self.mode != Mode::Comment && whitespace(c) {
            return None;
        }
        let (tag, mut style) = self.lex(c, start);
        if tag == Tag::Comment {
            self.previous_raw = tag;
            return style;
        }
        let text = &c.line[start..c.pos];
        self.previous_raw = tag;
        self.previous = if tag == Tag::Operator && matches!(text, "++" | "--") {
            Tag::IncDec
        } else {
            tag
        };
        let mut input = parser::Input {
            cursor: c,
            start,
            token: Lexeme { tag, text },
            style: &mut style,
            arrow_at: &mut self.arrow_at,
            mode: &mut self.mode,
            previous: &mut self.previous,
        };
        self.parser.token(&mut input);
        style
    }

    fn lex(&mut self, c: &mut Cursor<'_>, start: usize) -> (Tag, Option<Kind>) {
        match self.mode {
            Mode::Code => self.code(c, start),
            Mode::String(quote) => self.string(c, quote),
            Mode::Comment => self.comment(c),
            Mode::Quasi => self.quasi(c),
        }
    }

    fn code(&mut self, c: &mut Cursor<'_>, start: usize) -> (Tag, Option<Kind>) {
        let ch = c.next().expect("nonempty JavaScript token");
        match ch {
            '"' | '\'' => return self.string(c, ch),
            '.' if c.regex(&FRACTION) => return (Tag::Number, Some(Kind::Number)),
            '.' if c.eat("..") => return (Tag::Spread, Some(Kind::Directive)),
            '[' | ']' | '{' | '}' | '(' | ')' | ',' | ';' | ':' | '.' => {
                return (Tag::Character(ch), None);
            }
            '=' if c.eat(">") => return (Tag::Arrow, Some(Kind::Operator)),
            '0' if c.regex(&RADIX) => return (Tag::Number, Some(Kind::Number)),
            '0'..='9' => {
                c.regex(&DECIMAL);
                return (Tag::Number, Some(Kind::Number));
            }
            '/' if c.eat("*") => return self.comment(c),
            '/' if c.eat("/") => {
                c.end();
                return (Tag::Comment, Some(Kind::Comment));
            }
            '/' if self.expression_allowed(&c.line[..start]) => {
                regexp(c);
                return (Tag::Regex, Some(Kind::Value));
            }
            '/' => {
                c.eat("=");
                return (Tag::Operator, Some(Kind::Operator));
            }
            '\u{60}' => return self.quasi(c),
            '#' if c.rest().starts_with('!') => {
                c.end();
                return (Tag::Meta, Some(Kind::Directive));
            }
            '#' if c.peek().is_some_and(word) => {
                c.take(word);
                return (Tag::Word, Some(Kind::Member));
            }
            _ => {}
        }
        if ch == '<' && c.eat("!--")
            || ch == '-' && c.eat("->") && c.line[..start].chars().all(js_space)
        {
            c.end();
            return (Tag::Comment, Some(Kind::Comment));
        }
        if "+-*&%=<>!?|~^@".contains(ch) {
            if c.eat("=") {
                if matches!(ch, '!' | '=') {
                    c.eat("=");
                }
            } else if "<>*+-|&?".contains(ch) {
                if c.peek() == Some(ch) {
                    c.next();
                }
                if ch == '>' {
                    c.eat(">");
                }
            }
            if ch == '?' && c.eat(".") {
                return (Tag::Character('.'), None);
            }
            return (Tag::Operator, Some(Kind::Operator));
        }
        if word(ch) {
            c.take(word);
            if self.previous != Tag::Character('.') {
                let token = &c.line[start..c.pos];
                if let Some(tag) = keyword(token) {
                    return (
                        tag,
                        Some(if tag == Tag::Atom && token != "super" {
                            Kind::Atom
                        } else {
                            Kind::Global
                        }),
                    );
                }
                if token == "async" && async_argument(c.rest()) {
                    return (Tag::Async, Some(Kind::Global));
                }
            }
            return (Tag::Word, Some(Kind::Word));
        }
        // The legacy lexer retains the last token type on an unclassified
        // character. Keep that state local to each comparison document.
        (self.previous_raw, None)
    }

    fn expression_allowed(&self, before: &str) -> bool {
        matches!(
            self.previous,
            Tag::Start
                | Tag::Operator
                | Tag::KeywordB
                | Tag::KeywordC
                | Tag::KeywordD
                | Tag::Case
                | Tag::New
                | Tag::Export
                | Tag::Default
                | Tag::Spread
                | Tag::Arrow
                | Tag::Character('[' | '{' | '}' | '(' | ',' | ';' | ':')
        ) || self.previous == Tag::Quasi && before.trim_end_matches(js_space).ends_with('{')
    }

    fn string(&mut self, c: &mut Cursor<'_>, quote: char) -> (Tag, Option<Kind>) {
        let mut escaped = false;
        while let Some(ch) = c.next() {
            if ch == quote && !escaped {
                break;
            }
            escaped = !escaped && ch == '\\';
        }
        self.mode = if escaped {
            Mode::String(quote)
        } else {
            Mode::Code
        };
        (Tag::String, Some(Kind::String))
    }

    fn comment(&mut self, c: &mut Cursor<'_>) -> (Tag, Option<Kind>) {
        if let Some(end) = c.rest().find("*/") {
            c.pos += end + 2;
            self.mode = Mode::Code;
        } else {
            c.end();
            self.mode = Mode::Comment;
        }
        (Tag::Comment, Some(Kind::Comment))
    }

    fn quasi(&mut self, c: &mut Cursor<'_>) -> (Tag, Option<Kind>) {
        self.mode = Mode::Quasi;
        let mut escaped = false;
        while let Some(ch) = c.next() {
            if !escaped && (ch == '\u{60}' || ch == '$' && c.eat("{")) {
                self.mode = Mode::Code;
                break;
            }
            escaped = !escaped && ch == '\\';
        }
        (Tag::Quasi, Some(Kind::Value))
    }
}

fn word(ch: char) -> bool {
    ascii_word(ch) || ch == '$' || ch >= '\u{a1}'
}

fn async_argument(text: &str) -> bool {
    let mut tail = text.trim_start_matches(js_space);
    while let Some(comment) = tail.strip_prefix("/*") {
        let Some(end) = comment.find("*/") else {
            return false;
        };
        tail = comment[end + 2..].trim_start_matches(js_space);
    }
    tail.starts_with(|ch| ascii_word(ch) || matches!(ch, '[' | '('))
}

fn regexp(c: &mut Cursor<'_>) {
    let mut in_set = false;
    let mut escaped = false;
    while let Some(ch) = c.next() {
        if !escaped {
            match ch {
                '/' if !in_set => break,
                '[' => in_set = true,
                ']' => in_set = false,
                _ => {}
            }
        }
        escaped = !escaped && ch == '\\';
    }
    let tail = c.rest();
    let mut seen = 0u8;
    let mut len = 0;
    for value in tail.bytes() {
        let Some(bit) = b"gimyus".iter().position(|&flag| flag == value) else {
            break;
        };
        if seen & (1 << bit) != 0 {
            return;
        }
        seen |= 1 << bit;
        len += 1;
    }
    if !tail[len..].starts_with(ascii_word) {
        c.pos += len;
    }
}

fn keyword(text: &str) -> Option<Tag> {
    Some(match text {
        "if" => Tag::If,
        "while" | "with" => Tag::KeywordA,
        "else" | "do" | "try" | "finally" => Tag::KeywordB,
        "delete" | "void" | "throw" | "yield" | "extends" | "await" => Tag::KeywordC,
        "return" | "break" | "continue" => Tag::KeywordD,
        "in" | "typeof" | "instanceof" => Tag::Operator,
        "true" | "false" | "null" | "undefined" | "NaN" | "Infinity" | "super" => Tag::Atom,
        "new" => Tag::New,
        "debugger" => Tag::Debugger,
        "var" | "let" | "const" => Tag::Var,
        "function" => Tag::Function,
        "catch" => Tag::Catch,
        "for" => Tag::For,
        "switch" => Tag::Switch,
        "case" => Tag::Case,
        "default" => Tag::Default,
        "this" => Tag::This,
        "class" => Tag::Class,
        "import" => Tag::Import,
        "export" => Tag::Export,
        _ => return None,
    })
}

fn arrow_argument(line: &str, from: usize) -> Option<usize> {
    let mut at = from + line[from..].find("=>")?;
    let mut depth = 0;
    let mut found = false;
    while let Some((index, ch)) = line[..at].char_indices().next_back() {
        at = index;
        match ch {
            '(' | '[' | '{' if depth == 0 => {
                at += 1;
                break;
            }
            '(' | '[' | '{' => {
                depth -= 1;
                if depth == 0 {
                    found |= ch == '(';
                    break;
                }
            }
            ']' | '}' | ')' => depth += 1,
            '"' | '\'' | '/' | '\u{60}' => {
                at = line[..at]
                    .char_indices()
                    .rev()
                    .find_map(|(start, candidate)| {
                        (candidate == ch && !line[..start].ends_with('\\')).then_some(start)
                    })?;
            }
            _ if word(ch) => found = true,
            _ if found && depth == 0 => {
                at += ch.len_utf8();
                break;
            }
            _ => {}
        }
    }
    (found && depth == 0).then_some(at)
}

static FRACTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9][0-9_]*(?:[eE][+-]?[0-9_]+)?").unwrap());
static RADIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:x[0-9A-Fa-f_]+|o[0-7_]+|b[01_]+)n?").unwrap());
static DECIMAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9_]*(?:n|(?:\.[0-9_]*)?(?:[eE][+-]?[0-9_]+)?)?").unwrap());
