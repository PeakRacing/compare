//! RPM spec headings, macros and conditions as tokenized by CodeMirror.

use super::{Cursor, Kind, ascii_word};
use regex::Regex;
use std::sync::LazyLock;

static SECTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(r"^%(?:debug_package|package|description|prep|build|install|files|clean|changelog|preinstall|preun|",
                       r"postinstall|postun|pretrans|posttrans|pre|post|triggerin|triggerun|verifyscript|check|triggerpostun|triggerprein|trigger)")).unwrap()
});
static VARIABLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\$(?:[A-Za-z0-9_]+|\{[A-Za-z0-9_]+\})").unwrap());
static MACRO: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^%\{\??[A-Za-z0-9_ :!\-]+\}").unwrap());
static ARCH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:i386|i586|i686|x86_64|ppc64le|ppc64|ppc|ia64|s390x|s390|sparc64|sparcv9|sparc|noarch|alphaev6|alpha|hppa|mipsel)").unwrap()
});

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct State {
    conditional: bool,
    parameters: bool,
}

impl State {
    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if c.eat("#") {
            c.end();
            return Some(Kind::Comment);
        }
        if c.pos == 0 {
            let name = c
                .rest()
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'(' | b')'))
                .count();
            if name != 0 && c.rest().as_bytes().get(name) == Some(&b':') {
                c.pos += name + 1;
                return Some(Kind::Heading);
            }
            if c.rest().starts_with('%') && c.regex(&SECTION) {
                return Some(Kind::Atom);
            }
        }
        if c.rest().starts_with('$') && c.regex(&VARIABLE) {
            return Some(Kind::Definition);
        }
        if c.rest().starts_with('%') {
            if c.eat("%else") || c.eat("%endif") {
                return Some(Kind::Global);
            }
            if c.eat("%ifnarch") || c.eat("%ifarch") || c.eat("%if") {
                self.conditional = true;
                return Some(Kind::Global);
            }
        }
        if self.conditional {
            if ["!", "?", "<=", "<", ">=", ">", "==", "&&", "||"]
                .into_iter()
                .any(|op| c.eat(op))
            {
                return Some(Kind::Operator);
            }
            if c.peek().is_some_and(|ch| ch.is_ascii_digit()) {
                c.take(|v| v.is_ascii_digit());
                return Some(Kind::Number);
            }
        }
        if c.peek()
            .is_some_and(|ch| ch.is_ascii_lowercase() || matches!(ch, '6' | '8'))
            && c.regex(&ARCH)
        {
            self.conditional &= !c.rest().is_empty();
            return Some(Kind::Number);
        }
        let rest = c.rest();
        if rest.starts_with('%')
            && rest
                .as_bytes()
                .get(1)
                .is_some_and(|&b| ascii_word(b.into()))
        {
            c.next();
            c.take(ascii_word);
            self.parameters |= c.eat("(");
            return Some(Kind::Global);
        }
        if self.parameters {
            if c.peek().is_some_and(|ch| ch.is_ascii_digit()) {
                c.take(|v| v.is_ascii_digit());
                return Some(Kind::Number);
            }
            if c.eat(")") {
                self.parameters = false;
                return Some(Kind::Global);
            }
        }
        if c.rest().starts_with("%{") && c.regex(&MACRO) {
            self.conditional &= !c.rest().is_empty();
            return Some(Kind::Definition);
        }
        c.next();
        None
    }
}
