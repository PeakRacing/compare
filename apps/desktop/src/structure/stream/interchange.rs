//! Token boundaries of CodeMirror's ASCII armor and N-Triples modes (MIT).
use super::{Cursor, Kind, js_space};
use std::sync::Arc;

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) enum Armor {
    #[default]
    Top,
    Headers(Arc<str>),
    HeaderValue(Arc<str>),
    Body(Arc<str>),
    End,
}

fn label<'a>(line: &'a str, prefix: &str) -> Option<&'a str> {
    let name = line
        .trim_end_matches(js_space)
        .strip_prefix(prefix)?
        .strip_suffix("-----")?;
    (!name.contains(['\r', '\u{2028}', '\u{2029}'])).then_some(name)
}

fn unexpected(c: &mut Cursor<'_>) -> Option<Kind> {
    let nonblank = !c.rest().trim_matches(js_space).is_empty();
    c.end();
    nonblank.then_some(Kind::Error)
}

impl Armor {
    pub(super) fn blank_line(&mut self) {
        if let Self::Headers(name) = self {
            *self = Self::Body(name.clone());
        }
    }

    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        match self {
            Self::Top => {
                if let Some(name) = label(c.rest(), "-----BEGIN ") {
                    *self = Self::Headers(Arc::from(name));
                    c.end();
                    Some(Kind::Meta)
                } else {
                    unexpected(c)
                }
            }
            Self::Headers(name) => {
                let start = c.pos;
                c.take(|ch| ch.is_ascii_alphanumeric() || ch == '_');
                if c.pos > start && c.eat(":") {
                    *self = Self::HeaderValue(name.clone());
                    return Some(Kind::Atom);
                }
                c.pos = start;
                let kind = unexpected(c);
                if kind.is_some() {
                    *self = Self::Body(name.clone());
                }
                kind
            }
            Self::HeaderValue(name) => {
                c.end();
                *self = Self::Headers(name.clone());
                Some(Kind::String)
            }
            Self::Body(name) => {
                if c.pos == 0
                    && let Some(end) = label(c.line, "-----END ")
                {
                    c.end();
                    if end != name.as_ref() {
                        return Some(Kind::Error);
                    }
                    *self = Self::End;
                    return Some(Kind::Meta);
                }
                let start = c.pos;
                c.take(|ch| ch.is_ascii_alphanumeric() || "+/=".contains(ch));
                if c.pos > start {
                    None
                } else {
                    c.next();
                    Some(Kind::Error)
                }
            }
            Self::End => unexpected(c),
        }
    }
}

pub(super) fn ntriples(c: &mut Cursor<'_>) -> Option<Kind> {
    // The desktop mode records URI and label strings for consumers. Neither
    // its token style nor its end position depends on those collections.
    match c.next()? {
        '<' => {
            c.take(|ch| ch != '#' && ch != '>');
            c.eat(">");
            Some(Kind::Word)
        }
        '>' => Some(Kind::Word),
        '#' => {
            c.take(|ch| ch != '>' && ch != ' ');
            Some(Kind::Property)
        }
        ch @ ('_' | '@') => {
            c.take(|ch| ch != ' ');
            c.eat(" ");
            Some(if ch == '_' { Kind::Global } else { Kind::Value })
        }
        '"' => {
            c.take(|ch| ch != '"');
            c.eat("\"");
            Some(Kind::String)
        }
        '^' => {
            c.next();
            c.take(|ch| ch != '>');
            c.eat(">");
            Some(Kind::Word)
        }
        _ => None,
    }
}
