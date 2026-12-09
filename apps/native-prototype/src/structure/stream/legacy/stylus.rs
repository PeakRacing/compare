//! Stylus stream grammar (CodeMirror legacy mode, MIT).

use super::super::indentation::columns;
use super::css::{Mode, words};
use super::{Cursor, JS_SPACE_CLASS, Kind, ascii_lower, ascii_word, js_space, whitespace};
use regex::Regex;
use std::sync::LazyLock;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lex {
    Plain,
    At,
    Word,
    VariableName,
    Reference,
    Unit,
    Mixin,
    BlockMixin,
    Hash,
    Class,
    Vendor,
    WordOperator,
    Symbol(char),
    Punctuation(char),
    Literal,
    Comment,
}

#[derive(Clone, Copy)]
struct Lexeme<'a> {
    kind: Lex,
    text: &'a str,
    word: u32,
    starts_line: bool,
    ends_line: bool,
    starts_block: bool,
    interpolation: bool,
    pseudo: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Block,
    Parens,
    Vendor,
    Pseudo,
    At,
    AtParens,
    Keyframes,
    Interpolation,
    Extend,
    VariableName,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Line {
    column: i32,
    word_flags: u32,
    starts_comment: bool,
    ends_comma: bool,
    has_selector: bool,
    starts_brace: bool,
    starts_vendor: bool,
    property_indent_cue: bool,
}

impl Line {
    fn new(text: &str, column: i32) -> Self {
        let text = text.trim_matches(js_space);
        Self {
            column,
            word_flags: word_flags(text),
            starts_comment: text.starts_with("/*"),
            ends_comma: text.ends_with(','),
            has_selector: text.contains(is_selector),
            starts_brace: text.starts_with('{'),
            starts_vendor: VENDOR.is_match(text),
            property_indent_cue: text.starts_with(|ch| is_selector(ch) || matches!(ch, '@' | '-'))
                || text.ends_with('=')
                || text
                    .strip_prefix('$')
                    .is_some_and(|tail| tail.starts_with(property_char)),
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Row {
    line: Line,
    first_flags: u32,
    content_end: usize,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Context {
    phase: Phase,
    base: i32,
    units: i32,
    line: Line,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct State {
    mode: Mode,
    phase: Phase,
    stack: Vec<Context>,
    tab_width: usize,
    row: Row,
}

impl State {
    pub(super) fn new(tab_width: usize) -> Self {
        Self {
            mode: Mode::Code,
            phase: Phase::Block,
            stack: vec![Context::default()],
            tab_width: tab_width.max(1),
            row: Row::default(),
        }
    }

    pub(super) fn checkpointable(&self) -> bool {
        self.stack.len() <= 64
    }

    pub(super) fn token(
        &mut self,
        c: &mut Cursor<'_>,
        position: Option<(usize, usize)>,
    ) -> Option<Kind> {
        let start = c.pos;
        if start == 0 {
            let leading = c.line.len() - c.line.trim_start_matches(js_space).len();
            let column = position.map_or_else(
                || columns(&c.line[..leading], 0, self.tab_width),
                |(_, indent)| indent,
            );
            let first = CONTEXT_WORD.find(c.line).map_or("", |value| value.as_str());
            self.row = Row {
                line: Line::new(first, column as i32),
                first_flags: word_flags(first_word(c.line)),
                content_end: c.line.trim_end_matches(js_space).len(),
            };
        }
        loop {
            let (lex, style) = match self.mode {
                Mode::Code if whitespace(c) => return None,
                Mode::Code => {
                    self.stack.last_mut().expect("root context").line = self.row.line;
                    self.code(c)
                }
                Mode::Comment => self.comment(c),
                Mode::Literal(quote) => self.literal(c, quote),
                Mode::Url => {
                    self.mode.url(c);
                    (Lex::Punctuation('('), None)
                }
            };
            let style = self.transition(c, start, lex, style);
            if c.pos > start {
                return style;
            }
            // A URL continuation leaves the closing parenthesis unconsumed.
        }
    }

    fn comment(&mut self, c: &mut Cursor<'_>) -> (Lex, Option<Kind>) {
        self.mode.comment(c);
        (Lex::Comment, Some(Kind::Comment))
    }

    fn literal(&mut self, c: &mut Cursor<'_>, quote: char) -> (Lex, Option<Kind>) {
        self.mode.literal(c, quote);
        (Lex::Literal, Some(Kind::String))
    }

    fn code(&mut self, c: &mut Cursor<'_>) -> (Lex, Option<Kind>) {
        let start = c.pos;
        let head = c.peek().expect("nonempty line");
        if c.eat("//") {
            c.end();
            return (Lex::Comment, Some(Kind::Comment));
        }
        if c.eat("/*") {
            return self.comment(c);
        }
        if matches!(head, '"' | '\'') {
            c.next();
            return self.literal(c, head);
        }
        if c.eat("@") {
            c.take(|ch| ascii_word(ch) || matches!(ch, '\\' | '-'));
            return (Lex::At, Some(Kind::Definition));
        }
        if c.eat("#") {
            if hex_color(c) {
                return (Lex::Plain, Some(Kind::Atom));
            }
            if c.peek().is_some_and(|ch| ch.is_ascii_alphabetic()) {
                c.take(word_dash);
                return (Lex::Hash, Some(Kind::Meta));
            }
        }
        if c.regex(&VENDOR) {
            return (Lex::Vendor, Some(Kind::Directive));
        }
        if c.regex(&NUMBER) {
            c.take(|ch| ch.is_ascii_alphabetic() || ch == '%');
            return (Lex::Unit, Some(Kind::Number));
        }
        if head == '!' {
            c.next();
            let keyword = c.regex(&IMPORTANT);
            return (
                Lex::Plain,
                Some(if keyword {
                    Kind::Global
                } else {
                    Kind::Operator
                }),
            );
        }
        if head == '.' && c.regex(&CLASS) {
            return (Lex::Class, Some(Kind::Modifier));
        }
        if eat_word(c, &["domain", "regexp", "url-prefix", "url"]) {
            if c.peek() == Some('(') {
                self.mode = Mode::Url;
            }
            return (Lex::Word, Some(Kind::Member));
        }
        if c.regex(&MIXIN) {
            c.pos -= 1;
            return (Lex::Mixin, Some(Kind::Global));
        }
        if c.regex(&BLOCK_MIXIN) {
            c.pos -= 1;
            return (Lex::BlockMixin, Some(Kind::Global));
        }
        if c.line.trim_start_matches(js_space).starts_with('&') && c.regex(&BEM_CLASS) {
            return (Lex::Class, Some(Kind::Modifier));
        }
        if reference(c) {
            return (Lex::Reference, Some(Kind::Property));
        }
        if eat_word(
            c,
            &[
                "in",
                "and",
                "or",
                "not",
                "is not",
                "is a",
                "is",
                "isnt",
                "defined",
                "if unless",
            ],
        ) {
            return (Lex::WordOperator, Some(Kind::Operator));
        }
        if c.regex(&WORD) {
            if variable_suffix(c.rest())
                && word_flags(&c.line[start..c.pos]) & words::STYLUS_TAG == 0
            {
                c.eat(".");
                return (Lex::VariableName, Some(Kind::Word));
            }
            return (Lex::Word, Some(Kind::Word));
        }
        if c.regex(&OPERATOR) {
            let lex = match &c.line[start..c.pos] {
                "=" => Lex::Symbol('='),
                "*" => Lex::Symbol('*'),
                _ => Lex::Plain,
            };
            return (lex, Some(Kind::Operator));
        }
        if ":;,{}[]()".contains(head) {
            c.next();
            return (Lex::Punctuation(head), None);
        }
        c.next();
        (Lex::Plain, None)
    }

    fn context(&self) -> Context {
        *self.stack.last().expect("root context")
    }

    fn push(&mut self, phase: Phase, add_unit: bool) -> Phase {
        self.stack.push(Context {
            phase,
            base: self.row.line.column,
            units: i32::from(add_unit),
            line: Line::default(),
        });
        phase
    }

    fn pop(&mut self) -> Phase {
        if self.stack.len() > 1 {
            self.stack.pop();
        }
        self.context().phase
    }

    fn transition(
        &mut self,
        c: &mut Cursor<'_>,
        start: usize,
        lex: Lex,
        mut style: Option<Kind>,
    ) -> Option<Kind> {
        use Lex::Punctuation as P;
        let token = &c.line[start..c.pos];
        let word = if lex == Lex::Word {
            word_flags(token)
        } else {
            0
        };
        let end = c.pos >= self.row.content_end;
        let first_flags = self.row.first_flags;
        let starts_line = start == 0 || c.line.trim_start_matches(js_space).starts_with(token);
        let starts_block =
            (end && matches!(lex, P('{' | ']') | Lex::Hash | Lex::Class)) || lex == Lex::BlockMixin;
        let interpolation = lex == P('{') && starts_interpolation(c.rest());
        let pseudo = lex == P(':')
            && c.rest()
                .starts_with(|ch: char| ch.is_ascii_lowercase() || ch == '-');
        let lexeme = Lexeme {
            kind: lex,
            text: token,
            word,
            starts_line,
            ends_line: end,
            starts_block,
            interpolation,
            pseudo,
        };
        let mut phase = self.phase;
        self.phase = loop {
            break match phase {
                Phase::Block => self.block(c, lexeme, &mut style),
                Phase::Parens => match lex {
                    P('(') => self.push(Phase::Parens, true),
                    P(')')
                        if self
                            .stack
                            .iter()
                            .rev()
                            .nth(1)
                            .is_some_and(|ctx| ctx.phase == Phase::Parens) =>
                    {
                        self.pop()
                    }
                    P(')') => {
                        let nested = ((end && MIXIN.is_match(c.line))
                            || first_flags & words::STYLUS_BLOCK != 0
                            || (!ASSIGNMENT.is_match(c.line)
                                && first_flags & words::STYLUS_TAG != 0))
                            || (end && !assignment_or_argument_line(c.line));
                        self.push(Phase::Block, nested)
                    }
                    Lex::At if is_property(word_flags(&token[1..])) => {
                        style = Some(Kind::Word);
                        self.context().phase
                    }
                    Lex::Word => {
                        style = if is_property(word)
                            && word & (words::STYLUS_BLOCK | words::STYLUS_TAG) == 0
                            || token == "to"
                        {
                            Some(Kind::Atom)
                        } else if word & words::STYLUS_TAG != 0 && is_tag_variable(token) {
                            Some(Kind::Word)
                        } else {
                            Some(word_value(token, word))
                        };
                        self.context().phase
                    }
                    Lex::VariableName => self.push(Phase::VariableName, true),
                    _ if pseudo => self.push(Phase::Pseudo, true),
                    _ => self.context().phase,
                },
                Phase::Vendor => {
                    if lex == Lex::Word {
                        style = Some(Kind::Member);
                        self.push(Phase::Block, false)
                    } else {
                        self.pop()
                    }
                }
                Phase::Pseudo if !is_property(first_flags) => {
                    c.take(|ch| ch.is_ascii_lowercase() || ch == '-');
                    style = Some(Kind::Property);
                    if c.pos >= self.row.content_end {
                        self.push(Phase::Block, true)
                    } else {
                        self.pop()
                    }
                }
                Phase::Pseudo => {
                    phase = self.pop();
                    continue;
                }
                Phase::AtParens if matches!(lex, P('{' | '}')) => self.context().phase,
                Phase::AtParens if lex == P(')') => {
                    self.push(if end { Phase::Block } else { Phase::At }, true)
                }
                Phase::AtParens if lex == Lex::Word => {
                    let lower = ascii_lower(token);
                    style = if lower.starts_with("max") || lower.starts_with("min") {
                        Some(Kind::Member)
                    } else if word & words::STYLUS_TAG != 0 {
                        Some(if is_tag_variable(&lower) {
                            Kind::Word
                        } else {
                            Kind::Atom
                        })
                    } else {
                        Some(word_value(&lower, word))
                    };
                    self.context().phase
                }
                Phase::At | Phase::AtParens => match lex {
                    P('(') => self.push(Phase::AtParens, true),
                    _ if starts_block => self.push(Phase::Block, true),
                    _ if interpolation => self.push(Phase::Interpolation, true),
                    Lex::Word => {
                        style = Some(at_word(token, word));
                        if end && style == Some(Kind::Tag) {
                            self.push(Phase::Block, true)
                        } else {
                            self.context().phase
                        }
                    }
                    Lex::WordOperator if matches!(token, "not" | "and" | "or") => {
                        style = Some(Kind::Global);
                        self.context().phase
                    }
                    _ => self.context().phase,
                },
                Phase::Keyframes => {
                    if self.row.line.column == 0
                        && ((lex == P('}') && starts_line)
                            || matches!(lex, P(']') | Lex::Hash | Lex::Class)
                            || word_flags(token) & words::STYLUS_TAG != 0)
                        && self.stack.len() > 1
                    {
                        phase = self.pop();
                        continue;
                    }
                    match lex {
                        P('{') => self.push(Phase::Keyframes, true),
                        P('}') if starts_line && self.stack.len() > 1 => {
                            let popped = self.stack.pop().unwrap();
                            let parent = self.stack.last_mut().unwrap();
                            parent.base = popped.base;
                            parent.units = popped.units - 1;
                            parent.phase
                        }
                        P('}') => self.push(Phase::Keyframes, true),
                        Lex::Unit
                            if token.strip_suffix('%').is_some_and(|text| {
                                !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
                            }) =>
                        {
                            self.push(Phase::Keyframes, true)
                        }
                        Lex::Word if flow_word(word) => {
                            style = Some(Kind::Global);
                            self.push(Phase::Keyframes, true)
                        }
                        Lex::Word => {
                            style = Some(word_value(token, word));
                            self.context().phase
                        }
                        Lex::At if at_block(token) => {
                            self.push(if end { Phase::Block } else { Phase::At }, true)
                        }
                        Lex::Mixin => self.push(Phase::Block, false),
                        _ => self.context().phase,
                    }
                }
                Phase::Interpolation => match lex {
                    P('{') => {
                        self.pop();
                        self.push(Phase::Block, true)
                    }
                    P('}') => {
                        let trimmed = c.line.trim_start_matches(js_space);
                        let selector = trimmed.starts_with(is_selector)
                            || (trimmed.starts_with(|ch: char| ch.is_ascii_alphabetic())
                                && first_flags & words::STYLUS_TAG != 0);
                        let block = (c.line.starts_with('{') || trimmed.starts_with('&'))
                            && !c.rest().trim_start_matches(js_space).starts_with(word_dash);
                        self.push(Phase::Block, selector || block)
                    }
                    Lex::VariableName => self.push(Phase::VariableName, false),
                    Lex::Word => {
                        style = Some(if word & words::STYLUS_TAG != 0 {
                            Kind::Atom
                        } else {
                            word_value(token, word)
                        });
                        self.context().phase
                    }
                    _ => self.context().phase,
                },
                Phase::Extend => match lex {
                    P('[') | Lex::Symbol('=') => Phase::Extend,
                    Lex::Word => {
                        style = Some(word_value(token, word));
                        Phase::Extend
                    }
                    _ => self.pop(),
                },
                Phase::VariableName
                    if matches!(lex, Lex::Literal | P('[' | ']'))
                        || token.starts_with(['.', '$']) =>
                {
                    if token
                        .strip_prefix('.')
                        .is_some_and(|tail| tail.starts_with(word_dash))
                    {
                        style = Some(Kind::Word);
                    }
                    Phase::VariableName
                }
                Phase::VariableName => {
                    phase = self.pop();
                    continue;
                }
            };
        };
        style
    }

    fn block(&mut self, c: &Cursor<'_>, lexeme: Lexeme<'_>, style: &mut Option<Kind>) -> Phase {
        use Lex::Punctuation as P;
        let Lexeme {
            kind: lex,
            text: token,
            word,
            starts_line,
            ends_line: end,
            starts_block,
            interpolation,
            pseudo,
        } = lexeme;
        let first = self.row.first_flags;
        let leading = c.line.trim_start_matches(js_space);
        if (lex == Lex::Comment && starts_line) || (lex == P(',') && end) || lex == Lex::Mixin {
            return self.push(Phase::Block, false);
        }
        if interpolation {
            return self.push(Phase::Interpolation, true);
        }
        if end
            && lex == P(']')
            && !leading.starts_with(['.', '#', ':', '[', '*', '&'])
            && first & words::STYLUS_TAG == 0
        {
            return self.push(Phase::Block, false);
        }
        if starts_block {
            return self.push(Phase::Block, true);
        }
        match lex {
            P('}') if end => self.push(Phase::Block, false),
            Lex::VariableName => self.push(
                Phase::VariableName,
                first & words::STYLUS_BLOCK != 0 || PLACEHOLDER.is_match(c.line),
            ),
            Lex::Symbol('=') => self.push(Phase::Block, end || first & words::STYLUS_BLOCK != 0),
            Lex::Symbol('*')
                if end
                    || c.rest()
                        .trim_start_matches(js_space)
                        .starts_with([',', '.', '#', '[', ':', '{']) =>
            {
                *style = Some(Kind::Tag);
                self.push(Phase::Block, true)
            }
            _ if pseudo => self.push(Phase::Pseudo, true),
            Lex::At if at_block(token) => {
                self.push(if end { Phase::Block } else { Phase::At }, true)
            }
            Lex::At if is_keyframes(token) => self.push(Phase::Keyframes, true),
            Lex::At if token.starts_with("@extend") => self.push(Phase::Extend, false),
            Lex::At if self.row.line.column > 0 && is_property(word_flags(&token[1..])) => {
                *style = Some(Kind::Word);
                Phase::Block
            }
            Lex::At => self.push(
                Phase::Block,
                !["@import", "@require", "@charset"]
                    .iter()
                    .any(|prefix| token.starts_with(prefix)),
            ),
            Lex::Reference if end => self.push(Phase::Block, true),
            P('(') => self.push(Phase::Parens, true),
            Lex::Vendor => self.push(Phase::Vendor, true),
            Lex::Word => self.block_word(c, token, word, end, starts_line, style),
            _ => self.context().phase,
        }
    }

    fn block_word(
        &mut self,
        c: &Cursor<'_>,
        word: &str,
        flags: u32,
        end: bool,
        starts_line: bool,
        style: &mut Option<Kind>,
    ) -> Phase {
        let first = self.row.first_flags;
        *style = Some(word_value(word, flags));
        if *style == Some(Kind::Member) {
            if starts_line {
                return self.push(Phase::Block, false);
            }
            *style = Some(Kind::Atom);
            return Phase::Block;
        }
        if *style == Some(Kind::Tag) {
            if (["embed", "menu", "pre", "progress", "sub", "table"]
                .iter()
                .any(|piece| word.contains(piece))
                && is_property(first))
                || attribute_word(c.line, word)
            {
                *style = Some(Kind::Atom);
                return Phase::Block;
            }
            let line = c.line;
            if is_tag_variable(word)
                && ((starts_line && line.contains('='))
                    || (!starts_line
                        && !line.trim_start_matches(js_space).starts_with('.')
                        && !line.starts_with(['#', '&', '[', '/', '>', '*'])
                        && first & words::STYLUS_TAG == 0))
            {
                *style = Some(Kind::Word);
                return if first & words::STYLUS_BLOCK != 0 {
                    Phase::Block
                } else {
                    self.push(Phase::Block, false)
                };
            }
            if end {
                return self.push(Phase::Block, true);
            }
        }
        if flow_word(flags) {
            *style = Some(Kind::Global);
            return if starts_line {
                self.push(Phase::Block, true)
            } else {
                Phase::Block
            };
        }
        if word == "return" {
            return self.push(Phase::Block, false);
        }
        if *style == Some(Kind::Word) && PLACEHOLDER.is_match(c.line) {
            return self.push(Phase::Block, true);
        }
        self.context().phase
    }

    pub(super) fn indent(&self, after: &str, unit: i32) -> i32 {
        let context = self.context();
        let parent = self.stack.iter().rev().nth(1);
        let prior = parent.map_or(context.line, |ctx| ctx.line);
        let indent = context.base + context.units * unit;
        let head = after.chars().next();
        let flags = word_flags(first_word(after));
        let column = context.line.column;
        if parent.is_some()
            && (head == Some('}')
                && matches!(context.phase, Phase::Block | Phase::At | Phase::Keyframes)
                || head == Some(')') && matches!(context.phase, Phase::Parens | Phase::AtParens))
        {
            return indent - unit;
        }
        if head == Some('}') {
            return indent;
        }
        if head.is_some_and(|ch| matches!(ch, '@' | '$' | '{') || ch.is_ascii_digit())
            || ["//", "/*"]
                .iter()
                .any(|prefix| after.trim_start_matches(js_space).starts_with(prefix))
            || parent.is_some_and(|_| prior.starts_comment)
            || INDENT_ASSIGNMENT.is_match(after)
            || MIXIN.is_match(after)
            || BLOCK_MIXIN.is_match(after)
            || after.starts_with("return")
            || flags & words::STYLUS_BLOCK != 0
        {
            return column;
        }
        if head.is_some_and(is_selector) || flags & words::STYLUS_TAG != 0 {
            return if prior.ends_comma {
                prior.column
            } else if prior.has_selector || prior.word_flags & words::STYLUS_TAG != 0 {
                prior.column + if column > prior.column { unit } else { 0 }
            } else {
                column
            };
        }
        if !after.trim_end_matches(js_space).ends_with(',')
            && (VENDOR.is_match(first_word(after)) || is_property(flags))
        {
            if prior.word_flags & words::STYLUS_BLOCK != 0 {
                return prior.column + if column > prior.column { unit } else { 0 };
            }
            if prior.starts_brace {
                return if column <= prior.column {
                    column
                } else {
                    prior.column + unit
                };
            }
            if prior.starts_vendor || is_property(prior.word_flags) {
                return column.min(prior.column);
            }
            if prior.property_indent_cue || prior.word_flags & words::STYLUS_TAG != 0 {
                return prior.column + unit;
            }
            return column;
        }
        indent
    }
}

fn word_flags(word: &str) -> u32 {
    let lower = ascii_lower(word);
    let flags = words::lookup(&lower);
    if matches!(lower.as_ref(), "constructor" | "__proto__") {
        // The reference checks these groups with JavaScript's in operator.
        flags
            | words::STYLUS_TAG
            | words::STYLUS_BLOCK
            | words::STYLUS_PROPERTY
            | words::STYLUS_FONT
    } else {
        flags
    }
}

fn is_property(flags: u32) -> bool {
    flags & (words::STYLUS_PROPERTY | words::STYLUS_FONT) != 0
}

fn flow_word(flags: u32) -> bool {
    flags & words::STYLUS_BLOCK != 0 && flags & words::STYLUS_TAG == 0
}

fn word_value(word: &str, flags: u32) -> Kind {
    if flow_word(flags) {
        return Kind::Unnamed;
    }
    if flags & words::STYLUS_TAG != 0 {
        Kind::Tag
    } else if is_property(flags) {
        Kind::Member
    } else if flags & (words::STYLUS_VALUE | words::STYLUS_ATOM) != 0 {
        Kind::Atom
    } else if word.eq_ignore_ascii_case("return") || flags & words::STYLUS_COLOR != 0 {
        Kind::Global
    } else if word.as_bytes().first().is_some_and(u8::is_ascii_uppercase) {
        Kind::String
    } else {
        Kind::Word
    }
}

fn at_word(word: &str, flags: u32) -> Kind {
    if ["only", "not", "and", "or"]
        .iter()
        .any(|term| word.eq_ignore_ascii_case(term))
    {
        Kind::Global
    } else if flags & words::DOCUMENT != 0 {
        Kind::Tag
    } else if flags & words::MEDIA_TYPE != 0 {
        Kind::Attribute
    } else if flags & words::STYLUS_MEDIA_FEATURE != 0 {
        Kind::Member
    } else if flags & words::STYLUS_NONSTANDARD != 0 {
        Kind::Value
    } else {
        word_value(word, flags)
    }
}

fn first_word(line: &str) -> &str {
    FIRST_WORD
        .find(line.trim_start_matches(js_space))
        .map_or("", |value| value.as_str())
}

fn word_dash(ch: char) -> bool {
    ascii_word(ch) || ch == '-'
}

fn property_char(ch: char) -> bool {
    word_dash(ch) || ".[]'\"".contains(ch)
}

fn is_selector(ch: char) -> bool {
    ".#:[*&>~+/".contains(ch)
}

fn starts_interpolation(tail: &str) -> bool {
    let tail = tail.trim_start_matches(js_space);
    tail.strip_prefix('$')
        .unwrap_or(tail)
        .starts_with(word_dash)
}

fn at_block(word: &str) -> bool {
    [
        "@font-face",
        "@media",
        "@supports",
        "@document",
        "@-moz-document",
    ]
    .iter()
    .any(|prefix| word.starts_with(prefix))
}

fn is_keyframes(word: &str) -> bool {
    matches!(
        word,
        "@keyframes"
            | "@-moz-keyframes"
            | "@-ms-keyframes"
            | "@-o-keyframes"
            | "@-webkit-keyframes"
    )
}

fn is_tag_variable(word: &str) -> bool {
    matches!(
        ascii_lower(word).as_ref(),
        "a" | "b" | "i" | "s" | "col" | "em"
    )
}

fn attribute_word(line: &str, word: &str) -> bool {
    line.match_indices(word).any(|(start, _)| {
        line[..start].trim_end_matches(js_space).ends_with('[')
            || line[start + word.len()..]
                .trim_start_matches(js_space)
                .starts_with(']')
    })
}

fn eat_word(c: &mut Cursor<'_>, words: &[&str]) -> bool {
    let rest = c.rest();
    if let Some(word) = words.iter().find(|word| {
        rest.strip_prefix(**word)
            .is_some_and(|tail| !tail.starts_with(ascii_word))
    }) {
        c.pos += word.len();
        true
    } else {
        false
    }
}

fn assignment_or_argument_line(line: &str) -> bool {
    if ASSIGNMENT.is_match(line) {
        return true;
    }
    let trimmed = line.trim_start_matches(js_space);
    let indented = trimmed.len() != line.len();
    trimmed.starts_with(|ch: char| matches!(ch, '(' | ')') || ch.is_ascii_digit())
        || (indented
            && trimmed
                .strip_prefix(['$', '-'])
                .unwrap_or(trimmed)
                .starts_with(|ch: char| ch.is_ascii_alphabetic()))
}

fn variable_suffix(tail: &str) -> bool {
    tail.strip_prefix(['.', '['])
        .is_some_and(|tail| tail.starts_with(|ch| word_dash(ch) || "'\"]".contains(ch)))
}

fn hex_color(c: &mut Cursor<'_>) -> bool {
    let len = c.rest().bytes().take_while(u8::is_ascii_hexdigit).count();
    if matches!(len, 3 | 4 | 6 | 8) && !c.rest()[len..].starts_with(word_dash) {
        c.pos += len;
        true
    } else {
        false
    }
}

fn reference(c: &mut Cursor<'_>) -> bool {
    let text = c.rest();
    if text.strip_prefix(['/', '&']).is_some_and(|tail| {
        tail.starts_with(|ch: char| "-_:.#".contains(ch) || ch.is_ascii_lowercase())
    }) {
        c.next();
        true
    } else if text
        .strip_prefix('&')
        .is_some_and(|tail| tail.chars().all(js_space))
    {
        c.end();
        true
    } else {
        false
    }
}

static VENDOR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i-u)^-(?:moz|ms|o|webkit)-").unwrap());
static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^-?[0-9]?\.?[0-9]").unwrap());
static IMPORTANT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i-u)^(?:important|optional)").unwrap());
static CLASS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i-u)^\.[a-z][a-z0-9_-]*").unwrap());
static MIXIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i-u)^[a-z][a-z0-9_-]*\(").unwrap());
static BLOCK_MIXIN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i-u)^[+-][a-z][a-z0-9_-]*\(").unwrap());
static BEM_CLASS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[-_]+[a-z][a-zA-Z0-9_-]*").unwrap());
static WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i-u)^\$?[-_]*[a-z0-9]+[a-z0-9_-]*").unwrap());
static FIRST_WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i-u)^[-_]*[a-z0-9]+[a-z0-9_-]*").unwrap());
static OPERATOR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^[{JS_SPACE_CLASS}]*(?:\.{{2,3}}|&&|\|\||\*\*|[?!=:]?=|[-+*/%<>]=?|\?:|~)"
    ))
    .unwrap()
});
static PLACEHOLDER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r#"^[{JS_SPACE_CLASS}]?\$[a-zA-Z0-9_.\[\]'"-]+$"#)).unwrap()
});
static ASSIGNMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r#"^[$-]?[a-z][a-zA-Z0-9_.\[\]'"-]*[{JS_SPACE_CLASS}]*="#
    ))
    .unwrap()
});
static INDENT_ASSIGNMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r#"^[{JS_SPACE_CLASS}]*[a-zA-Z0-9_.\[\]'"-]+[{JS_SPACE_CLASS}]*[?:+]?="#
    ))
    .unwrap()
});
static CONTEXT_WORD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^(?:[a-zA-Z0-9_-]+[{JS_SPACE_CLASS}]*=[{JS_SPACE_CLASS}]*$|[{JS_SPACE_CLASS}]*[a-zA-Z0-9_-]+[{JS_SPACE_CLASS}]*=[{JS_SPACE_CLASS}]*[a-zA-Z0-9_-]|[{JS_SPACE_CLASS}]*(?:[.#@\$&\[0-9+\{{>~/]|::?)?[{JS_SPACE_CLASS}]*[a-zA-Z0-9_-]*(?:[a-z0-9-]|\*|/\*)(?:\(|,)?)"
    )).unwrap()
});
