//! Protobuf's CodeMirror stream mode (MIT) recognizes dotted floats and doubled quote literals.
use super::{Cursor, Kind, js_space, word};
use regex::Regex;
use std::sync::LazyLock;

static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"^[+-]?(?:0x[a-fA-F0-9]+|[0-9]*\.[0-9]+(?:[EeDd][+-]?[0-9]+)?|[0-9]+(?:[EeDd][+-]?[0-9]+)?)"
).unwrap()
});
static KEYWORD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"^(?i-u:package|message|import|syntax|required|optional|repeated|reserved|default|extensions|packed|bool|bytes|double|enum|float|string|int32|int64|uint32|uint64|sint32|sint64|fixed32|fixed64|sfixed32|sfixed64|option|service|rpc|returns)(?-u:\b)"
).unwrap()
});
static STRING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^(?:"(?:[^"]|"")*"|'(?:[^']|'')*')"#).unwrap());

pub(super) fn token(c: &mut Cursor<'_>) -> Option<Kind> {
    let ch = c.peek()?;
    if js_space(ch) {
        c.take(js_space);
        None
    } else if c.eat("//") {
        c.end();
        Some(Kind::Comment)
    } else if (ch.is_ascii_digit() || ".+-".contains(ch)) && c.regex(&NUMBER) {
        Some(Kind::Number)
    } else if matches!(ch, '"' | '\'') && c.regex(&STRING) {
        Some(Kind::String)
    } else if ch.is_ascii_alphabetic() && c.regex(&KEYWORD) {
        Some(Kind::Global)
    } else if word(ch) && !ch.is_ascii_digit() {
        c.take(word);
        Some(Kind::Word)
    } else {
        c.next();
        None
    }
}
