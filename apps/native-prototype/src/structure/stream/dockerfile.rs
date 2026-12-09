use super::{Cursor, Kind, js_space as space};
use smallvec::SmallVec;

#[derive(Clone, Copy, Default)]
pub(super) enum State {
    #[default]
    Start,
    From,
    Arguments,
    Array,
    Expose,
    Quoted(char),
}

pub(super) type Parts = SmallVec<[(usize, Option<Kind>); 4]>;

const INSTRUCTIONS: &[&str] = &[
    "from",
    "expose",
    "run",
    "cmd",
    "entrypoint",
    "shell",
    "arg",
    "maintainer",
    "label",
    "env",
    "add",
    "copy",
    "volume",
    "user",
    "workdir",
    "onbuild",
    "stopsignal",
    "healthcheck",
];

fn start(line: &str, state: &mut State, parts: &mut Parts) {
    let body = line.trim_start_matches(space);
    let leading = line.len() - body.len();
    if body.starts_with('#') {
        parts.push((line.len(), Some(Kind::Comment)));
        return;
    }
    let len = body.bytes().take_while(u8::is_ascii_alphabetic).count();
    let (word, tail) = body.split_at(len);
    if !INSTRUCTIONS
        .iter()
        .any(|known| word.eq_ignore_ascii_case(known))
    {
        return;
    }
    let args = tail.trim_start_matches(space);
    let prefix = line.len() - args.len();
    let start_word = leading + len;
    if word.eq_ignore_ascii_case("from")
        && !tail.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
    {
        *state = State::From;
    } else if args.is_empty() || args.starts_with('#') {
        if !args.is_empty() {
            parts.push((line.len(), Some(Kind::Error)));
        }
        if prefix > start_word {
            parts.push((prefix, None));
        }
    } else if prefix == start_word {
        return;
    } else if ["run", "cmd", "entrypoint", "shell"]
        .iter()
        .any(|s| word.eq_ignore_ascii_case(s))
        && args.starts_with('[')
    {
        parts.push((prefix + 1, None));
        *state = State::Array;
    } else {
        parts.push((prefix, None));
        *state = if word.eq_ignore_ascii_case("expose") {
            State::Expose
        } else {
            State::Arguments
        };
    }
    parts.push((start_word, Some(Kind::Word)));
    if leading != 0 {
        parts.push((leading, None));
    }
}

pub(super) fn token(c: &mut Cursor<'_>, state: &mut State, parts: &mut Parts) -> Option<Kind> {
    loop {
        if let Some((end, kind)) = parts.pop() {
            c.pos = end;
            return kind;
        }
        match *state {
            State::Start => {
                if c.pos == 0 {
                    start(c.line, state, parts);
                    if !parts.is_empty() {
                        continue;
                    }
                }
                c.end();
                return None;
            }
            State::From => {
                *state = State::Start;
                let entry = c.pos;
                c.take(space);
                if c.peek() == Some('#') {
                    if c.pos > entry {
                        parts.push((c.line.len(), Some(Kind::Error)));
                        return None;
                    }
                    c.end();
                    return Some(Kind::Error);
                }
                let image = c.pos;
                c.take(|ch| !space(ch));
                let end_image = c.pos;
                c.take(space);
                if end_image > image
                    && c.pos > end_image
                    && c.rest()
                        .get(..2)
                        .is_some_and(|s| s.eq_ignore_ascii_case("as"))
                {
                    parts.push((c.pos + 2, Some(Kind::Word)));
                    return None;
                }
                c.pos = entry;
            }
            State::Expose => {
                let number = c.peek()?.is_ascii_digit();
                c.take(|ch| ch.is_ascii_digit() == number);
                if c.rest().is_empty() {
                    *state = State::Start;
                }
                return number.then_some(Kind::Number);
            }
            State::Array => match c.next()? {
                ']' => {
                    *state = State::Start;
                    return None;
                }
                '"' => {
                    while let Some(ch) = c.peek() {
                        if ch == '\\' && c.rest().len() == 1 {
                            break;
                        }
                        c.next();
                        if ch == '"' {
                            break;
                        }
                        if ch == '\\' {
                            c.next();
                        }
                    }
                    return Some(Kind::String);
                }
                _ => return None,
            },
            State::Arguments => {
                if c.pos == 0 && c.rest().trim_start_matches(space).starts_with('#') {
                    c.end();
                    return Some(Kind::Comment);
                }
                match c.peek()? {
                    '#' => {
                        *state = State::Start;
                    }
                    q @ ('\'' | '"') => {
                        c.next();
                        // A quoted argument reaching EOL resets the instruction, including
                        // an unterminated quote. A dangling escape stays in quoted mode.
                        let body = c.pos;
                        let mut closed = false;
                        let mut dangling = false;
                        while let Some(ch) = c.next() {
                            if ch == q {
                                closed = true;
                                break;
                            }
                            if ch == '\\' && c.next().is_none() {
                                dangling = true;
                                break;
                            }
                        }
                        if !dangling && c.rest().is_empty() {
                            *state = State::Start;
                        } else if !closed {
                            c.pos = body;
                            *state = State::Quoted(q);
                        }
                        return Some(Kind::String);
                    }
                    _ => {
                        let from = c.pos;
                        c.take(|v| !matches!(v, '#' | '"' | '\''));
                        if c.rest().is_empty() {
                            let piece = &c.line[from..];
                            if piece.len() == 1 || !piece.ends_with(['\\', '`']) {
                                *state = State::Start;
                            }
                        }
                        return None;
                    }
                }
            }
            State::Quoted(q) => {
                let ch = c.next()?;
                if ch == q {
                    *state = State::Arguments;
                }
                if ch == '\\' && c.next().is_none() {
                    return None;
                }
                return Some(Kind::String);
            }
        }
    }
}
