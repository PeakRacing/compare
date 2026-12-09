//! Haxe tokenizer and statement continuations from the pinned CodeMirror mode (MIT).

use super::{Cursor, Kind, ascii_word, quoted, whitespace};
use std::{collections::HashSet, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Category {
    Punctuation(char),
    Atom,
    Number,
    Variable,
    Type,
    String,
    Regexp,
    Comment,
    Operator,
    Meta,
    ConditionalForm,
    Form,
    Prefix,
    Var,
    Attribute,
    Function,
    For,
    Switch,
    Case,
    Default,
    Catch,
    Import,
    Typedef,
    Keyword,
}

impl Category {
    fn atomic(self) -> bool {
        matches!(
            self,
            Self::Atom | Self::Number | Self::Variable | Self::String | Self::Regexp
        )
    }

    fn allows_regexp(self) -> bool {
        matches!(
            self,
            Self::Operator
                | Self::Prefix
                | Self::Punctuation('[' | '{' | '}' | '(' | ',' | ';' | ':')
        )
    }
}

#[derive(Clone, Copy, Default)]
struct Name<'a> {
    text: &'a str,
    surrogate: Option<u16>,
}

#[derive(Clone, Copy)]
struct Token<'a> {
    category: Category,
    style: Option<Kind>,
    name: Name<'a>,
}

impl<'a> Token<'a> {
    fn new(category: Category, style: Option<Kind>) -> Self {
        Self {
            category,
            style,
            name: Name::default(),
        }
    }

    fn named(category: Category, style: Option<Kind>, text: &'a str) -> Self {
        Self {
            category,
            style,
            name: Name {
                text,
                surrogate: None,
            },
        }
    }

    fn variable_unit(unit: u16, text: &'a str) -> Self {
        Self {
            category: Category::Variable,
            style: Some(Kind::Word),
            name: Name {
                text,
                surrogate: Some(unit),
            },
        }
    }

    fn is(self, text: &str) -> bool {
        self.name.surrogate.is_none() && self.name.text == text
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Code,
    String(char),
    BlockComment,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FrameKind {
    Root,
    Var,
    Form,
    Statement,
    Close(char),
    Switch,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Frame {
    kind: FrameKind,
    indent: i32,
    column: i32,
    align: Option<bool>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ListItem {
    Expression,
    MaybeExpression,
    ObjectProperty,
    TypeProperty,
    Argument,
}

impl ListItem {
    fn action(self) -> Action {
        match self {
            Self::Expression => Action::Expression,
            Self::MaybeExpression => Action::MaybeExpression,
            Self::ObjectProperty => Action::ObjectProperty,
            Self::TypeProperty => Action::TypeProperty,
            Self::Argument => Action::Argument,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    PushFrame(FrameKind),
    PopFrame,
    PushScope,
    PopScope,
    Expect(char),
    Statement,
    Expression,
    MaybeExpression,
    MaybeOperator,
    MaybeAttribute,
    Import,
    Typedef,
    MaybeLabel,
    Property,
    ObjectProperty,
    List(ListItem, char),
    Separator(ListItem, char),
    Block,
    Variable,
    VariableValue,
    ForVariable,
    ForIn,
    Function,
    TypeUse,
    TypeName,
    TypeProperty,
    Argument,
}

#[derive(Clone, Default, PartialEq, Eq)]
struct Scope {
    names: HashSet<Arc<str>>,
    split_names: Vec<(u16, Arc<str>)>,
}

#[derive(Clone, PartialEq, Eq)]
pub(in super::super) struct State {
    mode: Mode,
    regexp_allowed: bool,
    keyword_allowed: bool,
    actions: Vec<Action>,
    frames: Vec<Frame>,
    scopes: Vec<Scope>,
    has_seen_scope: bool,
    indent: i32,
    leading_surrogate: Option<Kind>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            mode: Mode::Code,
            regexp_allowed: true,
            keyword_allowed: true,
            actions: Vec::new(),
            frames: vec![Frame {
                kind: FrameKind::Root,
                indent: -2,
                column: 0,
                align: Some(false),
            }],
            scopes: Vec::new(),
            has_seen_scope: false,
            indent: 0,
            leading_surrogate: None,
        }
    }
}

impl State {
    pub(in super::super) fn checkpointable(&self) -> bool {
        self.frames.len() <= 64
            && self.actions.len() <= 192
            && self.scopes.len() <= 64
            && self
                .scopes
                .iter()
                .map(|s| s.names.len() + s.split_names.len())
                .sum::<usize>()
                <= 256
    }

    pub(super) fn leading_surrogate(&self) -> Option<Kind> {
        self.leading_surrogate
    }

    pub(in super::super) fn token(
        &mut self,
        c: &mut Cursor<'_>,
        position: Option<(usize, usize)>,
    ) -> Option<Kind> {
        self.leading_surrogate = None;
        if c.pos == 0 {
            self.frames.last_mut().unwrap().align.get_or_insert(false);
            self.indent = position.map_or(0, |(_, indent)| indent as i32);
        }
        if whitespace(c) {
            return None;
        }
        let column = position.map_or(0, |(column, _)| column as i32);
        if self.mode == Mode::Code
            && let Some(ch) = c.peek().filter(|ch| ch.len_utf16() == 2)
        {
            c.next();
            let tail = c.pos;
            c.take(ascii_word);
            let mut units = [0; 2];
            ch.encode_utf16(&mut units);
            let first = self.parse(Token::variable_unit(units[0], ""), column);
            let second = self.parse(
                Token::variable_unit(units[1], &c.line[tail..c.pos]),
                column + 1,
            );
            self.leading_surrogate = first.filter(|&style| Some(style) != second);
            return second;
        }
        let token = match self.mode {
            Mode::String(quote) => self.string(c, quote),
            Mode::BlockComment => self.comment(c),
            Mode::Code => self.code(c),
        };
        self.parse(token, column)
    }

    fn code<'a>(&mut self, c: &mut Cursor<'a>) -> Token<'a> {
        use Category as C;
        let from = c.pos;
        let ch = c.next().expect("nonempty Haxe token");
        match ch {
            '"' | '\'' => self.string(c, ch),
            '[' | ']' | '{' | '}' | '(' | ')' | ',' | ';' | ':' | '.' => {
                Token::new(C::Punctuation(ch), None)
            }
            '0' if c.eat("x") || c.eat("X") => {
                c.take(|ch| ch.is_ascii_hexdigit());
                Token::new(C::Number, Some(Kind::Number))
            }
            ch if ch.is_ascii_digit()
                || ch == '-' && c.peek().is_some_and(|ch| ch.is_ascii_digit()) =>
            {
                if ch == '-' {
                    c.next();
                }
                decimal(c);
                Token::new(C::Number, Some(Kind::Number))
            }
            '~' if self.regexp_allowed && c.eat("/") => {
                quoted(c, '/');
                c.take(|ch| "gimsu".contains(ch));
                Token::new(C::Regexp, Some(Kind::Value))
            }
            '/' if c.eat("*") => self.comment(c),
            '/' if c.eat("/") => {
                c.end();
                Token::new(C::Comment, Some(Kind::Comment))
            }
            '#' => {
                c.end();
                Token::new(C::Meta, Some(Kind::Directive))
            }
            '@' => {
                c.eat(":");
                c.take(ascii_word);
                Token::new(C::Meta, Some(Kind::Directive))
            }
            ch if ch == '/' || operator(ch) => {
                c.take(operator);
                Token::named(C::Operator, None, &c.line[from..c.pos])
            }
            'A'..='Z' => {
                c.take(|ch| ascii_word(ch) || ch == '<' || ch == '>');
                Token::named(C::Type, Some(Kind::Type), &c.line[from..c.pos])
            }
            _ => {
                c.take(ascii_word);
                let word = &c.line[from..c.pos];
                if self.keyword_allowed
                    && let Some((category, style)) = keyword(word)
                {
                    Token::named(category, Some(style), word)
                } else {
                    Token::named(C::Variable, Some(Kind::Word), word)
                }
            }
        }
    }

    fn string(&mut self, c: &mut Cursor<'_>, quote: char) -> Token<'static> {
        self.mode = if quoted(c, quote) {
            Mode::Code
        } else {
            Mode::String(quote)
        };
        Token::new(Category::String, Some(Kind::String))
    }

    fn comment(&mut self, c: &mut Cursor<'_>) -> Token<'static> {
        if let Some(end) = c.rest().find("*/") {
            c.pos += end + 2;
            self.mode = Mode::Code;
        } else {
            c.end();
            self.mode = Mode::BlockComment;
        }
        Token::new(Category::Comment, Some(Kind::Comment))
    }

    fn parse(&mut self, token: Token<'_>, column: i32) -> Option<Kind> {
        if token.category == Category::Comment {
            return token.style;
        }
        self.regexp_allowed = token.category.allows_regexp();
        self.keyword_allowed = token.category != Category::Punctuation('.');
        self.frames.last_mut().unwrap().align.get_or_insert(true);
        let mut marked = None;
        loop {
            let action = self.actions.pop().unwrap_or(Action::Statement);
            if !self.apply_context(action, column) && self.consume(action, token, &mut marked) {
                break;
            }
        }
        while let Some(action @ (Action::PushFrame(_) | Action::PopFrame | Action::PopScope)) =
            self.actions.last().copied()
        {
            self.actions.pop();
            self.apply_context(action, column);
        }
        marked
            .or_else(|| {
                (token.category == Category::Variable && self.local(token.name))
                    .then_some(Kind::Local)
            })
            .or(token.style)
    }

    fn apply_context(&mut self, action: Action, column: i32) -> bool {
        match action {
            Action::PushFrame(kind) => self.frames.push(Frame {
                kind,
                indent: self.indent,
                column,
                align: None,
            }),
            Action::PopFrame if self.frames.len() > 1 => {
                let frame = self.frames.pop().unwrap();
                if frame.kind == FrameKind::Close(')') {
                    self.indent = frame.indent;
                }
            }
            Action::PopFrame => {}
            Action::PushScope => {
                self.has_seen_scope = true;
                self.scopes.push(Scope::default());
            }
            Action::PopScope => {
                self.scopes.pop();
            }
            _ => return false,
        }
        true
    }

    fn push<const N: usize>(&mut self, actions: [Action; N], consumed: bool) -> bool {
        self.actions.extend(actions.into_iter().rev());
        consumed
    }

    fn consume(&mut self, action: Action, token: Token<'_>, marked: &mut Option<Kind>) -> bool {
        use Action as A;
        use Category as C;
        use FrameKind as F;
        use ListItem as L;
        let category = token.category;
        let punct = |ch| category == C::Punctuation(ch);
        match action {
            A::Statement => self.statement(category),
            A::Expression => match category {
                C::Function => self.push([A::Function], true),
                C::Prefix => self.push([A::MaybeExpression], true),
                C::Operator => self.push([A::Expression], true),
                C::Punctuation('(') => self.push(
                    [
                        A::PushFrame(F::Close(')')),
                        A::MaybeExpression,
                        A::Expect(')'),
                        A::PopFrame,
                        A::MaybeOperator,
                    ],
                    true,
                ),
                C::Punctuation('[') => self.push(
                    [
                        A::PushFrame(F::Close(']')),
                        A::List(L::MaybeExpression, ']'),
                        A::PopFrame,
                        A::MaybeOperator,
                    ],
                    true,
                ),
                C::Punctuation('{') => self.push(
                    [
                        A::PushFrame(F::Close('}')),
                        A::List(L::ObjectProperty, '}'),
                        A::PopFrame,
                        A::MaybeOperator,
                    ],
                    true,
                ),
                ch if ch.atomic() || ch == C::Type => self.push([A::MaybeOperator], true),
                _ => true,
            },
            A::Expect(ch) => punct(ch) || ch != ';' && self.push([A::Expect(ch)], true),
            A::MaybeExpression => match category {
                C::Punctuation(';' | '}' | ')' | ']' | ',') => false,
                _ => self.push([A::Expression], false),
            },
            A::MaybeOperator => match category {
                C::Operator if token.name.text.contains("++") || token.name.text.contains("--") => {
                    self.push([A::MaybeOperator], true)
                }
                C::Operator | C::Punctuation(':') => self.push([A::Expression], true),
                C::Punctuation('(') => self.push(
                    [
                        A::PushFrame(F::Close(')')),
                        A::List(L::Expression, ')'),
                        A::PopFrame,
                        A::MaybeOperator,
                    ],
                    true,
                ),
                C::Punctuation('.') => self.push([A::Property, A::MaybeOperator], true),
                C::Punctuation('[') => self.push(
                    [
                        A::PushFrame(F::Close(']')),
                        A::Expression,
                        A::Expect(']'),
                        A::PopFrame,
                        A::MaybeOperator,
                    ],
                    true,
                ),
                _ => false,
            },
            A::MaybeAttribute => match category {
                C::Attribute => self.push([A::MaybeAttribute], true),
                C::Function => self.push([A::Function], true),
                C::Var => self.push([A::Variable], true),
                _ => false,
            },
            A::Import => {
                (category == C::Variable || punct('.') || token.is("*"))
                    && self.push([A::Import], true)
            }
            A::Typedef => category == C::Type,
            A::MaybeLabel if punct(':') => self.push([A::PopFrame, A::Statement], true),
            A::MaybeLabel => self.push([A::MaybeOperator, A::Expect(';'), A::PopFrame], false),
            A::Property if category == C::Variable => {
                *marked = Some(Kind::Member);
                true
            }
            A::ObjectProperty if category.atomic() => {
                if category == C::Variable {
                    *marked = Some(Kind::Member);
                }
                self.push([A::Expect(':'), A::Expression], true)
            }
            A::List(_, end) if punct(end) => true,
            A::List(item, end) => self.push([item.action(), A::Separator(item, end)], false),
            A::Separator(item, end) if punct(',') => {
                self.push([item.action(), A::Separator(item, end)], true)
            }
            A::Separator(_, end) => punct(end) || self.push([A::Expect(end)], true),
            A::Block => punct('}') || self.push([A::Statement, A::Block], false),
            A::Variable => {
                if category == C::Variable {
                    self.register(token.name, marked);
                    self.push([A::TypeUse, A::VariableValue], true);
                }
                true
            }
            A::VariableValue if token.is("=") => self.push([A::Expression, A::VariableValue], true),
            A::VariableValue if punct(',') => self.push([A::Variable], true),
            A::ForVariable if category == C::Variable => {
                self.register(token.name, marked);
                self.push([A::ForIn, A::Expression], true)
            }
            A::ForIn => token.is("in"),
            A::Function if matches!(category, C::Variable | C::Type) => {
                self.register(token.name, marked);
                self.push([A::Function], true)
            }
            A::Function if token.is("new") => self.push([A::Function], true),
            A::Function if punct('(') => self.push(
                [
                    A::PushFrame(F::Close(')')),
                    A::PushScope,
                    A::List(L::Argument, ')'),
                    A::PopFrame,
                    A::TypeUse,
                    A::Statement,
                    A::PopScope,
                ],
                true,
            ),
            A::TypeUse if punct(':') => self.push([A::TypeName], true),
            A::TypeName if matches!(category, C::Type | C::Variable) => true,
            A::TypeName if punct('{') => self.push(
                [
                    A::PushFrame(F::Close('}')),
                    A::List(L::TypeProperty, '}'),
                    A::PopFrame,
                ],
                true,
            ),
            A::TypeProperty if category == C::Variable => self.push([A::TypeUse], true),
            A::Argument if category == C::Variable => {
                self.register(token.name, marked);
                self.push([A::TypeUse], true)
            }
            _ => false,
        }
    }

    fn statement(&mut self, category: Category) -> bool {
        use Action as A;
        use Category as C;
        use FrameKind as F;
        match category {
            C::Var => self.push(
                [
                    A::PushFrame(F::Var),
                    A::Variable,
                    A::Expect(';'),
                    A::PopFrame,
                ],
                true,
            ),
            C::ConditionalForm => self.push(
                [
                    A::PushFrame(F::Form),
                    A::Expression,
                    A::Statement,
                    A::PopFrame,
                ],
                true,
            ),
            C::Form => self.push([A::PushFrame(F::Form), A::Statement, A::PopFrame], true),
            C::Punctuation('{') => self.push(
                [
                    A::PushFrame(F::Close('}')),
                    A::PushScope,
                    A::Block,
                    A::PopFrame,
                    A::PopScope,
                ],
                true,
            ),
            C::Punctuation(';') => true,
            C::Attribute => self.push([A::MaybeAttribute], true),
            C::Function => self.push([A::Function], true),
            C::For => self.push(
                [
                    A::PushFrame(F::Form),
                    A::Expect('('),
                    A::PushFrame(F::Close(')')),
                    A::ForVariable,
                    A::Expect(')'),
                    A::PopFrame,
                    A::Statement,
                    A::PopFrame,
                ],
                true,
            ),
            C::Variable => self.push([A::PushFrame(F::Statement), A::MaybeLabel], true),
            C::Switch => self.push(
                [
                    A::PushFrame(F::Form),
                    A::Expression,
                    A::PushFrame(F::Switch),
                    A::Expect('{'),
                    A::Block,
                    A::PopFrame,
                    A::PopFrame,
                ],
                true,
            ),
            C::Case => self.push([A::Expression, A::Expect(':')], true),
            C::Default => self.push([A::Expect(':')], true),
            C::Catch => self.push(
                [
                    A::PushFrame(F::Form),
                    A::PushScope,
                    A::Expect('('),
                    A::Argument,
                    A::Expect(')'),
                    A::Statement,
                    A::PopFrame,
                    A::PopScope,
                ],
                true,
            ),
            C::Import => self.push([A::Import, A::Expect(';')], true),
            C::Typedef => self.push([A::Typedef], true),
            _ => self.push(
                [
                    A::PushFrame(F::Statement),
                    A::Expression,
                    A::Expect(';'),
                    A::PopFrame,
                ],
                false,
            ),
        }
    }

    fn local(&self, name: Name<'_>) -> bool {
        if let Some(unit) = name.surrogate {
            self.scopes.iter().rev().any(|scope| {
                scope
                    .split_names
                    .iter()
                    .any(|(part, tail)| *part == unit && tail.as_ref() == name.text)
            })
        } else {
            self.has_seen_scope && name.text == "this"
                || self
                    .scopes
                    .iter()
                    .rev()
                    .any(|scope| scope.names.contains(name.text))
        }
    }

    fn register(&mut self, name: Name<'_>, marked: &mut Option<Kind>) {
        if self.scopes.is_empty() {
            return;
        }
        *marked = Some(Kind::Definition);
        if self.local(name) {
            return;
        }
        let scope = self.scopes.last_mut().unwrap();
        if let Some(unit) = name.surrogate {
            scope.split_names.push((unit, Arc::from(name.text)));
        } else {
            scope.names.insert(Arc::from(name.text));
        }
    }

    pub(in super::super) fn column(&self, text_after: &str, unit: i32) -> usize {
        if self.mode != Mode::Code {
            return 0;
        }
        let first = text_after.chars().next();
        let mut frame = self.frames.last().unwrap();
        if frame.kind == FrameKind::Statement && first == Some('}') {
            frame = &self.frames[self.frames.len() - 2];
        }
        let closing = match frame.kind {
            FrameKind::Close(ch) => first == Some(ch),
            FrameKind::Switch => first == Some('}'),
            _ => false,
        };
        let column = match frame.kind {
            FrameKind::Var => frame.indent + 4,
            FrameKind::Form if first == Some('{') => frame.indent,
            FrameKind::Statement | FrameKind::Form => frame.indent + unit,
            FrameKind::Switch if !closing => {
                frame.indent + unit * if switch_label(text_after) { 1 } else { 2 }
            }
            _ if frame.align == Some(true) => frame.column + i32::from(!closing),
            _ => frame.indent + if closing { 0 } else { unit },
        };
        column.max(0) as usize
    }
}

fn operator(ch: char) -> bool {
    "+-*&%=<>!?|".contains(ch)
}

fn decimal(c: &mut Cursor<'_>) {
    c.take(|ch| ch.is_ascii_digit());
    let before_dot = c.pos;
    if c.eat(".") {
        let digits = c.pos;
        c.take(|ch| ch.is_ascii_digit());
        if c.peek() == Some('.') {
            c.pos = if c.pos == digits {
                before_dot
            } else {
                c.pos - 1
            };
        }
    }
    let exponent = c.pos;
    if c.eat("e") || c.eat("E") {
        if !c.eat("+") {
            c.eat("-");
        }
        let digits = c.pos;
        c.take(|ch| ch.is_ascii_digit());
        if digits == c.pos {
            c.pos = exponent;
        }
    }
}

fn switch_label(after: &str) -> bool {
    ["case", "default"].into_iter().any(|word| {
        after
            .strip_prefix(word)
            .is_some_and(|rest| rest.chars().next().is_none_or(|ch| !ascii_word(ch)))
    })
}

fn keyword(word: &str) -> Option<(Category, Kind)> {
    use Category as C;
    let category = match word {
        "if" | "while" => C::ConditionalForm,
        "else" | "do" | "try" => C::Form,
        "return" | "break" | "continue" | "new" | "throw" => C::Prefix,
        "var" => C::Var,
        "inline" | "static" | "public" | "private" => return Some((C::Attribute, Kind::Attribute)),
        "using" | "import" => C::Import,
        "function" => C::Function,
        "catch" => C::Catch,
        "for" => C::For,
        "switch" => C::Switch,
        "case" => C::Case,
        "default" => C::Default,
        "in" => C::Operator,
        "class" | "abstract" | "enum" | "interface" | "typedef" | "extends" | "implements"
        | "dynamic" => C::Typedef,
        "true" | "false" | "null" => return Some((C::Atom, Kind::Atom)),
        "cast" | "macro" | "untyped" | "callback" | "never" | "trace" => C::Keyword,
        _ => return None,
    };
    Some((category, Kind::Global))
}
