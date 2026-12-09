//! TTCN-3 and its configuration stream grammars, following CodeMirror (MIT).

use super::{Cursor, Kind, ascii_word, quoted, whitespace};
use std::{collections::HashSet, sync::LazyLock};

static KEYWORDS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "activate address alive all alt altstep and and4b any break case component const continue
     control deactivate display do else encode enumerated except exception execute extends
     extension external for from function goto group if import in infinity inout interleave
     label language length log match message mixed mod modifies module modulepar mtc noblock not
     not4b nowait of on optional or or4b out override param pattern port procedure record
     recursive rem repeat return runs select self sender set signature system template testcase
     to type union value valueof var variant while with xor xor4b"
        .split_ascii_whitespace()
        .collect()
});
static BUILTINS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "bit2hex bit2int bit2oct bit2str char2int char2oct encvalue decomp decvalue float2int
     float2str hex2bit hex2int hex2oct hex2str int2bit int2char int2float int2hex int2oct
     int2str int2unichar isbound ischosen ispresent isvalue lengthof log2str oct2bit oct2char
     oct2hex oct2int oct2str regexp replace rnd sizeof str2bit str2float str2hex str2int str2oct
     substr unichar2int unichar2char enum2int"
        .split_ascii_whitespace()
        .collect()
});
static CFG_KEYWORDS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "Yes No LogFile FileMask ConsoleMask AppendFile TimeStampFormat LogEventTypes
     SourceInfoFormat LogEntityName LogSourceInfo DiskFullAction LogFileNumber LogFileSize
     MatchingHints Detailed Compact SubCategories Stack Single None Seconds DateTime Time Stop
     Error Retry Delete TCPPort KillTimer NumHCs UnixSocketsEnabled LocalAddress"
        .split_ascii_whitespace()
        .collect()
});
static LOG_MASKS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "TTCN_EXECUTOR TTCN_ERROR TTCN_WARNING TTCN_PORTEVENT TTCN_TIMEROP TTCN_VERDICTOP
     TTCN_DEFAULTOP TTCN_TESTCASE TTCN_ACTION TTCN_USER TTCN_FUNCTION TTCN_STATISTICS
     TTCN_PARALLEL TTCN_MATCHING TTCN_DEBUG EXECUTOR ERROR WARNING PORTEVENT TIMEROP VERDICTOP
     DEFAULTOP TESTCASE ACTION USER FUNCTION STATISTICS PARALLEL MATCHING DEBUG LOG_ALL
     LOG_NOTHING ACTION_UNQUALIFIED DEBUG_ENCDEC DEBUG_TESTPORT DEBUG_UNQUALIFIED
     DEFAULTOP_ACTIVATE DEFAULTOP_DEACTIVATE DEFAULTOP_EXIT DEFAULTOP_UNQUALIFIED
     ERROR_UNQUALIFIED EXECUTOR_COMPONENT EXECUTOR_CONFIGDATA EXECUTOR_EXTCOMMAND
     EXECUTOR_LOGOPTIONS EXECUTOR_RUNTIME EXECUTOR_UNQUALIFIED FUNCTION_RND FUNCTION_UNQUALIFIED
     MATCHING_DONE MATCHING_MCSUCCESS MATCHING_MCUNSUCC MATCHING_MMSUCCESS MATCHING_MMUNSUCC
     MATCHING_PCSUCCESS MATCHING_PCUNSUCC MATCHING_PMSUCCESS MATCHING_PMUNSUCC MATCHING_PROBLEM
     MATCHING_TIMEOUT MATCHING_UNQUALIFIED PARALLEL_PORTCONN PARALLEL_PORTMAP PARALLEL_PTC
     PARALLEL_UNQUALIFIED PORTEVENT_DUALRECV PORTEVENT_DUALSEND PORTEVENT_MCRECV
     PORTEVENT_MCSEND PORTEVENT_MMRECV PORTEVENT_MMSEND PORTEVENT_MQUEUE PORTEVENT_PCIN
     PORTEVENT_PCOUT PORTEVENT_PMIN PORTEVENT_PMOUT PORTEVENT_PQUEUE PORTEVENT_STATE
     PORTEVENT_UNQUALIFIED STATISTICS_UNQUALIFIED STATISTICS_VERDICT TESTCASE_FINISH
     TESTCASE_START TESTCASE_UNQUALIFIED TIMEROP_GUARD TIMEROP_READ TIMEROP_START TIMEROP_STOP
     TIMEROP_TIMEOUT TIMEROP_UNQUALIFIED USER_UNQUALIFIED VERDICTOP_FINAL VERDICTOP_GETVERDICT
     VERDICTOP_SETVERDICT VERDICTOP_UNQUALIFIED WARNING_UNQUALIFIED"
        .split_ascii_whitespace()
        .collect()
});

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum State {
    #[default]
    Code,
    Quoted(char),
    Comment,
}

impl State {
    pub(super) fn token(&mut self, c: &mut Cursor<'_>, configuration: bool) -> Option<Kind> {
        if whitespace(c) {
            return None;
        }
        match *self {
            Self::Quoted(quote) => return Some(self.string(c, quote)),
            Self::Comment => return Some(self.comment(c)),
            Self::Code => {}
        }
        let start = c.pos;
        let ch = c.next()?;
        Some(match ch {
            '"' | '\'' => self.string(c, ch),
            '#' => {
                c.end();
                if configuration {
                    Kind::Comment
                } else {
                    Kind::Atom
                }
            }
            '0'..='9' => {
                c.take(|item| ascii_word(item) || item == '.');
                Kind::Number
            }
            _ if configuration => match ch {
                ':' | '=' => Kind::Punctuation,
                '|' => {
                    c.take(|item| item == '|');
                    Kind::Operator
                }
                '[' => {
                    c.take(|item| ascii_word(item) || item == ']');
                    Kind::Number
                }
                _ => {
                    c.take(|item| ascii_word(item) || item == '$');
                    classifier(&c.line[start..c.pos], true)
                }
            },
            '%' => {
                c.take(ascii_word);
                Kind::Atom
            }
            '[' | ']' | '{' | '}' | '(' | ')' | ',' | ';' | '\\' | ':' | '?' | '.' => {
                Kind::Punctuation
            }
            '/' if c.eat("*") => self.comment(c),
            '/' if c.eat("/") => {
                c.end();
                Kind::Comment
            }
            '@' if c.eat("try") || c.eat("catch") || c.eat("lazy") => Kind::Global,
            item if operator(item) => {
                c.take(operator);
                Kind::Operator
            }
            _ => {
                c.take(|item| super::super::word(item) || item == '$');
                classifier(&c.line[start..c.pos], false)
            }
        })
    }

    fn string(&mut self, c: &mut Cursor<'_>, quote: char) -> Kind {
        if quoted(c, quote) {
            if c.peek()
                .is_some_and(|ch| matches!(ch.to_ascii_lowercase(), 'b' | 'h' | 'o'))
            {
                c.next();
            }
            *self = Self::Code;
        } else {
            *self = Self::Quoted(quote);
        }
        Kind::String
    }

    fn comment(&mut self, c: &mut Cursor<'_>) -> Kind {
        if let Some(end) = c.rest().find("*/") {
            c.pos += end + 2;
            *self = Self::Code;
        } else {
            c.end();
            *self = Self::Comment;
        }
        Kind::Comment
    }
}

fn operator(ch: char) -> bool {
    "+-*&@=<>!/".contains(ch)
}

fn classifier(word: &str, configuration: bool) -> Kind {
    if configuration {
        return if CFG_KEYWORDS.contains(word) {
            Kind::Global
        } else if LOG_MASKS.contains(word) {
            Kind::Atom
        } else if matches!(
            word,
            "BeginControlPart" | "EndControlPart" | "BeginTestCase" | "EndTestCase"
        ) {
            Kind::Deleted
        } else {
            Kind::Word
        };
    }
    if KEYWORDS.contains(word) {
        return Kind::Global;
    }
    if BUILTINS.contains(word) {
        return Kind::Meta;
    }
    match word {
        "read" | "running" | "start" | "stop" | "timeout" | "create" | "connect" | "disconnect"
        | "done" | "kill" | "killed" | "map" | "unmap" | "getverdict" | "setverdict" | "call"
        | "check" | "clear" | "getcall" | "getreply" | "halt" | "raise" | "receive" | "reply"
        | "send" | "trigger" | "action" | "apply" | "derefers" | "refers" => Kind::Definition,
        "error" | "fail" | "inconc" | "none" | "pass" | "true" | "false" | "null" | "NULL"
        | "omit" => Kind::String,
        "anytype" | "bitstring" | "boolean" | "char" | "charstring" | "default" | "float"
        | "hexstring" | "integer" | "objid" | "octetstring" | "universal" | "verdicttype"
        | "timer" => Kind::Type,
        "private" | "public" | "friend" => Kind::Modifier,
        "complement" | "ifpresent" | "subset" | "superset" | "permutation" => Kind::Atom,
        _ => Kind::Word,
    }
}
