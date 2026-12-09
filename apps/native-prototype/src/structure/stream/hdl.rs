//! Token boundaries used by the Verilog and VHDL CodeMirror stream modes (MIT).
use super::{Cursor, Kind, js_space};
use regex::Regex;
use std::sync::LazyLock;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum State {
    #[default]
    Code,
    String,
    Comment,
}

fn word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '$'
}

fn verilog_keyword(word: &str) -> bool {
    matches!(
        word,
        "accept_on"
            | "alias"
            | "always"
            | "always_comb"
            | "always_ff"
            | "always_latch"
            | "and"
            | "assert"
            | "assign"
            | "assume"
            | "automatic"
            | "before"
            | "begin"
            | "bind"
            | "bins"
            | "binsof"
            | "bit"
            | "break"
            | "buf"
            | "bufif0"
            | "bufif1"
            | "byte"
            | "case"
            | "casex"
            | "casez"
            | "cell"
            | "chandle"
            | "checker"
            | "class"
            | "clocking"
            | "cmos"
            | "config"
            | "const"
            | "constraint"
            | "context"
            | "continue"
            | "cover"
            | "covergroup"
            | "coverpoint"
            | "cross"
            | "deassign"
            | "default"
            | "defparam"
            | "design"
            | "disable"
            | "dist"
            | "do"
            | "edge"
            | "else"
            | "end"
            | "endcase"
            | "endchecker"
            | "endclass"
            | "endclocking"
            | "endconfig"
            | "endfunction"
            | "endgenerate"
            | "endgroup"
            | "endinterface"
            | "endmodule"
            | "endpackage"
            | "endprimitive"
            | "endprogram"
            | "endproperty"
            | "endspecify"
            | "endsequence"
            | "endtable"
            | "endtask"
            | "enum"
            | "event"
            | "eventually"
            | "expect"
            | "export"
            | "extends"
            | "extern"
            | "final"
            | "first_match"
            | "for"
            | "force"
            | "foreach"
            | "forever"
            | "fork"
            | "forkjoin"
            | "function"
            | "generate"
            | "genvar"
            | "global"
            | "highz0"
            | "highz1"
            | "if"
            | "iff"
            | "ifnone"
            | "ignore_bins"
            | "illegal_bins"
            | "implements"
            | "implies"
            | "import"
            | "incdir"
            | "include"
            | "initial"
            | "inout"
            | "input"
            | "inside"
            | "instance"
            | "int"
            | "integer"
            | "interconnect"
            | "interface"
            | "intersect"
            | "join"
            | "join_any"
            | "join_none"
            | "large"
            | "let"
            | "liblist"
            | "library"
            | "local"
            | "localparam"
            | "logic"
            | "longint"
            | "macromodule"
            | "matches"
            | "medium"
            | "modport"
            | "module"
            | "nand"
            | "negedge"
            | "nettype"
            | "new"
            | "nexttime"
            | "nmos"
            | "nor"
            | "noshowcancelled"
            | "not"
            | "notif0"
            | "notif1"
            | "null"
            | "or"
            | "output"
            | "package"
            | "packed"
            | "parameter"
            | "pmos"
            | "posedge"
            | "primitive"
            | "priority"
            | "program"
            | "property"
            | "protected"
            | "pull0"
            | "pull1"
            | "pulldown"
            | "pullup"
            | "pulsestyle_ondetect"
            | "pulsestyle_onevent"
            | "pure"
            | "rand"
            | "randc"
            | "randcase"
            | "randsequence"
            | "rcmos"
            | "real"
            | "realtime"
            | "ref"
            | "reg"
            | "reject_on"
            | "release"
            | "repeat"
            | "restrict"
            | "return"
            | "rnmos"
            | "rpmos"
            | "rtran"
            | "rtranif0"
            | "rtranif1"
            | "s_always"
            | "s_eventually"
            | "s_nexttime"
            | "s_until"
            | "s_until_with"
            | "scalared"
            | "sequence"
            | "shortint"
            | "shortreal"
            | "showcancelled"
            | "signed"
            | "small"
            | "soft"
            | "solve"
            | "specify"
            | "specparam"
            | "static"
            | "string"
            | "strong"
            | "strong0"
            | "strong1"
            | "struct"
            | "super"
            | "supply0"
            | "supply1"
            | "sync_accept_on"
            | "sync_reject_on"
            | "table"
            | "tagged"
            | "task"
            | "this"
            | "throughout"
            | "time"
            | "timeprecision"
            | "timeunit"
            | "tran"
            | "tranif0"
            | "tranif1"
            | "tri"
            | "tri0"
            | "tri1"
            | "triand"
            | "trior"
            | "trireg"
            | "type"
            | "typedef"
            | "union"
            | "unique"
            | "unique0"
            | "unsigned"
            | "until"
            | "until_with"
            | "untyped"
            | "use"
            | "uwire"
            | "var"
            | "vectored"
            | "virtual"
            | "void"
            | "wait"
            | "wait_order"
            | "wand"
            | "weak"
            | "weak0"
            | "weak1"
            | "while"
            | "wildcard"
            | "wire"
            | "with"
            | "within"
            | "wor"
            | "xnor"
            | "xor"
    )
}

fn vhdl_keyword(word: &str) -> bool {
    // The mode folds VHDL keyword case. Every keyword fits in this ASCII buffer.
    let mut bytes = [0; 16];
    let Some(lower) = bytes.get_mut(..word.len()) else {
        return false;
    };
    if !word.is_ascii() {
        return false;
    }
    lower.copy_from_slice(word.as_bytes());
    lower.make_ascii_lowercase();
    matches!(
        std::str::from_utf8(lower).expect("ASCII token"),
        "abs"
            | "access"
            | "after"
            | "alias"
            | "all"
            | "and"
            | "architecture"
            | "array"
            | "assert"
            | "attribute"
            | "begin"
            | "block"
            | "body"
            | "buffer"
            | "bus"
            | "case"
            | "component"
            | "configuration"
            | "constant"
            | "disconnect"
            | "downto"
            | "else"
            | "elsif"
            | "end"
            | "entity"
            | "exit"
            | "file"
            | "for"
            | "function"
            | "generate"
            | "generic"
            | "group"
            | "guarded"
            | "if"
            | "impure"
            | "in"
            | "inertial"
            | "inout"
            | "is"
            | "label"
            | "library"
            | "linkage"
            | "literal"
            | "loop"
            | "map"
            | "mod"
            | "nand"
            | "new"
            | "next"
            | "nor"
            | "null"
            | "of"
            | "on"
            | "open"
            | "or"
            | "others"
            | "out"
            | "package"
            | "port"
            | "postponed"
            | "procedure"
            | "process"
            | "pure"
            | "range"
            | "record"
            | "register"
            | "reject"
            | "rem"
            | "report"
            | "return"
            | "rol"
            | "ror"
            | "select"
            | "severity"
            | "signal"
            | "sla"
            | "sll"
            | "sra"
            | "srl"
            | "subtype"
            | "then"
            | "to"
            | "transport"
            | "type"
            | "unaffected"
            | "units"
            | "until"
            | "use"
            | "variable"
            | "wait"
            | "when"
            | "while"
            | "with"
            | "xnor"
            | "xor"
    )
}

static VERILOG_NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    // ASCII digits and JS whitespace, including a BOM but excluding NEL.
    let space = r"[\s\x{FEFF}&&[^\x{85}]]*";
    Regex::new(&format!(
        r"(?x)^(?:[0-9][0-9_]*(?:\.[0-9][0-9_]*)?[Ee]-?[0-9_]+
        |[0-9][0-9_]*\.[0-9][0-9_]*
        |[0-9]*{space}'[sS]?(?:[dD]{space}[0-9][0-9_]*|[bB]{space}[xXzZ01][xXzZ01_]*
        |[oO]{space}[xXzZ0-7][xXzZ0-7_]*|[hH]{space}[0-9a-fA-FxXzZ?][0-9a-fA-FxXzZ?_]*)
        |[0-9][0-9_]*)"
    ))
    .unwrap()
});

fn string(c: &mut Cursor<'_>, state: &mut State) -> Kind {
    let mut escaped = false;
    while let Some(ch) = c.next() {
        if !escaped && ch == '"' {
            *state = State::Code;
            return Kind::String;
        }
        escaped = !escaped && ch == '\\';
    }
    *state = if escaped { State::String } else { State::Code };
    Kind::String
}

fn comment(c: &mut Cursor<'_>, state: &mut State) -> Kind {
    if let Some(end) = c.rest().find("*/") {
        c.pos += end + 2;
        *state = State::Code;
    } else {
        c.end();
        *state = State::Comment;
    }
    Kind::Comment
}

pub(super) fn verilog(c: &mut Cursor<'_>, state: &mut State) -> Option<Kind> {
    let first = c.peek()?;
    if js_space(first) {
        c.take(js_space);
        return None;
    }
    match state {
        State::Comment => return Some(comment(c, state)),
        State::String => return Some(string(c, state)),
        State::Code => {}
    }
    if (first.is_ascii_digit() || first == '\'') && c.regex(&VERILOG_NUMBER) {
        return Some(Kind::Number);
    }
    let start = c.pos;
    c.next();
    match first {
        ',' | ';' | ':' | '.' => None,
        '[' | ']' | '{' | '}' | '(' | ')' => Some(Kind::Atom),
        '\u{60}' | '$' => {
            let from = c.pos;
            c.take(word);
            (c.pos != from).then_some(if first == '$' {
                Kind::Meta
            } else {
                Kind::Property
            })
        }
        '#' => {
            c.take(|ch| ch.is_ascii_digit() || ch == '_' || ch == '.');
            Some(Kind::Property)
        }
        '"' => Some(string(c, state)),
        '/' if c.eat("*") => Some(comment(c, state)),
        '/' if c.eat("/") => {
            c.end();
            Some(Kind::Comment)
        }
        ch if "+-*/!~&|^%=?:".contains(ch) => {
            c.take(|ch| "+-*/!~&|^%=?:".contains(ch));
            Some(Kind::Meta)
        }
        ch if word(ch) => {
            c.take(word);
            Some(if verilog_keyword(&c.line[start..c.pos]) {
                Kind::Global
            } else {
                Kind::Word
            })
        }
        _ => None,
    }
}

pub(super) fn vhdl(c: &mut Cursor<'_>) -> Option<Kind> {
    let start = c.pos;
    let first = c.next()?;
    if js_space(first) {
        c.take(js_space);
        return None;
    }
    let operator = |ch| "&|~><!)(*#%@+/=?:;}{,.^-[]".contains(ch);
    match first {
        '\u{60}' | '$' => {
            c.take(word);
            Some(Kind::Meta)
        }
        '"' | '\'' => {
            if let Some(end) = c.rest().find(first) {
                c.pos += end + 1;
            } else {
                c.end();
            }
            Some(if first == '"' {
                Kind::Value
            } else {
                Kind::String
            })
        }
        '[' | ']' | '{' | '}' | '(' | ')' | ',' | ';' | ':' | '.' => None,
        '0'..='9' => {
            c.take(|ch| ch.is_ascii_alphanumeric() || "_.'".contains(ch));
            Some(Kind::Number)
        }
        '-' if c.eat("-") => {
            c.end();
            Some(Kind::Comment)
        }
        ch if operator(ch) => {
            c.take(operator);
            Some(Kind::Operator)
        }
        _ => {
            c.take(word);
            Some(if vhdl_keyword(&c.line[start..c.pos]) {
                Kind::Global
            } else {
                Kind::Word
            })
        }
    }
}
