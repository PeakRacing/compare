//! Lexical rules for CodeMirror's Cypher stream language (MIT).
use super::{Cursor, Kind, js_space};

fn identifier(source: &str) -> Kind {
    // Skip allocation for long identifiers and case-fold only the ASCII words
    // which could match the desktop grammar's built-in vocabulary.
    let mut key = [0u8; 16];
    if source.len() > key.len() || !source.is_ascii() {
        return Kind::Word;
    }
    let key = &mut key[..source.len()];
    key.copy_from_slice(source.as_bytes());
    key.make_ascii_lowercase();
    match &*key {
        b"abs" | b"acos" | b"allshortestpaths" | b"asin" | b"atan" | b"atan2" | b"avg"
        | b"ceil" | b"coalesce" | b"collect" | b"cos" | b"cot" | b"count" | b"degrees" | b"e"
        | b"endnode" | b"exp" | b"extract" | b"filter" | b"floor" | b"haversin" | b"head"
        | b"id" | b"keys" | b"labels" | b"last" | b"left" | b"length" | b"log" | b"log10"
        | b"lower" | b"ltrim" | b"max" | b"min" | b"node" | b"nodes" | b"percentilecont"
        | b"percentiledisc" | b"pi" | b"radians" | b"rand" | b"range" | b"reduce" | b"rel"
        | b"relationship" | b"relationships" | b"replace" | b"reverse" | b"right" | b"round"
        | b"rtrim" | b"shortestpath" | b"sign" | b"sin" | b"size" | b"split" | b"sqrt"
        | b"startnode" | b"stdev" | b"stdevp" | b"str" | b"substring" | b"sum" | b"tail"
        | b"tan" | b"timestamp" | b"tofloat" | b"toint" | b"tostring" | b"trim" | b"type"
        | b"upper" => Kind::Meta,
        b"all" | b"and" | b"any" | b"contains" | b"exists" | b"has" | b"in" | b"none" | b"not"
        | b"or" | b"single" | b"xor" => Kind::Property,
        b"access" | b"active" | b"alter" | b"as" | b"asc" | b"ascending" | b"assert"
        | b"assign" | b"by" | b"call" | b"case" | b"catalog" | b"change" | b"commit"
        | b"constraint" | b"constraints" | b"copy" | b"create" | b"csv" | b"current"
        | b"cypher" | b"database" | b"databases" | b"dbms" | b"default" | b"delete" | b"deny"
        | b"desc" | b"descending" | b"detach" | b"distinct" | b"drop" | b"element"
        | b"elements" | b"else" | b"end" | b"ends" | b"explain" | b"false" | b"fieldterminator"
        | b"foreach" | b"from" | b"grant" | b"graph" | b"graphs" | b"headers" | b"if"
        | b"index" | b"indexes" | b"is" | b"join" | b"label" | b"limit" | b"load"
        | b"management" | b"match" | b"merge" | b"name" | b"names" | b"new" | b"null" | b"of"
        | b"on" | b"optional" | b"order" | b"password" | b"periodic" | b"populated"
        | b"privileges" | b"profile" | b"property" | b"read" | b"remove" | b"required"
        | b"return" | b"revoke" | b"role" | b"roles" | b"scan" | b"set" | b"show" | b"skip"
        | b"start" | b"starts" | b"status" | b"stop" | b"suspended" | b"then" | b"to"
        | b"traverse" | b"true" | b"types" | b"union" | b"unique" | b"unwind" | b"user"
        | b"users" | b"using" | b"when" | b"where" | b"with" | b"write" | b"yield" => Kind::Global,
        _ => Kind::Word,
    }
}

pub(super) fn token(c: &mut Cursor<'_>) -> Option<Kind> {
    let start = c.pos;
    let ch = c.next()?;
    if js_space(ch) {
        c.take(js_space);
        return None;
    }
    if matches!(ch, '\'' | '"') {
        let rest = c.rest();
        if let Some(i) = rest.find([ch, '\r', '\u{2028}', '\u{2029}'])
            && rest[i..].starts_with(ch)
        {
            c.pos += i + 1;
        }
        return Some(Kind::String);
    }
    if "{}(),.;[]".contains(ch) {
        return Some(Kind::Value);
    }
    if ch == '/' && c.eat("/") {
        c.end();
        return Some(Kind::Comment);
    }
    let operator = |c| "*+-<>=&|~%^".contains(c);
    if operator(ch) {
        c.take(operator);
        return None;
    }
    let ascii_word = |c: char| c == '_' || c.is_ascii_alphanumeric();
    c.take(ascii_word);
    if c.eat(":") {
        c.take(|ch| ch == '-' || ascii_word(ch));
        Some(Kind::Atom)
    } else {
        Some(identifier(&c.line[start..c.pos]))
    }
}
