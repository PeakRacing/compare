//! ECL and Pig stream grammars (CodeMirror legacy modes, MIT).
//! Both share C-style quoted literals and block comments. Only ECL tracks
//! statement contexts for indentation.

use super::{Cursor, Kind, ascii_lower, ascii_word, whitespace};
use std::{borrow::Cow, collections::HashSet, sync::LazyLock};

macro_rules! vocabulary {
    ($name:ident, $words:literal) => {
        static $name: LazyLock<HashSet<&str>> =
            LazyLock::new(|| $words.split_ascii_whitespace().collect());
    };
}

vocabulary!(ECL_KEYWORD, "abs acos allnodes ascii asin asstring atan atan2 ave case choose choosen choosesets clustersize
     combine correlation cos cosh count covariance cron dataset dedup define denormalize distribute
     distributed distribution ebcdic enth error evaluate event eventextra eventname exists exp
     failcode failmessage fetch fromunicode getisvalid global graph group hash hash32 hash64 hashcrc
     hashmd5 having if index intformat isvalid iterate join keyunicode length library limit ln local
     log loop map matched matchlength matchposition matchtext matchunicode max merge mergejoin min
     nolocal nonempty normalize parse pipe power preload process project pull random range rank
     ranked realformat recordof regexfind regexreplace regroup rejected rollup round roundup row
     rowdiff sample set sin sinh sizeof soapcall sort sorted sqrt stepped stored sum table tan tanh
     thisnode topn tounicode transfer trim truncate typeof ungroup unicodeorder variance which
     workunit xmldecode xmlencode xmltext xmlunicode");
vocabulary!(
    ECL_VARIABLE,
    "apply assert build buildindex evaluate fail keydiff keypatch loadxml nothor notify output
     parallel sequential soapcall wait"
);
vocabulary!(ECL_MODIFIER, "__compressed__ all and any as atmost before beginc++ best between case const counter csv descend
     encrypt end endc++ endmacro except exclusive expire export extend false few first flat from full
     function group header heading hole ifblock import in interface joined keep keyed last left limit
     load local locale lookup macro many maxcount maxlength min skew module named nocase noroot
     noscan nosort not of only opt or outer overwrite packed partition penalty physicallength pipe
     quote record relationship repeat return right scan self separator service shared skip sql store
     terminator thor threshold token transform trim true type unicodeorder unsorted validate virtual
     whole wild within xml xpath");
vocabulary!(
    ECL_TYPE,
    "ascii big_endian boolean data decimal ebcdic integer pattern qstring real record rule set of
     string token udecimal unicode unsigned varstring varunicode"
);
vocabulary!(ECL_BUILTIN, "checkpoint deprecated failcode failmessage failure global independent onwarning persist priority
     recovery stored success wait when");
vocabulary!(
    PIG_BUILTIN,
    "ABS ACOS ARITY ASIN ATAN AVG BAGSIZE BINSTORAGE BLOOM BUILDBLOOM CBRT CEIL CONCAT COR COS COSH
     COUNT COUNT_STAR COV CONSTANTSIZE CUBEDIMENSIONS DIFF DISTINCT DOUBLEABS DOUBLEAVG DOUBLEBASE
     DOUBLEMAX DOUBLEMIN DOUBLEROUND DOUBLESUM EXP FLOOR FLOATABS FLOATAVG FLOATMAX FLOATMIN
     FLOATROUND FLOATSUM GENERICINVOKER INDEXOF INTABS INTAVG INTMAX INTMIN INTSUM INVOKEFORDOUBLE
     INVOKEFORFLOAT INVOKEFORINT INVOKEFORLONG INVOKEFORSTRING INVOKER ISEMPTY JSONLOADER
     JSONMETADATA JSONSTORAGE LAST_INDEX_OF LCFIRST LOG LOG10 LOWER LONGABS LONGAVG LONGMAX LONGMIN
     LONGSUM MAX MIN MAPSIZE MONITOREDUDF NONDETERMINISTIC OUTPUTSCHEMA PIGSTORAGE PIGSTREAMING
     RANDOM REGEX_EXTRACT REGEX_EXTRACT_ALL REPLACE ROUND SIN SINH SIZE SQRT STRSPLIT SUBSTRING SUM
     STRINGCONCAT STRINGMAX STRINGMIN STRINGSIZE TAN TANH TOBAG TOKENIZE TOMAP TOP TOTUPLE TRIM
     TEXTLOADER TUPLESIZE UCFIRST UPPER UTF8STORAGECONVERTER"
);
vocabulary!(PIG_KEYWORD, "VOID IMPORT RETURNS DEFINE LOAD FILTER FOREACH ORDER CUBE DISTINCT COGROUP JOIN CROSS UNION
     SPLIT INTO IF OTHERWISE ALL AS BY USING INNER OUTER ONSCHEMA PARALLEL PARTITION GROUP AND OR NOT
     GENERATE FLATTEN ASC DESC IS STREAM THROUGH STORE MAPREDUCE SHIP CACHE INPUT OUTPUT STDERROR
     STDIN STDOUT LIMIT SAMPLE LEFT RIGHT FULL EQ GT LT GTE LTE NEQ MATCHES TRUE FALSE DUMP");
vocabulary!(
    PIG_TYPE,
    "BOOLEAN INT LONG FLOAT DOUBLE CHARARRAY BYTEARRAY BAG TUPLE MAP"
);

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Code,
    String(char),
    Comment,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Context {
    Top,
    Statement,
    Closing(char),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Frame {
    context: Context,
    indent: i32,
    column: i32,
    aligned: Option<bool>,
}

const ROOT: Frame = Frame {
    context: Context::Top,
    indent: -2,
    column: 0,
    aligned: Some(false),
};

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct State {
    mode: Mode,
    start_of_line: bool,
    indent: i32,
    frames: Vec<Frame>,
}

impl State {
    pub(super) fn checkpointable(&self) -> bool {
        self.frames.len() <= 64
    }

    pub(super) fn token(
        &mut self,
        c: &mut Cursor<'_>,
        ecl: bool,
        position: Option<(usize, usize)>,
    ) -> Option<Kind> {
        let start = c.pos;
        if ecl && start == 0 {
            self.start_of_line = true;
            if let Some((_, indent)) = position {
                self.indent = indent as i32;
                if let Some(frame) = self.frames.last_mut() {
                    frame.aligned.get_or_insert(false);
                }
            }
        }
        if whitespace(c) {
            return None;
        }
        let style = match self.mode {
            Mode::Code => self.code(c, start, ecl),
            Mode::String(quote) => Some(self.string(c, quote, ecl)),
            Mode::Comment => Some(self.comment(c)),
        };
        if ecl && !matches!(style, Some(Kind::Comment | Kind::Directive)) {
            self.start_of_line = false;
            if let Some((column, _)) = position {
                self.context(style, &c.line[start..c.pos], column as i32);
            }
        }
        style
    }

    fn code(&mut self, c: &mut Cursor<'_>, start: usize, ecl: bool) -> Option<Kind> {
        let ch = c.next()?;
        Some(match ch {
            '#' if ecl && self.start_of_line => {
                c.end();
                Kind::Directive
            }
            quote @ ('"' | '\'') => self.string(c, quote, ecl),
            '[' | ']' | '{' | '}' | '(' | ')' | ',' | ';' | '.' => return None,
            ':' if ecl => return None,
            ch if ch.is_ascii_digit() => {
                c.take(|ch| ascii_word(ch) || ch == '.');
                Kind::Number
            }
            '/' if c.eat("*") => self.comment(c),
            '/' if ecl && c.eat("/") => {
                c.end();
                Kind::Comment
            }
            '-' if !ecl && c.eat("-") => {
                c.end();
                Kind::Comment
            }
            ch if operator(ch, ecl) => {
                c.take(|ch| operator(ch, ecl));
                Kind::Operator
            }
            _ => {
                c.take(|ch| ascii_word(ch) || ch == '$');
                if ecl {
                    return ecl_word(&c.line[start..c.pos]);
                }
                pig_word(c, start)
            }
        })
    }

    fn string(&mut self, c: &mut Cursor<'_>, quote: char, ecl: bool) -> Kind {
        let mut escaped = false;
        while let Some(ch) = c.next() {
            if ch == quote && !escaped {
                break;
            }
            escaped = !escaped && ch == '\\';
        }
        self.mode = if escaped {
            Mode::String(quote)
        } else {
            Mode::Code
        };
        if ecl { Kind::String } else { Kind::Error }
    }

    fn comment(&mut self, c: &mut Cursor<'_>) -> Kind {
        if let Some(end) = c.rest().find("*/") {
            c.pos += end + 2;
            self.mode = Mode::Code;
        } else {
            c.end();
            self.mode = Mode::Comment;
        }
        Kind::Comment
    }

    fn current(&self) -> Frame {
        self.frames.last().copied().unwrap_or(ROOT)
    }

    fn pop(&mut self) {
        if let Some(frame) = self.frames.pop()
            && matches!(frame.context, Context::Closing(_))
        {
            self.indent = frame.indent;
        }
    }

    fn pop_statements(&mut self) {
        while self.current().context == Context::Statement {
            self.pop();
        }
    }

    fn context(&mut self, style: Option<Kind>, word: &str, column: i32) {
        let top = self.current().context;
        if let Some(frame) = self.frames.last_mut() {
            frame.aligned.get_or_insert(true);
        }
        let context = match word {
            ";" | ":" if top == Context::Statement => {
                self.pop();
                return;
            }
            "{" => Context::Closing('}'),
            "[" => Context::Closing(']'),
            "(" => Context::Closing(')'),
            "}" => {
                self.pop_statements();
                if self.current().context == Context::Closing('}') {
                    self.pop();
                }
                self.pop_statements();
                return;
            }
            "]" if top == Context::Closing(']') => {
                self.pop();
                return;
            }
            ")" if top == Context::Closing(')') => {
                self.pop();
                return;
            }
            _ if matches!(top, Context::Top | Context::Closing('}'))
                || top == Context::Statement && starts_statement(style, word) =>
            {
                Context::Statement
            }
            _ => return,
        };
        self.frames.push(Frame {
            context,
            indent: self.indent,
            column,
            aligned: None,
        });
    }

    pub(super) fn indent(&self, after: &str, unit: i32) -> i32 {
        if self.mode != Mode::Code {
            return 0;
        }
        let first = after.chars().next();
        let mut frame = self.current();
        if frame.context == Context::Statement && first == Some('}') {
            frame = self.frames.iter().rev().nth(1).copied().unwrap_or(ROOT);
        }
        match frame.context {
            Context::Statement => frame.indent + if first == Some('{') { 0 } else { unit },
            context => {
                let closing = matches!(context, Context::Closing(ch) if first == Some(ch));
                if frame.aligned == Some(true) {
                    frame.column + i32::from(!closing)
                } else {
                    frame.indent + if closing { 0 } else { unit }
                }
            }
        }
    }
}

fn starts_statement(style: Option<Kind>, word: &str) -> bool {
    style.is_some()
        && matches!(
            ascii_lower(word).as_ref(),
            "catch"
                | "class"
                | "do"
                | "else"
                | "finally"
                | "for"
                | "if"
                | "switch"
                | "try"
                | "while"
        )
}

fn operator(ch: char, ecl: bool) -> bool {
    if ecl {
        "+-*&%=<>!?|/".contains(ch)
    } else {
        "*+-%<>=&?:/!|".contains(ch)
    }
}

fn ecl_word(word: &str) -> Option<Kind> {
    let lower = if word.is_ascii() {
        ascii_lower(word)
    } else {
        Cow::Owned(word.to_lowercase())
    };
    let word = lower.as_ref();
    Some(if ECL_KEYWORD.contains(word) {
        Kind::Global
    } else if ECL_VARIABLE.contains(word) {
        Kind::Word
    } else if ECL_MODIFIER.contains(word) {
        Kind::Modifier
    } else if ECL_TYPE.contains(word)
        || ECL_TYPE.contains(word.trim_end_matches(|ch: char| ch.is_ascii_digit() || ch == '_'))
    {
        Kind::Type
    } else if ECL_BUILTIN.contains(word) {
        Kind::Meta
    } else if matches!(word, "true" | "false" | "null") {
        Kind::Atom
    } else {
        return None;
    })
}

fn pig_word(c: &mut Cursor<'_>, start: usize) -> Kind {
    let name = &c.line[start..c.pos];
    let upper = if name.bytes().all(|b| !b.is_ascii_lowercase()) && name.is_ascii() {
        Cow::Borrowed(name)
    } else {
        Cow::Owned(name.to_uppercase())
    };
    if PIG_KEYWORD.contains(upper.as_ref()) {
        if !c.eat(")") && !c.eat(".") {
            return Kind::Global;
        }
        return Kind::Word;
    }
    if PIG_BUILTIN.contains(upper.as_ref()) {
        Kind::Meta
    } else if PIG_TYPE.contains(upper.as_ref()) {
        Kind::Type
    } else {
        Kind::Word
    }
}
