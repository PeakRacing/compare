//! Tokens for the desktop editor's JSON-LD stream mode. Indentation consumes
//! delimiters, while syntax navigation also tracks each object's property keys.

use super::{Cursor, Kind, js_space};

#[derive(Clone, Copy, Default)]
pub(super) enum Lexer {
    #[default]
    Code,
    Comment,
    Quoted(char),
    Template,
}

#[derive(Clone, Copy)]
pub(super) enum Token {
    Whitespace,
    Comment,
    String,
    SpecialString,
    Template,
    TemplateOpen,
    Meta,
    Keyword,
    Word,
    PrivateName,
    Number,
    Operator,
    Delimiter(char),
    Unknown,
}

impl Lexer {
    fn token(
        &mut self,
        c: &mut Cursor<'_>,
        regex_allowed: bool,
        stop: &impl Fn() -> bool,
    ) -> Option<Token> {
        if matches!(self, Self::Comment) || matches!(self, Self::Code) && c.eat("/*") {
            if let Some(end) = c.rest().find("*/") {
                c.pos += end + 2;
                *self = Self::Code;
            } else {
                c.end();
                *self = Self::Comment;
            }
            return Some(Token::Comment);
        }
        if c.peek().is_some_and(js_space) {
            take(c, js_space, stop)?;
            return Some(Token::Whitespace);
        }
        if let Self::Quoted(quote) = *self {
            return self.scan_string(quote, c, stop);
        }
        if matches!(self, Self::Template) {
            return self.scan_template(c, stop);
        }

        let start = c.pos;
        Some(match c.next()? {
            quote @ ('"' | '\'') => {
                *self = Self::Quoted(quote);
                return self.scan_string(quote, c, stop);
            }
            '`' => {
                *self = Self::Template;
                return self.scan_template(c, stop);
            }
            '/' if c.eat("/") => {
                c.end();
                Token::Comment
            }
            '/' if regex_allowed => {
                scan_regex(c, stop)?;
                Token::SpecialString
            }
            '/' => {
                c.eat("=");
                Token::Operator
            }
            '#' if c.rest().starts_with('!') => {
                c.end();
                Token::Meta
            }
            '#' if c.peek().is_some_and(word) => {
                take(c, word, stop)?;
                Token::PrivateName
            }
            '<' if c.eat("!--") => {
                c.end();
                Token::Comment
            }
            '-' if c.rest().starts_with("->") && c.line[..start].chars().all(js_space) => {
                c.end();
                Token::Comment
            }
            '.' if c.eat("..") => Token::Meta,
            '.' if c.peek().is_some_and(|ch| ch.is_ascii_digit()) => {
                take(c, digit, stop)?;
                exponent(c, stop)?;
                Token::Number
            }
            ch if ch.is_ascii_digit() => {
                number(c, ch, stop)?;
                Token::Number
            }
            ch @ ('[' | ']' | '{' | '}' | '(' | ')' | ',' | ':' | ';' | '.') => {
                Token::Delimiter(ch)
            }
            '=' if c.eat(">") => Token::Operator,
            ch if "+-*&%=<>!?|~^@".contains(ch) => {
                if c.eat("=") {
                    if matches!(ch, '=' | '!') {
                        c.eat("=");
                    }
                } else if "<>*+-|&?".contains(ch) && c.peek() == Some(ch) {
                    c.next();
                    if ch == '>' {
                        c.eat(">");
                    }
                }
                if ch == '?' && c.eat(".") {
                    Token::Delimiter('.')
                } else {
                    Token::Operator
                }
            }
            ch if word(ch) => {
                take(c, word, stop)?;
                Token::Word
            }
            _ => Token::Unknown,
        })
    }

    fn scan_string(
        &mut self,
        quote: char,
        c: &mut Cursor<'_>,
        stop: &impl Fn() -> bool,
    ) -> Option<Token> {
        if let Some(end) = keyword_end(c.rest()) {
            c.pos += end;
            *self = Self::Code;
            return Some(Token::Keyword);
        }
        let mut escaped = false;
        let mut check_at = c.pos + 4096;
        while let Some(ch) = c.next() {
            if ch == quote && !escaped {
                *self = Self::Code;
                break;
            }
            escaped = ch == '\\' && !escaped;
            if c.pos >= check_at {
                if stop() {
                    return None;
                }
                check_at = c.pos + 4096;
            }
        }
        if !escaped {
            *self = Self::Code;
        }
        Some(Token::String)
    }

    fn scan_template(&mut self, c: &mut Cursor<'_>, stop: &impl Fn() -> bool) -> Option<Token> {
        let mut escaped = false;
        let mut check_at = c.pos + 4096;
        while let Some(ch) = c.next() {
            if !escaped {
                if ch == '`' {
                    *self = Self::Code;
                    break;
                }
                if ch == '$' && c.eat("{") {
                    *self = Self::Code;
                    return Some(Token::TemplateOpen);
                }
            }
            escaped = ch == '\\' && !escaped;
            if c.pos >= check_at {
                if stop() {
                    return None;
                }
                check_at = c.pos + 4096;
            }
        }
        Some(Token::Template)
    }
}

fn keyword_end(rest: &str) -> Option<usize> {
    let tail = rest.strip_prefix('@')?;
    let end = tail.bytes().take(10).position(|byte| byte == b'"')?;
    matches!(
        tail.get(..end)?,
        "context"
            | "id"
            | "value"
            | "language"
            | "type"
            | "container"
            | "list"
            | "set"
            | "reverse"
            | "index"
            | "base"
            | "vocab"
            | "graph"
    )
    .then_some(end + 2)
}

fn word(ch: char) -> bool {
    super::word(ch) || ch == '$'
}

fn digit(ch: char) -> bool {
    ch.is_ascii_digit() || ch == '_'
}

fn take(
    c: &mut Cursor<'_>,
    predicate: impl Fn(char) -> bool,
    stop: &impl Fn() -> bool,
) -> Option<()> {
    let mut check_at = c.pos + 4096;
    while c.peek().is_some_and(&predicate) {
        c.next();
        if c.pos >= check_at {
            if stop() {
                return None;
            }
            check_at = c.pos + 4096;
        }
    }
    Some(())
}

fn number(c: &mut Cursor<'_>, first: char, stop: &impl Fn() -> bool) -> Option<()> {
    if first == '0' {
        let radix = match c.peek() {
            Some('x') => 16,
            Some('o') => 8,
            Some('b') => 2,
            _ => 0,
        };
        if radix != 0 {
            let marker = c.pos;
            c.next();
            let digits = c.pos;
            take(c, |ch| ch == '_' || ch.is_digit(radix), stop)?;
            if c.pos != digits {
                c.eat("n");
                return Some(());
            }
            c.pos = marker;
        }
    }
    take(c, digit, stop)?;
    if !c.eat("n") {
        if c.eat(".") {
            take(c, digit, stop)?;
        }
        exponent(c, stop)?;
    }
    Some(())
}

fn exponent(c: &mut Cursor<'_>, stop: &impl Fn() -> bool) -> Option<()> {
    let start = c.pos;
    if c.eat("e") || c.eat("E") {
        if !c.eat("+") {
            c.eat("-");
        }
        let digits = c.pos;
        take(c, digit, stop)?;
        if c.pos == digits {
            c.pos = start;
        }
    }
    Some(())
}

fn scan_regex(c: &mut Cursor<'_>, stop: &impl Fn() -> bool) -> Option<()> {
    let mut escaped = false;
    let mut in_set = false;
    let mut check_at = c.pos + 4096;
    while let Some(ch) = c.next() {
        if !escaped {
            match ch {
                '/' if !in_set => break,
                '[' => in_set = true,
                ']' => in_set = false,
                _ => {}
            }
        }
        escaped = ch == '\\' && !escaped;
        if c.pos >= check_at {
            if stop() {
                return None;
            }
            check_at = c.pos + 4096;
        }
    }
    let start = c.pos;
    let mut used_flags = 0u8;
    while let Some(flag) = c.peek().and_then(|ch| "gimyus".find(ch)) {
        if used_flags & (1 << flag) != 0 {
            c.pos = start;
            return Some(());
        }
        c.next();
        used_flags |= 1 << flag;
    }
    if c.peek()
        .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    {
        c.pos = start;
    }
    Some(())
}

#[derive(Clone, Copy)]
enum Phase {
    Key,
    Colon,
    Value,
    Operand,
    AfterValue,
    Closing,
}

#[derive(Clone, Copy)]
struct Container {
    close: char,
    phase: Phase,
    interpolation: bool,
    ternaries: usize,
}

impl Container {
    fn first(self) -> Phase {
        if self.close == '}' && !self.interpolation {
            Phase::Key
        } else {
            Phase::Value
        }
    }
}

#[derive(Clone)]
pub(super) struct Navigation {
    pub(super) lexer: Lexer,
    containers: Vec<Container>,
    regex_allowed: bool,
    after_dot: bool,
}

impl Default for Navigation {
    fn default() -> Self {
        Self {
            lexer: Lexer::Code,
            containers: Vec::new(),
            regex_allowed: true,
            after_dot: false,
        }
    }
}

impl Navigation {
    pub(super) fn checkpointable(&self) -> bool {
        self.containers.len() <= 64
    }

    pub(super) fn token(
        &mut self,
        c: &mut Cursor<'_>,
        stop: &impl Fn() -> bool,
    ) -> Option<(Token, Option<Kind>)> {
        let start = c.pos;
        let after_value = self
            .containers
            .last()
            .is_some_and(|frame| matches!(frame.phase, Phase::AfterValue));
        let token = self
            .lexer
            .token(c, self.regex_allowed && !after_value, stop)?;
        let source = &c.line[start..c.pos];
        let after_dot = self.after_dot;
        let mut kind = match token {
            Token::Whitespace => return Some((token, None)),
            Token::Comment => return Some((token, Some(Kind::Comment))),
            Token::String => Some(Kind::String),
            Token::SpecialString | Token::Template | Token::TemplateOpen => Some(Kind::Regex),
            Token::Meta | Token::Keyword => Some(Kind::Meta),
            Token::Word if after_dot => Some(Kind::Property),
            Token::Word => Some(word_kind(source)),
            Token::PrivateName => Some(Kind::Property),
            Token::Number => Some(Kind::Number),
            Token::Operator => Some(Kind::Operator),
            Token::Delimiter(_) | Token::Unknown => None,
        };
        self.after_dot =
            matches!(token, Token::Delimiter('.')) && (!self.regex_allowed || after_value);
        let operator = matches!(token, Token::Operator)
            || matches!(token, Token::Word)
                && matches!(
                    source,
                    "in" | "typeof"
                        | "instanceof"
                        | "delete"
                        | "void"
                        | "new"
                        | "throw"
                        | "yield"
                        | "await"
                );
        let increment = matches!(source, "++" | "--");
        self.regex_allowed = operator && !increment
            || matches!(
                token,
                Token::Delimiter('[' | '{' | '(' | ',' | ':' | ';' | '}')
                    | Token::TemplateOpen
                    | Token::Unknown
            )
            || source == "...";
        let property = self.advance(token, kind, operator, increment, source == "?");
        if property && !matches!(token, Token::Keyword) {
            kind = Some(Kind::Property);
        }
        if matches!(token, Token::Delimiter('}')) && matches!(self.lexer, Lexer::Template) {
            return Some((Token::Template, Some(Kind::Regex)));
        }
        Some((token, kind))
    }

    fn advance(
        &mut self,
        token: Token,
        kind: Option<Kind>,
        operator: bool,
        increment: bool,
        question: bool,
    ) -> bool {
        while let Some(frame) = self.containers.last_mut() {
            if let Token::Delimiter(ch @ (']' | '}' | ')')) = token {
                if matches!(frame.phase, Phase::Operand) {
                    // A draft such as {"key": } consumed the closer as its
                    // missing expression. The next token resumes the object.
                    frame.phase = Phase::AfterValue;
                    return false;
                }
                if frame.ternaries > 0 {
                    // Without a colon, the closer can be consumed as the
                    // missing alternate expression.
                    frame.ternaries -= 1;
                    frame.phase = Phase::AfterValue;
                    return false;
                }
                let matches = frame.close == ch;
                if matches && frame.interpolation {
                    self.lexer = Lexer::Template;
                }
                self.containers.pop();
                if matches {
                    return false;
                }
                continue;
            }
            match frame.phase {
                Phase::Key => match token {
                    Token::String | Token::Number | Token::Keyword | Token::PrivateName => {
                        frame.phase = Phase::Colon;
                        return true;
                    }
                    Token::Word if kind != Some(Kind::Atom) => {
                        frame.phase = Phase::Colon;
                        return true;
                    }
                    Token::Delimiter('[') => {
                        frame.phase = Phase::Colon;
                        break;
                    }
                    Token::Delimiter(':') => frame.phase = Phase::Operand,
                    Token::Delimiter(',') => {}
                    _ => frame.phase = Phase::Closing,
                },
                Phase::Colon => match token {
                    Token::Delimiter(':') => frame.phase = Phase::Operand,
                    Token::Delimiter(',') => frame.phase = Phase::Key,
                    _ => frame.phase = Phase::Closing,
                },
                Phase::AfterValue => match token {
                    Token::Delimiter(':') if frame.ternaries > 0 => {
                        frame.ternaries -= 1;
                        frame.phase = Phase::Operand;
                    }
                    // The branch before ':' allows a comma expression.
                    Token::Delimiter(',') if frame.ternaries > 0 => frame.phase = Phase::Value,
                    Token::Delimiter(',') => frame.phase = frame.first(),
                    Token::Delimiter('.' | '[' | '(') | Token::TemplateOpen => break,
                    Token::Template => {}
                    _ if question => {
                        frame.ternaries += 1;
                        frame.phase = Phase::Operand;
                    }
                    _ if operator && !increment => frame.phase = Phase::Operand,
                    _ if self.after_dot || increment || kind == Some(Kind::Property) => {}
                    _ if frame.ternaries > 0 => {}
                    _ => frame.phase = Phase::Closing,
                },
                Phase::Value | Phase::Operand => {
                    frame.phase = if operator {
                        Phase::Operand
                    } else {
                        Phase::AfterValue
                    };
                    break;
                }
                Phase::Closing => return false,
            }
            return false;
        }
        let (close, interpolation) = match token {
            Token::Delimiter('[') => (']', false),
            Token::Delimiter('{') => ('}', false),
            Token::Delimiter('(') => (')', false),
            Token::TemplateOpen => ('}', true),
            _ => return false,
        };
        let mut frame = Container {
            close,
            phase: Phase::Value,
            interpolation,
            ternaries: 0,
        };
        frame.phase = frame.first();
        self.containers.push(frame);
        false
    }
}

fn word_kind(word: &str) -> Kind {
    match word {
        "true" | "false" | "null" | "undefined" | "NaN" | "Infinity" => Kind::Atom,
        "if" | "while" | "with" | "else" | "do" | "try" | "finally" | "return" | "break"
        | "continue" | "new" | "delete" | "void" | "throw" | "debugger" | "var" | "const"
        | "let" | "function" | "catch" | "for" | "switch" | "case" | "default" | "in"
        | "typeof" | "instanceof" | "this" | "class" | "super" | "yield" | "export" | "import"
        | "extends" | "await" => Kind::ControlKeyword,
        _ => Kind::Word,
    }
}
