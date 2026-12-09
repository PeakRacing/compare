//! Groovy stream tokens used by Gradle and Jenkins files (CodeMirror, MIT).
use super::{Cursor, Kind, js_space};

#[derive(Clone, Copy)]
enum Mode {
    String { quote: char, triple: bool },
    Interpolation(usize),
    Dereference,
    Comment,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Last {
    #[default]
    Start,
    Punctuation(char),
    Arrow,
    Label,
    Statement,
    Standalone,
    Keyword,
    Operator,
    Other,
}

#[derive(Clone, Default)]
pub(super) struct State {
    stack: Vec<Mode>,
    pub(super) last: Last,
    pub(super) leading_surrogate: Option<Kind>,
}

impl State {
    pub(super) fn expression(&self, newline: bool) -> bool {
        matches!(
            self.last,
            Last::Start
                | Last::Operator
                | Last::Arrow
                | Last::Label
                | Last::Keyword
                | Last::Statement
                | Last::Punctuation('.' | '[' | '{' | '(' | ',' | ';' | ':')
        ) || self.last == Last::Standalone && !newline
    }
    pub(super) fn at_base(&self) -> bool {
        matches!(self.stack.last(), None | Some(Mode::Interpolation(_)))
    }
    pub(super) fn checkpointable(&self) -> bool {
        self.stack.len() <= 64
    }
}

fn word(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}
fn variable(ch: char) -> bool {
    word(ch) || ch == '$'
}

fn string(c: &mut Cursor<'_>, state: &mut State, quote: char, triple: bool) -> Kind {
    let mut escaped = false;
    while let Some(ch) = c.next() {
        if !escaped && ch == quote && (!triple || c.eat(if quote == '"' { "\"\"" } else { "''" })) {
            state.stack.pop();
            return Kind::String;
        }
        if !escaped && quote == '"' && ch == '$' {
            if c.eat("{") {
                state.stack.push(Mode::Interpolation(1));
                return Kind::String;
            }
            if c.peek().is_some_and(word) {
                state.stack.push(Mode::Dereference);
                return Kind::String;
            }
        }
        escaped = !escaped && ch == '\\';
    }
    if !triple {
        state.stack.pop();
    }
    Kind::String
}

fn comment(c: &mut Cursor<'_>, state: &mut State) -> Kind {
    if let Some(end) = c.rest().find("*/") {
        c.pos += end + 2;
        state.stack.pop();
    } else {
        c.end();
    }
    Kind::Comment
}

pub(super) fn token(c: &mut Cursor<'_>, state: &mut State) -> Option<Kind> {
    state.leading_surrogate = None;
    if c.peek().is_some_and(js_space) {
        c.take(js_space);
        return None;
    }
    loop {
        match state.stack.last().copied() {
            Some(Mode::Comment) => return Some(comment(c, state)),
            Some(Mode::String { quote, triple }) => {
                state.last = Last::Other;
                return Some(string(c, state, quote, triple));
            }
            Some(Mode::Interpolation(depth)) => match c.peek() {
                Some('}') if depth == 1 => {
                    state.stack.pop();
                    continue;
                }
                Some('}') => *state.stack.last_mut().unwrap() = Mode::Interpolation(depth - 1),
                Some('{') => *state.stack.last_mut().unwrap() = Mode::Interpolation(depth + 1),
                _ => {}
            },
            Some(Mode::Dereference) => {
                if c.eat(".") {
                    if c.peek().is_some_and(variable) {
                        c.next();
                    } else {
                        state.stack.pop();
                    }
                    state.last = Last::Start;
                    return None;
                } else if c.peek().is_some_and(variable) {
                    c.take(variable);
                    if !c.eat(".") {
                        state.stack.pop();
                    }
                    state.last = Last::Other;
                    return Some(Kind::Word);
                }
                state.stack.pop();
                continue;
            }
            None => {}
        }
        break;
    }
    let start = c.pos;
    let ch = c.next()?;
    if ch.len_utf16() == 2 {
        // tokenBase consumes the high surrogate as one identifier. The low
        // surrogate starts another identifier, which can absorb a label ':'.
        state.leading_surrogate = Some(if state.last == Last::Punctuation('.') {
            Kind::Property
        } else {
            Kind::Word
        });
        state.last = Last::Other;
    }
    if ch == '/' {
        if c.eat("*") {
            state.stack.push(Mode::Comment);
            return Some(comment(c, state));
        }
        if c.eat("/") {
            c.end();
            return Some(Kind::Comment);
        }
    }
    if matches!(ch, '"' | '\'') || ch == '/' && state.expression(false) {
        state.last = Last::Other;
        let mut triple = false;
        if ch != '/' && c.peek() == Some(ch) {
            c.next();
            if c.peek() != Some(ch) {
                return Some(Kind::String);
            }
            c.next();
            triple = true;
        }
        state.stack.push(Mode::String { quote: ch, triple });
        return Some(string(c, state, ch, triple));
    }
    let (kind, last) = if "[]{}(),;:.".contains(ch) {
        (None, Last::Punctuation(ch))
    } else if ch.is_ascii_digit() {
        c.take(|v| word(v) || v == '.');
        (Some(Kind::Number), Last::Other)
    } else if ch == '-' && c.eat(">") {
        (None, Last::Arrow)
    } else if "+-*&%=<>!?|/~".contains(ch) {
        c.take(|v| "+-*&%=<>|~".contains(v));
        (Some(Kind::Operator), Last::Operator)
    } else {
        c.take(variable);
        if ch == '@' {
            c.take(|v| v == '.' || variable(v));
            (Some(Kind::Meta), Last::Other)
        } else if state.last == Last::Punctuation('.') {
            (Some(Kind::Property), Last::Other)
        } else if c.eat(":") {
            (Some(Kind::Property), Last::Label)
        } else {
            match &c.line[start..c.pos] {
                "null" | "true" | "false" | "this" => (Some(Kind::Atom), Last::Other),
                "catch" | "class" | "def" | "do" | "else" | "enum" | "finally" | "for" | "if"
                | "interface" | "switch" | "trait" | "try" | "while" => {
                    (Some(Kind::Global), Last::Statement)
                }
                "return" | "break" | "continue" => (Some(Kind::Global), Last::Standalone),
                "abstract" | "as" | "assert" | "boolean" | "byte" | "case" | "char" | "const"
                | "default" | "double" | "extends" | "final" | "float" | "goto" | "implements"
                | "import" | "in" | "instanceof" | "int" | "long" | "native" | "new"
                | "package" | "private" | "protected" | "public" | "short" | "static"
                | "strictfp" | "super" | "synchronized" | "threadsafe" | "throw" | "throws"
                | "transient" | "void" | "volatile" => (Some(Kind::Global), Last::Keyword),
                _ => (Some(Kind::Word), Last::Other),
            }
        }
    };
    state.last = last;
    kind
}
