//! Perl stream grammar (CodeMirror legacy mode, MIT).

use super::{Cursor, Kind, ascii_word, js_space, quoted, whitespace};
use regex::Regex;
use std::sync::{Arc, LazyLock};

static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:-?(?:(?:[0-9][0-9_]*)?\.[0-9]+(?:e[+-]?[0-9]+)?|[0-9]+\.[0-9]*)|0x[0-9a-fA-F_]+|0b[01_]+|[0-9][0-9_]*(?:e[+-]?[0-9]+)?)").unwrap()
});

const WORDS: &[(&str, Kind)] = &[
    ("!=", Kind::Operator),
    ("!~", Kind::Operator),
    ("$!", Kind::Meta),
    ("$\"", Kind::Meta),
    ("$#", Kind::Meta),
    ("$$", Kind::Meta),
    ("$%", Kind::Meta),
    ("$&", Kind::Meta),
    ("$'", Kind::Meta),
    ("$(", Kind::Meta),
    ("$)", Kind::Meta),
    ("$*", Kind::Meta),
    ("$+", Kind::Meta),
    ("$,", Kind::Meta),
    ("$-", Kind::Meta),
    ("$.", Kind::Meta),
    ("$/", Kind::Meta),
    ("$0", Kind::Meta),
    ("$1", Kind::Meta),
    ("$:", Kind::Meta),
    ("$;", Kind::Meta),
    ("$<", Kind::Meta),
    ("$=", Kind::Meta),
    ("$>", Kind::Meta),
    ("$?", Kind::Meta),
    ("$@", Kind::Meta),
    ("$ACCUMULATOR", Kind::Meta),
    ("$ARG", Kind::Meta),
    ("$ARGV", Kind::Meta),
    ("$ARRAY_BASE", Kind::Meta),
    ("$BASETIME", Kind::Meta),
    ("$CHILD_ERROR", Kind::Meta),
    ("$COMPILING", Kind::Meta),
    ("$DEBUGGING", Kind::Meta),
    ("$EFFECTIVE_GROUP_ID", Kind::Meta),
    ("$EFFECTIVE_USER_ID", Kind::Meta),
    ("$EGID", Kind::Meta),
    ("$ENV", Kind::Meta),
    ("$ERRNO", Kind::Meta),
    ("$EUID", Kind::Meta),
    ("$EVAL_ERROR", Kind::Meta),
    ("$EXCEPTIONS_BEING_CAUGHT", Kind::Meta),
    ("$EXECUTABLE_NAME", Kind::Meta),
    ("$EXTENDED_OS_ERROR", Kind::Meta),
    ("$FORMAT_FORMFEED", Kind::Meta),
    ("$FORMAT_LINES_LEFT", Kind::Meta),
    ("$FORMAT_LINES_PER_PAGE", Kind::Meta),
    ("$FORMAT_LINE_BREAK_CHARACTERS", Kind::Meta),
    ("$FORMAT_NAME", Kind::Meta),
    ("$FORMAT_PAGE_NUMBER", Kind::Meta),
    ("$FORMAT_TOP_NAME", Kind::Meta),
    ("$GID", Kind::Meta),
    ("$INPLACE_EDIT", Kind::Meta),
    ("$INPUT_LINE_NUMBER", Kind::Meta),
    ("$INPUT_RECORD_SEPARATOR", Kind::Meta),
    ("$LAST_PAREN_MATCH", Kind::Meta),
    ("$LAST_REGEXP_CODE_RESULT", Kind::Meta),
    ("$LAST_SUBMATCH_RESULT", Kind::Meta),
    ("$LIST_SEPARATOR", Kind::Meta),
    ("$MATCH", Kind::Meta),
    ("$NR", Kind::Meta),
    ("$OFMT", Kind::Meta),
    ("$OFS", Kind::Meta),
    ("$OLD_PERL_VERSION", Kind::Meta),
    ("$ORS", Kind::Meta),
    ("$OSNAME", Kind::Meta),
    ("$OS_ERROR", Kind::Meta),
    ("$OUTPUT_AUTOFLUSH", Kind::Meta),
    ("$OUTPUT_FIELD_SEPARATOR", Kind::Meta),
    ("$OUTPUT_RECORD_SEPARATOR", Kind::Meta),
    ("$PERLDB", Kind::Meta),
    ("$PERL_VERSION", Kind::Meta),
    ("$PID", Kind::Meta),
    ("$POSTMATCH", Kind::Meta),
    ("$PREMATCH", Kind::Meta),
    ("$PROCESS_ID", Kind::Meta),
    ("$PROGRAM_NAME", Kind::Meta),
    ("$REAL_GROUP_ID", Kind::Meta),
    ("$REAL_USER_ID", Kind::Meta),
    ("$RS", Kind::Meta),
    ("$SIG", Kind::Meta),
    ("$SUBSCRIPT_SEPARATOR", Kind::Meta),
    ("$SUBSEP", Kind::Meta),
    ("$SYSTEM_FD_MAX", Kind::Meta),
    ("$UID", Kind::Meta),
    ("$WARNING", Kind::Meta),
    ("$[", Kind::Meta),
    ("$\\", Kind::Meta),
    ("$]", Kind::Meta),
    ("$^", Kind::Meta),
    ("$^A", Kind::Meta),
    ("$^C", Kind::Meta),
    ("$^D", Kind::Meta),
    ("$^E", Kind::Meta),
    ("$^F", Kind::Meta),
    ("$^H", Kind::Meta),
    ("$^I", Kind::Meta),
    ("$^L", Kind::Meta),
    ("$^M", Kind::Meta),
    ("$^N", Kind::Meta),
    ("$^O", Kind::Meta),
    ("$^P", Kind::Meta),
    ("$^R", Kind::Meta),
    ("$^S", Kind::Meta),
    ("$^T", Kind::Meta),
    ("$^V", Kind::Meta),
    ("$^W", Kind::Meta),
    ("$^X", Kind::Meta),
    ("$_", Kind::Meta),
    ("$`", Kind::Meta),
    ("$a", Kind::Meta),
    ("$b", Kind::Meta),
    ("${^CHILD_ERROR_NATIVE}", Kind::Meta),
    ("${^ENCODING}", Kind::Meta),
    ("${^GLOBAL_PHASE}", Kind::Meta),
    ("${^MATCH}", Kind::Meta),
    ("${^OPEN}", Kind::Meta),
    ("${^POSTMATCH}", Kind::Meta),
    ("${^PREMATCH}", Kind::Meta),
    ("${^RE_DEBUG_FLAGS}", Kind::Meta),
    ("${^RE_TRIE_MAXBUF}", Kind::Meta),
    ("${^TAINT}", Kind::Meta),
    ("${^UNICODE}", Kind::Meta),
    ("${^UTF8CACHE}", Kind::Meta),
    ("${^UTF8LOCALE}", Kind::Meta),
    ("${^WARNING_BITS}", Kind::Meta),
    ("${^WIN32_SLOPPY_STAT}", Kind::Meta),
    ("$|", Kind::Meta),
    ("$~", Kind::Meta),
    ("%", Kind::Operator),
    ("%!", Kind::Meta),
    ("%+", Kind::Meta),
    ("%-", Kind::Meta),
    ("%ENV", Kind::Meta),
    ("%ERRNO", Kind::Meta),
    ("%INC", Kind::Meta),
    ("%LAST_MATCH_START", Kind::Meta),
    ("%LAST_PAREN_MATCH", Kind::Meta),
    ("%OS_ERROR", Kind::Meta),
    ("%SIG", Kind::Meta),
    ("%^H", Kind::Meta),
    ("&", Kind::Operator),
    ("&&", Kind::Operator),
    ("*", Kind::Operator),
    ("**", Kind::Operator),
    ("*=", Kind::Operator),
    ("+", Kind::Operator),
    ("++", Kind::Operator),
    ("+=", Kind::Operator),
    (",", Kind::Operator),
    ("-", Kind::Operator),
    ("--", Kind::Operator),
    ("-=", Kind::Operator),
    ("->", Kind::Operator),
    (".", Kind::Operator),
    ("..", Kind::Operator),
    ("...", Kind::Operator),
    ("/", Kind::Operator),
    ("//", Kind::Operator),
    (":", Kind::Operator),
    ("::", Kind::Operator),
    ("<", Kind::Operator),
    ("<<", Kind::Operator),
    ("<=", Kind::Operator),
    ("<=>", Kind::Operator),
    ("=", Kind::Operator),
    ("==", Kind::Operator),
    ("=>", Kind::Operator),
    ("=~", Kind::Operator),
    (">", Kind::Operator),
    (">=", Kind::Operator),
    (">>", Kind::Operator),
    ("?", Kind::Operator),
    ("@+", Kind::Meta),
    ("@-", Kind::Meta),
    ("@ARG", Kind::Meta),
    ("@ARGV", Kind::Meta),
    ("@F", Kind::Meta),
    ("@INC", Kind::Meta),
    ("@LAST_MATCH_END", Kind::Meta),
    ("@LAST_MATCH_START", Kind::Meta),
    ("@_", Kind::Meta),
    ("ARGV", Kind::Meta),
    ("ARGVOUT", Kind::Meta),
    ("BEGIN", Kind::Meta),
    ("DESTROY", Kind::Meta),
    ("END", Kind::Meta),
    ("GETC", Kind::Meta),
    ("PRINT", Kind::Meta),
    ("PRINTF", Kind::Meta),
    ("READ", Kind::Meta),
    ("READLINE", Kind::Meta),
    ("STDERR", Kind::Meta),
    ("STDERR_TOP", Kind::Meta),
    ("STDIN", Kind::Meta),
    ("STDIN_TOP", Kind::Meta),
    ("STDOUT", Kind::Meta),
    ("STDOUT_TOP", Kind::Meta),
    ("TIE", Kind::Meta),
    ("TIEHANDLE", Kind::Meta),
    ("UNTIE", Kind::Meta),
    ("^", Kind::Operator),
    ("abs", Kind::Global),
    ("accept", Kind::Global),
    ("alarm", Kind::Global),
    ("and", Kind::Operator),
    ("atan2", Kind::Global),
    ("bind", Kind::Global),
    ("binmode", Kind::Global),
    ("bless", Kind::Global),
    ("bootstrap", Kind::Global),
    ("break", Kind::Global),
    ("caller", Kind::Global),
    ("chdir", Kind::Global),
    ("chmod", Kind::Global),
    ("chomp", Kind::Global),
    ("chop", Kind::Global),
    ("chown", Kind::Global),
    ("chr", Kind::Global),
    ("chroot", Kind::Global),
    ("close", Kind::Global),
    ("closedir", Kind::Global),
    ("cmp", Kind::Operator),
    ("connect", Kind::Global),
    ("continue", Kind::Global),
    ("cos", Kind::Global),
    ("crypt", Kind::Global),
    ("dbmclose", Kind::Global),
    ("dbmopen", Kind::Global),
    ("default", Kind::Global),
    ("defined", Kind::Global),
    ("delete", Kind::Global),
    ("die", Kind::Global),
    ("do", Kind::Global),
    ("dump", Kind::Global),
    ("each", Kind::Global),
    ("else", Kind::Global),
    ("elsif", Kind::Global),
    ("endgrent", Kind::Global),
    ("endhostent", Kind::Global),
    ("endnetent", Kind::Global),
    ("endprotoent", Kind::Global),
    ("endpwent", Kind::Global),
    ("endservent", Kind::Global),
    ("eof", Kind::Global),
    ("eq", Kind::Operator),
    ("eval", Kind::Global),
    ("exec", Kind::Global),
    ("exists", Kind::Global),
    ("exit", Kind::Global),
    ("exp", Kind::Global),
    ("fcntl", Kind::Global),
    ("fileno", Kind::Global),
    ("flock", Kind::Global),
    ("for", Kind::Global),
    ("foreach", Kind::Global),
    ("fork", Kind::Global),
    ("format", Kind::Global),
    ("formline", Kind::Global),
    ("ge", Kind::Operator),
    ("getc", Kind::Global),
    ("getgrent", Kind::Global),
    ("getgrgid", Kind::Global),
    ("getgrnam", Kind::Global),
    ("gethostbyaddr", Kind::Global),
    ("gethostbyname", Kind::Global),
    ("gethostent", Kind::Global),
    ("getlogin", Kind::Global),
    ("getnetbyaddr", Kind::Global),
    ("getnetbyname", Kind::Global),
    ("getnetent", Kind::Global),
    ("getpeername", Kind::Global),
    ("getpgrp", Kind::Global),
    ("getppid", Kind::Global),
    ("getpriority", Kind::Global),
    ("getprotobyname", Kind::Global),
    ("getprotobynumber", Kind::Global),
    ("getprotoent", Kind::Global),
    ("getpwent", Kind::Global),
    ("getpwnam", Kind::Global),
    ("getpwuid", Kind::Global),
    ("getservbyname", Kind::Global),
    ("getservbyport", Kind::Global),
    ("getservent", Kind::Global),
    ("getsockname", Kind::Global),
    ("getsockopt", Kind::Global),
    ("given", Kind::Global),
    ("glob", Kind::Global),
    ("gmtime", Kind::Global),
    ("goto", Kind::Global),
    ("grep", Kind::Global),
    ("gt", Kind::Operator),
    ("hex", Kind::Global),
    ("if", Kind::Global),
    ("import", Kind::Global),
    ("index", Kind::Global),
    ("int", Kind::Global),
    ("ioctl", Kind::Global),
    ("join", Kind::Global),
    ("keys", Kind::Global),
    ("kill", Kind::Global),
    ("last", Kind::Global),
    ("lc", Kind::Global),
    ("lcfirst", Kind::Global),
    ("le", Kind::Operator),
    ("length", Kind::Global),
    ("link", Kind::Global),
    ("listen", Kind::Global),
    ("local", Kind::Definition),
    ("localtime", Kind::Global),
    ("lock", Kind::Global),
    ("log", Kind::Global),
    ("lstat", Kind::Global),
    ("lt", Kind::Operator),
    ("map", Kind::Global),
    ("mkdir", Kind::Global),
    ("msgctl", Kind::Global),
    ("msgget", Kind::Global),
    ("msgrcv", Kind::Global),
    ("msgsnd", Kind::Global),
    ("my", Kind::Definition),
    ("ne", Kind::Operator),
    ("new", Kind::Global),
    ("next", Kind::Global),
    ("no", Kind::Global),
    ("not", Kind::Operator),
    ("oct", Kind::Global),
    ("open", Kind::Global),
    ("opendir", Kind::Global),
    ("or", Kind::Operator),
    ("ord", Kind::Global),
    ("our", Kind::Definition),
    ("pack", Kind::Global),
    ("package", Kind::Global),
    ("pipe", Kind::Global),
    ("pop", Kind::Global),
    ("pos", Kind::Global),
    ("print", Kind::Global),
    ("printf", Kind::Global),
    ("prototype", Kind::Global),
    ("push", Kind::Global),
    ("rand", Kind::Global),
    ("read", Kind::Global),
    ("readdir", Kind::Global),
    ("readline", Kind::Global),
    ("readlink", Kind::Global),
    ("readpipe", Kind::Global),
    ("recv", Kind::Global),
    ("redo", Kind::Global),
    ("ref", Kind::Global),
    ("rename", Kind::Global),
    ("require", Kind::Global),
    ("reset", Kind::Global),
    ("return", Kind::Global),
    ("reverse", Kind::Global),
    ("rewinddir", Kind::Global),
    ("rindex", Kind::Global),
    ("rmdir", Kind::Global),
    ("say", Kind::Global),
    ("scalar", Kind::Global),
    ("seek", Kind::Global),
    ("seekdir", Kind::Global),
    ("select", Kind::Global),
    ("semctl", Kind::Global),
    ("semget", Kind::Global),
    ("semop", Kind::Global),
    ("send", Kind::Global),
    ("setgrent", Kind::Global),
    ("sethostent", Kind::Global),
    ("setnetent", Kind::Global),
    ("setpgrp", Kind::Global),
    ("setpriority", Kind::Global),
    ("setprotoent", Kind::Global),
    ("setpwent", Kind::Global),
    ("setservent", Kind::Global),
    ("setsockopt", Kind::Global),
    ("shift", Kind::Global),
    ("shmctl", Kind::Global),
    ("shmget", Kind::Global),
    ("shmread", Kind::Global),
    ("shmwrite", Kind::Global),
    ("shutdown", Kind::Global),
    ("sin", Kind::Global),
    ("sleep", Kind::Global),
    ("socket", Kind::Global),
    ("socketpair", Kind::Global),
    ("sort", Kind::Global),
    ("splice", Kind::Global),
    ("split", Kind::Global),
    ("sprintf", Kind::Global),
    ("sqrt", Kind::Global),
    ("srand", Kind::Global),
    ("stat", Kind::Global),
    ("state", Kind::Global),
    ("study", Kind::Global),
    ("sub", Kind::Global),
    ("substr", Kind::Global),
    ("symlink", Kind::Global),
    ("syscall", Kind::Global),
    ("sysopen", Kind::Global),
    ("sysread", Kind::Global),
    ("sysseek", Kind::Global),
    ("system", Kind::Global),
    ("syswrite", Kind::Global),
    ("tell", Kind::Global),
    ("telldir", Kind::Global),
    ("tie", Kind::Global),
    ("tied", Kind::Global),
    ("time", Kind::Global),
    ("times", Kind::Global),
    ("truncate", Kind::Global),
    ("uc", Kind::Global),
    ("ucfirst", Kind::Global),
    ("umask", Kind::Global),
    ("undef", Kind::Global),
    ("unless", Kind::Global),
    ("unlink", Kind::Global),
    ("unpack", Kind::Global),
    ("unshift", Kind::Global),
    ("untie", Kind::Global),
    ("use", Kind::Global),
    ("utime", Kind::Global),
    ("values", Kind::Global),
    ("vec", Kind::Global),
    ("wait", Kind::Global),
    ("waitpid", Kind::Global),
    ("wantarray", Kind::Global),
    ("warn", Kind::Global),
    ("when", Kind::Global),
    ("while", Kind::Global),
    ("write", Kind::Global),
    ("x", Kind::Operator),
    ("xor", Kind::Operator),
    ("|", Kind::Operator),
    ("||", Kind::Operator),
    ("~~", Kind::Operator),
];

fn known(text: &str) -> Option<Kind> {
    let index = WORDS.binary_search_by_key(&text, |&(word, _)| word).ok()?;
    Some(WORDS[index].1)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Delimited {
    close: char,
    style: Kind,
    another: bool,
    modifiers: bool,
}

#[derive(Clone, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Code,
    Delimited(Delimited),
    NextHalf(Delimited),
    Here(Arc<str>),
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct State {
    mode: Mode,
}

impl State {
    pub(super) fn checkpointable(&self) -> bool {
        !matches!(&self.mode, Mode::Here(ending) if ending.len() > 64)
    }

    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        match &self.mode {
            Mode::Delimited(literal) => Some(self.delimited(c, *literal)),
            Mode::Here(ending) => {
                if c.line == ending.as_ref() {
                    self.mode = Mode::Code;
                }
                c.end();
                Some(Kind::String)
            }
            Mode::Code | Mode::NextHalf(_) if whitespace(c) => None,
            Mode::NextHalf(literal) => Some(self.delimited(c, *literal)),
            Mode::Code => self.code(c),
        }
    }

    fn code(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        let start = c.pos;
        if c.peek()
            .is_some_and(|ch| ch.is_ascii_digit() || matches!(ch, '.' | '-'))
            && c.regex(&NUMBER)
        {
            return Some(Kind::Number);
        }
        if c.rest()
            .strip_prefix("<<")
            .is_some_and(|rest| rest.starts_with(ident_start))
        {
            c.pos += 2;
            let word = c.pos;
            c.take(ascii_word);
            let ending = &c.line[word..c.pos];
            return Some(self.here_document(c, ending));
        }
        if start == 0
            && c.rest()
                .strip_prefix("=item")
                .is_some_and(|tail| !tail.starts_with(ascii_word))
        {
            return Some(self.here_document(c, "=cut"));
        }

        let ch = c.next()?;
        let previous = c.line[..start].chars().next_back();
        if matches!(ch, '\'' | '"') {
            if c.line[..start].ends_with("<<") {
                let open = c.pos;
                c.take(ascii_word);
                let end = c.pos;
                if end > open && c.peek() == Some(ch) {
                    c.next();
                    let ending = &c.line[open..end];
                    return Some(self.here_document(c, ending));
                }
                c.pos = open;
            }
            return Some(self.literal(c, ch, Kind::String));
        }
        if let Some(literal) = quote_operator(c, ch, previous) {
            return Some(self.delimited(c, literal));
        }
        if ch == '\u{60}' {
            return Some(self.literal(c, ch, Kind::Meta));
        }
        if ch == '/' {
            return Some(
                if c.line[..start].trim_end_matches(js_space).ends_with('~') {
                    self.delimited(
                        c,
                        Delimited {
                            close: ch,
                            style: Kind::Value,
                            another: false,
                            modifiers: true,
                        },
                    )
                } else {
                    Kind::Operator
                },
            );
        }
        if ch == '$' {
            let from = c.pos;
            if sigil_name(c, |ch| ch.is_ascii_digit()) {
                return Some(Kind::Meta);
            }
            c.pos = from;
        }
        if matches!(ch, '$' | '@' | '%') {
            let from = c.pos;
            let normal_previous = !matches!(previous, Some('@' | '$' | '%' | '&'));
            let caret = c.eat("^") && eat_if(c, |ch| ch.is_ascii_uppercase()).is_some();
            let punctuation = normal_previous
                && !caret
                && eat_if(c, |ch| "=|\\-#?@;:&\u{60}~^![]*'\"$+.,/<>()".contains(ch)).is_some();
            if (caret || punctuation) && known(&c.line[start..c.pos]).is_some() {
                return Some(Kind::Meta);
            }
            c.pos = from;
        }
        if matches!(ch, '$' | '@' | '%' | '&') && sigil_name(c, |ch| ascii_word(ch) || ch == '$') {
            return Some(if known(&c.line[start..c.pos]).is_some() {
                Kind::Meta
            } else {
                Kind::Word
            });
        }
        if ch == '#' && previous != Some('$') {
            c.end();
            return Some(Kind::Comment);
        }
        if symbolic_operator(ch) {
            let from = c.pos;
            c.take(symbolic_operator);
            if known(&c.line[start..c.pos]).is_some() {
                return Some(Kind::Operator);
            }
            c.pos = from;
        }
        if ch == '_' && start == 0 {
            let style = if c.rest().starts_with("_END__") {
                Some(Kind::Comment)
            } else if c.rest().starts_with("_DATA__") {
                Some(Kind::Meta)
            } else if c.rest() == "_C__" {
                Some(Kind::String)
            } else {
                None
            };
            if let Some(style) = style {
                return Some(self.literal(c, '\0', style));
            }
        }
        if ascii_word(ch) && previous == Some('{') {
            let from = c.pos;
            c.take(ascii_word);
            if c.peek() == Some('}') {
                return Some(Kind::String);
            }
            c.pos = from;
        }
        if ch.is_ascii_uppercase() {
            let from = c.pos;
            c.take(|ch| ch.is_ascii_uppercase() || ch == '_');
            if !c
                .peek()
                .is_some_and(|ch| ch.is_ascii_digit() || ch.is_ascii_lowercase())
            {
                return Some(word_style(&c.line[start..c.pos], previous));
            }
            c.pos = from;
        }
        if ident_start(ch) {
            c.take(ascii_word);
            return Some(word_style(&c.line[start..c.pos], previous));
        }
        None
    }

    fn here_document(&mut self, c: &mut Cursor<'_>, ending: &str) -> Kind {
        self.mode = Mode::Here(Arc::from(ending));
        c.end();
        Kind::String
    }

    fn literal(&mut self, c: &mut Cursor<'_>, close: char, style: Kind) -> Kind {
        self.delimited(
            c,
            Delimited {
                close,
                style,
                another: false,
                modifiers: false,
            },
        )
    }

    fn delimited(&mut self, c: &mut Cursor<'_>, mut literal: Delimited) -> Kind {
        if quoted(c, literal.close) {
            if literal.another {
                literal.another = false;
                self.mode = Mode::NextHalf(literal);
            } else {
                if literal.modifiers {
                    c.take(|ch| "goseximacplud".contains(ch));
                }
                self.mode = Mode::Code;
            }
        } else {
            self.mode = Mode::Delimited(literal);
        }
        literal.style
    }
}

fn quote_operator(c: &mut Cursor<'_>, ch: char, previous: Option<char>) -> Option<Delimited> {
    let previous_word = previous.is_some_and(ascii_word);
    let previous_expression =
        previous_word || matches!(previous, Some('/' | '>' | ']' | '}' | ')'));
    let (style, another) = match ch {
        'q' if !previous_word => {
            let variant = c.peek().filter(|ch| "xqwr".contains(*ch));
            if variant.is_some() {
                let opener = c.rest().as_bytes().get(1).copied();
                if !opener.is_some_and(|b| literal_delimiter(b as char)) {
                    return None;
                }
                c.next();
            }
            let style = match variant {
                Some('w') => Kind::Bracket,
                Some('x' | 'r') => Kind::Value,
                _ => Kind::String,
            };
            (style, false)
        }
        'm' if !previous_word => (Kind::Value, false),
        's' | 'y' if !previous_expression => (Kind::Value, true),
        't' if !previous_expression && c.eat("r") => (Kind::Value, true),
        _ => return None,
    };
    let open = eat_if(c, literal_delimiter)?;
    let close = match open {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        '<' => '>',
        ch => ch,
    };
    Some(Delimited {
        close,
        style,
        another,
        modifiers: style == Kind::Value,
    })
}

fn eat_if(c: &mut Cursor<'_>, match_char: impl FnOnce(char) -> bool) -> Option<char> {
    if match_char(c.peek()?) {
        c.next()
    } else {
        None
    }
}

fn sigil_name(c: &mut Cursor<'_>, name_char: impl Fn(char) -> bool) -> bool {
    let start = c.pos;
    c.take(&name_char);
    if c.pos > start {
        return true;
    }
    if !c.eat("{") {
        return false;
    }
    let inside = c.pos;
    c.take(name_char);
    c.pos > inside && c.eat("}")
}

fn word_style(word: &str, previous: Option<char>) -> Kind {
    if previous == Some(':') {
        Kind::Directive
    } else {
        known(word).unwrap_or(Kind::Directive)
    }
}

fn symbolic_operator(ch: char) -> bool {
    ":+-^*$&%@=<>!?|/~.".contains(ch)
}

fn ident_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_'
}

fn literal_delimiter(ch: char) -> bool {
    "([{<^'\"!~/".contains(ch)
}
