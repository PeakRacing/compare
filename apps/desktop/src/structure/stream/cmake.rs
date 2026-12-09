use super::{Cursor, Kind, js_space as space};

fn identifier(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

pub(super) fn token(c: &mut Cursor<'_>, quote: &mut Option<char>) -> Option<Kind> {
    if c.peek().is_some_and(space) {
        c.take(space);
        return None;
    }
    let start = c.pos;
    let ch = c.next()?;
    if ch == '$' {
        let dollar = c.pos;
        c.eat("{");
        let word = c.pos;
        c.take(identifier);
        if c.pos != word {
            c.eat("}");
            return Some(Kind::Global);
        }
        c.pos = dollar;
        return Some(Kind::Word);
    }
    if quote.is_some() {
        c.pos = start;
    } else {
        // The stream mode looks for the function suffix *after* its first character.
        let suffix = c.pos;
        c.take(space);
        let word = c.pos;
        c.take(identifier);
        if c.pos > word {
            c.eat(" ");
            if c.peek() == Some('(') {
                return Some(Kind::Property);
            }
        }
        c.pos = suffix;
        match ch {
            '#' => {
                c.end();
                return Some(Kind::Comment);
            }
            '(' | ')' => return Some(Kind::Operator),
            '0'..='9' => return Some(Kind::Number),
            '"' | '\'' => *quote = Some(ch),
            _ => {
                c.take(|v| identifier(v) || v == '-');
                return None;
            }
        }
    }
    let mut prev = None;
    while let Some(ch) = c.peek() {
        if ch == '$' && *quote == Some('"') && prev != Some('\\') {
            break;
        }
        c.next();
        if Some(ch) == *quote {
            *quote = None;
            break;
        }
        prev = Some(ch);
    }
    Some(Kind::String)
}
