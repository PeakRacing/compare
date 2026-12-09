//! XQuery stream grammar, following the pinned CodeMirror legacy mode (MIT).

use super::{Cursor, Kind, ascii_word, js_space, whitespace};
use std::{collections::HashSet, sync::LazyLock};

static KEYWORDS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "after all allowing ancestor ancestor-or-self any array as ascending at attribute base-uri
     before boundary-space by case cast castable catch child collation comment construction
     contains content context copy copy-namespaces count decimal-format declare default delete
     descendant descendant-or-self descending diacritics different distance document document-node
     element else empty empty-sequence encoding end entire every exactly except external first
     following following-sibling for from ftand ftnot ft-option ftor function fuzzy greatest group
     if import in inherit insensitive insert instance intersect into invoke is item language last
     lax least let levels lowercase map modify module most namespace next no node nodes no-inherit
     no-preserve not occurs of only option order ordered ordering paragraph paragraphs parent
     phrase preceding preceding-sibling preserve previous processing-instruction relationship
     rename replace return revalidation same satisfies schema schema-attribute schema-element
     score self sensitive sentence sentences sequence skip sliding some stable start stemming stop
     strict strip switch text then thesaurus times to transform treat try tumbling type typeswitch
     union unordered update updating uppercase using validate value variable version weight when
     where wildcards window with without word words xquery eq ne lt le gt ge and or div idiv mod
     := = > >= < <= . | ? * / + -"
        .split_ascii_whitespace()
        .collect()
});
static TYPES: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "xs:anyAtomicType xs:anySimpleType xs:anyType xs:anyURI xs:base64Binary xs:boolean xs:byte
     xs:date xs:dateTime xs:dateTimeStamp xs:dayTimeDuration xs:decimal xs:double xs:duration
     xs:ENTITIES xs:ENTITY xs:float xs:gDay xs:gMonth xs:gMonthDay xs:gYear xs:gYearMonth xs:hexBinary
     xs:ID xs:IDREF xs:IDREFS xs:int xs:integer xs:item xs:java xs:language xs:long xs:Name xs:NCName
     xs:negativeInteger xs:NMTOKEN xs:NMTOKENS xs:nonNegativeInteger xs:nonPositiveInteger
     xs:normalizedString xs:NOTATION xs:numeric xs:positiveInteger xs:precisionDecimal xs:QName
     xs:short xs:string xs:time xs:token xs:unsignedByte xs:unsignedInt xs:unsignedLong
     xs:unsignedShort xs:untyped xs:untypedAtomic xs:yearMonthDuration"
        .split_ascii_whitespace()
        .collect()
});

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Code,
    Attribute,
    String {
        quote: char,
        attribute: bool,
    },
    Comment,
    XmlComment,
    Cdata,
    ProcessingInstruction,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Frame {
    CodeBlock,
    Paren,
    Bracket,
    Tag,
    Attribute,
    String { quote: char, attribute: bool },
    Comment,
    Constructor,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct State {
    mode: Mode,
    stack: Vec<Frame>,
    leading_surrogate: Option<Kind>,
    single_quote_window: usize,
    last_qualified_quote: Option<usize>,
}

impl State {
    pub(super) fn checkpointable(&self) -> bool {
        self.stack.len() <= 64
    }

    pub(super) fn leading_surrogate(&self) -> Option<Kind> {
        self.leading_surrogate
    }

    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        self.leading_surrogate = None;
        if c.pos == 0 {
            self.single_quote_window = 0;
            self.last_qualified_quote = None;
        }
        let kind = if whitespace(c) {
            None
        } else {
            match self.mode {
                Mode::Code => self.code(c),
                Mode::Attribute => self.attribute(c),
                Mode::String { quote, attribute } => Some(self.string(c, quote, attribute)),
                Mode::Comment => Some(self.comment(c)),
                Mode::XmlComment => self.xml_delimited(c, "-->", Kind::Comment),
                Mode::Cdata => self.xml_delimited(c, "]]", Kind::Comment),
                Mode::ProcessingInstruction => {
                    self.xml_delimited(c, "?>", Kind::ProcessingInstruction)
                }
            }
        };
        if c.rest().is_empty() {
            self.single_quote_window = 0;
            self.last_qualified_quote = None;
        }
        kind
    }

    fn code(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        let start = c.pos;
        let ch = c.next()?;
        let kind = match ch {
            '<' => return self.tag(c),
            '{' => {
                self.stack.push(Frame::CodeBlock);
                return None;
            }
            '}' => {
                self.pop();
                return None;
            }
            _ if self.top(Frame::Tag) => {
                if ch == '/' && c.eat(">") {
                    self.pop();
                    Kind::Tag
                } else if ch == '>' {
                    Kind::Tag
                } else {
                    Kind::Word
                }
            }
            '0'..='9' => {
                number(c);
                Kind::Atom
            }
            '(' if c.eat(":") => {
                self.stack.push(Frame::Comment);
                self.mode = Mode::Comment;
                self.comment(c)
            }
            '"' | '\'' if !self.eq_name_ahead(c, ch) => self.start_string(c, ch, false),
            '$' => {
                variable(c);
                Kind::Word
            }
            ':' if c.eat("=") => Kind::Global,
            '(' => {
                self.stack.push(Frame::Paren);
                return None;
            }
            '[' => {
                self.stack.push(Frame::Bracket);
                return None;
            }
            ')' | ']' => {
                self.pop();
                return None;
            }
            _ => return self.word(c, start, ch),
        };
        Some(kind)
    }

    fn word(&mut self, c: &mut Cursor<'_>, start: usize, ch: char) -> Option<Kind> {
        if matches!(ch, '"' | '\'') {
            // Entry here means a quoted EQName prefix was found on this line.
            c.take(|item| item != ch);
            c.next();
        }
        if !",=><.|?*/+-".contains(ch) {
            c.take(name_char);
        }
        let colon = c.eat(":");
        if !c.eat(":") && colon {
            c.take(name_char);
        }

        let split_surrogate = ch.len_utf16() == 2;
        if split_surrogate && self.top(Frame::Constructor) {
            // The leading surrogate uses up the constructor's name slot.
            self.pop();
        }
        let name = &c.line[start..c.pos];
        let axis = matches!(
            name,
            "self::"
                | "attribute::"
                | "child::"
                | "descendant::"
                | "descendant-or-self::"
                | "parent::"
                | "ancestor::"
                | "ancestor-or-self::"
                | "following::"
                | "preceding::"
                | "following-sibling::"
                | "preceding-sibling::"
        );
        let kind = if self.top(Frame::Constructor) {
            self.pop();
            Kind::Word
        } else if axis || matches!(name, "element" | "attribute") {
            self.stack.push(Frame::Constructor);
            if axis { Kind::Modifier } else { Kind::Global }
        } else if name == "," {
            return None;
        } else if KEYWORDS.contains(name) {
            Kind::Global
        } else if TYPES.contains(name) {
            Kind::Atom
        } else if c.rest().trim_start_matches([' ', '\t']).starts_with('(') {
            Kind::Definition
        } else {
            Kind::Word
        };
        if split_surrogate && kind != Kind::Word {
            self.leading_surrogate = Some(Kind::Word);
        }
        Some(kind)
    }

    fn tag(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if c.eat("!--") {
            self.mode = Mode::XmlComment;
            return self.xml_delimited(c, "-->", Kind::Comment);
        }
        if c.rest().starts_with("![CDATA") {
            self.mode = Mode::Cdata;
            return Some(Kind::Tag);
        }
        if c.rest().starts_with('?') {
            self.mode = Mode::ProcessingInstruction;
            return self.xml_delimited(c, "?>", Kind::ProcessingInstruction);
        }
        let closing = c.eat("/");
        c.take(js_space);
        c.take(|item| !js_space(item) && !"=<>\"'/?".contains(item));
        c.take(js_space);
        if closing && c.eat(">") {
            self.pop();
            self.mode = Mode::Code;
        } else {
            if !c.eat("/") {
                self.stack.push(Frame::Tag);
            }
            self.mode = if c.eat(">") {
                Mode::Code
            } else {
                Mode::Attribute
            };
        }
        Some(Kind::Tag)
    }

    fn attribute(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        match c.next()? {
            '/' if c.eat(">") => {
                if self.top(Frame::Attribute) {
                    self.pop();
                }
                if self.top(Frame::Tag) {
                    self.pop();
                }
                Some(Kind::Tag)
            }
            '>' => {
                if self.top(Frame::Attribute) {
                    self.pop();
                }
                Some(Kind::Tag)
            }
            '=' => None,
            ch @ ('"' | '\'') => Some(self.start_string(c, ch, true)),
            _ => {
                if !self.top(Frame::Attribute) {
                    self.stack.push(Frame::Attribute);
                }
                c.take(|item| ascii_word(item) || "-:.".contains(item));
                c.take(js_space);
                if c.rest().starts_with(['>', '/']) {
                    self.pop();
                    self.mode = Mode::Code;
                }
                Some(Kind::Attribute)
            }
        }
    }

    fn start_string(&mut self, c: &mut Cursor<'_>, quote: char, attribute: bool) -> Kind {
        self.stack.push(Frame::String { quote, attribute });
        self.mode = Mode::String { quote, attribute };
        self.string(c, quote, attribute)
    }

    fn string(&mut self, c: &mut Cursor<'_>, quote: char, attribute: bool) -> Kind {
        c.take(|ch| ch != quote);
        if c.next().is_some() {
            self.pop();
            if attribute {
                self.mode = Mode::Attribute;
            }
        }
        Kind::String
    }

    fn comment(&mut self, c: &mut Cursor<'_>) -> Kind {
        let mut nested = 0;
        let mut previous = None;
        while let Some(ch) = c.next() {
            match (previous, ch) {
                (Some(':'), ')') if nested == 0 => {
                    self.pop();
                    break;
                }
                (Some(':'), ')') => nested -= 1,
                (Some('('), ':') => nested += 1,
                _ => {}
            }
            previous = Some(ch);
        }
        Kind::Comment
    }

    fn xml_delimited(&mut self, c: &mut Cursor<'_>, delimiter: &str, kind: Kind) -> Option<Kind> {
        if let Some(at) = c.rest().find(delimiter) {
            c.pos += at + delimiter.len();
            self.mode = Mode::Code;
            Some(kind)
        } else {
            c.end();
            None
        }
    }

    fn top(&self, frame: Frame) -> bool {
        self.stack.last() == Some(&frame)
    }

    fn eq_name_ahead(&mut self, c: &Cursor<'_>, quote: char) -> bool {
        if quote == '"' {
            return c
                .rest()
                .find('"')
                .is_some_and(|end| end != 0 && c.rest()[end..].starts_with("\":"));
        }
        // The single-quoted branch looks for a colon before the next double
        // quote. Reuse the last possible match in that span for later tokens.
        if c.pos > self.single_quote_window {
            let span = c.rest().split_once('"').map_or(c.rest(), |(span, _)| span);
            self.single_quote_window = c.pos + span.len();
            self.last_qualified_quote = span.rfind("':").map(|at| c.pos + at);
        }
        self.last_qualified_quote.is_some_and(|at| at > c.pos)
    }

    fn pop(&mut self) {
        self.stack.pop();
        self.mode = match self.stack.last().copied() {
            Some(Frame::Attribute) => Mode::Attribute,
            Some(Frame::String { quote, attribute }) => Mode::String { quote, attribute },
            _ => Mode::Code,
        };
    }
}

fn name_char(ch: char) -> bool {
    ascii_word(ch) || matches!(ch, '$' | '-')
}

fn variable(c: &mut Cursor<'_>) {
    if c.eat("\"") {
        // An incomplete quoted name still advances to the end of this line.
        c.take(|ch| ch != '"');
        c.eat("\"");
        c.eat(":");
    } else {
        c.take(name_char);
        if !c.rest().starts_with(":=") {
            c.eat(":");
        }
    }
    c.take(name_char);
}

fn number(c: &mut Cursor<'_>) {
    c.take(|ch| ch.is_ascii_digit());
    if c.eat(".") {
        c.take(|ch| ch.is_ascii_digit());
    }
    let exponent = c.pos;
    if c.eat("E") {
        if c.peek().is_some_and(|ch| ch == '-' || ch == '+') {
            c.next();
        }
        let digits = c.pos;
        c.take(|ch| ch.is_ascii_digit());
        if c.pos == digits {
            c.pos = exponent;
        }
    }
}
