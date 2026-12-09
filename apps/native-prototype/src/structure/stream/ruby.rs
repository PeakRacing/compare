use super::{Cursor, Kind, word};
use regex::Regex;
use std::sync::{Arc, LazyLock};

#[derive(Default, Clone)]
pub(super) struct State {
    frames: Vec<Frame>,
    block_start: bool,
    block_params: bool,
}
impl State {
    pub(super) fn at_base(&self) -> bool {
        self.frames.is_empty()
    }
    pub(super) fn checkpointable(&self) -> bool {
        self.frames.len() <= 32
    }
}

#[derive(Clone)]
enum Frame {
    Quoted {
        end: char,
        kind: Kind,
        interpolate: bool,
        literal_end: bool,
    },
    Interpolation(usize),
    Variable,
    Here(Arc<str>),
    Comment,
}

static RB_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9_]*(?:\.[0-9_]+)?(?:[eE][-+]?[0-9_]+)?").unwrap());
static HEREDOC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^<[-~][\x22'\x60]?([a-zA-Z_?][a-zA-Z_0-9]*)[\x22'\x60]?(?:;|$)"#).unwrap()
});
pub(super) fn token(c: &mut Cursor<'_>, state: &mut State) -> Option<Kind> {
    let start = c.pos;
    match state.frames.last() {
        Some(Frame::Comment) => {
            if start == 0 && c.line == "=end" {
                state.frames.pop();
            }
            c.end();
            return Some(Kind::Comment);
        }
        Some(Frame::Here(phrase)) => {
            c.take(char::is_whitespace);
            if c.eat(phrase) {
                state.frames.pop();
            } else {
                c.end();
            }
            return Some(Kind::String);
        }
        Some(Frame::Interpolation(depth)) if c.peek() == Some('}') && *depth == 1 => {
            state.frames.pop();
            // The closing brace belongs to the resumed string token.
            if matches!(state.frames.last(), Some(Frame::Quoted { end: '}', .. })) {
                c.next();
            }
            return ruby_string(c, state);
        }
        Some(Frame::Interpolation(_)) => {
            if let Some(Frame::Interpolation(depth)) = state.frames.last_mut() {
                match c.peek() {
                    Some('{') => *depth += 1,
                    Some('}') => *depth -= 1,
                    _ => {}
                }
            }
        }
        Some(Frame::Variable) => {
            state.frames.pop();
        }
        Some(Frame::Quoted { .. }) => return ruby_string(c, state),
        None => {}
    }
    if c.peek()?.is_whitespace() {
        c.take(char::is_whitespace);
        return None;
    }
    if start == 0 && c.line == "=begin" {
        c.end();
        state.frames.push(Frame::Comment);
        return Some(Kind::Comment);
    }
    let ch = c.next()?;
    let mut block_start = false;
    let mut string = None;
    let kind = match ch {
        '"' | '\'' | '\x60' => {
            string = Some((ch, Kind::String, ch != '\'', false));
            None
        }
        '/' if c.has_regex_end() => {
            string = Some(('/', Kind::Regex, true, false));
            None
        }
        '/' => Some(Kind::Operator),
        '%' => {
            let mut embed = true;
            let kind = match c.peek() {
                Some('s') => {
                    c.next();
                    Kind::Atom
                }
                Some('r') => {
                    c.next();
                    Kind::Regex
                }
                Some('W' | 'Q') => {
                    c.next();
                    Kind::String
                }
                Some('w' | 'x' | 'q') => {
                    c.next();
                    embed = false;
                    Kind::String
                }
                _ => Kind::String,
            };
            if let Some(d) = c.peek().filter(|d| {
                !(d.is_ascii_alphanumeric() || *d == '_' || d.is_whitespace() || *d == '=')
            }) {
                c.next();
                string = Some((
                    match d {
                        '(' => ')',
                        '{' => '}',
                        '[' => ']',
                        _ => d,
                    },
                    kind,
                    embed,
                    true,
                ));
                None
            } else {
                Some(Kind::Operator)
            }
        }
        '#' => {
            c.end();
            return Some(Kind::Comment);
        }
        '<' if HEREDOC.is_match(c.rest()) => {
            let caps = HEREDOC.captures(c.rest()).unwrap();
            let phrase = Arc::from(&caps[1]);
            c.pos += caps[0].len();
            state.frames.push(Frame::Here(phrase));
            c.end();
            Some(Kind::String)
        }
        '0' => {
            if c.eat("x") {
                c.take(|v| v.is_ascii_hexdigit());
            } else if c.eat("b") {
                c.take(|v| matches!(v, '0' | '1'));
            } else if c.eat(".") {
                c.next();
            } else {
                c.take(|v| matches!(v, '0'..='7'));
            }
            Some(Kind::Number)
        }
        '1'..='9' => {
            c.regex(&RB_NUMBER);
            Some(Kind::Number)
        }
        '?' => {
            while c.eat("\\C-") || c.eat("\\M-") {}
            if c.eat("\\") {
                c.take(|v| v.is_ascii_alphanumeric() || v == '_');
            } else {
                c.next();
            }
            Some(Kind::String)
        }
        ':' => {
            if let Some(q) = c.peek().filter(|q| matches!(q, '\'' | '"')) {
                c.next();
                string = Some((q, Kind::Atom, q == '"', false));
                None
            } else if c.peek().is_some_and(|q| q == '<' || q == '>') {
                c.next();
                if c.peek().is_some_and(|q| q == '<' || q == '>') {
                    c.next();
                }
                Some(Kind::Atom)
            } else if c.peek().is_some_and(|v| "+-*/&|:!".contains(v)) {
                c.next();
                Some(Kind::Atom)
            } else if c
                .peek()
                .is_some_and(|v| (word(v) && !v.is_ascii_digit()) || "$@".contains(v))
            {
                c.next();
                c.take(|v| word(v) || v == '$');
                if c.peek().is_some_and(|v| "?!=".contains(v)) {
                    c.next();
                }
                Some(Kind::Atom)
            } else {
                Some(Kind::Operator)
            }
        }
        '@' => {
            let tail = c.rest().strip_prefix('@').unwrap_or(c.rest());
            if tail
                .chars()
                .next()
                .is_some_and(|v| word(v) && !v.is_ascii_digit())
            {
                c.eat("@");
                c.next();
                c.eat("@");
                c.take(word);
                Some(Kind::Property)
            } else {
                None
            }
        }
        '$' => {
            match c.next() {
                Some(v) if v.is_ascii_alphabetic() || v == '_' => {
                    c.take(|v| v.is_ascii_alphanumeric() || v == '_')
                }
                Some(v) if v.is_ascii_digit() => {
                    if c.peek().is_some_and(|v| v.is_ascii_digit()) {
                        c.next();
                    }
                }
                _ => {}
            }
            Some(Kind::Global)
        }
        v if word(v) => {
            c.take(word);
            if c.peek().is_some_and(|v| v == '?' || v == '!') {
                c.next();
            }
            if c.eat(":") {
                Some(Kind::Atom)
            } else {
                block_start = &c.line[start..c.pos] == "do";
                Some(Kind::Word)
            }
        }
        '|' if state.block_params || state.block_start => {
            state.block_params = !state.block_params;
            None
        }
        '{' => {
            block_start = true;
            None
        }
        '-' if c.eat(">") => Some(Kind::Operator),
        v if "=+-/*:.^%<>~|".contains(v) => {
            c.take(|v| "=+-/*:.^%<>~|".contains(v));
            Some(Kind::Operator)
        }
        _ => None,
    };
    state.block_start = block_start;
    if let Some((end, kind, interpolate, literal_end)) = string {
        state.frames.push(Frame::Quoted {
            end,
            kind,
            interpolate,
            literal_end,
        });
        return ruby_string(c, state);
    }
    kind
}

fn ruby_string(c: &mut Cursor<'_>, state: &mut State) -> Option<Kind> {
    let Some(&Frame::Quoted {
        end,
        kind,
        interpolate,
        literal_end,
    }) = state.frames.last()
    else {
        return None;
    };
    let mut escaped = false;
    while let Some(ch) = c.next() {
        if ch == end && (literal_end || !escaped) {
            state.frames.pop();
            break;
        }
        if ch == '#' && interpolate && !escaped {
            if c.eat("{") {
                state.frames.push(Frame::Interpolation(1));
                break;
            }
            if matches!(c.peek(), Some('$' | '@')) {
                state.frames.push(Frame::Variable);
                break;
            }
        }
        escaped = ch == '\\' && !escaped;
    }
    Some(kind)
}

impl Cursor<'_> {
    // A slash starts a regex only when another unescaped slash occurs at
    // the same nesting depth before an unmatched closer. Compute that
    // answer for every slash once, even on a line with many divisions.
    fn has_regex_end(&mut self) -> bool {
        let starts = self.regex_starts.get_or_insert_with(|| {
            let bytes = self.line.as_bytes();
            let mut starts = Vec::new();
            let mut outer = Vec::new();
            let mut reachable = false;
            for (i, &ch) in bytes.iter().enumerate().rev() {
                if !b"/[({])}".contains(&ch) {
                    continue;
                }
                if ch == b'/' && reachable {
                    starts.push(i);
                }
                // A run of backslashes immediately precedes at most one
                // delimiter, so these lookbacks together are linear.
                if bytes[..i].iter().rev().take_while(|&&b| b == b'\\').count() % 2 == 1 {
                    continue;
                }
                match ch {
                    b'/' => reachable = true,
                    b']' | b')' | b'}' => {
                        outer.push(reachable);
                        reachable = false;
                    }
                    _ => reachable = outer.pop().unwrap_or(false),
                }
            }
            starts.reverse();
            starts
        });
        starts.binary_search(&(self.pos - 1)).is_ok()
    }
}
