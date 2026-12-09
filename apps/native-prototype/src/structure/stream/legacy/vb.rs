//! Visual Basic .NET and VBScript stream grammars (CodeMirror legacy modes, MIT).

use super::{Cursor, Kind, ascii_lower, ascii_word, ascii_word_prefix, js_space, whitespace};
use regex::Regex;
use std::{collections::HashSet, sync::LazyLock};

macro_rules! words {
    ($name:ident, $values:literal) => {
        static $name: LazyLock<HashSet<&str>> =
            LazyLock::new(|| $values.split_ascii_whitespace().collect());
    };
}

words!(NET_KEYWORDS, "#const #else #elseif #end #if #region addhandler addressof alias as byref byval cbool cbyte
     cchar cdate cdbl cdec cint clng cobj compare const continue csbyte cshort csng cstr cuint culng
     cushort declare default delegate dim directcast each erase error event exit explicit false for
     friend gettype goto handles implements imports infer inherits interface isfalse istrue lib me
     mod mustinherit mustoverride my mybase myclass namespace narrowing new nothing notinheritable
     notoverridable of off on operator option optional out overloads overridable overrides paramarray
     partial private protected public raiseevent readonly redim removehandler resume return shadows
     shared static step stop strict then throw to true trycast typeof until when widening withevents
     writeonly object boolean char string byte sbyte short ushort int16 uint16 integer uinteger int32
     uint32 long ulong int64 uint64 decimal single double float date datetime intptr uintptr");
words!(VB_SCRIPT_KEYWORDS, "dim redim then until randomize byval byref new property exit in const private public get set let
     stop call me");
words!(BUILTINS, "abs array asc atn cbool cbyte ccur cdate cdbl chr cint clng cos csng cstr date dateadd datediff
     datepart dateserial datevalue day escape eval execute exp filter formatcurrency formatdatetime
     formatnumber formatpercent getlocale getobject getref hex hour inputbox instr instrrev int fix
     isarray isdate isempty isnull isnumeric isobject join lbound lcase left len loadpicture log
     ltrim rtrim trim maths mid minute month monthname msgbox now oct replace rgb right rnd round
     scriptengine scriptenginebuildversion scriptenginemajorversion scriptengineminorversion second
     setlocale sgn sin space split sqr strcomp string strreverse tan time timer timeserial timevalue
     typename ubound ucase unescape vartype weekday weekdayname year wscript err debug regexp vbblack
     vbred vbgreen vbyellow vbblue vbmagenta vbcyan vbwhite vbbinarycompare vbtextcompare vbsunday
     vbmonday vbtuesday vbwednesday vbthursday vbfriday vbsaturday vbusesystemdayofweek vbfirstjan1
     vbfirstfourdays vbfirstfullweek vbgeneraldate vblongdate vbshortdate vblongtime vbshorttime
     vbobjecterror vbokonly vbokcancel vbabortretryignore vbyesnocancel vbyesno vbretrycancel
     vbcritical vbquestion vbexclamation vbinformation vbdefaultbutton1 vbdefaultbutton2
     vbdefaultbutton3 vbdefaultbutton4 vbapplicationmodal vbsystemmodal vbok vbcancel vbabort vbretry
     vbignore vbyes vbno vbcr vbcrlf vbformfeed vblf vbnewline vbnullchar vbnullstring vbtab
     vbverticaltab vbusedefault vbtrue vbfalse vbempty vbnull vbinteger vblong vbsingle vbdouble
     vbcurrency vbdate vbstring vbobject vberror vbboolean vbvariant vbdataobject vbdecimal vbbyte
     vbarray");
words!(
    KNOWN_MEMBERS,
    "clear execute raise replace test write writeline close open state eof update addnew end
     createobject quit description firstindex global helpcontext helpfile ignorecase length number
     pattern source value count"
);

static FLOAT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9]*\.[0-9]+").unwrap());
static TRAILING_DOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9]+\.[0-9]*").unwrap());
static RADIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^&(?:h[0-9a-f]+|o[0-7]+)").unwrap());
static VB_SCRIPT_NUMBER_PREFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(?:&[ho])?[0-9.]+[a-z_]").unwrap());

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct State {
    depth: i32,
    skip_next_block: bool,
}

impl State {
    pub(super) fn token(&mut self, c: &mut Cursor<'_>, script: bool) -> Option<Kind> {
        let start = c.pos;
        if start == 0 {
            self.skip_next_block = false;
        }

        let style = self.code(c, script);
        let current = &c.line[start..c.pos];
        if current == "." {
            let inner = self.code(c, script);
            if script {
                return Some(match inner {
                    Some(Kind::Word | Kind::Property | Kind::Meta | Kind::Global) => {
                        if KNOWN_MEMBERS.contains(&c.line[start + 1..c.pos]) {
                            Kind::Global
                        } else if inner == Some(Kind::Property) {
                            Kind::Property
                        } else {
                            Kind::Word
                        }
                    }
                    _ => Kind::Error,
                });
            }
            return Some(if inner == Some(Kind::Word) {
                Kind::Word
            } else {
                Kind::Error
            });
        }

        if !script {
            match current {
                "[" | "(" | "{" => self.depth += 1,
                "]" | ")" | "}" => self.depth -= 1,
                _ => {}
            }
        }
        style
    }

    fn code(&mut self, c: &mut Cursor<'_>, script: bool) -> Option<Kind> {
        if whitespace(c) {
            return None;
        }
        let ch = c.peek()?;
        let word = ascii_lower(word_prefix(c.rest(), script));
        if ch == '\'' || script && word == "rem" {
            c.end();
            return Some(Kind::Comment);
        }
        if number(c, ch, script) {
            return Some(Kind::Number);
        }
        if c.eat("\"") {
            if let Some(close) = c.rest().find('"') {
                c.pos += close + 1;
            } else {
                c.end();
            }
            return Some(Kind::String);
        }
        if !script
            && [
                "//=", ">>=", "<<=", "**=", "+=", "-=", "*=", "%=", "/=", "&=", "|=", "^=",
            ]
            .into_iter()
            .any(|op| c.eat(op))
        {
            return None;
        }
        if (if script {
            &["<>", "<=", ">="][..]
        } else {
            &["==", "<>", "<=", ">=", "<<", ">>", "//", "**"][..]
        })
        .iter()
        .any(|op| c.eat(op))
        {
            return Some(Kind::Operator);
        }
        let operators = if script {
            "+-*/&\\^<>="
        } else {
            "+-*/%&\\|^~<>!"
        };
        if operators.contains(ch) {
            c.next();
            return Some(Kind::Operator);
        }
        if matches!(word.as_ref(), "and" | "or" | "not" | "xor" | "is")
            || (if script {
                matches!(word.as_ref(), "mod" | "eqv" | "imp")
            } else {
                matches!(
                    word.as_ref(),
                    "andalso" | "orelse" | "in" | "isnot" | "like"
                )
            })
        {
            c.pos += word.len();
            return Some(Kind::Operator);
        }
        let delimiters = if script { ".," } else { "()[]{}@,:\u{60}=;." };
        if delimiters.contains(ch) {
            c.next();
            return None;
        }
        if script && matches!(ch, '(' | ')') {
            c.next();
            return Some(Kind::Bracket);
        }

        if script && (word == "exit" || phrase(c.rest(), "on error resume next")) {
            c.pos += if word == "exit" {
                word.len()
            } else {
                "on error resume next".len()
            };
            self.skip_next_block = true;
            return Some(Kind::Global);
        }
        if word == "do" {
            c.pos += word.len();
            self.depth += 1;
            self.skip_next_block = true;
            return Some(Kind::Global);
        }
        if opens_block(word.as_ref(), script) {
            c.pos += word.len();
            if !std::mem::take(&mut self.skip_next_block) {
                self.depth += 1;
            }
            return Some(Kind::Global);
        }
        if middle(word.as_ref(), script) {
            c.pos += word.len();
            return Some(Kind::Global);
        }
        if word == "end" {
            c.pos += word.len();
            self.depth -= 2;
            return Some(Kind::Global);
        }
        if closes_block(word.as_ref(), script) {
            c.pos += word.len();
            if !script || !std::mem::take(&mut self.skip_next_block) {
                self.depth -= 1;
            }
            return Some(Kind::Global);
        }

        let kind = if script {
            if let Some(phrase) = ["on error goto 0", "option explicit"]
                .into_iter()
                .find(|p| phrase(c.rest(), p))
            {
                c.pos += phrase.len();
                return Some(Kind::Global);
            }
            if VB_SCRIPT_KEYWORDS.contains(word.as_ref()) {
                Some(Kind::Global)
            } else if matches!(
                word.as_ref(),
                "true" | "false" | "nothing" | "empty" | "null"
            ) {
                Some(Kind::Atom)
            } else if KNOWN_MEMBERS.contains(word.as_ref()) {
                Some(Kind::Property)
            } else if BUILTINS.contains(word.as_ref()) {
                Some(Kind::Meta)
            } else {
                None
            }
        } else {
            NET_KEYWORDS.contains(word.as_ref()).then_some(Kind::Global)
        };
        if kind.is_some() {
            c.pos += word.len();
            return kind;
        }
        if ch.is_ascii_alphabetic() || !script && ch == '_' {
            c.take(ascii_word);
            return Some(Kind::Word);
        }
        c.next();
        Some(Kind::Error)
    }

    pub(super) fn indent(&self, after: &str, unit: i32, script: bool) -> i32 {
        let word = ascii_lower(word_prefix(after.trim_matches(js_space), script));
        let closer =
            word == "end" || closes_block(word.as_ref(), script) || middle(word.as_ref(), script);
        (self.depth - i32::from(closer)).max(0) * unit
    }
}

fn word_prefix(text: &str, script: bool) -> &str {
    if !script && text.starts_with('#') {
        &text[..ascii_word_prefix(&text[1..]).len() + 1]
    } else {
        ascii_word_prefix(text)
    }
}

fn phrase(text: &str, words: &str) -> bool {
    text.get(..words.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(words))
        && !text[words.len()..].starts_with(ascii_word)
}

fn opens_block(word: &str, script: bool) -> bool {
    matches!(
        word,
        "class" | "sub" | "select" | "while" | "if" | "function" | "property" | "with"
    ) || if script {
        word == "for"
    } else {
        matches!(
            word,
            "module" | "enum" | "get" | "set" | "try" | "structure" | "synclock" | "using"
        )
    }
}

fn middle(word: &str, script: bool) -> bool {
    matches!(word, "else" | "elseif" | "case") || !script && matches!(word, "catch" | "finally")
}

fn closes_block(word: &str, script: bool) -> bool {
    matches!(word, "next" | "loop") || script && word == "wend"
}

fn number(c: &mut Cursor<'_>, ch: char, script: bool) -> bool {
    if !ch.is_ascii_digit() && ch != '.' && ch != '&' {
        return false;
    }
    let source = c.rest();
    if script {
        let body = source
            .get(..2)
            .filter(|text| matches!(text.as_bytes(), [b'&', b'h' | b'H' | b'o' | b'O']))
            .map_or(source, |_| &source[2..]);
        if !body.starts_with(|ch: char| ch == '.' || ch.is_ascii_digit())
            || VB_SCRIPT_NUMBER_PREFIX.is_match(source)
        {
            return false;
        }
    }
    let fraction = c.regex(&FLOAT);
    if fraction || c.regex(&TRAILING_DOT) {
        if !script {
            let _ = c.eat("F") || fraction && c.eat("f");
        }
        let _ = c.eat("J") || c.eat("j");
        return true;
    }
    if c.regex(&RADIX) {
        let _ = c.eat("L") || c.eat("l");
        return true;
    }
    if matches!(ch, '1'..='9') {
        c.take(|ch| ch.is_ascii_digit());
        c.eat("F");
        let _ = c.eat("J") || c.eat("j");
    } else if ch == '0'
        && !c.rest()[1..].starts_with(|ch: char| ch.is_ascii_digit() || matches!(ch, 'x' | 'X'))
    {
        c.next();
    } else {
        return false;
    }
    let _ = c.eat("L") || c.eat("l");
    true
}
