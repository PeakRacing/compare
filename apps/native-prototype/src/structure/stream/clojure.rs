//! Clojure, ClojureScript and EDN stream rules used by CodeMirror (MIT).
use super::{Cursor, Kind, js_space};
use regex::Regex;
use std::sync::LazyLock;

static KEYWORDS: LazyLock<Vec<&str>> = LazyLock::new(|| {
    include_str!("clojure.words")
        .split_ascii_whitespace()
        .collect()
});
static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[+-]?[0-9]+(?:N|[eE][+-]?[0-9]+|\.?[0-9]*(?:M|[eE][+-]?[0-9]+)?|/[0-9]+|[xX][0-9a-fA-F]+|r[0-9a-zA-Z]+)?$").unwrap()
});

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Base,
    String,
    Comment,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct State {
    mode: Mode,
    after_paren: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Form {
    Space,
    Open,
    Close,
    Symbol,
    Other,
}

fn delimiter(ch: char) -> bool {
    js_space(ch)
        || matches!(
            ch,
            '\\' | '[' | ']' | '"' | '(' | ')' | ',' | ';' | '@' | '^' | '\x60' | '{' | '}' | '~'
        )
}

impl State {
    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> (Option<Kind>, Form) {
        let start = c.pos;
        let pair = self.read(c);
        if pair.1 != Form::Space {
            self.after_paren = &c.line[start..c.pos] == "(";
        }
        pair
    }

    fn read(&mut self, c: &mut Cursor<'_>) -> (Option<Kind>, Form) {
        if self.mode == Mode::Comment && self.comment(c) {
            return (Some(Kind::Comment), Form::Space);
        }
        if self.mode == Mode::String || c.eat("\"") {
            self.mode = Mode::String;
            let mut escaped = false;
            while let Some(ch) = c.next() {
                if ch == '"' && !escaped {
                    self.mode = Mode::Base;
                    break;
                }
                escaped = ch == '\\' && !escaped;
            }
            return (Some(Kind::String), Form::Other);
        }
        let start = c.pos;
        let ch = c.next().expect("nonempty input");
        match ch {
            ',' => (None, Form::Space),
            ch if js_space(ch) => {
                c.take(js_space);
                (None, Form::Space)
            }
            '(' | '[' | '{' => (Some(Kind::Operator), Form::Open),
            ')' | ']' | '}' => (Some(Kind::Operator), Form::Close),
            ';' => {
                c.end();
                (Some(Kind::Comment), Form::Space)
            }
            '#' | '\'' | '@' | '^' | '\x60' | '~' => (Some(Kind::Meta), Form::Other),
            '\\' if character(c) => (Some(Kind::Value), Form::Other),
            _ => {
                if ch.is_ascii_digit()
                    || matches!(ch, '+' | '-') && c.peek().is_some_and(|n| n.is_ascii_digit())
                {
                    c.take(|n| !delimiter(n) && n != '\'' && n != '#');
                    if NUMBER.is_match(&c.line[start..c.pos]) {
                        return (Some(Kind::Number), Form::Other);
                    }
                }
                c.take(|n| !delimiter(n));
                let word = &c.line[start..c.pos];
                // A leading slash can stand alone or precede another symbol.
                // Once a symbol has started, digits, quotes and hashes are valid.
                if ch == '\\'
                    || word
                        .trim_start_matches('/')
                        .chars()
                        .next()
                        .is_some_and(|n| n.is_ascii_digit() || n == '\'' || n == '#')
                {
                    return (Some(Kind::Error), Form::Other);
                }
                let kind = if word == "comment" && self.after_paren {
                    self.mode = Mode::Comment;
                    self.comment(c);
                    return (Some(Kind::Comment), Form::Space);
                } else if word.starts_with(':') || matches!(word, "true" | "false" | "nil") {
                    Kind::Atom
                } else if KEYWORDS.binary_search(&word).is_ok() {
                    Kind::Global
                } else if self.after_paren {
                    Kind::Property
                } else {
                    Kind::Word
                };
                (Some(kind), Form::Symbol)
            }
        }
    }

    // The stream mode starts a fresh nesting count on each continuation line.
    // Leave the closing paren for normal tokenization, including at column zero.
    fn comment(&mut self, c: &mut Cursor<'_>) -> bool {
        let start = c.pos;
        let mut depth = 1usize;
        while let Some(ch) = c.peek() {
            if ch == '(' {
                depth += 1;
            }
            if ch == ')' {
                depth -= 1;
                if depth == 0 {
                    self.mode = Mode::Base;
                    break;
                }
            }
            c.next();
        }
        c.pos != start
    }
}

fn character(c: &mut Cursor<'_>) -> bool {
    let rest = c.rest();
    let boundary = |n: usize| rest[n..].chars().next().is_none_or(delimiter);
    let Some(first) = c.peek() else {
        return true;
    };
    let named = ["backspace", "formfeed", "newline", "return", "space", "tab"]
        .into_iter()
        .find(|name| rest.starts_with(name) && boundary(name.len()));
    if let Some(name) = named {
        c.pos += name.len();
        return true;
    }
    let digits = match first {
        'o' => 3,
        'u' | 'x' => 4,
        _ => 0,
    };
    if digits != 0
        && rest.as_bytes().get(1..1 + digits).is_some_and(|s| {
            s.iter().all(|b| {
                if first == 'o' {
                    matches!(b, b'0'..=b'7')
                } else {
                    b.is_ascii_hexdigit()
                }
            })
        })
        && boundary(1 + digits)
    {
        c.pos += 1 + digits;
        return true;
    }
    if first.len_utf16() == 1
        && !matches!(first, '\n' | '\r' | '\u{2028}' | '\u{2029}')
        && boundary(first.len_utf8())
    {
        c.next();
        return true;
    }
    delimiter(first)
}

#[derive(Clone, Copy)]
enum Align {
    Head,
    Next,
    Column(usize),
}

#[derive(Clone, Copy)]
struct Context {
    start: usize,
    align: Align,
}

#[derive(Clone)]
pub(super) struct Indentation {
    state: State,
    context: Context,
    parents: Vec<Context>,
}

impl Default for Indentation {
    fn default() -> Self {
        Self {
            state: State::default(),
            context: Context {
                start: 0,
                align: Align::Column(0),
            },
            parents: Vec::new(),
        }
    }
}

impl Indentation {
    pub(super) fn column(&self) -> usize {
        match self.context.align {
            Align::Column(n) => n,
            Align::Head | Align::Next => self.context.start + 1,
        }
    }

    pub(super) fn checkpointable(&self) -> bool {
        self.parents.len() <= 64
    }

    pub(super) fn token(&mut self, c: &mut Cursor<'_>, column: usize, unit: usize) {
        let start = c.pos;
        if start == 0 {
            self.context.align = Align::Column(self.column());
        }
        let after_paren = self.state.after_paren;
        let (_, form) = self.state.token(c);
        if form == Form::Space {
            return;
        }
        match self.context.align {
            Align::Head if after_paren => {
                let head = &c.line[start..c.pos];
                self.context.align = if form == Form::Symbol && has_body(head) {
                    Align::Column(self.context.start + unit)
                } else {
                    Align::Next
                };
            }
            Align::Next => self.context.align = Align::Column(column),
            _ => {}
        }
        if form == Form::Open {
            self.parents.push(self.context);
            self.context = Context {
                start: column,
                align: Align::Head,
            };
        } else if form == Form::Close
            && let Some(parent) = self.parents.pop()
        {
            self.context = parent;
        }
    }
}

fn has_body(word: &str) -> bool {
    matches!(
        word,
        "->" | "->>"
            | "as->"
            | "binding"
            | "bound-fn"
            | "case"
            | "catch"
            | "comment"
            | "cond"
            | "cond->"
            | "cond->>"
            | "condp"
            | "def"
            | "definterface"
            | "defmethod"
            | "defn"
            | "defmacro"
            | "defprotocol"
            | "defrecord"
            | "defstruct"
            | "deftype"
            | "do"
            | "doseq"
            | "dotimes"
            | "doto"
            | "extend"
            | "extend-protocol"
            | "extend-type"
            | "fn"
            | "for"
            | "future"
            | "if"
            | "if-let"
            | "if-not"
            | "if-some"
            | "let"
            | "letfn"
            | "locking"
            | "loop"
            | "ns"
            | "proxy"
            | "reify"
            | "struct-map"
            | "some->"
            | "some->>"
            | "try"
            | "when"
            | "when-first"
            | "when-let"
            | "when-not"
            | "when-some"
            | "while"
            | "with-bindings"
            | "with-bindings*"
            | "with-in-str"
            | "with-loading-context"
            | "with-local-vars"
            | "with-meta"
            | "with-open"
            | "with-out-str"
            | "with-precision"
            | "with-redefs"
            | "with-redefs-fn"
    )
}
