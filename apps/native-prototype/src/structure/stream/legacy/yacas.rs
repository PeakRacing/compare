//! Yacas stream grammar (CodeMirror legacy mode, MIT).

use super::{Cursor, Kind, ascii_word, js_space, quoted, whitespace};
use regex::Regex;
use std::sync::LazyLock;

static RULE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9]+ *#").unwrap());
static FLOAT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:\.[0-9]+|[0-9]+\.[0-9]*|[0-9]+)(?:[eE][+-]?[0-9]+)?").unwrap()
});
static PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:[a-zA-Z$'][a-zA-Z0-9$']*)?_[a-zA-Z$'][a-zA-Z0-9$']*").unwrap()
});

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Code,
    String,
    Comment,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Body,
    Delimiter(char),
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct State {
    mode: Mode,
    scopes: Vec<Scope>,
}

impl State {
    pub(super) fn checkpointable(&self) -> bool {
        self.scopes.len() <= 64
    }

    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if whitespace(c) {
            return None;
        }
        Some(match self.mode {
            Mode::Code => self.code(c)?,
            Mode::String => self.string(c),
            Mode::Comment => self.comment(c),
        })
    }

    fn code(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if c.eat("\"") {
            return Some(self.string(c));
        }
        if c.eat("/*") {
            return Some(self.comment(c));
        }
        if c.eat("//") {
            c.end();
            return Some(Kind::Comment);
        }
        let ch = c.peek()?;
        self.context(c.rest(), ch);
        Some(if ch.is_ascii_digit() && c.regex(&RULE) {
            Kind::Modifier
        } else if (ch.is_ascii_digit() || ch == '.') && c.regex(&FLOAT) {
            Kind::Number
        } else if (identifier_start(ch) || ch == '_') && c.regex(&PATTERN) {
            Kind::Property
        } else if "[]{}()".contains(ch) {
            c.next();
            Kind::Bracket
        } else if identifier_start(ch) {
            c.take(|ch| identifier_start(ch) || ch.is_ascii_digit());
            let tail = c.rest().trim_start_matches(js_space);
            if tail.starts_with('(') {
                c.pos = c.line.len() - tail.len();
                Kind::FunctionName
            } else {
                Kind::Word
            }
        } else {
            c.next();
            if "\\+-*/,;.:@~=>&|<_\u{60}'^?!%#".contains(ch) {
                Kind::Operator
            } else {
                Kind::Error
            }
        })
    }

    fn context(&mut self, tail: &str, ch: char) {
        let word_end = tail
            .bytes()
            .take_while(|&b| b.is_ascii() && ascii_word(b as char))
            .count();
        if matches!(
            &tail[..word_end],
            "Assert"
                | "BackQuote"
                | "D"
                | "Defun"
                | "Deriv"
                | "For"
                | "ForEach"
                | "FromFile"
                | "FromString"
                | "Function"
                | "Integrate"
                | "InverseTaylor"
                | "Limit"
                | "LocalSymbols"
                | "Macro"
                | "MacroRule"
                | "MacroRulePattern"
                | "NIntegrate"
                | "Rule"
                | "RulePattern"
                | "Subst"
                | "TD"
                | "TExplicitSum"
                | "TSum"
                | "Taylor"
                | "Taylor1"
                | "Taylor2"
                | "Taylor3"
                | "ToFile"
                | "ToStdout"
                | "ToString"
                | "TraceRule"
                | "Until"
                | "While"
        ) && tail[word_end..]
            .trim_start_matches(js_space)
            .starts_with('(')
        {
            self.scopes.push(Scope::Body);
        }

        if ch == '[' && self.scopes.last() == Some(&Scope::Body) {
            self.scopes.pop();
        }
        let closer = match ch {
            '[' => Some(']'),
            '{' => Some('}'),
            '(' => Some(')'),
            _ => None,
        };
        if let Some(closer) = closer {
            self.scopes.push(Scope::Delimiter(closer));
        } else if self.scopes.last() == Some(&Scope::Delimiter(ch)) {
            self.scopes.pop();
        }
        if ch == ';' {
            while self.scopes.last() == Some(&Scope::Body) {
                self.scopes.pop();
            }
        }
    }

    fn string(&mut self, c: &mut Cursor<'_>) -> Kind {
        self.mode = if quoted(c, '"') {
            Mode::Code
        } else {
            Mode::String
        };
        Kind::String
    }

    fn comment(&mut self, c: &mut Cursor<'_>) -> Kind {
        if let Some(end) = c.rest().find("*/") {
            c.pos += end + 2;
            self.mode = Mode::Code;
        } else {
            c.end();
            self.mode = Mode::Comment;
        }
        Kind::Comment
    }

    pub(super) fn indent(&self, after: &str, unit: i32) -> Option<i32> {
        (self.mode == Mode::Code).then(|| {
            let closing = matches!(after, "]" | "];" | "}" | "};" | ");");
            (self.scopes.len() as i32 - i32::from(closing)) * unit
        })
    }
}

fn identifier_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || matches!(ch, '$' | '\'')
}
