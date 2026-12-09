//! Shared C-like stream parser and dialect hooks from CodeMirror (MIT).

use super::{Cursor, Dialect, Kind, ascii_word, js_space, line_end, whitespace};
use regex::Regex;
use std::{collections::HashSet, sync::LazyLock};

macro_rules! words {
    ($name:ident, $vocabulary:expr) => {
        static $name: LazyLock<HashSet<&str>> =
            LazyLock::new(|| $vocabulary.split_ascii_whitespace().collect());
    };
}

words!(
    DART_KEYWORDS,
    "this super static final const abstract class extends external factory implements mixin get
     native set typedef with enum throw rethrow assert break case continue default in return new
     deferred async await covariant try catch finally do else for if switch while import library
     export part of show hide is as extension on yield late required sealed base interface when inline"
);
words!(
    SCALA_KEYWORDS,
    "abstract case catch class def do else extends final finally for forSome if implicit import
     lazy match new null object override package private protected return sealed super this throw
     trait try type val var while with yield _ assert assume require print println printf readLine
     readBoolean readByte readShort readChar readInt readLong readFloat readDouble"
);
words!(
    SCALA_TYPES,
    "AnyVal App Application Array BufferedIterator BigDecimal BigInt Char Console Either
     Enumeration Equiv Error Exception Fractional Function IndexedSeq Int Integral Iterable
     Iterator List Map Numeric Nil NotNull Option Ordered Ordering PartialFunction PartialOrdering
     Product Proxy Range Responder Seq Serializable Set Specializable Stream StringBuilder
     StringContext Symbol Throwable Traversable TraversableOnce Tuple Unit Vector Boolean Byte
     Character CharSequence Class ClassLoader Cloneable Comparable Compiler Double Float Integer
     Long Math Number Object Package Pair Process Runtime Runnable SecurityManager Short
     StackTraceElement StrictMath String StringBuffer System Thread ThreadGroup ThreadLocal Triple Void"
);
words!(
    OBJECTIVE_CPP_KEYWORDS,
    "auto if break case register continue return default do sizeof static else struct switch extern
     typedef union for goto while enum const volatile inline restrict asm fortran alignas alignof
     and and_eq audit axiom bitand bitor catch class compl concept constexpr const_cast decltype
     delete dynamic_cast explicit export final friend import module mutable namespace new noexcept
     not not_eq operator or or_eq override private protected public reinterpret_cast requires
     static_assert static_cast template this thread_local throw try typeid typename using virtual
     xor xor_eq bycopy byref in inout oneway out self super atomic nonatomic retain copy readwrite
     readonly strong weak assign typeof nullable nonnull null_resettable _cmd @interface
     @implementation @end @protocol @encode @property @synthesize @dynamic @class @public
     @package @private @protected @required @optional @try @catch @finally @import @selector
     @defs @synchronized @autoreleasepool @compatibility_alias @available"
);
words!(
    OBJECTIVE_CPP_BUILTINS,
    "FOUNDATION_EXPORT FOUNDATION_EXTERN NS_INLINE NS_FORMAT_FUNCTION
     NS_RETURNS_RETAINEDNS_ERROR_ENUM NS_RETURNS_NOT_RETAINED NS_RETURNS_INNER_POINTER
     NS_DESIGNATED_INITIALIZER NS_ENUM NS_OPTIONS NS_REQUIRES_NIL_TERMINATION
     NS_ASSUME_NONNULL_BEGIN NS_ASSUME_NONNULL_END NS_SWIFT_NAME NS_REFINED_FOR_SWIFT"
);
words!(
    SQUIRREL_KEYWORDS,
    "base break clone continue const default delete enum extends function in class foreach local
     resume return this throw typeof yield constructor instanceof static"
);

static DART_NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:0x[a-f0-9_]+|(?:[0-9_]+\.?[0-9_]*|\.[0-9_]+)(?:e[-+]?[0-9_]+)?)")
        .expect("Dart number grammar")
});

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Code,
    Directive,
    Comment(usize),
    Quoted(char),
    ScalaTriple,
    RawCpp,
    DartString(DartString),
    DartInterpolation,
    DartIdentifier,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct DartString {
    quote: char,
    triple: bool,
    raw: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FrameKind {
    Top,
    Statement,
    Close(char),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Statement {
    #[default]
    Other,
    Namespace,
    Switch,
    Annotation,
    Template,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Frame {
    kind: FrameKind,
    statement: Statement,
    top_scope: bool,
    indent: i32,
    column: i32,
    aligned: Option<bool>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Previous {
    Style(Kind),
    Punctuation(char),
}

#[derive(Default)]
struct Token {
    kind: Option<Kind>,
    punctuation: Option<char>,
    block_keyword: bool,
    definition: bool,
    reset_alignment: bool,
}

impl Token {
    fn styled(kind: Kind) -> Self {
        Self {
            kind: Some(kind),
            ..Self::default()
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(in super::super) struct State {
    dialect: Dialect,
    mode: Mode,
    frames: Vec<Frame>,
    previous: Option<Previous>,
    start_of_line: bool,
    type_at_eol: bool,
    indent: i32,
    raw_closer: String,
    interpolation: Vec<DartString>,
}

impl State {
    pub(in super::super) fn new(dialect: Dialect) -> Self {
        Self {
            dialect,
            mode: Mode::Code,
            frames: vec![Frame {
                kind: FrameKind::Top,
                statement: Statement::Other,
                top_scope: true,
                indent: -2,
                column: 0,
                aligned: Some(false),
            }],
            previous: None,
            start_of_line: true,
            type_at_eol: false,
            indent: 0,
            raw_closer: String::new(),
            interpolation: Vec::new(),
        }
    }

    pub(in super::super) fn checkpointable(&self) -> bool {
        self.frames.len() <= 64 && self.interpolation.len() <= 64
    }

    pub(in super::super) fn token(
        &mut self,
        c: &mut Cursor<'_>,
        position: Option<(usize, usize)>,
    ) -> Option<Kind> {
        let start = c.pos;
        loop {
            let kind = self.next_token(c, position);
            if c.pos > start {
                return kind;
            }
            // Dart interpolation can change the lexer state without advancing.
        }
    }

    fn next_token(&mut self, c: &mut Cursor<'_>, position: Option<(usize, usize)>) -> Option<Kind> {
        let from = c.pos;
        if from == 0 {
            self.frames.last_mut()?.aligned.get_or_insert(false);
            self.indent = position.map_or(0, |(_, indent)| indent as i32);
            self.start_of_line = true;
        }
        if whitespace(c) {
            self.end_of_line(c, from);
            return None;
        }
        let Token {
            mut kind,
            punctuation,
            block_keyword,
            definition,
            reset_alignment,
        } = self.lex(c);
        if matches!(kind, Some(Kind::Comment | Kind::Directive)) {
            return kind;
        }
        if reset_alignment {
            self.frames.last_mut()?.aligned = None;
        } else {
            self.frames.last_mut()?.aligned.get_or_insert(true);
        }
        let value = &c.line[from..c.pos];
        self.update_context(
            punctuation,
            block_keyword,
            value,
            c.rest(),
            position.map_or(0, |(column, _)| column as i32),
        );

        if kind == Some(Kind::Word) {
            let previous_definition = self.previous == Some(Previous::Style(Kind::Definition));
            let type_first_definition = self.type_first()
                && self.type_before(c, from, from)
                && self.frames.last()?.top_scope
                && c.rest().trim_start_matches(js_space).starts_with('(');
            let constructor = self.dialect == Dialect::ObjectiveCpp
                && c.peek() == Some('(')
                && matches!(self.previous, None | Some(Previous::Punctuation(';' | '}')))
                && looks_like_constructor(value);
            if previous_definition || type_first_definition || constructor {
                kind = Some(Kind::Definition);
            } else if self.dialect == Dialect::Dart && dart_class_name(value) {
                kind = Some(Kind::Type);
            }
        }
        self.start_of_line = false;
        self.previous = if definition {
            Some(Previous::Style(Kind::Definition))
        } else {
            kind.map(Previous::Style)
                .or(punctuation.map(Previous::Punctuation))
        };
        self.end_of_line(c, from);
        kind
    }

    fn lex(&mut self, c: &mut Cursor<'_>) -> Token {
        Token::styled(match self.mode {
            Mode::Code => return self.code(c),
            Mode::Directive => {
                self.directive(c);
                Kind::Directive
            }
            Mode::Comment(depth) => {
                self.comment(c, depth);
                Kind::Comment
            }
            Mode::Quoted(quote) => {
                self.quoted(c, quote);
                Kind::String
            }
            Mode::ScalaTriple => {
                self.scala_triple(c);
                Kind::String
            }
            Mode::RawCpp => {
                self.raw_cpp(c);
                Kind::String
            }
            Mode::DartString(string) => {
                self.dart_string(c, string);
                Kind::String
            }
            Mode::DartInterpolation => {
                c.eat("$");
                self.mode = if c.eat("{") {
                    Mode::Code
                } else {
                    Mode::DartIdentifier
                };
                return Token::default();
            }
            Mode::DartIdentifier => {
                c.take(ascii_word);
                self.end_interpolation();
                return Token::styled(Kind::Word);
            }
        })
    }

    fn code(&mut self, c: &mut Cursor<'_>) -> Token {
        let from = c.pos;
        let Some(ch) = c.next() else {
            return Token::default();
        };
        let string = matches!(ch, '"' | '\'');
        match self.dialect {
            Dialect::Dart if string => return self.start_dart_string(c, ch, false),
            Dialect::Dart if ch == 'r' && c.peek().is_some_and(|ch| ch == '"' || ch == '\'') => {
                let quote = c.next().unwrap();
                return self.start_dart_string(c, quote, true);
            }
            Dialect::Dart if ch == '}' && !self.interpolation.is_empty() => {
                self.end_interpolation();
                return Token::default();
            }
            Dialect::Scala if ch == '"' && c.eat("\"\"") => {
                self.scala_triple(c);
                return Token::styled(Kind::String);
            }
            Dialect::Scala if ch == '\'' => return scala_character(c),
            Dialect::Scala
                if ch == '='
                    && self.frames.last().is_some_and(|frame| {
                        frame.kind == FrameKind::Close('}') && frame.aligned == Some(true)
                    })
                    && c.eat(">") =>
            {
                return Token {
                    reset_alignment: true,
                    ..Token::styled(Kind::Operator)
                };
            }
            Dialect::Dart | Dialect::Scala if ch == '@' => {
                c.take(|ch| {
                    ascii_word(ch) || ch == '$' || self.dialect == Dialect::Dart && ch == '.'
                });
                return Token::styled(Kind::Directive);
            }
            Dialect::ObjectiveCpp | Dialect::Squirrel if ch == '#' && self.start_of_line => {
                self.directive(c);
                return Token::styled(Kind::Directive);
            }
            Dialect::ObjectiveCpp
                if ch == '*' && self.previous == Some(Previous::Style(Kind::Type)) =>
            {
                return Token::styled(Kind::Type);
            }
            Dialect::ObjectiveCpp if matches!(ch, 'u' | 'U' | 'L' | 'R') => {
                if self.cpp_string(c, from) {
                    return Token::styled(Kind::String);
                }
            }
            Dialect::ObjectiveCpp if ch.is_ascii_digit() => {
                c.take(|ch| ascii_word(ch) || ch == '.' || ch == '\'');
                return Token::styled(Kind::Number);
            }
            _ => {}
        }
        if string {
            self.quoted(c, ch);
            return Token::styled(Kind::String);
        }
        if ch.is_ascii_digit() || ch == '.' {
            c.pos = from;
            let re = if self.dialect == Dialect::Dart {
                &DART_NUMBER
            } else {
                &super::super::csharp::CS_NUMBER
            };
            if c.regex(re) {
                return Token::styled(Kind::Number);
            }
            c.next();
        }
        if "[]{}(),;:.".contains(ch) {
            return Token {
                punctuation: Some(ch),
                ..Token::default()
            };
        }
        if ch == '/' && c.eat("*") {
            self.comment(c, 1);
            return Token::styled(Kind::Comment);
        }
        if ch == '/' && c.eat("/") {
            c.end();
            return Token::styled(Kind::Comment);
        }
        if self.operator(ch) {
            while c.peek().is_some_and(|ch| self.operator(ch))
                && !c.rest().starts_with("//")
                && !c.rest().starts_with("/*")
            {
                c.next();
            }
            return Token::styled(Kind::Operator);
        }
        c.take(identifier_char);
        if self.dialect == Dialect::ObjectiveCpp {
            while c.eat("::") {
                c.take(identifier_char);
            }
        }
        self.classify(&c.line[from..c.pos])
    }

    fn classify(&self, value: &str) -> Token {
        let (keyword, kind, block_keyword, definition) = vocabulary(self.dialect, value);
        Token {
            kind: Some(if keyword { Kind::Global } else { kind }),
            block_keyword,
            definition,
            ..Token::default()
        }
    }

    fn operator(&self, ch: char) -> bool {
        "+-*&%=<>!?|/".contains(ch) || self.dialect == Dialect::Scala && "#:@".contains(ch)
    }

    fn directive(&mut self, c: &mut Cursor<'_>) {
        self.mode = Mode::Code;
        while c.peek().is_some() {
            if c.rest() == "\\" {
                c.next();
                self.mode = Mode::Directive;
                break;
            }
            if c.rest().starts_with("//") || c.rest().starts_with("/*") {
                break;
            }
            c.next();
        }
    }

    fn comment(&mut self, c: &mut Cursor<'_>, mut depth: usize) {
        if matches!(self.dialect, Dialect::Dart | Dialect::Scala) {
            while let Some(ch) = c.next() {
                if ch == '/' && c.eat("*") {
                    depth += 1;
                } else if ch == '*' && c.eat("/") {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
            }
            self.mode = if depth == 0 {
                Mode::Code
            } else {
                Mode::Comment(depth)
            };
        } else if let Some(end) = c.rest().find("*/") {
            c.pos += end + 2;
            self.mode = Mode::Code;
        } else {
            c.end();
            self.mode = Mode::Comment(1);
        }
    }

    fn quoted(&mut self, c: &mut Cursor<'_>, quote: char) {
        let mut escaped = false;
        while let Some(ch) = c.next() {
            if ch == quote && !escaped {
                self.mode = Mode::Code;
                return;
            }
            escaped = ch == '\\' && !escaped;
        }
        self.mode = if escaped || self.dialect == Dialect::Scala {
            Mode::Quoted(quote)
        } else {
            Mode::Code
        };
    }

    fn scala_triple(&mut self, c: &mut Cursor<'_>) {
        let mut escaped = false;
        while c.peek().is_some() {
            if !escaped && c.eat("\"\"\"") {
                self.mode = Mode::Code;
                return;
            }
            escaped = c.next() == Some('\\') && !escaped;
        }
        self.mode = Mode::ScalaTriple;
    }

    fn cpp_string(&mut self, c: &mut Cursor<'_>, start: usize) -> bool {
        let after_first = c.pos;
        c.pos = start;
        if ["R", "u8R", "uR", "UR", "LR"]
            .into_iter()
            .any(|prefix| c.eat(prefix))
        {
            if let Some(raw_body) = c.rest().strip_prefix('"')
                && let Some((open, _)) = raw_body
                    .char_indices()
                    .take(17)
                    .find(|&(_, ch)| js_space(ch) || "\\()".contains(ch))
                && raw_body[open..].starts_with('(')
                && raw_body[..open].encode_utf16().take(17).count() <= 16
            {
                self.raw_closer.clear();
                self.raw_closer.push(')');
                self.raw_closer.push_str(&raw_body[..open]);
                self.raw_closer.push('"');
                c.pos += open + 2;
                self.raw_cpp(c);
                return true;
            }
            return false;
        }
        if ["u8", "u", "U", "L"]
            .into_iter()
            .any(|prefix| c.eat(prefix))
        {
            return c.peek().is_some_and(|ch| ch == '"' || ch == '\'');
        }
        c.pos = after_first;
        false
    }

    fn raw_cpp(&mut self, c: &mut Cursor<'_>) {
        let text = c.rest().split(line_end).next().unwrap_or_default();
        if let Some(end) = text.find(&self.raw_closer) {
            c.pos += end + self.raw_closer.len();
            self.raw_closer.clear();
            self.mode = Mode::Code;
        } else {
            c.end();
            self.mode = Mode::RawCpp;
        }
    }

    fn start_dart_string(&mut self, c: &mut Cursor<'_>, quote: char, raw: bool) -> Token {
        let mut triple = false;
        if c.peek() == Some(quote) {
            c.next();
            if c.peek() != Some(quote) {
                return Token::styled(Kind::String);
            }
            c.next();
            triple = true;
        }
        self.dart_string(c, DartString { quote, triple, raw });
        Token::styled(Kind::String)
    }

    fn dart_string(&mut self, c: &mut Cursor<'_>, string: DartString) {
        let mut escaped = false;
        while let Some(ch) = c.peek() {
            if !string.raw && !escaped && ch == '$' {
                self.interpolation.push(string);
                self.mode = Mode::DartInterpolation;
                return;
            }
            c.next();
            if ch == string.quote && !escaped {
                let rest = if ch == '"' { "\"\"" } else { "''" };
                if !string.triple || c.eat(rest) {
                    self.mode = Mode::Code;
                    return;
                }
            }
            escaped = !string.raw && !escaped && ch == '\\';
        }
        self.mode = Mode::DartString(string);
    }

    fn end_interpolation(&mut self) {
        self.mode = self
            .interpolation
            .pop()
            .map_or(Mode::Code, Mode::DartString);
    }

    fn update_context(
        &mut self,
        punctuation: Option<char>,
        block_keyword: bool,
        text: &str,
        tail: &str,
        column: i32,
    ) {
        let ctx = *self.frames.last().unwrap();
        match punctuation {
            Some(';' | ':') => self.pop_statements(),
            Some(',') if ends_with_comment(tail) => self.pop_statements(),
            Some(ch @ ('{' | '[' | '(')) => {
                let close = match ch {
                    '{' => '}',
                    '[' => ']',
                    _ => ')',
                };
                self.push(FrameKind::Close(close), Statement::Other, column);
            }
            Some('}') => {
                self.pop_statements();
                if self.frames.last().unwrap().kind == FrameKind::Close('}') {
                    self.pop();
                }
                self.pop_statements();
            }
            Some(ch) if ctx.kind == FrameKind::Close(ch) => self.pop(),
            _ if self.dialect != Dialect::Scala
                && (matches!(ctx.kind, FrameKind::Top | FrameKind::Close('}'))
                    || ctx.kind == FrameKind::Statement && block_keyword) =>
            {
                self.push(FrameKind::Statement, statement(text), column);
            }
            _ => {}
        }
    }

    fn pop_statements(&mut self) {
        while self.frames.last().unwrap().kind == FrameKind::Statement {
            self.pop();
        }
    }

    fn push(&mut self, kind: FrameKind, statement: Statement, column: i32) {
        let parent = self.frames.last().unwrap();
        self.frames.push(Frame {
            kind,
            statement,
            top_scope: parent.top_scope
                && (kind != FrameKind::Close('}') || parent.statement == Statement::Namespace),
            indent: if parent.kind == FrameKind::Statement && kind != FrameKind::Statement {
                parent.indent
            } else {
                self.indent
            },
            column,
            aligned: None,
        });
    }

    fn pop(&mut self) {
        let frame = self.frames.pop().unwrap();
        if matches!(frame.kind, FrameKind::Close(_)) {
            self.indent = frame.indent;
        }
    }

    fn type_first(&self) -> bool {
        matches!(self.dialect, Dialect::ObjectiveCpp | Dialect::Squirrel)
    }

    fn type_before(&self, c: &Cursor<'_>, pos: usize, from: usize) -> bool {
        if matches!(
            self.previous,
            Some(Previous::Style(Kind::Word | Kind::Type))
        ) {
            return true;
        }
        let prefix = &c.line[..pos];
        prefix.ends_with('*')
            || has_type_suffix(prefix)
            || self.type_at_eol && from == c.line.len() - c.line.trim_start_matches(js_space).len()
    }

    fn end_of_line(&mut self, c: &Cursor<'_>, from: usize) {
        if self.type_first() && c.rest().is_empty() && self.frames.last().unwrap().top_scope {
            self.type_at_eol = self.type_before(c, c.pos, from);
        }
    }

    pub(in super::super) fn column(&self, after: &str, unit: i32) -> Option<usize> {
        let mut index = self.frames.len() - 1;
        let mut frame = &self.frames[index];
        if self.mode != Mode::Code || self.type_at_eol && frame.top_scope {
            return None;
        }
        let first = after.chars().next();
        let closing = matches!(frame.kind, FrameKind::Close(ch) if first == Some(ch));
        if frame.kind == FrameKind::Statement && first == Some('}') {
            index -= 1;
            frame = &self.frames[index];
        }
        if self.dialect == Dialect::ObjectiveCpp {
            while frame.kind == FrameKind::Statement
                && matches!(frame.statement, Statement::Annotation | Statement::Template)
            {
                index -= 1;
                frame = &self.frames[index];
            }
        }
        let switch = index > 0 && self.frames[index - 1].statement == Statement::Switch;
        let column = if frame.kind == FrameKind::Statement {
            frame.indent + if first == Some('{') { 0 } else { unit }
        } else if frame.aligned == Some(true) {
            frame.column + i32::from(!closing)
        } else {
            frame.indent
                + if closing {
                    0
                } else {
                    unit * if switch && !switch_label(after) && frame.kind != FrameKind::Close(')')
                    {
                        2
                    } else {
                        1
                    }
                }
        };
        Some(column.max(0) as usize)
    }
}

fn identifier_char(ch: char) -> bool {
    super::super::word(ch) || ch == '$'
}

fn scala_character(c: &mut Cursor<'_>) -> Token {
    let text = c.rest();
    let length = if let Some(escape) = text.strip_prefix('\\') {
        let end = escape
            .find(|ch| ch == '\'' || js_space(ch))
            .unwrap_or(escape.len());
        (end != 0 && escape[end..].starts_with('\'')).then_some(end + 2)
    } else {
        text.chars()
            .next()
            .filter(|ch| *ch != '\'' && ch.len_utf16() == 1)
            .and_then(|ch| {
                text[ch.len_utf8()..]
                    .starts_with('\'')
                    .then_some(ch.len_utf8() + 1)
            })
    };
    if let Some(length) = length {
        c.pos += length;
        Token::styled(Kind::Character)
    } else {
        c.take(identifier_char);
        Token::styled(Kind::Atom)
    }
}

fn vocabulary(dialect: Dialect, word: &str) -> (bool, Kind, bool, bool) {
    let (keywords, definition, block, spelled_type, builtin) = match dialect {
        Dialect::Dart => (
            &*DART_KEYWORDS,
            false,
            matches!(
                word,
                "try" | "catch" | "finally" | "do" | "else" | "for" | "if" | "switch" | "while"
            ),
            false,
            matches!(
                word,
                "void"
                    | "bool"
                    | "num"
                    | "int"
                    | "double"
                    | "dynamic"
                    | "var"
                    | "String"
                    | "Null"
                    | "Never"
            ),
        ),
        Dialect::Scala => (
            &*SCALA_KEYWORDS,
            matches!(
                word,
                "class" | "enum" | "def" | "object" | "package" | "trait" | "type" | "val" | "var"
            ),
            false,
            SCALA_TYPES.contains(word),
            false,
        ),
        Dialect::Squirrel => (
            &*SQUIRREL_KEYWORDS,
            matches!(word, "function" | "local" | "class"),
            matches!(
                word,
                "case"
                    | "catch"
                    | "class"
                    | "else"
                    | "for"
                    | "foreach"
                    | "if"
                    | "switch"
                    | "try"
                    | "while"
            ),
            c_type(word),
            false,
        ),
        Dialect::ObjectiveCpp => (
            &*OBJECTIVE_CPP_KEYWORDS,
            matches!(
                word,
                "struct"
                    | "enum"
                    | "union"
                    | "@interface"
                    | "@implementation"
                    | "@protocol"
                    | "@class"
                    | "class"
                    | "namespace"
            ),
            matches!(
                word,
                "case"
                    | "do"
                    | "else"
                    | "for"
                    | "if"
                    | "switch"
                    | "while"
                    | "struct"
                    | "enum"
                    | "union"
                    | "@synthesize"
                    | "@try"
                    | "@catch"
                    | "@finally"
                    | "@autoreleasepool"
                    | "@synchronized"
                    | "class"
                    | "try"
                    | "catch"
            ),
            c_type(word)
                || matches!(
                    word,
                    "SEL" | "instancetype" | "id" | "Class" | "Protocol" | "BOOL"
                ),
            OBJECTIVE_CPP_BUILTINS.contains(word) || reserved_c_identifier(word),
        ),
        _ => unreachable!("C-like dialect"),
    };
    let keyword = keywords.contains(word);
    let atom = matches!(word, "true" | "false")
        || match dialect {
            Dialect::ObjectiveCpp => {
                matches!(word, "YES" | "NO" | "NULL" | "Nil" | "nil" | "nullptr")
            }
            _ => word == "null",
        };
    (
        keyword,
        if spelled_type {
            Kind::Type
        } else if builtin {
            Kind::Meta
        } else if atom {
            Kind::Atom
        } else {
            Kind::Word
        },
        block && (keyword || builtin),
        keyword && definition,
    )
}

fn c_type(word: &str) -> bool {
    matches!(
        word,
        "int"
            | "long"
            | "char"
            | "short"
            | "double"
            | "float"
            | "unsigned"
            | "signed"
            | "void"
            | "bool"
    ) || word
        .strip_suffix("_t")
        .and_then(|prefix| prefix.chars().next_back())
        .is_some_and(|ch| !line_end(ch))
}

fn reserved_c_identifier(word: &str) -> bool {
    word.strip_prefix('_')
        .and_then(|tail| tail.chars().next())
        .is_some_and(|ch| {
            ch == '_' || ch.len_utf16() == 1 && ch.to_lowercase().ne(std::iter::once(ch))
        })
}

fn dart_class_name(word: &str) -> bool {
    let name = word.trim_start_matches(['$', '_']);
    name.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'$' || b == b'_')
}

fn looks_like_constructor(value: &str) -> bool {
    value.rsplit_once("::").is_some_and(|(prefix, name)| {
        let name = name.strip_prefix('~').unwrap_or(name);
        let prefix = prefix.rsplit(|ch| !ascii_word(ch)).next().unwrap_or("");
        !name.is_empty() && prefix == name
    })
}

fn has_type_suffix(prefix: &str) -> bool {
    let mut units = [0u16; 3];
    let mut used = 0;
    for ch in prefix.trim_end_matches(js_space).chars().rev() {
        let mut pair = [0; 2];
        for &unit in ch.encode_utf16(&mut pair).iter().rev() {
            units[used] = unit;
            used += 1;
            if used == units.len() {
                break;
            }
        }
        if used == units.len() {
            break;
        }
    }
    let nonspace = |unit: u16| !char::from_u32(u32::from(unit)).is_some_and(js_space);
    match units[0] {
        value if value == b'*' as u16 || value == b']' as u16 => used >= 2 && nonspace(units[1]),
        value if value == b'>' as u16 => {
            used == 3 && units[1] != b'-' as u16 && units[1] != b' ' as u16 && nonspace(units[2])
        }
        _ => false,
    }
}

fn statement(text: &str) -> Statement {
    match text {
        "namespace" => Statement::Namespace,
        "switch" => Statement::Switch,
        "template" => Statement::Template,
        _ if text.starts_with('@') && !text.chars().any(line_end) => Statement::Annotation,
        _ => Statement::Other,
    }
}

fn ends_with_comment(tail: &str) -> bool {
    let tail = tail.trim_start_matches(js_space);
    tail.is_empty() || tail.starts_with("//") && !tail.chars().any(line_end)
}

fn switch_label(after: &str) -> bool {
    ["case", "default"].into_iter().any(|word| {
        after
            .strip_prefix(word)
            .is_some_and(|rest| rest.chars().next().is_none_or(|ch| !ascii_word(ch)))
    })
}
