//! LiveScript stream grammar (CodeMirror legacy mode, MIT).

use super::super::indentation::columns;
use super::{Cursor, Kind, ascii_word, ascii_word_prefix, js_space, line_end, whitespace};
use regex::Regex;
use std::sync::LazyLock;

static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^(?:0x[0-9a-fA-F][0-9a-fA-F_]*|(?:[2-9]|[12][0-9]|3[0-6])r[0-9a-zA-Z][0-9a-zA-Z_]*",
        r"|(?:[0-9][0-9_]*(?:\.[0-9][0-9_]*)?|\.[0-9][0-9_]*)(?:e[+-]?[0-9][0-9_]*)?[a-zA-Z0-9_$]*)",
    )).unwrap()
});

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Code,
    Key,
    Comment,
    Heregex,
    Quoted(char),
    Until(&'static str),
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct State {
    mode: Mode,
    tab_width: usize,
    row_indent: usize,
    last_indent: usize,
}

impl State {
    pub(super) fn new(tab_width: usize) -> Self {
        Self {
            mode: Mode::Code,
            tab_width: tab_width.max(1),
            row_indent: 0,
            last_indent: 0,
        }
    }

    pub(super) fn token(
        &mut self,
        c: &mut Cursor<'_>,
        position: Option<(usize, usize)>,
    ) -> Option<Kind> {
        let start = c.pos;
        if let Some((_, indent)) = position {
            self.row_indent = indent;
        } else if start == 0 {
            let indent = c.line.len() - c.line.trim_start_matches(js_space).len();
            self.row_indent = columns(&c.line[..indent], 0, self.tab_width);
        }
        let kind = match self.mode {
            Mode::Code => self.code(c),
            Mode::Key if c.peek().is_some_and(|ch| ".?@!".contains(ch)) => {
                c.take(|ch| ".?@!".contains(ch));
                Kind::OperatorKeyword
            }
            Mode::Key => {
                self.mode = Mode::Code;
                let len = identifier(c.rest());
                if len > 0 {
                    c.pos += len;
                    Kind::Word
                } else {
                    self.code(c)
                }
            }
            Mode::Comment => {
                if let Some(end) = before_break(c.rest()).find("*/") {
                    c.pos += end + 2;
                    self.mode = Mode::Code;
                    Kind::DocComment
                } else {
                    fallback(c, Kind::DocComment)
                }
            }
            Mode::Heregex => self.heregex(c),
            Mode::Quoted(quote) => self.quoted(c, quote),
            Mode::Until(delimiter) => {
                if let Some(end) = before_break(c.rest()).find(delimiter) {
                    c.pos += end + delimiter.len();
                    self.mode = Mode::Key;
                    Kind::String
                } else {
                    fallback(c, Kind::String)
                }
            }
        };

        let content = &c.line[start..c.pos];
        self.last_indent = self.row_indent + if adds_indent(content) { 2 } else { 0 };
        Some(kind)
    }

    fn code(&mut self, c: &mut Cursor<'_>) -> Kind {
        if c.eat("/*") {
            self.mode = Mode::Comment;
            return Kind::DocComment;
        }
        if c.peek() == Some('#') {
            c.pos += before_break(c.rest()).len();
            return Kind::Comment;
        }
        if let Some((len, kind)) = reserved(c.rest()) {
            c.pos += len;
            return kind;
        }
        let len = identifier(c.rest());
        if len > 0 {
            c.pos += len;
            let after = c.rest().trim_start_matches(js_space);
            if after
                .strip_prefix(':')
                .is_some_and(|rest| !rest.starts_with([':', '=']))
            {
                c.pos = c.line.len() - after.len() + 1;
            }
            return Kind::Word;
        }
        if c.eat("...") {
            return Kind::OperatorKeyword;
        }

        if c.peek().is_some_and(js_space) {
            whitespace(c);
            return if c.eat("?") {
                Kind::OperatorKeyword
            } else {
                Kind::Content
            };
        }
        if c.eat("..") || c.eat("::") || c.eat("@") {
            if c.line.as_bytes()[c.pos - 1] == b'@' {
                c.take(|ch| ch == '@');
            }
            self.mode = Mode::Key;
            return Kind::Global;
        }
        if c.eat(".") {
            whitespace(c);
            self.mode = Mode::Key;
            return Kind::OperatorKeyword;
        }
        if c.rest()
            .strip_prefix('\\')
            .is_some_and(|rest| rest.starts_with(|ch| !js_space(ch)))
        {
            c.next();
            c.next();
            c.take(|ch| !js_space(ch) && !",;)}]".contains(ch));
            return Kind::String;
        }
        if let Some(delimiter) = ["'''", "\"\"\""].into_iter().find(|d| c.eat(d)) {
            self.mode = Mode::Until(delimiter);
            return Kind::DocString;
        }
        if let Some(quote) = c.peek().filter(|&ch| matches!(ch, '\'' | '"' | '\u{60}')) {
            c.next();
            self.mode = Mode::Quoted(quote);
            return Kind::String;
        }
        if c.eat("<[") {
            self.mode = Mode::Until("]>");
            return Kind::String;
        }
        if c.eat("//") {
            self.mode = Mode::Heregex;
            return Kind::Regex;
        }
        if c.peek() == Some('/')
            && let Some(len) = regexp(c.rest())
        {
            c.pos += len;
            self.mode = Mode::Key;
            return Kind::Regex;
        }
        if c.peek().is_some_and(|ch| ch.is_ascii_digit()) && c.regex(&NUMBER) {
            return Kind::Number;
        }
        if let Some(ch) = c.peek().filter(|&ch| "(){}[]".contains(ch)) {
            c.next();
            if ")}]".contains(ch) {
                self.mode = Mode::Key;
            }
            return Kind::Bracket;
        }
        c.take(|ch| !js_space(ch));
        Kind::OperatorKeyword
    }

    fn heregex(&mut self, c: &mut Cursor<'_>) -> Kind {
        if let Some(end) = before_break(c.rest()).find("//") {
            c.pos += end + 2;
            c.pos += flags(c.rest(), true);
            self.mode = Mode::Code;
            return Kind::Regex;
        }
        let rest = c.rest().trim_start_matches(js_space);
        if let Some(rest) = rest.strip_prefix("#{") {
            c.pos = c.line.len() - rest.len();
            return Kind::Regex;
        }
        if whitespace(c) {
            if c.peek() == Some('#') {
                c.pos += before_break(c.rest()).len();
            }
            return Kind::Comment;
        }
        c.take(|ch| !js_space(ch));
        Kind::Regex
    }

    fn quoted(&mut self, c: &mut Cursor<'_>, quote: char) -> Kind {
        let mut chars = c.rest().char_indices();
        while let Some((offset, ch)) = chars.next() {
            if ch == quote {
                c.pos += offset + quote.len_utf8();
                self.mode = Mode::Key;
                return Kind::String;
            }
            if ch == '\\' && !chars.next().is_some_and(|(_, ch)| !line_end(ch)) {
                break;
            }
        }
        fallback(c, Kind::String)
    }

    pub(super) fn indent(&self) -> i32 {
        self.last_indent as i32
    }
}

fn before_break(text: &str) -> &str {
    text.split(line_end).next().unwrap_or_default()
}

fn fallback(c: &mut Cursor<'_>, kind: Kind) -> Kind {
    let len = before_break(c.rest()).len();
    if len > 0 {
        c.pos += len;
        kind
    } else {
        c.next();
        Kind::Error
    }
}

fn allowed_identifier(ch: char) -> bool {
    ch == '$'
        || ascii_word(ch)
        || !js_space(ch) && (('\u{aa}'..='\u{ffdc}').contains(&ch) || ch.len_utf16() == 2)
}

fn identifier(text: &str) -> usize {
    let mut chars = text.char_indices();
    let Some((_, head)) = chars
        .next()
        .filter(|&(_, ch)| !ch.is_ascii_digit() && allowed_identifier(ch))
    else {
        return 0;
    };
    let mut end = head.len_utf8();
    while let Some((offset, ch)) = chars.next() {
        if allowed_identifier(ch) {
            end = offset + ch.len_utf8();
        } else if ch == '-'
            && let Some((letter_at, _)) = chars.next().filter(|&(_, ch)| ch.is_ascii_alphabetic())
        {
            end = letter_at + 1;
        } else {
            break;
        }
    }
    end
}

fn permitted_ending(tail: &str) -> bool {
    !tail.starts_with(|ch| ascii_word(ch) || ch == '$')
        && !tail
            .strip_prefix('-')
            .is_some_and(|s| s.starts_with(|ch: char| ch.is_ascii_alphabetic()))
        && !tail
            .trim_start_matches(js_space)
            .strip_prefix(':')
            .is_some_and(|rest| !rest.starts_with([':', '=']))
}

fn reserved(text: &str) -> Option<(usize, Kind)> {
    let word = ascii_word_prefix(text);
    let len = word.len();
    let tail = &text[len..];

    if word == "typeof" && tail.strip_prefix('!').is_some_and(permitted_ending) {
        return Some((len + 1, Kind::Global));
    }
    if let Some(suffix) = match word {
        "import" => Some("all"),
        "for" => Some("own"),
        _ => None,
    } && tail.starts_with(js_space)
    {
        let part = tail.trim_start_matches(js_space);
        if let Some(rest) = part
            .strip_prefix(suffix)
            .filter(|rest| permitted_ending(rest))
        {
            return Some((text.len() - rest.len(), Kind::Global));
        }
    }

    if !permitted_ending(tail) {
        return None;
    }
    Some((
        len,
        match word {
            "this" | "throw" | "then" | "try" | "typeof" | "continue" | "const" | "case"
            | "catch" | "class" | "in" | "instanceof" | "import" | "implements" | "if" | "is"
            | "default" | "delete" | "debugger" | "do" | "for" | "finally" | "function"
            | "super" | "switch" | "else" | "extends" | "export" | "eval" | "and" | "arguments"
            | "new" | "not" | "unless" | "until" | "while" | "with" | "of" | "or" | "return"
            | "break" | "let" | "var" | "loop" => Kind::Global,
            "true" | "false" | "yes" | "no" | "on" | "off" | "null" | "void" | "undefined" => {
                Kind::Atom
            }
            "package" | "private" | "protected" | "public" | "interface" | "enum" | "static"
            | "yield" => Kind::Error,
            "RegExp" | "ReferenceError" | "RangeError" | "String" | "SyntaxError" | "Error"
            | "EvalError" | "Array" | "Boolean" | "Date" | "Function" | "Number" | "Object"
            | "TypeError" | "URIError" => Kind::Type,
            "isNaN" | "isFinite" | "parseInt" | "parseFloat" | "Math" | "JSON" | "encodeURI"
            | "decodeURI" | "encodeURIComponent" | "decodeURIComponent" => Kind::FunctionName,
            "that" | "til" | "to" | "from" | "fallthrough" | "it" | "by" | "e" => Kind::Meta,
            _ => return None,
        },
    ))
}

fn regexp(text: &str) -> Option<usize> {
    let mut class = false;
    let mut chars = text.char_indices().skip(1);
    while let Some((offset, ch)) = chars.next() {
        match ch {
            '\n' => return None,
            '\\' if !chars.next().is_some_and(|(_, ch)| !line_end(ch)) => return None,
            '[' => class = true,
            ']' if class => class = false,
            '/' if !class => return Some(offset + 1 + flags(&text[offset + 1..], false)),
            _ => {}
        }
    }
    None
}

fn flags(rest: &str, heregex: bool) -> usize {
    rest.chars()
        .take(4)
        .take_while(|&ch| "gimy$".contains(ch) || heregex && ch == '?')
        .count()
}

fn adds_indent(content: &str) -> bool {
    let text = content.trim_end_matches(js_space);
    if text.ends_with(['(', '{', '[', '=', ':']) || text.ends_with("->") || text.ends_with("~>") {
        return true;
    }
    if [
        "else", "export", "do", "default", "try", "then", "finally", "import", "const", "var",
        "let", "new",
    ]
    .into_iter()
    .any(|word| word_suffix(text, word))
    {
        return true;
    }
    if let Some(before) = text.strip_suffix("all")
        && word_suffix(before.trim_end_matches(js_space), "import")
    {
        return true;
    }
    text.match_indices("catch").any(|(at, word)| {
        let before = &text[..at];
        let tail = text[at + word.len()..].trim_start_matches(js_space);
        before.chars().next_back().is_none_or(|ch| !ascii_word(ch))
            && identifier(tail) == tail.len()
    })
}

fn word_suffix(text: &str, word: &str) -> bool {
    text.strip_suffix(word)
        .is_some_and(|before| before.chars().next_back().is_none_or(|ch| !ascii_word(ch)))
}
