use super::{Cursor, Dialect, Kind, ascii_word, js_space, quoted, whitespace};
use std::{borrow::Cow, collections::HashSet, sync::LazyLock};

static KEYWORDS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "base prefix select distinct reduced construct describe ask from named where order limit
     offset filter optional graph by asc desc as having undef values group minus in not service
     silent using insert delete union true false with data copy to move add create drop clear
     load into"
        .split_ascii_whitespace()
        .collect()
});
static BUILTINS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "str lang langmatches datatype bound sameterm isiri isuri iri uri bnode count sum min max avg
     sample group_concat rand abs ceil floor round concat substr strlen replace ucase lcase
     encode_for_uri contains strstarts strends strbefore strafter year month day hours minutes
     seconds timezone tz now uuid struuid md5 sha1 sha256 sha384 sha512 coalesce if strlang strdt
     isnumeric regex exists isblank isliteral a bind"
        .split_ascii_whitespace()
        .collect()
});

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct State {
    quote: Option<char>,
}

impl State {
    pub(super) fn token(&mut self, dialect: Dialect, c: &mut Cursor<'_>) -> Option<Kind> {
        self.read(dialect, c).0
    }

    fn read(&mut self, dialect: Dialect, c: &mut Cursor<'_>) -> (Option<Kind>, Option<char>) {
        if whitespace(c) {
            return (None, None);
        }
        let start = c.pos;
        let sparql = dialect == Dialect::Sparql;
        let ch = if let Some(quote) = self.quote {
            quote
        } else {
            c.next().expect("nonempty input")
        };
        let kind = match ch {
            '?' if sparql && c.peek().is_some_and(js_space) => Kind::Operator,
            '?' | '$' if sparql => {
                if c.peek().is_some_and(variable_start) {
                    c.next();
                    c.take(variable_more);
                }
                Kind::Local
            }
            '<' if !c.peek().is_some_and(|v| v == '=' || js_space(v)) => {
                c.take(|v| v != '>' && !js_space(v));
                c.eat(">");
                Kind::Atom
            }
            '"' | '\'' => {
                self.quote = (!quoted(c, ch)).then_some(ch);
                Kind::String
            }
            '{' | '}' | '(' | ')' | ',' | '.' | ';' | '[' | ']' => {
                return (sparql.then_some(Kind::Bracket), Some(ch));
            }
            '#' => {
                c.end();
                Kind::Comment
            }
            '*' | '+' | '-' | '<' | '>' | '=' | '&' | '|' if !sparql => {
                c.take(|v| "*+-<>=&|".contains(v));
                return (None, None);
            }
            '*' | '+' | '-' | '<' | '>' | '=' | '&' | '|' | '^' | '/' | '!' if sparql => {
                Kind::Operator
            }
            ':' if sparql => {
                local_name(c);
                Kind::Atom
            }
            ':' => Kind::Operator,
            '@' if sparql => {
                c.take(|v| v.is_ascii_alphanumeric() || v == '-');
                Kind::Directive
            }
            v if sparql && v.is_ascii_alphabetic() && prefix(c) => {
                local_name(c);
                Kind::Atom
            }
            v => {
                c.take(ascii_word);
                let text = &c.line[start..c.pos];
                if sparql {
                    let lower = if text.bytes().any(|b| b.is_ascii_uppercase()) {
                        Cow::Owned(text.to_ascii_lowercase())
                    } else {
                        Cow::Borrowed(text)
                    };
                    if BUILTINS.contains(lower.as_ref()) {
                        Kind::Meta
                    } else if KEYWORDS.contains(lower.as_ref()) {
                        Kind::Global
                    } else {
                        Kind::Word
                    }
                } else if c.peek() == Some(':') {
                    Kind::Property
                } else if ["@prefix", "@base", "a"]
                    .iter()
                    .any(|word| text.eq_ignore_ascii_case(word))
                {
                    Kind::Directive
                } else if v.is_ascii_uppercase() {
                    Kind::Comment
                } else {
                    Kind::Global
                }
            }
        };
        (Some(kind), None)
    }
}

fn variable_start(ch: char) -> bool {
    ascii_word(ch)
        || matches!(ch, '\u{00c0}'..='\u{00d6}' | '\u{00d8}'..='\u{00f6}'
            | '\u{00f8}'..='\u{02ff}' | '\u{0370}'..='\u{037d}' | '\u{037f}'..='\u{1fff}'
            | '\u{200c}'..='\u{200d}' | '\u{2070}'..='\u{218f}' | '\u{2c00}'..='\u{2fef}'
            | '\u{3001}'..='\u{d7ff}' | '\u{f900}'..='\u{fdcf}' | '\u{fdf0}'..='\u{fffd}')
}

fn variable_more(ch: char) -> bool {
    variable_start(ch)
        || matches!(ch, '\u{00b7}' | '\u{0300}'..='\u{036f}' | '\u{203f}'..='\u{2040}')
}

fn pn_char(ch: char) -> bool {
    ascii_word(ch) || ch == '-'
}

fn prefix(c: &mut Cursor<'_>) -> bool {
    let start = c.pos;
    c.take(|ch| pn_char(ch) || ch == '.');
    if (c.pos == start || c.line.as_bytes()[c.pos - 1] != b'.') && c.eat(":") {
        true
    } else {
        c.pos = start;
        false
    }
}

fn local_name(c: &mut Cursor<'_>) {
    while let Some(ch) = c.peek() {
        let rest = c.rest();
        match ch {
            ':' => {
                c.next();
            }
            v if pn_char(v) => {
                c.next();
            }
            '.' if rest[1..]
                .chars()
                .next()
                .is_some_and(|v| pn_char(v) || v == '\\' || v == '%') =>
            {
                c.next();
            }
            '\\' if rest[1..]
                .chars()
                .next()
                .is_some_and(|v| "-\\_~.!$&'()*+,;=/?#@%".contains(v)) =>
            {
                c.next();
                c.next();
            }
            '%' if rest
                .as_bytes()
                .get(1..3)
                .is_some_and(|bytes| bytes.iter().all(u8::is_ascii_hexdigit)) =>
            {
                c.pos += 3;
            }
            _ => break,
        }
    }
}

#[derive(Clone, Copy)]
enum FrameKind {
    Close(char),
    Pattern,
}

#[derive(Clone, Copy)]
struct Frame {
    kind: FrameKind,
    indent: usize,
    column: usize,
    aligned: Option<bool>,
}

#[derive(Clone, Default)]
pub(in super::super) struct Indentation {
    lexer: State,
    frames: Vec<Frame>,
    indent: usize,
}

impl Indentation {
    pub(in super::super) fn checkpointable(&self) -> bool {
        self.frames.len() <= 64
    }

    pub(in super::super) fn token(
        &mut self,
        dialect: Dialect,
        c: &mut Cursor<'_>,
        column: usize,
        indent: usize,
    ) {
        let start = c.pos;
        if start == 0 {
            if let Some(frame) = self.frames.last_mut() {
                frame.aligned.get_or_insert(false);
            }
            self.indent = indent;
        }
        let (kind, punctuation) = self.lexer.read(dialect, c);
        if c.line[start..c.pos].chars().all(js_space) {
            return;
        }
        if kind != Some(Kind::Comment)
            && let Some(frame) = self.frames.last_mut()
            && matches!(frame.kind, FrameKind::Close(_))
        {
            frame.aligned.get_or_insert(true);
        }
        match punctuation {
            Some('(') => self.push(FrameKind::Close(')'), column),
            Some('[') => self.push(FrameKind::Close(']'), column),
            Some('{') => self.push(FrameKind::Close('}'), column),
            Some(close @ (')' | ']' | '}')) => {
                while self.at_pattern() {
                    self.pop();
                }
                if matches!(self.frames.last().map(|f| f.kind), Some(FrameKind::Close(ch)) if ch == close)
                {
                    self.pop();
                    if close == '}' && dialect == Dialect::Sparql && self.at_pattern() {
                        self.pop();
                    }
                }
            }
            Some('.') if self.at_pattern() => self.pop(),
            _ if matches!(
                kind,
                Some(Kind::Atom | Kind::String | Kind::Word | Kind::Property | Kind::Local)
            ) =>
            {
                if let Some(frame) = self.frames.last_mut() {
                    match frame.kind {
                        FrameKind::Close('}' | ']') => self.push(FrameKind::Pattern, column),
                        FrameKind::Pattern if frame.aligned != Some(true) => {
                            frame.aligned = Some(true);
                            frame.column = column;
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    fn push(&mut self, kind: FrameKind, column: usize) {
        self.frames.push(Frame {
            kind,
            indent: self.indent,
            column,
            aligned: None,
        });
    }

    fn pop(&mut self) {
        self.indent = self.frames.pop().expect("active frame").indent;
    }

    fn at_pattern(&self) -> bool {
        self.frames
            .last()
            .is_some_and(|frame| matches!(frame.kind, FrameKind::Pattern))
    }

    pub(in super::super) fn column(&self, first: Option<char>, unit: usize) -> usize {
        let frame = self.frames.iter().rev().find(|frame| {
            !matches!(first, Some(']' | '}')) || !matches!(frame.kind, FrameKind::Pattern)
        });
        match frame {
            Some(Frame {
                kind: FrameKind::Pattern,
                column,
                ..
            }) => *column,
            Some(Frame {
                kind: FrameKind::Close(ch),
                indent,
                column,
                aligned,
            }) => {
                if *aligned == Some(true) {
                    column + usize::from(first != Some(*ch))
                } else {
                    indent + if first == Some(*ch) { 0 } else { unit }
                }
            }
            None => 0,
        }
    }
}
