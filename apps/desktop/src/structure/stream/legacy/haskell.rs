//! CodeMirror's Haskell stream mode (MIT), including pragma and string gaps.

use super::{Cursor, Kind, ascii_word};
use std::{collections::HashSet, sync::LazyLock};

static BUILTINS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    r#"!! $! $ && + ++ - . / /= < <* <= <$> <*> =<< == > >= >> >>= ^ ^^ || * *> **
       Applicative Bool Bounded Char Double EQ Either Enum Eq False FilePath Float Floating
       Fractional Functor GT IO IOError Int Integer Integral Just LT Left Maybe Monad Nothing Num
       Ord Ordering Rational Read ReadS Real RealFloat RealFrac Right Show ShowS String True
       abs acos acosh all and any appendFile asTypeOf asin asinh atan atan2 atanh break catch
       ceiling compare concat concatMap const cos cosh curry cycle decodeFloat div divMod drop
       dropWhile either elem encodeFloat enumFrom enumFromThen enumFromThenTo enumFromTo error
       even exp exponent fail filter flip floatDigits floatRadix floatRange floor fmap foldl foldl1
       foldr foldr1 fromEnum fromInteger fromIntegral fromRational fst gcd getChar getContents
       getLine head id init interact ioError isDenormalized isIEEE isInfinite isNaN isNegativeZero
       iterate last lcm length lex lines log logBase lookup map mapM mapM_ max maxBound
       maximum maybe min minBound minimum mod negate not notElem null odd or otherwise pi pred print
       product properFraction pure putChar putStr putStrLn quot quotRem read readFile readIO readList
       readLn readParen reads readsPrec realToFrac recip rem repeat replicate return reverse round
       scaleFloat scanl scanl1 scanr scanr1 seq sequence sequence_ show showChar showList showParen
       showString shows showsPrec significand signum sin sinh snd span splitAt sqrt subtract succ
       sum tail take takeWhile tan tanh toEnum toInteger toRational truncate uncurry undefined
       unlines until unwords unzip unzip3 userError words writeFile zip zip3 zipWith zipWith3"#
        .split_ascii_whitespace()
        .collect()
});

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum State {
    #[default]
    Code,
    Block {
        depth: usize,
        pragma: bool,
    },
    Gap,
}

impl State {
    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        let start = c.pos;
        let kind = match *self {
            Self::Block { depth, pragma } => Some(self.block(c, depth, pragma)),
            Self::Gap if c.eat("\\") => Some(self.string(c)),
            Self::Gap => {
                c.next();
                *self = Self::Code;
                Some(Kind::Error)
            }
            Self::Code => self.code(c),
        };
        match &c.line[start..c.pos] {
            "case" | "class" | "data" | "default" | "deriving" | "do" | "else" | "foreign"
            | "if" | "import" | "in" | "infix" | "infixl" | "infixr" | "instance" | "let"
            | "module" | "newtype" | "of" | "then" | "type" | "where" | "_" | ".." | ":" | "::"
            | "=" | "\\" | "<-" | "->" | "@" | "~" | "=>" => Some(Kind::Global),
            word if BUILTINS.contains(word) => Some(Kind::Meta),
            _ => kind,
        }
    }

    fn code(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        let start = c.pos;
        c.take(whitespace);
        if c.pos != start {
            return None;
        }
        let ch = c.next()?;
        Some(match ch {
            '{' if c.eat("-") => {
                let pragma = c.eat("#");
                self.block(c, 1, pragma)
            }
            '(' | ')' | ',' | ';' | '[' | ']' | '{' | '}' | '\u{60}' => return None,
            '\'' => {
                c.eat("\\");
                c.next();
                if c.eat("'") {
                    Kind::String
                } else {
                    Kind::Error
                }
            }
            '"' => self.string(c),
            'A'..='Z' => {
                c.take(identifier);
                if c.eat(".") {
                    Kind::Modifier
                } else {
                    Kind::Type
                }
            }
            'a'..='z' | '_' => {
                c.take(identifier);
                Kind::Word
            }
            '0' if c.eat("x") || c.eat("X") => {
                c.take(|v| v.is_ascii_hexdigit());
                // Hexadecimal integers have a distinct navigation token.
                Kind::Integer
            }
            '0' if c.eat("o") || c.eat("O") => {
                c.take(|v| matches!(v, '0'..='7'));
                Kind::Number
            }
            '0'..='9' => {
                c.take(|v| v.is_ascii_digit());
                if c.rest()
                    .as_bytes()
                    .get(0..2)
                    .is_some_and(|v| v[0] == b'.' && v[1].is_ascii_digit())
                {
                    c.next();
                    c.take(|v| v.is_ascii_digit());
                }
                if c.eat("e") || c.eat("E") {
                    if !c.eat("+") {
                        c.eat("-");
                    }
                    c.take(|v| v.is_ascii_digit());
                }
                Kind::Number
            }
            '.' if c.eat(".") => Kind::Global,
            v if symbol(v) => {
                if v == '-' && c.eat("-") {
                    c.take(|v| v == '-');
                    if !c.peek().is_some_and(symbol) {
                        c.end();
                        return Some(Kind::Comment);
                    }
                }
                c.take(symbol);
                Kind::Word
            }
            _ => Kind::Error,
        })
    }

    fn block(&mut self, c: &mut Cursor<'_>, mut depth: usize, pragma: bool) -> Kind {
        while let Some(ch) = c.next() {
            if ch == '{' && c.eat("-") {
                depth += 1;
            } else if ch == '-' && c.eat("}") {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
        }
        *self = if depth == 0 {
            Self::Code
        } else {
            Self::Block { depth, pragma }
        };
        if pragma {
            Kind::Directive
        } else {
            Kind::Comment
        }
    }

    fn string(&mut self, c: &mut Cursor<'_>) -> Kind {
        *self = Self::Code;
        while let Some(ch) = c.next() {
            if ch == '"' {
                return Kind::String;
            }
            if ch == '\\' {
                if c.peek().is_none_or(whitespace) {
                    c.next();
                    *self = Self::Gap;
                    return Kind::String;
                }
                c.next();
            }
        }
        Kind::Error
    }
}

fn whitespace(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\x0b' | '\x0c')
}

fn identifier(ch: char) -> bool {
    ascii_word(ch) || ch == '\'' || ch >= '\u{a1}'
}

fn symbol(ch: char) -> bool {
    "-!#$%&*+./<=>?@\\^|~:".contains(ch)
}
