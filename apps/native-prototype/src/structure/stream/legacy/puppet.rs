//! Puppet stream grammar (CodeMirror legacy mode, MIT).

use super::{Cursor, Kind, ascii_word, js_space, whitespace};
use regex::Regex;
use std::{collections::HashSet, sync::LazyLock};

static BUILTINS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "action augeas burst chain computer cron destination dport exec file filebucket group host icmp
     iniface interface jump k5login limit log_level log_prefix macauthorization mailalias maillist
     mcx mount nagios_command nagios_contact nagios_contactgroup nagios_host nagios_hostdependency
     nagios_hostescalation nagios_hostextinfo nagios_hostgroup nagios_service
     nagios_servicedependency nagios_serviceescalation nagios_serviceextinfo nagios_servicegroup
     nagios_timeperiod name notify outiface package proto reject resources router schedule
     scheduled_task selboolean selmodule service source sport ssh_authorized_key sshkey stage state
     table tidy todest toports tosource user vlan yumrepo zfs zone zpool"
        .split_ascii_whitespace()
        .collect()
});
static VARIABLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\{?(?:[a-z][a-z0-9_]*)?(?:(?:::[a-z][a-z0-9_]*)*::)?[a-zA-Z0-9_]+\}?").unwrap()
});

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct State {
    quote: Option<char>,
    definition: bool,
    include: bool,
}

impl State {
    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if whitespace(c) {
            return None;
        }
        let start = c.pos;
        let ch = c.next()?;
        if ch == '$' {
            return Some(if c.regex(&VARIABLE) {
                if self.quote.is_some() {
                    Kind::Property
                } else {
                    Kind::Word
                }
            } else {
                Kind::Error
            });
        }
        if let Some(quote) = self.quote {
            c.pos = start;
            return Some(self.string(c, quote));
        }
        let tail = &c.line[start..];
        let simple_name = prefix(tail, ascii_word);

        if self.definition {
            if padded_word(c, resource_char, true) {
                return Some(Kind::Definition);
            }
            let saved = c.pos;
            if !whitespace(c) || !c.eat("{") {
                c.pos = saved;
            }
            self.definition = false;
        }
        if std::mem::take(&mut self.include) {
            padded_word(c, |ch| !js_space(ch), true);
            return Some(Kind::Definition);
        }

        let after_space = c.rest().trim_start_matches(js_space);
        let func = prefix(after_space, ascii_word);
        if !func.is_empty() && after_space[func.len()..].starts_with('(') {
            c.pos = c.line.len() - after_space.len() + func.len();
            return Some(Kind::Definition);
        }
        let after_name = &tail[simple_name.len()..];
        if !simple_name.is_empty()
            && after_name.starts_with(js_space)
            && after_name.trim_start_matches(js_space).starts_with("=>")
        {
            padded_word(c, ascii_word, false);
            return Some(Kind::Tag);
        }
        if let Some(style) = known(simple_name) {
            c.pos = start + simple_name.len();
            let after = c.rest().trim_start_matches(js_space);
            if after.len() != c.rest().len() {
                let name = prefix(after, |ch| !js_space(ch));
                let remaining = &after[name.len()..];
                self.definition = !name.is_empty()
                    && remaining.starts_with(js_space)
                    && remaining.trim_start_matches(js_space).starts_with('{');
            }
            self.include = simple_name == "include";
            return Some(style);
        }
        if simple_name.len() >= 2 && ch.is_ascii_uppercase() {
            c.take(resource_char);
            return Some(Kind::Definition);
        }
        if resource(tail) {
            padded_word(c, resource_char, false);
            return Some(Kind::Definition);
        }
        if let Some(special) = tail.strip_prefix("@@").or_else(|| tail.strip_prefix('@'))
            && resource(special)
        {
            c.eat("@");
            return Some(Kind::Atom);
        }
        Some(match ch {
            '#' => {
                c.end();
                Kind::Comment
            }
            '"' | '\'' => self.string(c, ch),
            '{' | '}' => Kind::Bracket,
            '/' => {
                if let Some(end) = c.rest().find('/') {
                    c.pos += end + 1;
                }
                Kind::Value
            }
            '0'..='9' => {
                c.take(|ch| ch.is_ascii_digit());
                Kind::Number
            }
            '=' => {
                c.eat(">");
                Kind::Operator
            }
            _ => {
                c.take(|ch| ascii_word(ch) || ch == '-');
                return None;
            }
        })
    }

    fn string(&mut self, c: &mut Cursor<'_>, quote: char) -> Kind {
        self.quote = Some(quote);
        let mut previous = None;
        while let Some(ch) = c.peek() {
            if ch == '$' && quote == '"' && previous != Some('\\') {
                break;
            }
            c.next();
            if ch == quote {
                self.quote = None;
                break;
            }
            previous = Some(ch);
        }
        Kind::String
    }
}

fn padded_word(c: &mut Cursor<'_>, char_matches: impl Fn(char) -> bool, trailing: bool) -> bool {
    let start = c.pos;
    whitespace(c);
    let word = c.pos;
    c.take(char_matches);
    if c.pos == word {
        c.pos = start;
        false
    } else {
        if trailing {
            whitespace(c);
        }
        true
    }
}

fn prefix(text: &str, predicate: impl Fn(char) -> bool) -> &str {
    let end = text.find(|ch| !predicate(ch)).unwrap_or(text.len());
    &text[..end]
}

fn resource_char(ch: char) -> bool {
    ascii_word(ch) || ch == ':'
}

fn resource(text: &str) -> bool {
    let name = prefix(text, resource_char);
    !name.is_empty()
        && text[name.len()..]
            .trim_start_matches(js_space)
            .starts_with('{')
}

fn known(word: &str) -> Option<Kind> {
    Some(
        if matches!(
            word,
            "class"
                | "define"
                | "site"
                | "node"
                | "include"
                | "import"
                | "inherits"
                | "case"
                | "if"
                | "else"
                | "in"
                | "and"
                | "elsif"
                | "default"
                | "or"
        ) {
            Kind::Global
        } else if BUILTINS.contains(word) {
            Kind::Meta
        } else if matches!(
            word,
            "false" | "true" | "running" | "present" | "absent" | "directory" | "undef"
        ) {
            Kind::Atom
        } else {
            return None;
        },
    )
}
