//! Token boundaries from the CodeMirror PowerShell stream mode (MIT).
use super::{Cursor, Kind, js_space};
use regex::Regex;
use std::sync::LazyLock;

static COMMAND: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(include_str!("powershell_commands.regex")).unwrap());
static AUTOMATIC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(include_str!("powershell_variables.regex")).unwrap());
static KEYWORD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i-u)^(?:begin|break|catch|continue|data|default|do|dynamicparam|else|elseif|end|exit|filter|finally|for|foreach|from|function|if|in|param|process|return|switch|throw|trap|try|until|where|while)$"
).unwrap()
});
static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i-u)^(?:0x[0-9a-f]+|(?:[0-9]+\.[0-9]+|[0-9]\.|\.[0-9]+|[0-9]+)(?:e[+-]?[0-9]+)?)[ld]?(?:[kmgtp]b)?"
).unwrap()
});
static WORD_OP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i-u)^-(?:f|b?not|[ic]?split|join|is(?:not)?|as|[ic]?(?:eq|ne|[gl][te])|[ic]?(?:not)?(?:like|match|contains)|[ic]?replace|b?(?:and|or|xor))\b"
).unwrap()
});

#[derive(Clone, Copy, Default)]
enum Mode {
    #[default]
    Base,
    Braced,
    Comment,
    Double,
    Here(char),
    Interpolation(bool),
}

#[derive(Clone, Default)]
pub(super) struct State {
    mode: Mode,
    depth: i64,
    // An expression returns at its opening parenthesis depth; a variable
    // returns on the next base token, possibly after a multiline braced name.
    returns: Vec<(Option<i64>, Mode)>,
}
impl State {
    pub(super) fn checkpointable(&self) -> bool {
        self.returns.len() <= 64
    }
}

fn name(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-')
}
fn variable(c: &mut Cursor<'_>, state: &mut State) -> Kind {
    if c.eat("{") {
        state.mode = Mode::Braced;
        return braced(c, state);
    }
    let start = c.pos;
    c.take(|ch| name(ch) || ch == ':');
    state.mode = Mode::Base;
    if c.pos == start {
        Kind::Error
    } else {
        Kind::Word
    }
}
fn braced(c: &mut Cursor<'_>, state: &mut State) -> Kind {
    if let Some(n) = c.rest().find('}') {
        c.pos += n + 1;
        state.mode = Mode::Base;
    } else {
        c.end();
    }
    Kind::Word
}
fn quoted(c: &mut Cursor<'_>, state: &mut State, here: bool) -> Kind {
    while let Some(ch) = c.peek() {
        if ch == '$' {
            state.mode = Mode::Interpolation(here);
            return Kind::String;
        }
        c.next();
        if ch == '`' {
            c.next();
        } else if !here && ch == '"' && !c.eat("\"") {
            state.mode = Mode::Base;
            return Kind::String;
        }
    }
    if here { Kind::String } else { Kind::Error }
}

pub(super) fn token(c: &mut Cursor<'_>, state: &mut State) -> Option<Kind> {
    let start = c.pos;
    loop {
        let kind = match state.mode {
            Mode::Base => {
                if state
                    .returns
                    .last()
                    .is_some_and(|(at, _)| at.is_none_or(|n| n == state.depth))
                {
                    state.mode = state.returns.pop().unwrap().1;
                    continue;
                }
                return base(c, state);
            }
            Mode::Comment => {
                if let Some(n) = c.rest().find("#>") {
                    c.pos += n + 2;
                    state.mode = Mode::Base;
                } else {
                    c.end();
                }
                Kind::Comment
            }
            Mode::Braced => braced(c, state),
            Mode::Double => quoted(c, state, false),
            Mode::Here(q) => {
                if c.pos == 0 && c.peek() == Some(q) && c.rest().as_bytes().get(1) == Some(&b'@') {
                    c.pos += 2;
                    state.mode = Mode::Base;
                    Kind::String
                } else if q == '"' {
                    quoted(c, state, true)
                } else {
                    c.end();
                    Kind::String
                }
            }
            Mode::Interpolation(here) => {
                let parent = if here { Mode::Here('"') } else { Mode::Double };
                if c.eat("$(") {
                    state.returns.push((Some(state.depth), parent));
                    state.depth += 1;
                    state.mode = Mode::Base;
                    Kind::Property
                } else {
                    c.next();
                    state.returns.push((None, parent));
                    variable(c, state)
                }
            }
        };
        if c.pos > start {
            return Some(kind);
        }
        // The first character of a resumed string may be another interpolation.
    }
}

fn base(c: &mut Cursor<'_>, state: &mut State) -> Option<Kind> {
    let ch = c.peek()?;
    if js_space(ch) {
        c.take(js_space);
        return None;
    }
    if ch == '(' || ch == ')' {
        c.next();
        state.depth += if ch == '(' { 1 } else { -1 };
        return Some(Kind::Property);
    }
    if (ch.is_ascii_digit() || ch == '.') && c.regex(&NUMBER) {
        return Some(Kind::Number);
    }
    if ch == '-' && c.regex(&WORD_OP) {
        return Some(Kind::Operator);
    }
    if "+-*/%.".contains(ch)
        && ["+=", "-=", "*=", "/=", "%=", "++", "--", ".."]
            .iter()
            .any(|op| c.eat(op))
    {
        return Some(Kind::Operator);
    }
    if "+-*&^%:=!|/<>".contains(ch) && !c.rest().starts_with("<#") {
        c.next();
        return Some(Kind::Operator);
    }
    if ch.is_ascii_alphabetic() || ch == '_' {
        let start = c.pos;
        c.take(name);
        let id = &c.line[start..c.pos];
        if KEYWORD.is_match(id) {
            return Some(Kind::Meta);
        }
        if ch.is_ascii_alphabetic()
            && id.len() == 1
            && c.rest().starts_with(':')
            && !c.rest()[1..].starts_with(name)
        {
            c.next();
            return Some(Kind::Global);
        }
        if COMMAND.is_match(id) {
            return Some(Kind::Global);
        }
        c.pos = start + id.trim_end_matches('-').len();
        return Some(Kind::Word);
    }
    if c.eat("@(") || c.eat("@{") {
        return Some(Kind::Property);
    }
    if "[]{},;`\\.".contains(ch) {
        c.next();
        return Some(Kind::Property);
    }
    c.next();
    match ch {
        '?' if !c.rest().starts_with(name) => Some(Kind::Global),
        '$' => {
            let after = c.pos;
            if c.peek().is_some_and(|x| "$?^_".contains(x)) {
                c.next();
            } else {
                c.take(name);
            }
            if AUTOMATIC.is_match(&c.line[after..c.pos]) && !c.rest().starts_with(name) {
                return Some(Kind::Global);
            }
            c.pos = after;
            Some(variable(c, state))
        }
        '\'' => {
            while let Some(v) = c.next() {
                if v == '\'' && !c.eat("'") {
                    return Some(Kind::String);
                }
            }
            Some(Kind::Error)
        }
        '"' => Some(quoted(c, state, false)),
        '<' if c.eat("#") => {
            state.mode = Mode::Comment;
            if let Some(n) = c.rest().find("#>") {
                c.pos += n + 2;
                state.mode = Mode::Base;
            } else {
                c.end();
            }
            Some(Kind::Comment)
        }
        '#' => {
            c.end();
            Some(Kind::Comment)
        }
        '@' => {
            if let Some(q @ ('"' | '\'')) = c.peek() {
                c.next();
                if c.rest().is_empty() {
                    state.mode = Mode::Here(q);
                    return Some(Kind::String);
                }
            }
            if c.peek().is_some_and(|v| name(v) || v == ':') {
                Some(variable(c, state))
            } else if c.peek().is_some_and(|v| "({".contains(v)) {
                Some(Kind::Property)
            } else {
                Some(Kind::Error)
            }
        }
        _ => Some(Kind::Error),
    }
}
