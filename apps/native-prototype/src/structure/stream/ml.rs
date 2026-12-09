//! Shared lexical state for the desktop OCaml, F# and Standard ML stream modes.
use super::{Cursor, Kind, js_space, word};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Dialect {
    OCaml,
    FSharp,
    StandardMl,
}

impl Dialect {
    pub(crate) fn for_extension(ext: &str) -> Option<Self> {
        if ["ml", "mli", "mll", "mly"]
            .iter()
            .any(|s| ext.eq_ignore_ascii_case(s))
        {
            Some(Self::OCaml)
        } else if ext.eq_ignore_ascii_case("fs") {
            Some(Self::FSharp)
        } else if ["sml", "fun", "smackspec"]
            .iter()
            .any(|s| ext.eq_ignore_ascii_case(s))
        {
            // The Tauri loader assigns .sig to ASCII Armor first.
            Some(Self::StandardMl)
        } else {
            None
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::OCaml => "OCaml",
            Self::FSharp => "F#",
            Self::StandardMl => "Standard ML",
        }
    }

    fn identifier(self, text: &str) -> Kind {
        use Dialect::*;
        match (self, text) {
            (
                _,
                "as" | "do" | "else" | "end" | "exception" | "fun" | "functor" | "if" | "in"
                | "include" | "let" | "of" | "open" | "rec" | "struct" | "then" | "type" | "val"
                | "while" | "with",
            ) => Kind::Global,
            (
                OCaml | FSharp,
                "assert" | "begin" | "class" | "constraint" | "done" | "downto" | "external"
                | "function" | "lazy" | "match" | "method" | "module" | "mutable" | "new"
                | "object" | "private" | "to" | "try" | "virtual" | "when",
            ) => Kind::Global,
            (OCaml | StandardMl, "and" | "sig") => Kind::Global,
            (OCaml, "initializer" | "nonrec" | "value") => Kind::Global,
            (
                FSharp,
                "abstract" | "base" | "default" | "delegate" | "downcast" | "elif" | "extern"
                | "finally" | "for" | "global" | "inherit" | "inline" | "interface" | "internal"
                | "member" | "namespace" | "null" | "override" | "public" | "return" | "select"
                | "static" | "upcast" | "use" | "void" | "yield" | "atomic" | "break" | "checked"
                | "component" | "const" | "constructor" | "continue" | "eager" | "event" | "fixed"
                | "mixin" | "parallel" | "process" | "protected" | "pure" | "sealed" | "tailcall"
                | "trait" | "volatile",
            ) => Kind::Global,
            (
                StandardMl,
                "abstype" | "andalso" | "case" | "datatype" | "fn" | "handle" | "infix" | "infixr"
                | "local" | "nonfix" | "op" | "orelse" | "raise" | "withtype" | "eqtype"
                | "sharing" | "signature" | "structure" | "where" | "true" | "false",
            ) => Kind::Global,
            (OCaml | FSharp, "List" | "raise" | "failwith" | "true" | "false") => Kind::Meta,
            (
                OCaml,
                "asr" | "land" | "lor" | "lsl" | "lsr" | "lxor" | "mod" | "or" | "raise_notrace"
                | "trace" | "exit" | "print_string" | "print_endline",
            ) => Kind::Meta,
            (OCaml, "int" | "float" | "bool" | "char" | "string" | "unit") => Kind::Atom,
            (FSharp | StandardMl, "int" | "string") => Kind::Meta,
            (FSharp, "Seq" | "Map" | "Set" | "Option" | "not") => Kind::Meta,
            (StandardMl, "real" | "char" | "bool") => Kind::Meta,
            _ => Kind::Word,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum State {
    #[default]
    Code,
    String,
    LongString,
    Comment(usize),
}

impl State {
    pub(super) fn token(&mut self, c: &mut Cursor<'_>, dialect: Dialect) -> Option<Kind> {
        if c.peek().is_some_and(js_space) {
            c.take(js_space);
            return None;
        }
        if *self == Self::Code {
            let start = c.pos;
            let ch = c.next()?;
            match ch {
                '"' => *self = Self::String,
                '{' if c.eat("|") => *self = Self::LongString,
                '(' if c.rest().starts_with('*') && !c.rest().starts_with("*)") => {
                    c.pos += 1;
                    *self = Self::Comment(1);
                }
                '/' if dialect != Dialect::OCaml && c.eat("/") => {
                    c.end();
                    return Some(Kind::Comment);
                }
                '~' | '?' | '`' => {
                    c.take(|ch| ch.is_ascii_alphanumeric() || ch == '_');
                    return Some(if ch == '`' {
                        Kind::Value
                    } else {
                        Kind::Property
                    });
                }
                '0'..='9' => {
                    number(c, ch);
                    return Some(Kind::Number);
                }
                '+' | '-' | '*' | '&' | '%' | '=' | '<' | '>' | '!' | '|' | '@' | '.' | ':' => {
                    return Some(Kind::Operator);
                }
                ch if word(ch) => {
                    c.take(word);
                    return Some(dialect.identifier(&c.line[start..c.pos]));
                }
                _ => return None,
            }
        }
        match *self {
            Self::String => {
                let mut escaped = false;
                while let Some(ch) = c.next() {
                    if ch == '"' && !escaped {
                        *self = Self::Code;
                        break;
                    }
                    escaped = ch == '\\' && !escaped;
                }
                Some(Kind::String)
            }
            Self::LongString => {
                if let Some(end) = c.rest().find("|}") {
                    c.pos += end + 2;
                    *self = Self::Code;
                } else {
                    c.end();
                }
                Some(Kind::String)
            }
            Self::Comment(mut depth) => {
                let mut previous = None;
                while let Some(ch) = c.next() {
                    match (previous, ch) {
                        (Some('('), '*') => depth += 1,
                        (Some('*'), ')') => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                    previous = Some(ch);
                }
                *self = if depth == 0 {
                    Self::Code
                } else {
                    Self::Comment(depth)
                };
                Some(Kind::Comment)
            }
            Self::Code => unreachable!(),
        }
    }
}

fn number(c: &mut Cursor<'_>, first: char) {
    // The desktop mode checks the binary and hex prefixes before the octal
    // or decimal tail. Preserve the token boundary even in unfinished numbers.
    if first == '0' {
        if c.eat("b") || c.eat("B") {
            c.take(|ch| matches!(ch, '0' | '1'));
        }
        if c.eat("x") || c.eat("X") {
            c.take(|ch| ch.is_ascii_hexdigit());
        }
        if c.eat("o") || c.eat("O") {
            c.take(|ch| matches!(ch, '0'..='7'));
            return;
        }
    }
    c.take(|ch| ch.is_ascii_digit() || ch == '_');
    if c.eat(".") {
        c.take(|ch| ch.is_ascii_digit());
    }
    if c.eat("e") || c.eat("E") {
        c.take(|ch| ch.is_ascii_digit() || matches!(ch, '+' | '-'));
    }
}
