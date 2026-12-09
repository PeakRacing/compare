//! CoffeeScript stream grammar (CodeMirror legacy mode, MIT).

use super::super::indentation::columns;
use super::{Cursor, Kind, ascii_word, ascii_word_prefix, js_space, line_end, whitespace};
use regex::Regex;
use std::sync::LazyLock;

const INDENT: usize = 2;

static OPERATORS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:->|=>|\+[+=]?|-[\-=]?|\*[\*=]?|/[\/=]?|[=!]=|<[><]?=?|>>?=?|%=?|&=?|\|=?|\^=?|~|!|\?|(?:or|and|\|\||&&|\?)=)").unwrap()
});
static FLOATS: LazyLock<[Regex; 3]> = LazyLock::new(|| {
    [
        r"(?i)^-?[0-9]*\.[0-9]+(?:e[+-]?[0-9]+)?",
        r"^-?[0-9]+\.[0-9]*",
        r"^-?\.[0-9]+",
    ]
    .map(|pattern| Regex::new(pattern).unwrap())
});
static INTEGERS: LazyLock<[Regex; 2]> = LazyLock::new(|| {
    [r"(?i)^-?0x[0-9a-f]+", r"^-?[1-9][0-9]*(?:e[+-]?[0-9]+)?"]
        .map(|pattern| Regex::new(pattern).unwrap())
});

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Code,
    Comment,
    Literal(&'static str, bool),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Coffee,
    Close(char),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Frame {
    scope: Scope,
    offset: usize,
    align: Option<bool>,
    align_offset: usize,
    id: usize,
}

enum Lexed {
    Style(Option<Kind>),
    Indent,
    Dedent,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct State {
    tab_width: usize,
    column: usize,
    line_indent: usize,
    mode: Mode,
    scopes: Vec<Frame>,
    last_id: usize,
    property: bool,
    return_at_eol: bool,
}

impl State {
    pub(super) fn new(tab_width: usize) -> Self {
        Self {
            tab_width: tab_width.max(1),
            column: 0,
            line_indent: 0,
            mode: Mode::Code,
            scopes: vec![Frame {
                scope: Scope::Coffee,
                offset: 0,
                align: Some(false),
                align_offset: 0,
                id: 0,
            }],
            last_id: 0,
            property: false,
            return_at_eol: false,
        }
    }

    pub(super) fn checkpointable(&self) -> bool {
        self.scopes.len() <= 64
    }

    pub(super) fn token(
        &mut self,
        c: &mut Cursor<'_>,
        position: Option<(usize, usize)>,
    ) -> Option<Kind> {
        let start = c.pos;
        if start == 0 && position.is_none() {
            self.column = 0;
            let indent = c.line.len() - c.line.trim_start_matches(js_space).len();
            self.line_indent = columns(&c.line[..indent], 0, self.tab_width);
        }
        let (column, indent) = position.unwrap_or((self.column, self.line_indent));

        let index = self.scopes.len() - 1;
        let frame = &mut self.scopes[index];
        let fill = frame.align.is_none().then_some((index, frame.id));
        if start == 0 && fill.is_some() {
            frame.align = Some(false);
        }

        let style = match self.mode {
            Mode::Code => self.code(c, indent),
            Mode::Comment => Lexed::Style(Some(self.comment(c))),
            Mode::Literal(delimiter, regexp) => {
                Lexed::Style(Some(self.literal(c, delimiter, regexp)))
            }
        };
        let token = &c.line[start..c.pos];
        if token == "return" {
            self.return_at_eol = true;
        }
        if matches!(style, Lexed::Indent) || matches!(token, "->" | "=>") && c.rest().is_empty() {
            self.push(Scope::Coffee, 0);
        }
        if let Some(end) = match token {
            "[" => Some(']'),
            "(" => Some(')'),
            "{" => Some('}'),
            _ => None,
        } {
            self.push(Scope::Close(end), column + 1);
        }
        if indent_keyword(ascii_word_prefix(token)) {
            self.push(Scope::Coffee, 0);
        }
        if token == "then" {
            self.dedent(indent);
        }
        let kind = match style {
            Lexed::Style(kind) => kind,
            Lexed::Indent => None,
            Lexed::Dedent => (!self.dedent(indent)).then_some(Kind::Error),
        };
        if matches!(token, "]" | ")" | "}") {
            while self.scopes.len() > 1 && self.top().scope == Scope::Coffee {
                self.scopes.pop();
            }
            if self.top().scope == Scope::Close(token.chars().next().unwrap()) {
                self.scopes.pop();
            }
        }
        if self.return_at_eol && c.rest().is_empty() {
            if self.scopes.len() > 1 && self.top().scope == Scope::Coffee {
                self.scopes.pop();
            }
            self.return_at_eol = false;
        }

        if kind.is_some() && kind != Some(Kind::Comment) {
            if let Some((index, id)) = fill
                && let Some(frame) = self.scopes.get_mut(index)
                && frame.id == id
            {
                frame.align = Some(true);
            }
            self.property = kind == Some(Kind::Punctuation) && token == ".";
        }
        if position.is_none() {
            self.column = columns(token, column, self.tab_width);
        }
        kind
    }

    fn code(&mut self, c: &mut Cursor<'_>, line_indent: usize) -> Lexed {
        if c.pos == 0 {
            let scope = *self.top();
            if whitespace(c) {
                return if line_indent > scope.offset && scope.scope == Scope::Coffee {
                    Lexed::Indent
                } else if line_indent < scope.offset {
                    Lexed::Dedent
                } else {
                    Lexed::Style(None)
                };
            }
            if scope.offset > 0 {
                self.dedent(line_indent);
            }
        }
        if whitespace(c) {
            return Lexed::Style(None);
        }
        Lexed::Style(self.read_code(c))
    }

    fn read_code(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if c.eat("####") {
            c.end();
            return Some(Kind::Comment);
        }
        if c.eat("###") {
            return Some(self.comment(c));
        }
        let ch = c.peek()?;
        if ch == '#' {
            c.end();
            return Some(Kind::Comment);
        }
        if number(c) {
            return Some(Kind::Number);
        }
        if let Some(delimiter) = ["'''", "\"\"\"", "'", "\""].into_iter().find(|d| c.eat(d)) {
            return Some(self.literal(c, delimiter, false));
        }
        if c.eat("///") {
            return Some(self.literal(c, "///", true));
        }
        if ch == '/'
            && c.rest()[1..]
                .split(line_end)
                .next()
                .is_some_and(|line| line.contains('/'))
        {
            c.next();
            return Some(self.literal(c, "/", true));
        }
        if c.regex(&OPERATORS) {
            return Some(Kind::Operator);
        }
        let word = ascii_word_prefix(c.rest());
        if matches!(
            word,
            "and" | "or" | "not" | "is" | "isnt" | "in" | "instanceof" | "typeof"
        ) {
            c.pos += word.len();
            return Some(Kind::Operator);
        }
        if "()[]{},:\u{60}=;.".contains(ch) {
            c.next();
            if ch == '.' {
                let _ = c.eat("..") || c.eat(".");
            }
            return Some(Kind::Punctuation);
        }
        if matches!(
            word,
            "Infinity"
                | "NaN"
                | "undefined"
                | "null"
                | "true"
                | "false"
                | "on"
                | "off"
                | "yes"
                | "no"
        ) {
            c.pos += word.len();
            return Some(Kind::Atom);
        }
        if ch == '@' && c.rest()[1..].starts_with(identifier_start) {
            c.next();
            c.take(identifier_part);
            return Some(Kind::Member);
        }
        if self.property && identifier_start(ch) {
            c.take(identifier_part);
            return Some(Kind::Member);
        }
        if indent_keyword(word)
            || matches!(
                word,
                "break"
                    | "by"
                    | "continue"
                    | "debugger"
                    | "delete"
                    | "do"
                    | "in"
                    | "of"
                    | "new"
                    | "return"
                    | "then"
                    | "this"
                    | "throw"
                    | "when"
                    | "until"
                    | "extends"
            )
        {
            c.pos += word.len();
            return Some(Kind::Global);
        }
        if ch == '@' && c.rest()[1..].starts_with(ascii_word) {
            // A digit after @ excludes the property pattern and creates a word boundary.
            c.next();
            return Some(Kind::Global);
        }
        if identifier_start(ch) {
            c.take(identifier_part);
            return Some(Kind::Word);
        }
        c.next();
        Some(Kind::Error)
    }

    fn comment(&mut self, c: &mut Cursor<'_>) -> Kind {
        if let Some(end) = c.rest().find("###") {
            c.pos += end + 3;
            self.mode = Mode::Code;
        } else {
            c.end();
            self.mode = Mode::Comment;
        }
        Kind::Comment
    }

    fn literal(&mut self, c: &mut Cursor<'_>, delimiter: &'static str, regexp: bool) -> Kind {
        self.mode = Mode::Literal(delimiter, regexp);
        let style = if regexp { Kind::Value } else { Kind::String };
        while c.peek().is_some() {
            if c.eat("\\") {
                c.next();
                if regexp && c.rest().is_empty() {
                    return style;
                }
            } else if c.eat(delimiter) {
                self.mode = Mode::Code;
                return style;
            } else {
                c.next();
            }
        }
        if regexp {
            self.mode = Mode::Code;
        }
        style
    }

    fn top(&self) -> &Frame {
        self.scopes.last().expect("root CoffeeScript scope")
    }

    fn push(&mut self, scope: Scope, align_offset: usize) {
        let offset = self
            .scopes
            .iter()
            .rev()
            .find(|frame| matches!(frame.scope, Scope::Coffee | Scope::Close('}')))
            .map_or(0, |frame| frame.offset + INDENT);
        if scope == Scope::Coffee && self.top().align == Some(true) {
            self.scopes.last_mut().unwrap().align = Some(false);
        }
        self.last_id += 1;
        self.scopes.push(Frame {
            scope,
            offset,
            align: (scope == Scope::Coffee).then_some(false),
            align_offset,
            id: self.last_id,
        });
    }

    fn dedent(&mut self, indent: usize) -> bool {
        if self.scopes.len() == 1 {
            return true;
        }
        if self.top().scope == Scope::Coffee {
            if let Some(index) = self.scopes.iter().rposition(|frame| frame.offset == indent) {
                self.scopes.truncate(index + 1);
            } else {
                return false;
            }
        } else {
            self.scopes.pop();
        }
        true
    }

    pub(super) fn indent(&self, after: &str) -> i32 {
        if self.mode != Mode::Code {
            return 0;
        }
        let head = after.chars().next();
        let mut index = self.scopes.len() - 1;
        let closer = matches!(head, Some(']' | ')' | '}'));
        if closer {
            while index > 0 && self.scopes[index].scope == Scope::Coffee {
                index -= 1;
            }
        }
        let frame = self.scopes[index];
        let closes = closer && frame.scope == Scope::Close(head.unwrap());
        if frame.align == Some(true) {
            frame.align_offset as i32 - i32::from(closes)
        } else {
            self.scopes[index - usize::from(closes)].offset as i32
        }
    }
}

fn indent_keyword(word: &str) -> bool {
    matches!(
        word,
        "for"
            | "while"
            | "loop"
            | "if"
            | "unless"
            | "else"
            | "switch"
            | "try"
            | "catch"
            | "finally"
            | "class"
    )
}

fn identifier_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_' || ch == '$'
}

fn identifier_part(ch: char) -> bool {
    identifier_start(ch) || ch.is_ascii_digit()
}

fn number(c: &mut Cursor<'_>) -> bool {
    let tail = c.rest().strip_prefix('-').unwrap_or(c.rest());
    if !tail.starts_with(|ch: char| ch.is_ascii_digit() || ch == '.') {
        return false;
    }
    let mut matched = false;
    for pattern in &*FLOATS {
        matched |= c.regex(pattern);
    }
    if matched {
        if c.peek() == Some('.') {
            c.pos -= 1;
        }
        return true;
    }
    for pattern in &*INTEGERS {
        matched |= c.regex(pattern);
    }
    let zero = if c.rest().starts_with("-0") {
        2
    } else if c.rest().starts_with('0') {
        1
    } else {
        0
    };
    if zero > 0
        && !c.rest()[zero..].starts_with(|ch: char| ch.is_ascii_digit() || matches!(ch, 'x' | 'X'))
    {
        c.pos += zero;
        matched = true;
    }
    matched
}
