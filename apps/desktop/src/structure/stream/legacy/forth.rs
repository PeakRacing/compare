use super::{Cursor, Kind, js_space, whitespace};
use std::{
    borrow::Cow,
    collections::HashSet,
    sync::{Arc, LazyLock},
};

static BUILTINS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "INVERT AND OR XOR 2* 2/ LSHIFT RSHIFT 0= = 0< < > U< MIN MAX
     2DROP 2DUP 2OVER 2SWAP ?DUP DEPTH DROP DUP OVER ROT SWAP >R R> R@ + - 1+ 1- ABS NEGATE
     S>D * M* UM* FM/MOD SM/REM UM/MOD */ */MOD / /MOD MOD HERE , @ ! CELL+ CELLS C, C@ C! CHARS
     2@ 2! ALIGN ALIGNED +! ALLOT CHAR [CHAR] [ ] BL FIND EXECUTE IMMEDIATE COUNT LITERAL STATE
     ; DOES> >BODY EVALUATE SOURCE >IN <# # #S #> HOLD SIGN BASE >NUMBER HEX DECIMAL FILL MOVE
     . CR EMIT SPACE SPACES TYPE U. .R U.R ACCEPT TRUE FALSE <> U> 0<> 0> NIP TUCK ROLL PICK
     2>R 2R@ 2R> WITHIN UNUSED MARKER I J TO COMPILE, [COMPILE] SAVE-INPUT RESTORE-INPUT PAD ERASE
     2LITERAL DNEGATE D- D+ D0< D0= D2* D2/ D< D= DMAX DMIN D>S DABS M+ M*/ D. D.R 2ROT DU<
     CATCH THROW FREE RESIZE ALLOCATE CS-PICK CS-ROLL GET-CURRENT SET-CURRENT FORTH-WORDLIST
     GET-ORDER SET-ORDER PREVIOUS SEARCH-WORDLIST WORDLIST ALSO ONLY FORTH DEFINITIONS ORDER
     -TRAILING /STRING SEARCH COMPARE CMOVE CMOVE> BLANK SLITERAL"
        .split_ascii_whitespace()
        .collect()
});

// Each occupied slot holds 2^slot words in an immutable set. Carry two full
// sets into the next slot on insertion. A checkpoint shares the existing
// sets, and a word is copied at most once per level over the whole scan.
type WordSet = Arc<HashSet<Arc<str>>>;

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct State {
    compiling: bool,
    words: Vec<Option<WordSet>>,
}

impl State {
    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if whitespace(c) {
            return None;
        }
        let start = c.pos;
        c.take(|ch| !js_space(ch));
        let word = &c.line[start..c.pos];
        let upper = if word
            .bytes()
            .any(|b| b.is_ascii_lowercase() || !b.is_ascii())
        {
            Cow::Owned(word.to_uppercase())
        } else {
            Cow::Borrowed(word)
        };
        if self.compiling {
            if matches!(word, ";" | "[") {
                self.compiling = false;
                return Some(Kind::Meta);
            }
            if word == "POSTPONE" && argument(c).is_some() {
                return Some(Kind::Meta);
            }
        } else if matches!(upper.as_ref(), "]" | ":NONAME") {
            self.compiling = true;
            c.next();
            return Some(Kind::Meta);
        } else if matches!(
            upper.as_ref(),
            ":" | "VARIABLE"
                | "2VARIABLE"
                | "CONSTANT"
                | "2CONSTANT"
                | "CREATE"
                | "POSTPONE"
                | "VALUE"
                | "WORD"
                | "'"
                | "[']"
        ) && let Some(name) = argument(c)
        {
            if matches!(word, "'" | "[']") {
                return Some(Kind::Meta);
            }
            self.compiling = word == ":";
            self.define(&name.to_uppercase());
            return Some(Kind::Definition);
        }
        c.take(js_space);
        Some(if self.contains(&upper) {
            Kind::Word
        } else if word == "\\" {
            c.end();
            Kind::Comment
        } else if BUILTINS.contains(upper.as_ref()) {
            Kind::Meta
        } else if matches!(
            upper.as_ref(),
            "IF" | "ELSE"
                | "THEN"
                | "BEGIN"
                | "WHILE"
                | "REPEAT"
                | "UNTIL"
                | "RECURSE"
                | "[IF]"
                | "[ELSE]"
                | "[THEN]"
                | "?DO"
                | "DO"
                | "LOOP"
                | "+LOOP"
                | "UNLOOP"
                | "LEAVE"
                | "EXIT"
                | "AGAIN"
                | "CASE"
                | "OF"
                | "ENDOF"
                | "ENDCASE"
        ) {
            Kind::Global
        } else if word == "(" {
            to_closing(c, ')');
            Kind::Comment
        } else if word == ".(" {
            to_closing(c, ')');
            Kind::String
        } else if matches!(word, "S\"" | ".\"" | "C\"") {
            to_closing(c, '"');
            Kind::String
        } else if number(word).is_some_and(|n| n != 0xfffffffffu64 as f64) {
            Kind::Number
        } else {
            Kind::Atom
        })
    }

    fn contains(&self, word: &str) -> bool {
        self.words
            .iter()
            .flatten()
            .any(|words| words.contains(word))
    }

    fn define(&mut self, word: &str) {
        if self.contains(word) {
            return;
        }
        let mut words = HashSet::from([Arc::from(word)]);
        for slot in &mut self.words {
            let Some(previous) = slot.take() else {
                *slot = Some(Arc::new(words));
                return;
            };
            match Arc::try_unwrap(previous) {
                Ok(previous) => words.extend(previous),
                Err(previous) => words.extend(previous.iter().cloned()),
            }
        }
        self.words.push(Some(Arc::new(words)));
    }
}

fn argument<'a>(c: &mut Cursor<'a>) -> Option<&'a str> {
    let mark = c.pos;
    c.take(js_space);
    let start = c.pos;
    c.take(|ch| !js_space(ch));
    if c.pos == start {
        c.pos = mark;
        return None;
    }
    let argument = &c.line[start..c.pos];
    c.take(js_space);
    Some(argument)
}

fn to_closing(c: &mut Cursor<'_>, close: char) {
    c.take(|v| v != close);
    c.next();
}

fn number(word: &str) -> Option<f64> {
    if matches!(word, "Infinity" | "+Infinity" | "-Infinity") {
        return word.parse().ok();
    }
    if let Some(tail) = word.strip_prefix('0')
        && let Some((prefix, digits)) = tail.split_at_checked(1)
        && !digits.is_empty()
    {
        let radix = match prefix {
            "x" | "X" => 16,
            "o" | "O" => 8,
            "b" | "B" => 2,
            _ => 0,
        };
        if radix != 0 {
            return digits.chars().try_fold(0.0, |n, digit| {
                Some(n * f64::from(radix) + f64::from(digit.to_digit(radix)?))
            });
        }
    }
    let unsigned = word.trim_start_matches(['+', '-']);
    if unsigned.starts_with(|ch: char| ch.is_ascii_digit() || ch == '.') {
        word.parse().ok()
    } else {
        None
    }
}
