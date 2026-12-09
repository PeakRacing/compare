//! Token boundaries for the MSCGen, Xù and MsGenny CodeMirror stream modes.
use super::{Cursor, Kind};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Dialect {
    MscGen,
    Xu,
    MsGenny,
}

impl Dialect {
    pub(crate) fn for_extension(ext: &str) -> Option<Self> {
        if ["msc", "mscin", "mscgen"]
            .iter()
            .any(|s| ext.eq_ignore_ascii_case(s))
        {
            Some(Self::MscGen)
        } else if ext.eq_ignore_ascii_case("xu") {
            Some(Self::Xu)
        } else if ext.eq_ignore_ascii_case("msgenny") {
            Some(Self::MsGenny)
        } else {
            None
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::MscGen => "MSCGen",
            Self::Xu => "Xù",
            Self::MsGenny => "MsGenny",
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct State {
    comment: bool,
    string: bool,
    attributes: bool,
}

fn prefix(source: &str, token: &str) -> bool {
    source
        .as_bytes()
        .get(..token.len())
        .is_some_and(|s| s.eq_ignore_ascii_case(token.as_bytes()))
}

fn symbol(source: &str, first: u8) -> Option<usize> {
    let choices: &[&str] = match first {
        b'|' => &["|||"],
        b'.' => &["...", ".."],
        b'-' => &["---", "--", "->", "-x"],
        b'<' => &[
            "<->", "<<=>>", "<=>", "<<>>", "<:>", "<-", "<<=", "<=", "<<", "<:",
        ],
        b'=' => &["==", "=>>", "=>"],
        b':' => &["::", ":>"],
        b'>' => &[">>"],
        b'x' | b'X' => &["x-"],
        _ => return None,
    };
    choices.iter().find(|s| prefix(source, s)).map(|s| s.len())
}

impl State {
    pub(super) fn token(&mut self, c: &mut Cursor<'_>, dialect: Dialect) -> Option<Kind> {
        if c.eat("{") || c.eat("}") {
            return Some(Kind::Value);
        }
        if !self.comment {
            if c.eat("/*") {
                c.take(|ch| ch != '*' && ch != '/');
                self.comment = true;
                return Some(Kind::Comment);
            }
            if c.eat("//") || c.eat("#") {
                c.end();
                return Some(Kind::Comment);
            }
        }
        if self.comment {
            c.take(|ch| ch != '*' && ch != '/');
            if c.eat("*/") {
                self.comment = false;
            } else {
                c.end();
            }
            return Some(Kind::Comment);
        }
        if !self.string && c.eat("\"") {
            while !c.rest().is_empty() && !c.rest().starts_with('"') {
                if !c.eat("\\\"") {
                    c.next();
                }
            }
            self.string = true;
            return Some(Kind::String);
        }
        if self.string {
            c.take(|ch| ch != '"');
            if c.eat("\"") {
                self.string = false;
            }
            return Some(Kind::String);
        }
        let source = c.rest();
        let first = source.as_bytes()[0];
        if first.is_ascii_alphabetic() {
            // Only a bounded prefix can match a reserved word. The mode can
            // recognize a suffix of an otherwise unstyled entity name.
            let mut key = [0u8; 16];
            let len = source
                .bytes()
                .take(key.len() + 1)
                .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
                .count();
            if len <= key.len() {
                key[..len].copy_from_slice(&source.as_bytes()[..len]);
                key[..len].make_ascii_lowercase();
                let kind = match &key[..len] {
                    b"hscale" | b"width" | b"arcgradient" | b"wordwraparcs" | b"note" | b"abox"
                    | b"rbox" | b"box" => Some(Kind::Global),
                    b"msc" if dialect != Dialect::MsGenny => Some(Kind::Global),
                    b"xu" if dialect == Dialect::Xu => Some(Kind::Global),
                    b"wordwrapentities" | b"watermark" | b"alt" | b"else" | b"opt" | b"break"
                    | b"par" | b"seq" | b"strict" | b"neg" | b"critical" | b"ignore"
                    | b"consider" | b"assert" | b"loop" | b"ref" | b"exc"
                        if dialect != Dialect::MscGen =>
                    {
                        Some(Kind::Global)
                    }
                    b"label" | b"idurl" | b"id" | b"url" | b"linecolor" | b"linecolour"
                    | b"textcolor" | b"textcolour" | b"textbgcolor" | b"textbgcolour"
                    | b"arclinecolor" | b"arclinecolour" | b"arctextcolor" | b"arctextcolour"
                    | b"arctextbgcolor" | b"arctextbgcolour" | b"arcskip"
                        if self.attributes =>
                    {
                        Some(Kind::Property)
                    }
                    b"title" | b"deactivate" | b"activate" | b"activation"
                        if self.attributes && dialect == Dialect::Xu =>
                    {
                        Some(Kind::Property)
                    }
                    _ => None,
                };
                if let Some(kind) = kind {
                    c.pos += len;
                    return Some(kind);
                }
            }
        }
        if let Some(n) = symbol(source, first) {
            c.pos += n;
            return Some(Kind::Global);
        }
        if c.eat("=") {
            return Some(Kind::Operator);
        }
        for value in ["true", "false", "on", "off", "auto"] {
            if (value != "auto" || dialect != Dialect::MscGen) && prefix(c.rest(), value) {
                c.pos += value.len();
                return Some(Kind::Word);
            }
        }
        if dialect != Dialect::MsGenny && !self.attributes && c.eat("[") {
            self.attributes = true;
            return Some(Kind::Value);
        }
        if self.attributes && c.eat("]") {
            self.attributes = false;
            return Some(Kind::Value);
        }
        c.next();
        None
    }
}
