//! GSS stream grammar (CodeMirror legacy CSS mode, MIT).

use super::super::indentation::columns;
use super::css::{Mode, words};
use super::{Cursor, Kind, ascii_lower, ascii_word, js_space, whitespace};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lex {
    Plain,
    At(AtRule),
    Hash,
    Class,
    Prefix,
    Word,
    VariableDefinition,
    Punctuation(char),
    Comment,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AtRule {
    Component,
    Document,
    Media,
    Restricted(Restriction),
    Keyframes,
    Other,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Top,
    Block,
    MaybeProperty,
    Property,
    Parens,
    Pseudo,
    DocumentTypes,
    AtBlock,
    AtComponent,
    AtParens,
    BeforeRestricted,
    Restricted,
    Keyframes,
    At,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Restriction {
    #[default]
    None,
    Font,
    Counter,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Context {
    phase: Phase,
    indent: usize,
    add_unit: bool,
}

impl Context {
    fn column(self, unit: i32) -> i32 {
        self.indent as i32 + if self.add_unit { unit } else { 0 }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct State {
    mode: Mode,
    last_lex: Lex,
    phase: Phase,
    stack: Vec<Context>,
    restriction: Restriction,
    tab_width: usize,
    row_indent: usize,
    starts_inside_scalar: bool,
}

impl State {
    pub(super) fn new(tab_width: usize) -> Self {
        Self {
            mode: Mode::Code,
            last_lex: Lex::Plain,
            phase: Phase::Top,
            stack: vec![Context::default()],
            restriction: Restriction::None,
            tab_width: tab_width.max(1),
            row_indent: 0,
            starts_inside_scalar: false,
        }
    }

    pub(super) fn checkpointable(&self) -> bool {
        self.stack.len() <= 64
    }

    pub(super) fn starts_inside_scalar(&self) -> bool {
        self.starts_inside_scalar
    }

    pub(super) fn token(
        &mut self,
        c: &mut Cursor<'_>,
        position: Option<(usize, usize)>,
    ) -> Option<Kind> {
        let start = c.pos;
        self.starts_inside_scalar = false;
        if let Some((_, indent)) = position {
            self.row_indent = indent;
        } else if start == 0 {
            let leading = c.line.len() - c.line.trim_start_matches(js_space).len();
            self.row_indent = columns(&c.line[..leading], 0, self.tab_width);
        }
        loop {
            let (lex, style) = match self.mode {
                Mode::Code if whitespace(c) => return None,
                Mode::Code => self.code(c),
                Mode::Comment => self.comment(c),
                Mode::Literal(quote) => self.literal(c, quote),
                Mode::Url => {
                    self.mode.url(c);
                    (Lex::Punctuation('('), None)
                }
            };
            self.last_lex = lex;
            let style = if lex == Lex::Comment {
                style
            } else {
                self.transition(lex, &c.line[start..c.pos], style)
            };
            if c.pos > start {
                return style;
            }
            // A URL can finish before its closing parenthesis.
        }
    }

    fn code(&mut self, c: &mut Cursor<'_>) -> (Lex, Option<Kind>) {
        let start = c.pos;
        let ch = c.next().expect("nonempty line");
        match ch {
            '/' if c.eat("*") => self.comment(c),
            '@' => {
                c.take(identifier);
                (
                    Lex::At(at_rule(&c.line[start..c.pos])),
                    Some(Kind::Definition),
                )
            }
            '=' => (Lex::Plain, None),
            '~' | '|' if c.eat("=") => (Lex::Plain, None),
            '"' | '\'' => self.literal(c, ch),
            '#' => {
                c.take(identifier);
                (Lex::Hash, Some(Kind::Atom))
            }
            '!' => {
                whitespace(c);
                c.take(ascii_word);
                (Lex::Plain, Some(Kind::Global))
            }
            '0'..='9' => unit(c),
            '.' if c.peek().is_some_and(|ch| ch.is_ascii_digit()) => unit(c),
            '-' if c.peek().is_some_and(|ch| ch.is_ascii_digit() || ch == '.') => unit(c),
            '-' if c.eat("-") => {
                c.take(identifier);
                if c.rest().trim_start_matches(js_space).starts_with(':') {
                    (Lex::VariableDefinition, Some(Kind::Definition))
                } else {
                    (Lex::Plain, Some(Kind::Word))
                }
            }
            '-' if vendor_prefix(c) => (Lex::Prefix, Some(Kind::Directive)),
            // A standalone hyphen leaves the stream mode's token type unchanged.
            '-' => (self.last_lex, None),
            ',' | '+' | '>' | '*' | '/' => (Lex::Plain, None),
            '.' if class_name(c) => (Lex::Class, Some(Kind::Modifier)),
            ':' | ';' | '{' | '}' | '[' | ']' | '(' | ')' => (Lex::Punctuation(ch), None),
            _ if function(c) => {
                // A failed high-surrogate probe leaves the embedded function
                // token starting from the low surrogate in CodeMirror.
                self.starts_inside_scalar = ch.len_utf16() == 2;
                let name = ascii_lower(&c.line[start..c.pos]);
                if matches!(name.as_ref(), "url" | "url-prefix" | "domain" | "regexp") {
                    self.mode = Mode::Url;
                }
                (Lex::Plain, Some(Kind::FunctionName))
            }
            _ if identifier(ch) => {
                c.take(identifier);
                (Lex::Word, Some(Kind::Member))
            }
            _ => (Lex::Plain, None),
        }
    }

    fn comment(&mut self, c: &mut Cursor<'_>) -> (Lex, Option<Kind>) {
        self.mode.comment(c);
        (Lex::Comment, Some(Kind::Comment))
    }

    fn literal(&mut self, c: &mut Cursor<'_>, quote: char) -> (Lex, Option<Kind>) {
        self.mode.literal(c, quote);
        (Lex::Plain, Some(Kind::String))
    }

    fn context(&self) -> Context {
        *self.stack.last().expect("root context")
    }

    fn push(&mut self, phase: Phase, add_unit: bool) -> Phase {
        self.stack.push(Context {
            phase,
            indent: self.row_indent,
            add_unit,
        });
        phase
    }

    fn pop(&mut self) -> Phase {
        if self.stack.len() > 1 {
            self.stack.pop();
        }
        self.context().phase
    }

    fn transition(&mut self, lex: Lex, token: &str, mut style: Option<Kind>) -> Option<Kind> {
        use Lex::Punctuation as P;
        let mut phase = self.phase;
        let word = if lex == Lex::Word {
            ascii_lower(token)
        } else {
            "".into()
        };
        let flags = if lex == Lex::Word {
            words::lookup(&word)
        } else {
            0
        };
        self.phase = loop {
            break match phase {
                Phase::Top => match lex {
                    P('{') => self.push(Phase::Block, true),
                    P('}') => self.pop(),
                    Lex::At(AtRule::Component) => self.push(Phase::AtComponent, true),
                    Lex::At(AtRule::Document) => self.push(Phase::DocumentTypes, true),
                    Lex::At(AtRule::Media) => self.push(Phase::AtBlock, true),
                    Lex::At(AtRule::Restricted(restriction)) => {
                        self.restriction = restriction;
                        Phase::BeforeRestricted
                    }
                    Lex::At(AtRule::Keyframes) => Phase::Keyframes,
                    Lex::At(AtRule::Other) => self.push(Phase::At, true),
                    Lex::Hash => {
                        style = Some(Kind::Meta);
                        self.context().phase
                    }
                    Lex::Word => {
                        style = Some(Kind::Tag);
                        self.context().phase
                    }
                    Lex::VariableDefinition => Phase::MaybeProperty,
                    P(':') => Phase::Pseudo,
                    _ => self.context().phase,
                },
                Phase::Block if lex == Lex::Word => {
                    style = Some(property(flags, Kind::Error));
                    Phase::MaybeProperty
                }
                Phase::Block if matches!(lex, Lex::Hash | Lex::Class) => {
                    style = Some(Kind::Error);
                    Phase::Block
                }
                Phase::Block if lex == Lex::Prefix => Phase::Block,
                Phase::Block => {
                    phase = Phase::Top;
                    continue;
                }
                Phase::MaybeProperty if lex == P(':') => self.push(Phase::Property, true),
                Phase::MaybeProperty => {
                    phase = self.context().phase;
                    continue;
                }
                Phase::Property | Phase::Parens => match lex {
                    P(';' | ')')
                        if (phase == Phase::Property && lex == P(';'))
                            || (phase == Phase::Parens && lex == P(')')) =>
                    {
                        self.pop()
                    }
                    P('{' | '}') => {
                        phase = self.pop();
                        continue;
                    }
                    P('(') => self.push(Phase::Parens, true),
                    Lex::Word => {
                        style = Some(value(flags, Kind::Word));
                        phase
                    }
                    Lex::Hash if phase == Phase::Property && !hex_color(token) => {
                        style = Some(Kind::Error);
                        phase
                    }
                    _ => phase,
                },
                Phase::Pseudo if lex == Lex::Prefix => Phase::Pseudo,
                Phase::Pseudo if lex == Lex::Word => {
                    style = Some(Kind::Constant);
                    self.context().phase
                }
                Phase::Pseudo => {
                    phase = self.context().phase;
                    continue;
                }
                Phase::DocumentTypes
                    if lex == Lex::Word && token == word && flags & words::DOCUMENT != 0 =>
                {
                    style = Some(Kind::Tag);
                    self.context().phase
                }
                Phase::AtParens if lex == P(')') => self.pop(),
                Phase::AtParens if matches!(lex, P('{' | '}')) => {
                    self.pop();
                    phase = self.pop();
                    continue;
                }
                Phase::DocumentTypes | Phase::AtBlock | Phase::AtParens => match lex {
                    P('(') => self.push(Phase::AtParens, true),
                    P('}' | ';') => {
                        phase = self.pop();
                        continue;
                    }
                    P('{') => {
                        self.pop();
                        self.push(Phase::Top, true)
                    }
                    Lex::Word => {
                        style = Some(media(&word, flags));
                        self.context().phase
                    }
                    _ => self.context().phase,
                },
                Phase::AtComponent => match lex {
                    P('}') => {
                        phase = self.pop();
                        continue;
                    }
                    P('{') => {
                        self.pop();
                        self.push(Phase::Top, false)
                    }
                    Lex::Word => {
                        style = Some(Kind::Error);
                        self.context().phase
                    }
                    _ => self.context().phase,
                },
                Phase::BeforeRestricted if lex == P('{') => self.push(Phase::Restricted, true),
                Phase::BeforeRestricted
                    if lex == Lex::Word && self.restriction == Restriction::Counter =>
                {
                    style = Some(Kind::Word);
                    Phase::BeforeRestricted
                }
                Phase::BeforeRestricted => {
                    phase = self.context().phase;
                    continue;
                }
                Phase::Restricted => match lex {
                    P('}') => {
                        self.restriction = Restriction::None;
                        self.pop()
                    }
                    Lex::Word => {
                        let allowed = match self.restriction {
                            Restriction::Font => flags & words::FONT != 0,
                            Restriction::Counter => flags & words::COUNTER != 0,
                            Restriction::None => true,
                        };
                        style = Some(if allowed { Kind::Member } else { Kind::Error });
                        Phase::MaybeProperty
                    }
                    _ => Phase::Restricted,
                },
                Phase::Keyframes if lex == Lex::Word => {
                    style = Some(Kind::Word);
                    Phase::Keyframes
                }
                Phase::Keyframes if lex == P('{') => self.push(Phase::Top, true),
                Phase::Keyframes => {
                    phase = self.context().phase;
                    continue;
                }
                Phase::At => match lex {
                    P(';') => self.pop(),
                    P('{' | '}') => {
                        phase = self.pop();
                        continue;
                    }
                    Lex::Word => {
                        style = Some(Kind::Tag);
                        Phase::At
                    }
                    Lex::Hash => {
                        style = Some(Kind::Meta);
                        Phase::At
                    }
                    _ => Phase::At,
                },
            };
        };
        style
    }

    pub(super) fn indent(&self, after: &str, unit: i32) -> i32 {
        let head = after.chars().next();
        let mut index = self.stack.len() - 1;
        let mut indent = self.stack[index].column(unit);
        if self.stack[index].phase == Phase::Property
            && matches!(head, Some('}' | ')'))
            && index > 0
        {
            index -= 1;
        }
        let phase = self.stack[index].phase;
        if index > 0 {
            if head == Some('}') && matches!(phase, Phase::Block | Phase::Top | Phase::Restricted) {
                indent = self.stack[index - 1].column(unit);
            } else if head == Some(')') && matches!(phase, Phase::Parens | Phase::AtParens)
                || head == Some('{') && matches!(phase, Phase::At | Phase::AtBlock)
            {
                indent = (self.stack[index].column(unit) - unit).max(0);
            }
        }
        indent
    }
}

fn at_rule(token: &str) -> AtRule {
    let lower = ascii_lower(token);
    let lower = lower.as_ref();
    if lower.contains("@component") {
        return AtRule::Component;
    }
    match lower {
        "@document" | "@-moz-document" => AtRule::Document,
        "@media" | "@supports" | "@import" => AtRule::Media,
        "@keyframes" | "@-moz-keyframes" | "@-ms-keyframes" | "@-o-keyframes"
        | "@-webkit-keyframes" => AtRule::Keyframes,
        _ if lower.starts_with("@font-face") || lower.starts_with("@counter-style") => {
            AtRule::Restricted(match token {
                "@font-face" => Restriction::Font,
                "@counter-style" => Restriction::Counter,
                _ => Restriction::None,
            })
        }
        _ => AtRule::Other,
    }
}

fn identifier(ch: char) -> bool {
    ascii_word(ch) || matches!(ch, '\\' | '-')
}

fn unit(c: &mut Cursor<'_>) -> (Lex, Option<Kind>) {
    c.take(|ch| ascii_word(ch) || matches!(ch, '.' | '%'));
    (Lex::Plain, Some(Kind::Number))
}

fn vendor_prefix(c: &mut Cursor<'_>) -> bool {
    let len = super::ascii_word_prefix(c.rest()).len();
    if len > 0 && c.rest()[len..].starts_with('-') {
        c.pos += len + 1;
        true
    } else {
        false
    }
}

fn class_name(c: &mut Cursor<'_>) -> bool {
    let after = c.rest().strip_prefix('-').unwrap_or(c.rest());
    if after.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_') {
        if after.len() != c.rest().len() {
            c.next();
        }
        c.take(|ch| ascii_word(ch) || ch == '-');
        true
    } else {
        false
    }
}

fn function(c: &mut Cursor<'_>) -> bool {
    let len = c
        .rest()
        .bytes()
        .take_while(|ch| ascii_word(*ch as char) || *ch == b'-' || *ch == b'.')
        .count();
    if len > 0 && c.rest()[len..].starts_with('(') {
        c.pos += len;
        true
    } else {
        false
    }
}

fn hex_color(token: &str) -> bool {
    let hex = &token[1..];
    matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|ch| ch.is_ascii_hexdigit())
}

fn property(mask: u32, fallback: Kind) -> Kind {
    if mask & words::PROPERTY != 0 {
        Kind::Member
    } else if mask & words::NONSTANDARD != 0 {
        Kind::Value
    } else {
        fallback
    }
}

fn value(mask: u32, fallback: Kind) -> Kind {
    if mask & words::VALUE != 0 {
        Kind::Atom
    } else if mask & words::COLOR != 0 {
        Kind::Global
    } else {
        fallback
    }
}

fn media(word: &str, mask: u32) -> Kind {
    if matches!(word, "only" | "not" | "and" | "or") {
        Kind::Global
    } else if mask & words::MEDIA_TYPE != 0 {
        Kind::Attribute
    } else if mask & words::MEDIA_FEATURE != 0 {
        Kind::Member
    } else if mask & words::MEDIA_VALUE != 0 {
        Kind::Global
    } else {
        property(mask, value(mask, Kind::Error))
    }
}
