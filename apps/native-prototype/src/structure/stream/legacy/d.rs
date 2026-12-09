//! D stream grammar, following the pinned CodeMirror legacy mode (MIT).

use super::{Cursor, Kind, ascii_word, whitespace};
use std::{collections::HashSet, sync::LazyLock};

static BLOCKS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "body catch class do else enum for foreach foreach_reverse if in interface mixin out scope
     struct switch try union unittest version while with"
        .split_ascii_whitespace()
        .collect()
});
static KEYWORDS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "abstract alias align asm assert auto break case cast cdouble cent cfloat const continue
     debug default delegate delete deprecated export extern final finally function goto immutable
     import inout invariant is lazy macro module new nothrow override package pragma private
     protected public pure ref return shared short static super synchronized template this
     throw typedef typeid typeof volatile __FILE__ __LINE__ __gshared __traits __vector __parameters"
        .split_ascii_whitespace()
        .collect()
});
static BUILTINS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "bool byte char creal dchar double float idouble ifloat int ireal long real short ubyte
     ucent uint ulong ushort wchar wstring void size_t sizediff_t"
        .split_ascii_whitespace()
        .collect()
});

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(in super::super) enum State {
    #[default]
    Code,
    Comment(char),
    Quoted(char),
}

#[derive(Clone, Copy)]
pub(in super::super) enum Form {
    Ignored,
    Ordinary,
    BlockKeyword,
    Punctuation(char),
}

impl State {
    pub(in super::super) fn at_base(self) -> bool {
        self == Self::Code
    }

    pub(in super::super) fn token(&mut self, c: &mut Cursor<'_>) -> (Option<Kind>, Form) {
        if whitespace(c) {
            return (None, Form::Ignored);
        }
        let kind = match *self {
            Self::Comment(marker) => return self.comment(c, marker),
            Self::Quoted(quote) => self.quoted(c, quote),
            Self::Code => {
                let start = c.pos;
                let Some(ch) = c.next() else {
                    return (None, Form::Ignored);
                };
                match ch {
                    '"' | '\'' | '`' => self.quoted(c, ch),
                    '@' => {
                        c.take(|v| ascii_word(v) || v == '$');
                        return (Some(Kind::Directive), Form::Ignored);
                    }
                    '[' | ']' | '{' | '}' | '(' | ')' | ',' | ';' | ':' | '.' => {
                        return (None, Form::Punctuation(ch));
                    }
                    '0'..='9' => {
                        c.take(|v| ascii_word(v) || v == '.');
                        Kind::Number
                    }
                    '/' if c.eat("+") => return self.comment(c, '+'),
                    '/' if c.eat("*") => return self.comment(c, '*'),
                    '/' if c.eat("/") => {
                        c.end();
                        return (Some(Kind::Comment), Form::Ignored);
                    }
                    ch if operator(ch) => {
                        c.take(operator);
                        Kind::Operator
                    }
                    _ => {
                        c.take(|v| super::super::word(v) || v == '$');
                        let value = &c.line[start..c.pos];
                        if BLOCKS.contains(value) {
                            return (Some(Kind::Global), Form::BlockKeyword);
                        }
                        if KEYWORDS.contains(value) {
                            Kind::Global
                        } else if BUILTINS.contains(value) {
                            Kind::Meta
                        } else if matches!(
                            value,
                            "exit" | "failure" | "success" | "true" | "false" | "null"
                        ) {
                            Kind::Atom
                        } else {
                            Kind::Word
                        }
                    }
                }
            }
        };
        (Some(kind), Form::Ordinary)
    }

    fn comment(&mut self, c: &mut Cursor<'_>, marker: char) -> (Option<Kind>, Form) {
        let close = if marker == '+' { "+/" } else { "*/" };
        if let Some(at) = c.rest().find(close) {
            c.pos += at + close.len();
            *self = Self::Code;
        } else {
            c.end();
            *self = Self::Comment(marker);
        }
        (Some(Kind::Comment), Form::Ignored)
    }

    fn quoted(&mut self, c: &mut Cursor<'_>, quote: char) -> Kind {
        let mut escaped = false;
        while let Some(ch) = c.next() {
            if ch == quote && !escaped {
                *self = Self::Code;
                return Kind::String;
            }
            escaped = ch == '\\' && !escaped;
        }
        *self = if escaped {
            Self::Quoted(quote)
        } else {
            Self::Code
        };
        Kind::String
    }
}

fn operator(ch: char) -> bool {
    "+-*&%=<>!?|/".contains(ch)
}
