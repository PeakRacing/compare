use super::{Cursor, Kind, ascii_word, js_space, whitespace};
use regex::Regex;
use std::sync::LazyLock;

static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    // Integer alternatives take precedence even at the start of a float.
    Regex::new(concat!(
        r"^-?(?:[1-9][0-9]*|0[Xx][0-9A-Fa-f]+|0[0-7]*|",
        r"(?:[0-9]+\.[0-9]*|[0-9]*\.[0-9]+)(?:[Ee][+-]?[0-9]+)?|[0-9]+[Ee][+-]?[0-9]+)"
    ))
    .unwrap()
});
static COMMENT_END: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[^\r\n\u{2028}\u{2029}]*?\*/").unwrap());
static NEXT_TOKEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[\s\u{feff}]*([^\r\n\u{2028}\u{2029}]+?)(?-u:\b)").unwrap());

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct State {
    comment: bool,
    type_as_identifier: bool,
    start_definition: bool,
    end_definition: bool,
}

impl State {
    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        let start = c.pos;
        let kind = self.read(c)?;
        let word = &c.line[start..c.pos];
        self.type_as_identifier = matches!(word, ":" | "implements");
        self.start_definition = kind == Kind::Global
            && matches!(word, "callback" | "dictionary" | "enum" | "interface");
        self.end_definition |= kind == Kind::Global && word == "typedef";
        Some(kind)
    }

    fn read(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if whitespace(c) {
            return None;
        }
        if self.comment {
            self.comment = !c.regex(&COMMENT_END);
            if self.comment {
                c.end();
            }
            return Some(Kind::Comment);
        }
        if c.eat("/*") {
            self.comment = !c.regex(&COMMENT_END);
            if self.comment {
                c.take(|v| !matches!(v, '\r' | '\n' | '\u{2028}' | '\u{2029}'));
            }
            return Some(Kind::Comment);
        }
        if c.eat("//") {
            c.end();
            return Some(Kind::Comment);
        }
        let rest = c.rest();
        if rest.starts_with(|v: char| v.is_ascii_digit() || v == '-' || v == '.')
            && c.regex(&NUMBER)
        {
            return Some(Kind::Number);
        }
        if let Some(tail) = rest.strip_prefix('"')
            && let Some(end) = tail.find('"')
        {
            c.pos += end + 2;
            return Some(Kind::String);
        }
        let identifier = rest.strip_prefix('_').unwrap_or(rest);
        if identifier.starts_with(|v: char| v.is_ascii_alphabetic()) {
            let size = rest
                .bytes()
                .take_while(|&b| ascii_word(b.into()) || b == b'-')
                .count();
            let head_size = rest.bytes().take_while(|&b| ascii_word(b.into())).count();
            if self.start_definition {
                c.pos += size;
                return Some(Kind::Definition);
            }
            if self.end_definition && rest[size..].trim_start_matches(js_space).starts_with(';') {
                self.end_definition = false;
                c.pos += size;
                return Some(Kind::Definition);
            }
            let word = &rest[..head_size];
            if let Some(kind) = word_kind(word) {
                c.pos += head_size;
                return Some(if kind == Kind::Type && self.used_as_identifier(c.rest()) {
                    Kind::Meta
                } else {
                    kind
                });
            }
            c.pos += size;
            return Some(Kind::Word);
        }
        c.next()
            .filter(|&v| ":<=>?".contains(v))
            .map(|_| Kind::Operator)
    }

    fn used_as_identifier(&self, tail: &str) -> bool {
        self.type_as_identifier
            || NEXT_TOKEN
                .captures(tail)
                .is_some_and(|c| matches!(&c[1], "implements" | "="))
    }
}

fn word_kind(word: &str) -> Option<Kind> {
    Some(match word {
        "attribute" | "callback" | "const" | "deleter" | "dictionary" | "enum" | "getter"
        | "implements" | "inherit" | "interface" | "iterable" | "legacycaller" | "maplike"
        | "partial" | "required" | "serializer" | "setlike" | "setter" | "static"
        | "stringifier" | "typedef" | "optional" | "readonly" | "or" => Kind::Global,
        "unsigned" | "short" | "long" | "unrestricted" | "float" | "double" | "boolean"
        | "byte" | "octet" | "Promise" | "ArrayBuffer" | "DataView" | "Int8Array"
        | "Int16Array" | "Int32Array" | "Uint8Array" | "Uint16Array" | "Uint32Array"
        | "Uint8ClampedArray" | "Float32Array" | "Float64Array" | "ByteString" | "DOMString"
        | "USVString" | "sequence" | "object" | "RegExp" | "Error" | "DOMException"
        | "FrozenArray" | "any" | "void" => Kind::Type,
        "Clamp"
        | "Constructor"
        | "EnforceRange"
        | "Exposed"
        | "ImplicitThis"
        | "Global"
        | "PrimaryGlobal"
        | "LegacyArrayClass"
        | "LegacyUnenumerableNamedProperties"
        | "LenientThis"
        | "NamedConstructor"
        | "NewObject"
        | "NoInterfaceObject"
        | "OverrideBuiltins"
        | "PutForwards"
        | "Replaceable"
        | "SameObject"
        | "TreatNonObjectAsNull"
        | "TreatNullAs"
        | "EmptyString"
        | "Unforgeable"
        | "Unscopeable" => Kind::Meta,
        "true" | "false" | "Infinity" | "NaN" | "null" => Kind::Atom,
        _ => return None,
    })
}
