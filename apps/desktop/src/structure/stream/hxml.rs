//! Haxe compiler argument files. A single-quoted argument may span lines.
use super::{Cursor, Kind};

pub(super) fn token(c: &mut Cursor<'_>, quoted: &mut bool) -> Option<Kind> {
    if c.peek() == Some('#') {
        c.end();
        return Some(Kind::Comment);
    }
    if c.pos == 0 && c.eat("-") {
        let long = c.eat("-");
        let define = c.eat("D");
        c.take(|ch| ch.is_ascii_alphabetic());
        return Some(if define {
            Kind::Meta
        } else if long {
            Kind::Global
        } else {
            Kind::Property
        });
    }
    if *quoted || c.eat("'") {
        c.take(|ch| ch != '\'');
        *quoted = !c.eat("'");
        return Some(Kind::String);
    }
    c.next();
    None
}
