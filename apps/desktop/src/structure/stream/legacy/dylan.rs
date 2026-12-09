//! Dylan stream grammar (CodeMirror legacy mode, MIT).

use super::{Cursor, Kind, ascii_word, whitespace};
use regex::Regex;
use std::sync::LazyLock;

static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^[+-]?(?:[0-9]*\.[0-9]*(?:[esdx][+-]?[0-9]+)?|[0-9]+(?:[esdx][+-]?[0-9]+)?)")
        .unwrap()
});
static SYMBOLS: LazyLock<[(Regex, Kind); 4]> = LazyLock::new(|| {
    [
        (r"^[-_a-zA-Z?!*@<>$%]+:", Kind::Atom),
        (r"^<[-_a-zA-Z?!*@<>$%]+>", Kind::Tag),
        (r"^\*[-_a-zA-Z?!*@<>$%]+\*", Kind::Meta),
        (r"^\$[-_a-zA-Z?!*@<>$%]+", Kind::Constant),
    ]
    .map(|(pattern, style)| (Regex::new(pattern).unwrap(), style))
});
static HASH_SYMBOL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(?:f|t|all-keys|include|key|next|rest)").unwrap());

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum State {
    #[default]
    Code,
    String(char),
    Comment,
}

impl State {
    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if whitespace(c) {
            return None;
        }
        match *self {
            Self::Code => self.code(c),
            Self::String(quote) => Some(self.string(c, quote)),
            Self::Comment => Some(self.comment(c)),
        }
    }

    fn code(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        let start = c.pos;
        let mut ch = c.peek()?;
        match ch {
            '"' | '\'' => {
                c.next();
                return Some(self.string(c, ch));
            }
            '/' if c.eat("/*") => return Some(self.comment(c)),
            '/' if c.eat("//") => {
                c.end();
                return Some(Kind::Comment);
            }
            ch if (ch.is_ascii_digit() || "+-.".contains(ch)) && c.regex(&NUMBER) => {
                return Some(Kind::Number);
            }
            '#' => {
                c.next();
                return Some(self.hash(c));
            }
            '~' => {
                c.next();
                if c.eat("=") {
                    c.eat("=");
                }
                return Some(Kind::Operator);
            }
            ':' => {
                c.next();
                ch = c.peek().unwrap_or('\0');
                if c.eat("=") {
                    return Some(Kind::Operator);
                }
                if c.eat(":") {
                    return Some(Kind::Punctuation);
                }
            }
            '[' | ']' | '(' | ')' | '{' | '}' => {
                c.next();
                return Some(Kind::Bracket);
            }
            ',' => {
                c.next();
                return Some(Kind::Punctuation);
            }
            _ if c.eat("end") => return Some(Kind::Global),
            _ => {}
        }
        for (pattern, kind) in &*SYMBOLS {
            if c.regex(pattern) {
                return Some(*kind);
            }
        }
        let rest = c.rest();
        if rest
            .strip_prefix("with-")
            .or_else(|| rest.strip_prefix("without-"))
            .is_some_and(|s| s.starts_with(symbol_char))
        {
            c.take(symbol_char);
            return None;
        }
        if "+-*/^=<>&|".contains(ch) {
            c.next();
            return Some(Kind::Operator);
        }
        if c.eat("define") {
            return Some(Kind::Definition);
        }
        c.take(|ch| ascii_word(ch) || ch == '-');
        let word = &c.line[start..c.pos];
        Some(match word {
            "module" | "library" | "macro" | "interface" | "C-struct" | "C-union"
            | "C-function" | "C-callable-wrapper" | "class" | "C-subtype" | "C-mapped-subtype"
            | "method" | "function" | "C-variable" | "C-address" | "constant" | "variable"
            | "generic" | "domain" | "C-pointer-type" | "table" => Kind::Definition,
            "if" | "block" | "begin" | "case" | "for" | "select" | "when" | "unless" | "until"
            | "while" | "iterate" | "profiling" | "dynamic-bind" | "finally" | "exception"
            | "cleanup" | "else" | "elseif" | "afterwards" | "above" | "below" | "by" | "from"
            | "handler" | "in" | "instance" | "let" | "local" | "otherwise" | "slot"
            | "subclass" | "then" | "to" | "keyed-by" | "virtual" => Kind::Global,
            "signal" | "error" | "cerror" | "break" | "check-type" | "abort" => Kind::Meta,
            _ if word.starts_with(symbol_char) => Kind::Word,
            _ => {
                c.next();
                Kind::Meta
            }
        })
    }

    fn hash(&mut self, c: &mut Cursor<'_>) -> Kind {
        match c.peek() {
            Some('"') => {
                c.next();
                self.string(c, '"')
            }
            Some('b' | 'o' | 'x') => {
                let radix = c.next().unwrap();
                c.take(|ch| match radix {
                    'b' => matches!(ch, '0' | '1'),
                    'o' => matches!(ch, '0'..='7'),
                    _ => ch.is_ascii_hexdigit(),
                });
                Kind::Number
            }
            Some('#') => {
                c.next();
                Kind::Punctuation
            }
            Some('[' | '(') => {
                c.next();
                Kind::Bracket
            }
            _ if c.regex(&HASH_SYMBOL) => Kind::Atom,
            _ => {
                c.take(|ch| ch.is_ascii_alphabetic() || ch == '-');
                Kind::Error
            }
        }
    }

    fn comment(&mut self, c: &mut Cursor<'_>) -> Kind {
        let mut previous = None;
        let mut depth = 0;
        while let Some(ch) = c.next() {
            if ch == '/' && previous == Some('*') {
                if depth == 0 {
                    *self = Self::Code;
                    return Kind::Comment;
                }
                depth -= 1;
            } else if ch == '*' && previous == Some('/') {
                depth += 1;
            }
            previous = Some(ch);
        }
        // The pinned mode counts nested pairs within each source line.
        *self = Self::Comment;
        Kind::Comment
    }

    fn string(&mut self, c: &mut Cursor<'_>, quote: char) -> Kind {
        let mut escaped = false;
        while let Some(ch) = c.next() {
            if ch == quote && !escaped {
                break;
            }
            escaped = !escaped && ch == '\\';
        }
        *self = if escaped {
            Self::String(quote)
        } else {
            Self::Code
        };
        Kind::String
    }
}

fn symbol_char(ch: char) -> bool {
    ch.is_ascii_alphabetic() || "-_?!*@<>$%".contains(ch)
}
