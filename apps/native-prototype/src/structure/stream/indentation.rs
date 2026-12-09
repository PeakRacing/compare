//! Stateful indentation for stream languages with block rules.
//! Token columns refer to the original line. The block's indentation can
//! use a previously corrected prefix during a multi-line indent command.
use super::{
    Cursor, Kind, Language, LegacyDialect, LegacyLexer, clojure, csharp, groovy, hdl, jsonld,
    kotlin, legacy, nsis, r, ruby,
};
use crate::structure::{Rope, Selection, indent};
use gpui_kit::component::input::RopeExt;
use std::borrow::Cow;

mod hardware;

const UNIT: i32 = 2;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Block {
    Top,
    Pattern,
    RubyKeyword,
    Keyword(&'static str),
    Statement,
    Close(char),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Owner {
    Ordinary,
    Switch,
    Namespace,
}

#[derive(Clone, Copy)]
struct Frame {
    block: Block,
    indent: i32,
    column: i32,
    aligned: Option<bool>,
    owner: Owner,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Previous {
    #[default]
    Other,
    TypeOrVariable,
    DefinitionKeyword,
}

#[derive(Clone)]
struct Scanner {
    language: Language,
    cs: csharp::State,
    verilog: hdl::State,
    ruby: ruby::State,
    groovy: groovy::State,
    kotlin: kotlin::State,
    nsis: nsis::State,
    clojure: clojure::Indentation,
    r: r::Indentation,
    jsonld: jsonld::Navigation,
    legacy: Option<LegacyIndent>,
    frames: Vec<Frame>,
    row_indent: i32,
    ruby_dot: bool,
    continuation: bool,
    previous: Previous,
    ends_in_type: bool,
    class_braces: usize,
}

#[derive(Clone)]
enum LegacyIndent {
    Lexer(LegacyLexer),
    CLike(legacy::clike::State),
    Cython(legacy::cython::State),
    D(legacy::d::State),
    Dtd(legacy::dtd::Indentation),
    Haxe(legacy::haxe::State),
    Lisp(legacy::lisp::Indentation),
    Modelica(legacy::modelica::State),
    Rdf(LegacyDialect, legacy::rdf::Indentation),
    Scheme(legacy::scheme::State),
    Sieve(legacy::sieve::State),
    Swift(legacy::swift::Indentation),
}

impl Scanner {
    fn new(language: Language, tab_width: usize) -> Self {
        Self {
            language,
            cs: Default::default(),
            verilog: Default::default(),
            ruby: Default::default(),
            groovy: Default::default(),
            kotlin: Default::default(),
            nsis: Default::default(),
            clojure: Default::default(),
            r: Default::default(),
            jsonld: Default::default(),
            legacy: match language {
                Language::Legacy(
                    dialect @ (LegacyDialect::Dart
                    | LegacyDialect::ObjectiveCpp
                    | LegacyDialect::Scala
                    | LegacyDialect::Squirrel),
                ) => Some(LegacyIndent::CLike(legacy::clike::State::new(dialect))),
                Language::Legacy(LegacyDialect::Cython) => {
                    Some(LegacyIndent::Cython(legacy::cython::State::new(tab_width)))
                }
                Language::Legacy(LegacyDialect::D) => Some(LegacyIndent::D(Default::default())),
                Language::Legacy(LegacyDialect::Dtd) => Some(LegacyIndent::Dtd(Default::default())),
                Language::Legacy(LegacyDialect::Haxe) => {
                    Some(LegacyIndent::Haxe(Default::default()))
                }
                Language::Legacy(LegacyDialect::CommonLisp) => {
                    Some(LegacyIndent::Lisp(Default::default()))
                }
                Language::Legacy(LegacyDialect::Modelica) => {
                    Some(LegacyIndent::Modelica(Default::default()))
                }
                Language::Legacy(LegacyDialect::Scheme) => {
                    Some(LegacyIndent::Scheme(Default::default()))
                }
                Language::Legacy(LegacyDialect::Sieve) => {
                    Some(LegacyIndent::Sieve(Default::default()))
                }
                Language::Legacy(d @ (LegacyDialect::Sparql | LegacyDialect::Turtle)) => {
                    Some(LegacyIndent::Rdf(d, Default::default()))
                }
                Language::Legacy(LegacyDialect::Swift) => {
                    Some(LegacyIndent::Swift(Default::default()))
                }
                Language::Legacy(dialect) if dialect.has_indent() => {
                    Some(LegacyIndent::Lexer(LegacyLexer::new(dialect, tab_width)))
                }
                _ => None,
            },
            frames: vec![Frame {
                block: Block::Top,
                indent: -UNIT,
                column: 0,
                aligned: Some(false),
                owner: Owner::Ordinary,
            }],
            row_indent: 0,
            ruby_dot: false,
            continuation: false,
            previous: Previous::Other,
            ends_in_type: false,
            class_braces: 0,
        }
    }
    fn top(&self) -> Frame {
        *self.frames.last().expect("permanent root frame")
    }

    fn push(&mut self, block: Block, column: i32, owner: Owner) {
        let top = self.top();
        if block == Block::Close('}') && top.owner != Owner::Namespace {
            self.class_braces += 1;
        }
        let inherit = match self.language {
            Language::Legacy(LegacyDialect::D) => true,
            Language::CSharp | Language::Ruby => block != Block::Statement,
            _ => false,
        };
        let indent = if inherit && top.block == Block::Statement {
            top.indent
        } else {
            self.row_indent
        };
        self.frames.push(Frame {
            block,
            indent,
            column,
            aligned: None,
            owner,
        });
    }

    fn pop(&mut self) {
        if self.frames.len() == 1 {
            return;
        }
        let popped = self.frames.pop().unwrap();
        if let Block::Close(ch) = popped.block {
            if match self.language {
                Language::JsonLd => ch == ')',
                Language::Ruby => false,
                _ => true,
            } {
                self.row_indent = popped.indent;
            }
            if ch == '}' && self.top().owner != Owner::Namespace {
                self.class_braces -= 1;
            }
        }
    }

    fn pop_statements(&mut self) {
        while self.top().block == Block::Statement {
            self.pop();
        }
    }

    fn scan(
        &mut self,
        line: &str,
        limit: usize,
        width: usize,
        override_indent: Option<usize>,
        stop: &impl Fn() -> bool,
    ) -> Option<()> {
        let line = if matches!(self.language, Language::JsonLd | Language::Legacy(_)) {
            line.strip_suffix('\n').unwrap_or(line)
        } else {
            line
        };
        let limit = limit.min(line.len());
        if limit == 0 {
            if line.is_empty()
                && let Some(LegacyIndent::Lexer(lexer)) = &mut self.legacy
            {
                lexer.blank_line();
            }
            return Some(());
        }
        self.row_indent = override_indent.unwrap_or_else(|| {
            columns(
                &line[..line.len() - line.trim_start_matches(whitespace).len()],
                0,
                width,
            )
        }) as i32;
        let mut c = Cursor {
            line,
            pos: 0,
            regex_starts: None,
        };
        let mut col = 0;
        while c.pos < limit {
            if stop() {
                return None;
            }
            let start = c.pos;
            match self.language {
                Language::JsonLd => {
                    if start == 0 {
                        self.frames.last_mut()?.aligned.get_or_insert(false);
                    }
                    let (token, _) = self.jsonld.token(&mut c, stop)?;
                    self.jsonld_context(token, col as i32);
                }
                Language::Cypher => {
                    if start == 0 && self.top().aligned.is_none() {
                        self.frames.last_mut()?.aligned = Some(false);
                    }
                    let kind = super::cypher::token(&mut c);
                    if !line[start..c.pos].chars().all(super::js_space) {
                        self.cypher_token(kind, &line[start..c.pos], col as i32);
                    }
                }
                Language::R => self.r.token(&mut c, col, self.row_indent as usize),
                Language::Clojure => self.clojure.token(&mut c, col, UNIT as usize),
                Language::Legacy(_) => match self.legacy.as_mut()? {
                    LegacyIndent::Lexer(lexer) => {
                        lexer.token_at(&mut c, Some((col, self.row_indent as usize)));
                    }
                    LegacyIndent::CLike(state) => {
                        state.token(&mut c, Some((col, self.row_indent as usize)));
                    }
                    LegacyIndent::Cython(state) => {
                        state.token(
                            &mut c,
                            Some(col),
                            Some(self.row_indent as usize),
                            UNIT as usize,
                        );
                    }
                    LegacyIndent::D(state) => {
                        let (_, form) = state.token(&mut c);
                        if start == 0 {
                            self.frames.last_mut()?.aligned.get_or_insert(false);
                        }
                        self.d_token(form, col as i32);
                    }
                    LegacyIndent::Dtd(state) => state.token(&mut c),
                    LegacyIndent::Haxe(state) => {
                        state.token(&mut c, Some((col, self.row_indent as usize)));
                    }
                    LegacyIndent::Lisp(state) => state.token(&mut c, col, UNIT as usize),
                    LegacyIndent::Modelica(state) => {
                        state.token(&mut c);
                    }
                    LegacyIndent::Rdf(dialect, state) => {
                        state.token(*dialect, &mut c, col, self.row_indent as usize)
                    }
                    LegacyIndent::Scheme(state) => {
                        state.token(&mut c, Some((col, self.row_indent as usize)));
                    }
                    LegacyIndent::Sieve(state) => {
                        state.token(&mut c);
                    }
                    LegacyIndent::Swift(state) => {
                        state.token(&mut c, col, self.row_indent as usize)
                    }
                },
                Language::Nsis => match self.nsis.token(&mut c).1 {
                    nsis::Indent::Push => self.push(Block::Statement, col as i32, Owner::Ordinary),
                    nsis::Indent::Pop => self.pop(),
                    nsis::Indent::Keep => {}
                },
                Language::Kotlin => {
                    if start == 0 && self.top().aligned.is_none() {
                        self.frames.last_mut()?.aligned = Some(false);
                    }
                    let kind = self.kotlin.token(&mut c);
                    if !matches!(kind, Some(Kind::Comment | Kind::Meta))
                        && !line[start..c.pos].chars().all(super::js_space)
                    {
                        if self.top().aligned.is_none() {
                            self.frames.last_mut()?.aligned = Some(true);
                        }
                        if let kotlin::Previous::Punctuation(ch) = self.kotlin.previous {
                            match ch {
                                '{' => self.push(Block::Close('}'), col as i32, Owner::Ordinary),
                                '[' => self.push(Block::Close(']'), col as i32, Owner::Ordinary),
                                '(' => self.push(Block::Close(')'), col as i32, Owner::Ordinary),
                                _ if self.top().block == Block::Close(ch) => self.pop(),
                                _ => {}
                            }
                        }
                    }
                }
                Language::Groovy => {
                    if start == 0 {
                        if self.top().aligned.is_none() {
                            self.frames.last_mut()?.aligned = Some(false);
                        }
                        if self.top().block == Block::Statement && !self.groovy.expression(true) {
                            self.pop();
                        }
                    }
                    let kind = groovy::token(&mut c, &mut self.groovy);
                    if kind != Some(Kind::Comment)
                        && !line[start..c.pos].chars().all(super::js_space)
                    {
                        self.groovy_context(col as i32);
                    }
                }
                Language::Ruby => {
                    let kind = ruby::token(&mut c, &mut self.ruby);
                    let token = &line[start..c.pos];
                    self.ruby_token(token, kind, col as i32, c.pos == line.len());
                }
                Language::CSharp => {
                    if start == 0 && self.top().aligned.is_none() {
                        self.frames.last_mut()?.aligned = Some(false);
                    }
                    let kind = csharp::token(&mut c, &mut self.cs);
                    self.cs_token(&c, start, kind, col as i32);
                }
                Language::Verilog | Language::Vhdl => {
                    if start == 0 && self.top().aligned.is_none() {
                        self.frames.last_mut()?.aligned = Some(false);
                    }
                    let kind = if self.language == Language::Verilog {
                        hdl::verilog(&mut c, &mut self.verilog)
                    } else {
                        hdl::vhdl(&mut c)
                    };
                    self.hardware_token(&line[start..c.pos], kind, col as i32);
                }
                _ => return None,
            }
            col = columns(&line[start..c.pos], col, width);
        }
        Some(())
    }

    fn jsonld_context(&mut self, token: jsonld::Token, column: i32) {
        use jsonld::Token::{Comment, Delimiter, Whitespace};

        if matches!(token, Comment | Whitespace) {
            return;
        }
        self.frames.last_mut().unwrap().aligned.get_or_insert(true);
        let close = match token {
            Delimiter('[') => ']',
            Delimiter('{') => '}',
            Delimiter('(') => ')',
            Delimiter(ch) if self.top().block == Block::Close(ch) => {
                self.pop();
                return;
            }
            _ => return,
        };
        self.push(Block::Close(close), column, Owner::Ordinary);
    }

    fn d_token(&mut self, form: legacy::d::Form, column: i32) {
        use legacy::d::Form;

        if matches!(form, Form::Ignored) {
            return;
        }
        self.frames.last_mut().unwrap().aligned.get_or_insert(true);
        let block = self.top().block;
        match form {
            Form::Punctuation(';' | ':' | ',') if block == Block::Statement => self.pop(),
            Form::Punctuation('{') => self.push(Block::Close('}'), column, Owner::Ordinary),
            Form::Punctuation('[') => self.push(Block::Close(']'), column, Owner::Ordinary),
            Form::Punctuation('(') => self.push(Block::Close(')'), column, Owner::Ordinary),
            Form::Punctuation('}') => {
                self.pop_statements();
                if self.top().block == Block::Close('}') {
                    self.pop();
                }
                self.pop_statements();
            }
            Form::Punctuation(ch) if block == Block::Close(ch) => self.pop(),
            _ if matches!(block, Block::Top | Block::Close('}'))
                && !matches!(form, Form::Punctuation(';'))
                || block == Block::Statement && matches!(form, Form::BlockKeyword) =>
            {
                self.push(Block::Statement, column, Owner::Ordinary);
            }
            _ => {}
        }
    }

    fn cypher_token(&mut self, kind: Option<Kind>, text: &str, column: i32) {
        let frame = self.top();
        if frame.block == Block::Top && kind != Some(Kind::Value) {
            return;
        }
        if frame.aligned.is_none() && frame.block != Block::Pattern && kind != Some(Kind::Comment) {
            self.frames.last_mut().unwrap().aligned = Some(true);
        }
        match text {
            "(" => self.push(Block::Close(')'), column, Owner::Ordinary),
            "[" => self.push(Block::Close(']'), column, Owner::Ordinary),
            "{" => self.push(Block::Close('}'), column, Owner::Ordinary),
            ")" | "]" | "}" => {
                if frame.block == Block::Pattern {
                    self.row_indent = frame.indent;
                    self.pop();
                }
                if matches!(self.top().block, Block::Close(close) if text.starts_with(close)) {
                    self.pop();
                }
            }
            "." if frame.block == Block::Pattern => {
                self.row_indent = frame.indent;
                self.pop();
            }
            _ if matches!(kind, Some(Kind::Word | Kind::Atom | Kind::String)) => {
                if matches!(frame.block, Block::Close('}' | ']')) {
                    self.push(Block::Pattern, column, Owner::Ordinary);
                } else if frame.block == Block::Pattern && frame.aligned != Some(true) {
                    let pattern = self.frames.last_mut().unwrap();
                    pattern.aligned = Some(true);
                    pattern.column = column;
                }
            }
            _ => {}
        }
    }

    fn groovy_context(&mut self, column: i32) {
        use groovy::Last;
        let frame = self.top();
        if frame.aligned.is_none() {
            self.frames.last_mut().unwrap().aligned = Some(true);
        }
        match self.groovy.last {
            Last::Punctuation(';' | ':') if frame.block == Block::Statement => self.pop(),
            Last::Arrow
                if frame.block == Block::Statement
                    && self.frames[self.frames.len() - 2].block == Block::Close('}') =>
            {
                self.pop();
                self.frames.last_mut().unwrap().aligned = Some(false);
            }
            Last::Punctuation(ch @ ('(' | '[' | '{')) => {
                let close = match ch {
                    '(' => ')',
                    '[' => ']',
                    _ => '}',
                };
                self.push(Block::Close(close), column, Owner::Ordinary);
            }
            Last::Punctuation('}') => {
                self.pop_statements();
                if self.top().block == Block::Close('}') {
                    self.pop();
                }
                self.pop_statements();
            }
            Last::Punctuation(ch) if frame.block == Block::Close(ch) => self.pop(),
            last if matches!(frame.block, Block::Top | Block::Close('}'))
                || frame.block == Block::Statement && last == Last::Statement =>
            {
                self.push(Block::Statement, column, Owner::Ordinary);
            }
            _ => {}
        }
    }

    fn ruby_token(&mut self, t: &str, kind: Option<Kind>, column: i32, eol: bool) {
        let word = kind == Some(Kind::Word) && !self.ruby_dot;
        let punctuation = kind.is_none() && t.len() == 1 && "()[]{}\\;|".contains(t);
        if word
            && (matches!(
                t,
                "def"
                    | "class"
                    | "case"
                    | "for"
                    | "while"
                    | "until"
                    | "module"
                    | "catch"
                    | "loop"
                    | "proc"
                    | "begin"
            ) || matches!(t, "if" | "unless") && column == self.row_indent
                || t == "do" && self.top().indent < self.row_indent)
        {
            self.push(Block::RubyKeyword, column, Owner::Ordinary);
        } else if punctuation && let Some(end) = closer(t) {
            self.push(Block::Close(end), column, Owner::Ordinary);
        } else if word && matches!(t, "end" | "until")
            || punctuation && matches!(t, ")" | "]" | "}")
        {
            self.pop();
        }
        if punctuation || kind.is_some() && kind != Some(Kind::Comment) {
            self.ruby_dot = kind == Some(Kind::Operator) && t == ".";
        }
        if eol {
            self.continuation = t == "\\" || kind == Some(Kind::Operator);
        }
    }

    fn cs_token(&mut self, c: &Cursor<'_>, start: usize, kind: Option<Kind>, column: i32) {
        let t = &c.line[start..c.pos];
        let eol = c.pos == c.line.len();
        if kind.is_none() && t.chars().all(whitespace) {
            if eol && self.class_braces == 0 {
                self.ends_in_type = self.type_before(c.line, column);
            }
            return;
        }
        if matches!(kind, Some(Kind::Comment | Kind::Meta)) {
            return;
        }
        if self.top().aligned.is_none() {
            self.frames.last_mut().unwrap().aligned = Some(true);
        }
        if matches!(t, ";" | ":")
            || t == ","
                && (c.rest().trim_start().is_empty() || c.rest().trim_start().starts_with("//"))
        {
            self.pop_statements();
        } else if let Some(end) = closer(t) {
            self.push(Block::Close(end), column, Owner::Ordinary);
        } else if t == "}" {
            self.pop_statements();
            if self.top().block == Block::Close('}') {
                self.pop();
            }
            self.pop_statements();
        } else if matches!(self.top().block,Block::Close(ch) if t.starts_with(ch) && t.len()==1) {
            self.pop();
        } else if matches!(self.top().block, Block::Top | Block::Close('}'))
            || self.top().block == Block::Statement
                && matches!(
                    t,
                    "catch"
                        | "class"
                        | "do"
                        | "else"
                        | "finally"
                        | "for"
                        | "foreach"
                        | "if"
                        | "struct"
                        | "switch"
                        | "try"
                        | "while"
                )
        {
            let owner = match t {
                "switch" => Owner::Switch,
                "namespace" => Owner::Namespace,
                _ => Owner::Ordinary,
            };
            self.push(Block::Statement, column, owner);
        }
        let definition = self.previous == Previous::DefinitionKeyword
            || self.class_braces == 0
                && c.rest().trim_start().starts_with('(')
                && self.type_before(&c.line[..start], column);
        self.previous = match t {
            "class" | "interface" | "namespace" | "record" | "struct" | "var" => {
                Previous::DefinitionKeyword
            }
            _ if kind == Some(Kind::Word) && !cs_keyword(t) && !definition => {
                Previous::TypeOrVariable
            }
            _ => Previous::Other,
        };
        if eol && self.class_braces == 0 {
            self.ends_in_type = self.type_before(c.line, column);
        }
    }

    fn type_before(&self, prefix: &str, column: i32) -> bool {
        if self.previous == Previous::TypeOrVariable
            || self.ends_in_type && column == self.row_indent
        {
            return true;
        }
        let trimmed = prefix.trim_end();
        if prefix.ends_with('*') {
            return true;
        }
        let mut chars = trimmed.chars().rev();
        match chars.next() {
            Some(']') | Some('*') => chars.next().is_some_and(|c| !whitespace(c)),
            Some('>') => {
                chars.next().is_some_and(|c| c != '-' && c != ' ')
                    && chars.next().is_some_and(|c| !whitespace(c))
            }
            _ => false,
        }
    }

    fn want(&self, after: &str) -> Option<usize> {
        let mut f = self.top();
        let first = after.chars().next();
        let closing = matches!(f.block,Block::Close(ch) if Some(ch)==first);
        let want = match self.language {
            Language::JsonLd => match self.jsonld.lexer {
                jsonld::Lexer::Comment | jsonld::Lexer::Template => return None,
                jsonld::Lexer::Quoted(_) => 0,
                jsonld::Lexer::Code if f.aligned == Some(true) => f.column + i32::from(!closing),
                jsonld::Lexer::Code => f.indent + if closing { 0 } else { UNIT },
            },
            Language::Cypher => {
                if f.block == Block::Pattern && matches!(first, Some(']' | '}')) {
                    f = self.frames[self.frames.len() - 2];
                }
                let closing = matches!(f.block, Block::Close(ch) if Some(ch) == first);
                if f.block == Block::Top {
                    0
                } else if f.aligned == Some(true) {
                    f.column + i32::from(!closing)
                } else {
                    f.indent + if closing { 0 } else { UNIT }
                }
            }
            Language::R => return Some(self.r.column(first, UNIT as usize)),
            Language::Clojure => return Some(self.clojure.column()),
            Language::Legacy(_) => {
                return Some(match self.legacy.as_ref()? {
                    LegacyIndent::Lexer(lexer) => lexer.indent(after, UNIT)?,
                    LegacyIndent::CLike(state) => state.column(after, UNIT)?,
                    LegacyIndent::Cython(state) => state.column(after, UNIT as usize)?,
                    LegacyIndent::D(state) => {
                        if !state.at_base() {
                            return None;
                        }
                        if f.block == Block::Statement && first == Some('}') {
                            f = self.frames[self.frames.len() - 2];
                        }
                        let closing = matches!(f.block, Block::Close(ch) if Some(ch) == first);
                        let indent = if f.block == Block::Statement {
                            f.indent + if first == Some('{') { 0 } else { UNIT }
                        } else if f.aligned == Some(true) {
                            f.column + i32::from(!closing)
                        } else {
                            f.indent + if closing { 0 } else { UNIT }
                        };
                        indent.max(0) as usize
                    }
                    LegacyIndent::Dtd(state) => state.column(after, UNIT).max(0) as usize,
                    LegacyIndent::Haxe(state) => state.column(after, UNIT),
                    LegacyIndent::Lisp(state) => state.column(),
                    LegacyIndent::Modelica(state) => state.column(after, UNIT as usize)?,
                    LegacyIndent::Rdf(_, state) => state.column(first, UNIT as usize),
                    LegacyIndent::Scheme(state) => state.column(),
                    LegacyIndent::Sieve(state) => state.column(first, UNIT as usize),
                    LegacyIndent::Swift(state) => state.column(after, UNIT as usize),
                });
            }
            Language::Nsis => {
                let depth = self.frames.len() - 1;
                self.frames[depth - self.nsis.dedents(after, depth)].indent + UNIT
            }
            Language::Kotlin => {
                use kotlin::Previous;
                if !self.kotlin.at_base() {
                    return None;
                }
                let last = self.kotlin.previous;
                let closed = matches!(last, Previous::Punctuation('}' | ')'));
                if closed && after.is_empty() {
                    self.row_indent
                } else if last == Previous::Operator && after != "}" && f.block != Block::Close('}')
                    || first == Some('.') && (closed || last == Previous::Variable)
                {
                    f.indent + 2 * UNIT
                } else if f.aligned == Some(true) && f.block != Block::Close('}') {
                    f.column + i32::from(!closing)
                } else {
                    f.indent + if closing { 0 } else { UNIT }
                }
            }
            Language::Groovy => {
                if !self.groovy.at_base() {
                    return None;
                }
                if f.block == Block::Statement && !self.groovy.expression(true) {
                    f = self.frames[self.frames.len() - 2];
                }
                let closes = matches!(f.block, Block::Close(ch) if Some(ch) == first);
                if f.block == Block::Statement {
                    f.indent + if first == Some('{') { 0 } else { UNIT }
                } else if f.aligned == Some(true) {
                    f.column + i32::from(!closes)
                } else {
                    f.indent + if closes { 0 } else { UNIT }
                }
            }
            Language::Verilog | Language::Vhdl => self.hardware_indent(after)?,
            Language::Ruby => {
                if !self.ruby.at_base() {
                    return None;
                }
                let dedent = closing
                    || f.block == Block::RubyKeyword
                        && matches!(
                            first_word(after),
                            "end" | "until" | "else" | "elsif" | "when" | "rescue"
                        );
                f.indent + if dedent { 0 } else { UNIT } + if self.continuation { UNIT } else { 0 }
            }
            Language::CSharp => {
                if !matches!(self.cs, csharp::State::Code)
                    || self.class_braces == 0 && self.ends_in_type
                {
                    return None;
                }
                let mut i = self.frames.len() - 1;
                if f.block == Block::Statement && first == Some('}') {
                    i -= 1;
                    f = self.frames[i];
                }
                if f.block == Block::Statement {
                    f.indent + if first == Some('{') { 0 } else { UNIT }
                } else if f.aligned == Some(true) {
                    f.column + i32::from(!closing)
                } else {
                    let switch = i > 0 && self.frames[i - 1].owner == Owner::Switch;
                    f.indent
                        + if closing { 0 } else { UNIT }
                        + if !closing && switch && !matches!(first_word(after), "case" | "default")
                        {
                            UNIT
                        } else {
                            0
                        }
                }
            }
            _ => return None,
        };
        Some(want.max(0) as usize)
    }
}

fn first_word(text: &str) -> &str {
    text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .next()
        .unwrap_or("")
}
fn closer(t: &str) -> Option<char> {
    match t {
        "(" => Some(')'),
        "[" => Some(']'),
        "{" => Some('}'),
        _ => None,
    }
}

fn cs_keyword(t: &str) -> bool {
    matches!(
        t,
        "abstract"
            | "as"
            | "async"
            | "await"
            | "base"
            | "break"
            | "case"
            | "catch"
            | "checked"
            | "class"
            | "const"
            | "continue"
            | "default"
            | "delegate"
            | "do"
            | "else"
            | "enum"
            | "event"
            | "explicit"
            | "extern"
            | "finally"
            | "fixed"
            | "for"
            | "foreach"
            | "goto"
            | "if"
            | "implicit"
            | "in"
            | "init"
            | "interface"
            | "internal"
            | "is"
            | "lock"
            | "namespace"
            | "new"
            | "operator"
            | "out"
            | "override"
            | "params"
            | "private"
            | "protected"
            | "public"
            | "readonly"
            | "record"
            | "ref"
            | "required"
            | "return"
            | "sealed"
            | "sizeof"
            | "stackalloc"
            | "static"
            | "struct"
            | "switch"
            | "this"
            | "throw"
            | "try"
            | "typeof"
            | "unchecked"
            | "unsafe"
            | "using"
            | "virtual"
            | "void"
            | "volatile"
            | "while"
            | "add"
            | "alias"
            | "ascending"
            | "descending"
            | "dynamic"
            | "from"
            | "get"
            | "global"
            | "group"
            | "into"
            | "join"
            | "let"
            | "orderby"
            | "partial"
            | "remove"
            | "select"
            | "set"
            | "value"
            | "var"
            | "yield"
            | "true"
            | "false"
            | "null"
    )
}

fn whitespace(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}
pub(super) fn columns(s: &str, initial: usize, width: usize) -> usize {
    s.chars().fold(initial, |col, c| {
        col + if c == '\t' {
            width - col % width
        } else {
            c.len_utf16()
        }
    })
}
fn line_at(text: &Rope, row: usize) -> Cow<'_, str> {
    let line = text.slice_line(row);
    // RopeSlice::as_str borrows the underlying rope, not the slice.
    match line.as_str() {
        Some(s) => Cow::Borrowed(s),
        None => Cow::Owned(line.to_string()),
    }
}

pub(in crate::structure) fn prepare(
    language: Language,
    text: &Rope,
    selection: Selection,
    additional: &mut [Selection],
    width: usize,
    stop: &impl Fn() -> bool,
) -> Option<indent::Edit> {
    let mut state = Scanner::new(language, width);
    let mut cursor = 0;
    indent::prepare_rows(text, selection, additional, stop, |row, _, _, changed| {
        while cursor < row {
            if stop() {
                return None;
            }
            let line = line_at(text, cursor);
            state.scan(
                &line,
                line.len(),
                width.max(1),
                changed.get(&cursor).copied(),
                stop,
            )?;
            cursor += 1;
        }
        Some(state.want(line_at(text, row).trim_start_matches(whitespace)))
    })
}

#[derive(Default)]
pub(in crate::structure) struct Checkpoints {
    rows: Vec<(usize, Scanner)>,
}
impl Checkpoints {
    pub(in crate::structure) fn invalidate(&mut self, first: usize) {
        self.rows
            .truncate(self.rows.partition_point(|(row, _)| *row <= first));
    }

    pub(in crate::structure) fn at_break(
        &mut self,
        language: Language,
        text: &Rope,
        row: usize,
        split_in_line: usize,
        after: &str,
        width: usize,
        stop: &impl Fn() -> bool,
    ) -> Option<Option<usize>> {
        let i = self.rows.partition_point(|(r, _)| *r <= row);
        let (start, mut state) = i
            .checked_sub(1)
            .map(|j| self.rows[j].clone())
            .unwrap_or_else(|| (0, Scanner::new(language, width)));
        for r in start..=row {
            if stop() {
                return None;
            }
            if r % 128 == 0
                && self.rows.last().is_none_or(|(n, _)| *n < r)
                && state.frames.len() <= 64
                && state.clojure.checkpointable()
                && state.r.checkpointable()
                && state.ruby.checkpointable()
                && state.groovy.checkpointable()
                && state.jsonld.checkpointable()
                && state.legacy.as_ref().is_none_or(|legacy| match legacy {
                    LegacyIndent::D(_)
                    | LegacyIndent::Dtd(_)
                    | LegacyIndent::Modelica(_)
                    | LegacyIndent::Sieve(_) => true,
                    LegacyIndent::Lexer(lexer) => lexer.checkpointable(),
                    LegacyIndent::CLike(state) => state.checkpointable(),
                    LegacyIndent::Cython(state) => state.checkpointable(),
                    LegacyIndent::Haxe(state) => state.checkpointable(),
                    LegacyIndent::Lisp(state) => state.checkpointable(),
                    LegacyIndent::Rdf(_, state) => state.checkpointable(),
                    LegacyIndent::Scheme(state) => state.checkpointable(),
                    LegacyIndent::Swift(state) => state.checkpointable(),
                })
            {
                self.rows.push((r, state.clone()));
            }
            let line = line_at(text, r);
            let limit = if r == row { split_in_line } else { line.len() };
            // A caret at the start of an empty row has not consumed that row.
            if r < row || limit > 0 {
                state.scan(&line, limit, width.max(1), None, stop)?;
            }
        }
        Some(state.want(after))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indent_cache_resumes_after_deep_groovy_interpolation() {
        let open = "\"${".repeat(96);
        let close = "}\"".repeat(96);
        let source = format!(
            "{open}{}{close}{}print(1)",
            "\n".repeat(260),
            "\n".repeat(150)
        );
        let rope = Rope::from(source.as_str());
        let mut cache = Checkpoints::default();
        let indent = cache.at_break(Language::Groovy, &rope, 410, 8, "", 4, &|| false);
        assert!(indent.is_some());
        let rows: Vec<_> = cache.rows.iter().map(|(row, _)| *row).collect();
        assert_eq!(rows, [0, 384]);
        assert_eq!(
            cache.at_break(Language::Groovy, &rope, 410, 8, "", 4, &|| false),
            indent
        );
    }
}
