//! Cucumber feature documents use the localized vocabulary of the desktop editor.
use super::{Cursor, Kind, js_space};

mod keywords;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Argument {
    #[default]
    None,
    Allowed,
    DocString,
    TableHeader,
    TableBody,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct State {
    feature_seen: bool,
    background_allowed: bool,
    steps_allowed: bool,
    placeholders: bool,
    keyword_line: bool,
    argument: Argument,
}

impl State {
    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        let line_start = c.pos == 0;
        c.take(js_space);
        if line_start {
            self.keyword_line = false;
            if matches!(self.argument, Argument::TableHeader | Argument::TableBody) {
                self.argument = if c.peek() == Some('|') {
                    Argument::TableBody
                } else {
                    Argument::None
                };
            }
        }
        match self.argument {
            Argument::DocString => {
                if c.eat("\"\"\"") {
                    self.argument = Argument::None;
                } else {
                    c.take(|ch| !matches!(ch, '\r' | '\u{2028}' | '\u{2029}'));
                }
                return Some(Kind::String);
            }
            Argument::TableHeader | Argument::TableBody => {
                if c.eat("|") {
                    c.take(js_space);
                    return Some(Kind::Value);
                }
                c.take(|ch| ch != '|');
                return Some(if self.argument == Argument::TableHeader {
                    Kind::Meta
                } else {
                    Kind::String
                });
            }
            Argument::Allowed if c.eat("\"\"\"") => {
                self.argument = Argument::DocString;
                return Some(Kind::String);
            }
            Argument::Allowed if c.eat("|") => {
                self.argument = Argument::TableHeader;
                return Some(Kind::Value);
            }
            _ => {}
        }
        let first = c.peek()?;
        if first == '#' {
            c.take(|ch| !matches!(ch, '\r' | '\u{2028}' | '\u{2029}'));
            return Some(Kind::Comment);
        }
        if first == '@'
            && !self.keyword_line
            && c.rest()[1..].chars().next().is_some_and(|ch| !js_space(ch))
        {
            c.take(|ch| !js_space(ch));
            return Some(Kind::Property);
        }
        if !self.keyword_line && c.regex(&keywords::FEATURE) {
            self.feature_seen = true;
            self.background_allowed = true;
            self.steps_allowed = false;
            self.placeholders = false;
        } else if !self.keyword_line && self.background_allowed && c.regex(&keywords::BACKGROUND) {
            self.background_allowed = false;
            self.steps_allowed = true;
            self.placeholders = false;
        } else if !self.keyword_line && self.feature_seen && c.regex(&keywords::OUTLINE) {
            self.steps_allowed = true;
            self.placeholders = true;
        } else if self.feature_seen && c.regex(&keywords::EXAMPLES) {
            self.placeholders = false;
            self.steps_allowed = true;
            self.background_allowed = false;
            self.argument = Argument::Allowed;
            return Some(Kind::Global);
        } else if !self.keyword_line && self.feature_seen && c.regex(&keywords::SCENARIO) {
            self.background_allowed = false;
            self.steps_allowed = true;
            self.placeholders = false;
        } else if !self.keyword_line && self.steps_allowed && c.regex(&keywords::STEP) {
            self.placeholders = true;
            self.argument = Argument::Allowed;
            self.keyword_line = true;
            return Some(Kind::Global);
        } else {
            if c.eat("\"") {
                c.take(|ch| ch != '"');
                c.eat("\"");
                return Some(Kind::String);
            }
            if self.placeholders && c.eat("<") {
                c.take(|ch| ch != '>');
                c.eat(">");
                return Some(Kind::Word);
            }
            c.next();
            c.take(|ch| !matches!(ch, '@' | '"' | '<' | '#'));
            return None;
        }
        self.keyword_line = true;
        self.argument = Argument::None;
        Some(Kind::Global)
    }
}
