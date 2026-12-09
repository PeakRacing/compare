//! Oz stream grammar (CodeMirror legacy mode, MIT).

use super::{Cursor, Kind, ascii_word, js_space, line_end, whitespace};
use regex::Regex;
use std::sync::LazyLock;

static HEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[xX][0-9a-fA-F]+").unwrap());
static NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9]*(?:\.[0-9]+)?(?:[eE][~+]?[0-9]+)?").unwrap());

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Code,
    String(char),
    Comment,
    ClassName,
    MethodName,
    FunctionOpen,
    FunctionName,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct State {
    mode: Mode,
    indent_depth: i32,
}

impl State {
    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if matches!(
            self.mode,
            Mode::Code
                | Mode::ClassName
                | Mode::MethodName
                | Mode::FunctionOpen
                | Mode::FunctionName
        ) && whitespace(c)
        {
            return None;
        }
        match self.mode {
            Mode::Code => self.code(c),
            Mode::String(quote) => Some(self.string(c, quote)),
            Mode::Comment => Some(self.comment(c)),
            Mode::FunctionOpen if c.eat("{") => {
                self.mode = Mode::FunctionName;
                Some(Kind::Bracket)
            }
            Mode::FunctionOpen => {
                self.mode = Mode::Code;
                self.code(c)
            }
            Mode::ClassName | Mode::MethodName | Mode::FunctionName => self.signature(c),
        }
    }

    fn code(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        if c.rest().starts_with(['{', '}']) {
            c.next();
            return Some(Kind::Bracket);
        }
        if c.eat("[]") {
            return Some(Kind::Global);
        }
        if [
            ":::", "...", "=<:", ">=:", "<-", ":=", "=<", ">=", "<=", "<:", ">:", "=:", "\\=",
            "!!", "==", "::",
        ]
        .into_iter()
        .any(|operator| c.eat(operator))
        {
            return Some(Kind::Operator);
        }
        let word = word_at(c.rest());
        if matches!(word, "true" | "false" | "nil" | "unit") {
            c.pos += word.len();
            return Some(Kind::Atom);
        }
        if matches!(
            word,
            "local"
                | "proc"
                | "fun"
                | "case"
                | "class"
                | "if"
                | "cond"
                | "or"
                | "dis"
                | "choice"
                | "not"
                | "thread"
                | "try"
                | "raise"
                | "lock"
                | "for"
                | "suchthat"
                | "meth"
                | "functor"
        ) {
            self.indent_depth += 1;
            self.mode = match word {
                "proc" | "fun" => Mode::FunctionOpen,
                "class" => Mode::ClassName,
                "meth" => Mode::MethodName,
                _ => Mode::Code,
            };
            c.pos += word.len();
            return Some(Kind::Global);
        }
        if word == "end" {
            self.indent_depth -= 1;
            c.pos += word.len();
            return Some(Kind::Global);
        }
        if middle(word)
            || matches!(
                word,
                "andthen"
                    | "at"
                    | "attr"
                    | "declare"
                    | "feat"
                    | "from"
                    | "lex"
                    | "mod"
                    | "div"
                    | "mode"
                    | "orelse"
                    | "parser"
                    | "prod"
                    | "prop"
                    | "scanner"
                    | "self"
                    | "syn"
                    | "token"
            )
        {
            c.pos += word.len();
            return Some(Kind::Global);
        }
        let mut ch = c.next()?;
        Some(match ch {
            '\'' | '"' => self.string(c, ch),
            '~' | '0'..='9' => {
                if ch == '~' {
                    if !c.peek().is_some_and(|ch| ch.is_ascii_digit()) {
                        return None;
                    }
                    ch = c.next().unwrap();
                }
                if ch != '0' || !c.regex(&HEX) {
                    c.regex(&NUMBER);
                }
                Kind::Number
            }
            '%' => {
                c.end();
                Kind::Comment
            }
            '/' if c.eat("*") => self.comment(c),
            ch if "^@!|<>#~.*-+\\/,=".contains(ch) => Kind::Operator,
            _ => {
                c.take(ascii_word);
                Kind::Word
            }
        })
    }

    fn signature(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        let mode = std::mem::take(&mut self.mode);
        let ch = c.peek()?;
        let accepted =
            if ch.is_ascii_uppercase() || mode == Mode::MethodName && ch.is_ascii_lowercase() {
                c.take(ascii_word);
                true
            } else if ch == '\u{60}' {
                // The reference matches the last closing backtick before a JS line break.
                let rest = &c.rest()[1..];
                if let Some(end) = rest
                    .split(line_end)
                    .next()?
                    .rfind('\u{60}')
                    .filter(|&p| p > 0)
                {
                    c.pos += end + 2;
                    true
                } else {
                    false
                }
            } else {
                mode == Mode::FunctionName && c.eat("$")
            };
        if accepted {
            Some(if mode == Mode::ClassName {
                Kind::Type
            } else {
                Kind::Definition
            })
        } else {
            self.code(c)
        }
    }

    fn string(&mut self, c: &mut Cursor<'_>, quote: char) -> Kind {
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
        Kind::String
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

    pub(super) fn indent(&self, after: &str, unit: i32) -> i32 {
        let tail = after.trim_matches(js_space);
        let word = word_at(tail);
        let closing = word == "end" || middle(word) || tail.contains("[]");
        (self.indent_depth - i32::from(closing)).max(0) * unit
    }
}

fn word_at(text: &str) -> &str {
    let len = text
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
        .count();
    &text[..len]
}

fn middle(word: &str) -> bool {
    matches!(
        word,
        "in" | "then"
            | "else"
            | "of"
            | "elseof"
            | "elsecase"
            | "elseif"
            | "catch"
            | "finally"
            | "with"
            | "require"
            | "prepare"
            | "import"
            | "export"
            | "define"
            | "do"
    )
}
