//! Q stream grammar (CodeMirror legacy mode, MIT).

use super::{Cursor, Kind, js_space, quoted};
use regex::Regex;
use std::{collections::HashSet, sync::LazyLock};

static KEYWORDS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "abs acos aj aj0 all and any asc asin asof atan attr avg avgs bin by ceiling cols cor cos count
     cov cross csv cut delete deltas desc dev differ distinct div do each ej enlist eval except exec
     exit exp fby fills first fkeys flip floor from get getenv group gtime hclose hcount hdel hopen
     hsym iasc idesc if ij in insert inter inv key keys last like list lj load log lower lsq ltime
     ltrim mavg max maxs mcount md5 mdev med meta min mins mmax mmin mmu mod msum neg next not null
     or over parse peach pj plist prd prds prev prior rand rank ratios raze read0 read1 reciprocal
     reverse rload rotate rsave rtrim save scan select set setenv show signum sin sqrt ss ssr string
     sublist sum sums sv system tables tan til trim txf type uj ungroup union update upper upsert
     value var view views vs wavg where while within wj wj1 wsum xasc xbar xcol xcols xdesc xexp
     xgroup xkey xlog xprev xrank"
        .split_ascii_whitespace()
        .collect()
});

static TEMPORAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^(?:[0-9]{4}\.[0-9]{2}(?:m|\.[0-9]{2}(?:[DT](?:[0-9]{2}(?::[0-9]{2}(?::[0-9]{2}(?:\.[0-9]{1,9})?)?)?)?)?)",
        r"|[0-9]+D(?:[0-9]{2}(?::[0-9]{2}(?::[0-9]{2}(?:\.[0-9]{1,9})?)?)?)?",
        r"|[0-9]{2}:[0-9]{2}(?::[0-9]{2}(?:\.[0-9]{1,9})?)?|[0-9]+[ptuv])",
    )).unwrap()
});

static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:0[NwW]|0x[0-9a-fA-F]*|[01]+b|[0-9]+[chijn]|-?[0-9]*(?:\.[0-9]*)?(?:e[+\-]?[0-9]+)?[ef]?)").unwrap()
});

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum State {
    #[default]
    Code,
    String,
    BlockComment,
    CommentToEnd,
}

impl State {
    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        match *self {
            Self::Code => self.code(c),
            Self::String => Some(self.string(c)),
            Self::BlockComment => {
                if c.pos == 0 && c.rest().trim_end_matches(js_space) == "\\" {
                    *self = Self::Code;
                }
                c.end();
                Some(Kind::Comment)
            }
            Self::CommentToEnd => {
                c.end();
                Some(Kind::Comment)
            }
        }
    }

    fn code(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        let start = c.pos;
        let ch = c.next()?;
        Some(match ch {
            '/' if start == 0 => {
                if c.rest().chars().all(js_space) {
                    *self = Self::BlockComment;
                }
                c.end();
                Kind::Comment
            }
            '\\' if start == 0 => {
                if c.rest().chars().all(js_space) {
                    *self = Self::CommentToEnd;
                    c.end();
                    Kind::Comment
                } else if c.peek().is_some_and(js_space) {
                    c.end();
                    Kind::Comment
                } else {
                    Kind::Meta
                }
            }
            ch if js_space(ch) => {
                if c.peek() == Some('/') {
                    c.end();
                    Kind::Comment
                } else {
                    Kind::Null
                }
            }
            '"' => self.string(c),
            '\u{60}' => {
                c.take(|ch| ch.is_ascii_alphanumeric() || "_:/.".contains(ch));
                Kind::MacroName
            }
            ch if ch.is_ascii_digit()
                || ch == '.' && c.peek().is_some_and(|x| x.is_ascii_digit()) =>
            {
                c.pos = start;
                let style = if c.regex(&TEMPORAL) {
                    // The pinned mode emits an anonymous stream token for temporal literals.
                    Kind::Unnamed
                } else if c.regex(&NUMBER) {
                    Kind::Number
                } else {
                    Kind::Error
                };
                if style != Kind::Error && c.peek().is_none_or(number_boundary) {
                    style
                } else {
                    c.next();
                    Kind::Error
                }
            }
            ch if ch.is_ascii_alphabetic() || ch == '.' => {
                c.take(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_'));
                if KEYWORDS.contains(&c.line[start..c.pos]) {
                    Kind::Global
                } else {
                    Kind::Word
                }
            }
            ch if "|/&^!+:\\-*%$=~#;@><,?_\'{}()[]".contains(ch) => return None,
            _ => Kind::Error,
        })
    }

    fn string(&mut self, c: &mut Cursor<'_>) -> Kind {
        *self = if quoted(c, '"') {
            Self::Code
        } else {
            Self::String
        };
        Kind::String
    }
}

fn number_boundary(ch: char) -> bool {
    js_space(ch) || "|/&^!+:\\-*%$=~#;@><,?_\'\"[()]{}".contains(ch)
}
