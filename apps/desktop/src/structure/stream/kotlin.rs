//! CodeMirror's C-like Kotlin stream rules (MIT), including the Kotlin hooks.
use super::{Cursor, Kind, js_space, word};
use regex::Regex;
use std::sync::LazyLock;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Code,
    Comment(usize),
    Character,
    String {
        triple: bool,
    },
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Previous {
    #[default]
    Other,
    Punctuation(char),
    Definition,
    Variable,
    Operator,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct State {
    mode: Mode,
    pub(super) previous: Previous,
}

static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:0x[a-f0-9_]+|0b[01_]+|(?:[0-9_]+(?:\.[0-9]+)?|\.[0-9]+)(?:e[-+]?[0-9_]+)?)(?:ul?|l|f)?").unwrap()
});

impl State {
    pub(super) fn at_base(self) -> bool {
        self.mode == Mode::Code
    }

    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if c.peek().is_some_and(js_space) {
            c.take(js_space);
            return None;
        }
        let start = c.pos;
        let mut definition = false;
        let mut punctuation = None;
        let kind = if self.at_base() {
            let ch = c.next()?;
            match ch {
                '@' => {
                    c.take(|v| v.is_ascii_alphanumeric() || "_$".contains(v));
                    return Some(Kind::Meta);
                }
                '/' if c.eat("/") => {
                    c.end();
                    return Some(Kind::Comment);
                }
                '/' if c.eat("*") => {
                    self.mode = Mode::Comment(1);
                    return Some(self.continued(c));
                }
                '"' | '\'' => {
                    self.mode = if ch == '\'' {
                        Mode::Character
                    } else {
                        Mode::String {
                            triple: c.eat("\"\""),
                        }
                    };
                    Some(self.continued(c))
                }
                '*' => Some(if self.previous == Previous::Punctuation('.') {
                    Kind::Word
                } else {
                    Kind::Operator
                }),
                _ => {
                    if ch.is_ascii_digit() || ch == '.' {
                        c.pos = start;
                        if c.regex(&NUMBER) {
                            self.previous = Previous::Other;
                            return Some(Kind::Number);
                        }
                        c.next();
                    }
                    if "[]{}(),;:.".contains(ch) {
                        punctuation = Some(ch);
                        None
                    } else if operator(ch) {
                        while c.peek().is_some_and(operator)
                            && !c.rest().starts_with("//")
                            && !c.rest().starts_with("/*")
                        {
                            c.next();
                        }
                        Some(Kind::Operator)
                    } else {
                        c.take(|v| word(v) || v == '$');
                        let style = match &c.line[start..c.pos] {
                            "class" | "val" | "var" | "object" | "interface" | "fun" => {
                                definition = true;
                                Kind::Global
                            }
                            "package" | "as" | "typealias" | "this" | "super" | "operator"
                            | "for" | "is" | "in" | "This" | "throw" | "return" | "annotation"
                            | "break" | "continue" | "if" | "else" | "while" | "do" | "try"
                            | "when" | "file" | "import" | "where" | "by" | "get" | "set"
                            | "abstract" | "enum" | "open" | "inner" | "override" | "private"
                            | "public" | "internal" | "protected" | "catch" | "finally" | "out"
                            | "final" | "vararg" | "reified" | "dynamic" | "companion"
                            | "constructor" | "init" | "sealed" | "field" | "property"
                            | "receiver" | "param" | "sparam" | "lateinit" | "data" | "inline"
                            | "noinline" | "tailrec" | "external" | "crossinline" | "const"
                            | "infix" | "suspend" | "actual" | "expect" | "setparam" => {
                                Kind::Global
                            }
                            "Boolean"
                            | "Byte"
                            | "Character"
                            | "CharSequence"
                            | "Class"
                            | "ClassLoader"
                            | "Cloneable"
                            | "Comparable"
                            | "Compiler"
                            | "Double"
                            | "Exception"
                            | "Float"
                            | "Integer"
                            | "Long"
                            | "Math"
                            | "Number"
                            | "Object"
                            | "Package"
                            | "Pair"
                            | "Process"
                            | "Runtime"
                            | "Runnable"
                            | "SecurityManager"
                            | "Short"
                            | "StackTraceElement"
                            | "StrictMath"
                            | "String"
                            | "StringBuffer"
                            | "System"
                            | "Thread"
                            | "ThreadGroup"
                            | "ThreadLocal"
                            | "Throwable"
                            | "Triple"
                            | "Void"
                            | "Annotation"
                            | "Any"
                            | "BooleanArray"
                            | "ByteArray"
                            | "Char"
                            | "CharArray"
                            | "DeprecationLevel"
                            | "DoubleArray"
                            | "Enum"
                            | "FloatArray"
                            | "Function"
                            | "Int"
                            | "IntArray"
                            | "Lazy"
                            | "LazyThreadSafetyMode"
                            | "LongArray"
                            | "Nothing"
                            | "ShortArray"
                            | "Unit" => Kind::Value,
                            "true" | "false" | "null" => Kind::Atom,
                            _ => Kind::Word,
                        };
                        Some(style)
                    }
                }
            }
        } else {
            let k = self.continued(c);
            if k == Kind::Comment {
                return Some(k);
            }
            Some(k)
        };
        let kind = if kind == Some(Kind::Word) && self.previous == Previous::Definition {
            Some(Kind::Property)
        } else {
            kind
        };
        self.previous = match kind {
            Some(Kind::Property) => Previous::Definition,
            _ if definition => Previous::Definition,
            Some(Kind::Word) => Previous::Variable,
            Some(Kind::Operator) => Previous::Operator,
            _ => punctuation.map_or(Previous::Other, Previous::Punctuation),
        };
        kind
    }

    fn continued(&mut self, c: &mut Cursor<'_>) -> Kind {
        if let Mode::Comment(mut depth) = self.mode {
            while let Some(ch) = c.next() {
                if ch == '/' && c.eat("*") {
                    depth += 1;
                } else if ch == '*' && c.eat("/") {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
            }
            self.mode = if depth == 0 {
                Mode::Code
            } else {
                Mode::Comment(depth)
            };
            return Kind::Comment;
        }
        let triple = self.mode == (Mode::String { triple: true });
        let character = self.mode == Mode::Character;
        let mut escaped = false;
        let mut may_have_closing_brace = true;
        while let Some(ch) = c.next() {
            if !escaped
                && (character && ch == '\''
                    || !character && ch == '"' && (!triple || c.eat("\"\"")))
            {
                self.mode = Mode::Code;
                break;
            }
            if !character && !escaped && ch == '$' && c.eat("{") && may_have_closing_brace {
                if let Some(close) = c.rest().find('}') {
                    c.pos += close;
                } else {
                    may_have_closing_brace = false;
                }
            }
            escaped = !triple && !escaped && ch == '\\';
        }
        if !triple && !character {
            self.mode = Mode::Code;
        }
        Kind::String
    }
}

fn operator(ch: char) -> bool {
    "+-*&%=<>!?|/".contains(ch)
}
