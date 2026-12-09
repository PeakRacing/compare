//! Message separators and folded headers in the desktop Mbox mode.

use super::{Cursor, Kind, line_end};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Part {
    #[default]
    Body,
    Separator,
    Header,
    HeaderWithEmail,
    Subject,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct State {
    part: Part,
    in_headers: bool,
}

impl State {
    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if c.pos == 0 {
            if matches!(
                self.part,
                Part::Header | Part::HeaderWithEmail | Part::Subject
            ) && c.peek().is_some_and(|ch| ch == ' ' || ch == '\t')
            {
                c.next();
                return None;
            }
            if c.eat("From ") {
                self.part = Part::Separator;
                self.in_headers = true;
                return Some(Kind::Atom);
            }
            if let Some(at) = c.rest().find(':') {
                let word = &c.rest()[..at];
                let known = c.line.as_bytes().get(at + 1) == Some(&b' ');
                let part = match word {
                    "Subject" if known => Some(Part::Subject),
                    "Date" | "Comments" | "Keywords" | "Resent-Date" if known => Some(Part::Header),
                    "From" | "Sender" | "Reply-To" | "To" | "Cc" | "Bcc" | "Message-ID"
                    | "In-Reply-To" | "References" | "Resent-From" | "Resent-Sender"
                    | "Resent-To" | "Resent-Cc" | "Resent-Bcc" | "Resent-Message-ID"
                    | "Return-Path" | "Received"
                        if known =>
                    {
                        Some(Part::HeaderWithEmail)
                    }
                    _ if self.in_headers && !word.is_empty() => {
                        self.part = Part::HeaderWithEmail;
                        c.pos += at + 1;
                        return Some(Kind::Atom);
                    }
                    _ => None,
                };
                if let Some(part) = part {
                    self.part = part;
                    self.in_headers = true;
                    c.pos += at + 2;
                    return Some(Kind::Atom);
                }
            }
            self.part = Part::Body;
            self.in_headers = false;
        }
        match self.part {
            Part::Body => {
                c.end();
                None
            }
            Part::Subject | Part::Header => {
                c.end();
                Some(if self.part == Part::Subject {
                    Kind::Heading
                } else {
                    Kind::String
                })
            }
            Part::HeaderWithEmail => {
                // The optional angle brackets are recognized within a single
                // display line, including the folded continuation of a header.
                let rest = c.rest();
                let segment = rest.split(line_end).next().unwrap();
                if let Some(open) = segment.find('<')
                    && let Some(close) = segment[open + 1..].find('>')
                {
                    if open != 0 {
                        c.pos += open;
                        return Some(Kind::String);
                    }
                    c.pos += close + 2;
                    return Some(Kind::LinkedString);
                }
                c.end();
                Some(Kind::String)
            }
            Part::Separator => {
                let rest = c.rest();
                let segment = rest.split(line_end).next().unwrap();
                let first_word = rest.split(' ').next().unwrap();
                if contains_email(first_word) {
                    c.pos += first_word.len();
                    return Some(Kind::Link);
                }
                let mut from = first_word.len() + 1;
                for word in rest.split(' ').skip(1) {
                    if from > segment.len() {
                        break;
                    }
                    if contains_email(word) {
                        c.pos += from;
                        return Some(Kind::Atom);
                    }
                    from += word.len() + 1;
                }
                c.end();
                Some(Kind::Atom)
            }
        }
    }
}

fn contains_email(word: &str) -> bool {
    word.len() >= 3 && word.as_bytes()[1..word.len() - 1].contains(&b'@')
}
