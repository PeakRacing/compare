//! Fixed columns, continuations and vocabulary for CodeMirror's COBOL mode (MIT).

use super::{Cursor, Kind, whitespace};
use std::{collections::HashSet, sync::LazyLock};

static KEYWORDS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "ACCEPT ACCESS ACQUIRE ADD ADDRESS ADVANCING AFTER ALIAS ALL ALPHABET ALPHABETIC ALPHABETIC-LOWER
     ALPHABETIC-UPPER ALPHANUMERIC ALPHANUMERIC-EDITED ALSO ALTER ALTERNATE AND ANY ARE AREA AREAS
     ARITHMETIC ASCENDING ASSIGN AT ATTRIBUTE AUTHOR AUTO AUTO-SKIP AUTOMATIC B-AND B-EXOR B-LESS
     B-NOT B-OR BACKGROUND-COLOR BACKGROUND-COLOUR BEEP BEFORE BELL BINARY BIT BITS BLANK BLINK BLOCK
     BOOLEAN BOTTOM BY CALL CANCEL CD CF CH CHARACTER CHARACTERS CLASS CLOCK-UNITS CLOSE COBOL CODE
     CODE-SET COL COLLATING COLUMN COMMA COMMIT COMMITMENT COMMON COMMUNICATION COMP COMP-0 COMP-1
     COMP-2 COMP-3 COMP-4 COMP-5 COMP-6 COMP-7 COMP-8 COMP-9 COMPUTATIONAL COMPUTATIONAL-0
     COMPUTATIONAL-1 COMPUTATIONAL-2 COMPUTATIONAL-3 COMPUTATIONAL-4 COMPUTATIONAL-5 COMPUTATIONAL-6
     COMPUTATIONAL-7 COMPUTATIONAL-8 COMPUTATIONAL-9 COMPUTE CONFIGURATION CONNECT CONSOLE CONTAINED
     CONTAINS CONTENT CONTINUE CONTROL CONTROL-AREA CONTROLS CONVERTING COPY CORR CORRESPONDING COUNT
     CRT CRT-UNDER CURRENCY CURRENT CURSOR DATA DATE DATE-COMPILED DATE-WRITTEN DAY DAY-OF-WEEK DB
     DB-ACCESS-CONTROL-KEY DB-DATA-NAME DB-EXCEPTION DB-FORMAT-NAME DB-RECORD-NAME DB-SET-NAME
     DB-STATUS DBCS DBCS-EDITED DE DEBUG-CONTENTS DEBUG-ITEM DEBUG-LINE DEBUG-NAME DEBUG-SUB-1
     DEBUG-SUB-2 DEBUG-SUB-3 DEBUGGING DECIMAL-POINT DECLARATIVES DEFAULT DELETE DELIMITED DELIMITER
     DEPENDING DESCENDING DESCRIBED DESTINATION DETAIL DISABLE DISCONNECT DISPLAY DISPLAY-1 DISPLAY-2
     DISPLAY-3 DISPLAY-4 DISPLAY-5 DISPLAY-6 DISPLAY-7 DISPLAY-8 DISPLAY-9 DIVIDE DIVISION DOWN DROP
     DUPLICATE DUPLICATES DYNAMIC EBCDIC EGI EJECT ELSE EMI EMPTY EMPTY-CHECK ENABLE END END.
     END-ACCEPT END-ACCEPT. END-ADD END-CALL END-COMPUTE END-DELETE END-DISPLAY END-DIVIDE
     END-EVALUATE END-IF END-INVOKE END-MULTIPLY END-OF-PAGE END-PERFORM END-READ END-RECEIVE
     END-RETURN END-REWRITE END-SEARCH END-START END-STRING END-SUBTRACT END-UNSTRING END-WRITE
     END-XML ENTER ENTRY ENVIRONMENT EOP EQUAL EQUALS ERASE ERROR ESI EVALUATE EVERY EXCEEDS
     EXCEPTION EXCLUSIVE EXIT EXTEND EXTERNAL EXTERNALLY-DESCRIBED-KEY FD FETCH FILE FILE-CONTROL
     FILE-STREAM FILES FILLER FINAL FIND FINISH FIRST FOOTING FOR FOREGROUND-COLOR FOREGROUND-COLOUR
     FORMAT FREE FROM FULL FUNCTION GENERATE GET GIVING GLOBAL GO GOBACK GREATER GROUP HEADING
     HIGH-VALUE HIGH-VALUES HIGHLIGHT I-O I-O-CONTROL ID IDENTIFICATION IF IN INDEX INDEX-1 INDEX-2
     INDEX-3 INDEX-4 INDEX-5 INDEX-6 INDEX-7 INDEX-8 INDEX-9 INDEXED INDIC INDICATE INDICATOR
     INDICATORS INITIAL INITIALIZE INITIATE INPUT INPUT-OUTPUT INSPECT INSTALLATION INTO INVALID
     INVOKE IS JUST JUSTIFIED KANJI KEEP KEY LABEL LAST LD LEADING LEFT LEFT-JUSTIFY LENGTH
     LENGTH-CHECK LESS LIBRARY LIKE LIMIT LIMITS LINAGE LINAGE-COUNTER LINE LINE-COUNTER LINES
     LINKAGE LOCAL-STORAGE LOCALE LOCALLY LOCK MEMBER MEMORY MERGE MESSAGE METACLASS MODE MODIFIED
     MODIFY MODULES MOVE MULTIPLE MULTIPLY NATIONAL NATIVE NEGATIVE NEXT NO NO-ECHO NONE NOT NULL
     NULL-KEY-MAP NULL-MAP NULLS NUMBER NUMERIC NUMERIC-EDITED OBJECT OBJECT-COMPUTER OCCURS OF OFF
     OMITTED ON ONLY OPEN OPTIONAL OR ORDER ORGANIZATION OTHER OUTPUT OVERFLOW OWNER PACKED-DECIMAL
     PADDING PAGE PAGE-COUNTER PARSE PERFORM PF PH PIC PICTURE PLUS POINTER POSITION POSITIVE PREFIX
     PRESENT PRINTING PRIOR PROCEDURE PROCEDURE-POINTER PROCEDURES PROCEED PROCESS PROCESSING PROGRAM
     PROGRAM-ID PROMPT PROTECTED PURGE QUEUE QUOTE QUOTES RANDOM RD READ READY REALM RECEIVE
     RECONNECT RECORD RECORD-NAME RECORDS RECURSIVE REDEFINES REEL REFERENCE REFERENCE-MONITOR
     REFERENCES RELATION RELATIVE RELEASE REMAINDER REMOVAL RENAMES REPEATED REPLACE REPLACING REPORT
     REPORTING REPORTS REPOSITORY REQUIRED RERUN RESERVE RESET RETAINING RETRIEVAL RETURN RETURN-CODE
     RETURNING REVERSE-VIDEO REVERSED REWIND REWRITE RF RH RIGHT RIGHT-JUSTIFY ROLLBACK ROLLING
     ROUNDED RUN SAME SCREEN SD SEARCH SECTION SECURE SECURITY SEGMENT SEGMENT-LIMIT SELECT SEND
     SENTENCE SEPARATE SEQUENCE SEQUENTIAL SET SHARED SIGN SIZE SKIP1 SKIP2 SKIP3 SORT SORT-MERGE
     SORT-RETURN SOURCE SOURCE-COMPUTER SPACE-FILL SPECIAL-NAMES STANDARD STANDARD-1 STANDARD-2 START
     STARTING STATUS STOP STORE STRING SUB-QUEUE-1 SUB-QUEUE-2 SUB-QUEUE-3 SUB-SCHEMA SUBFILE
     SUBSTITUTE SUBTRACT SUM SUPPRESS SYMBOLIC SYNC SYNCHRONIZED SYSIN SYSOUT TABLE TALLYING TAPE
     TENANT TERMINAL TERMINATE TEST TEXT THAN THEN THROUGH THRU TIME TIMES TITLE TO TOP TRAILING
     TRAILING-SIGN TRANSACTION TYPE TYPEDEF UNDERLINE UNEQUAL UNIT UNSTRING UNTIL UP UPDATE UPON
     USAGE USAGE-MODE USE USING VALID VALIDATE VALUE VALUES VARYING VLR WAIT WHEN WHEN-COMPILED WITH
     WITHIN WORDS WORKING-STORAGE WRITE XML XML-CODE XML-EVENT XML-NTEXT XML-TEXT ZERO ZERO-FILL"
        .split_ascii_whitespace()
        .collect()
});

#[derive(Clone, PartialEq, Eq)]
pub(super) struct State {
    tab_width: usize,
    column: usize,
    inside_string: bool,
    indent: i32,
    inside_scalar: bool,
}

impl State {
    pub(super) fn new(tab_width: usize) -> Self {
        Self {
            tab_width: tab_width.max(1),
            column: 0,
            inside_string: false,
            indent: 0,
            inside_scalar: false,
        }
    }

    pub(super) fn indent(&self) -> i32 {
        self.indent
    }

    pub(super) fn starts_inside_scalar(&self) -> bool {
        self.inside_scalar
    }

    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        let start = c.pos;
        self.inside_scalar = false;
        if start == 0 {
            self.column = 0;
            self.indent = 6;
        }
        let style = if whitespace(c) {
            None
        } else if self.inside_string {
            while let Some(ch) = c.next() {
                if matches!(ch, '\'' | '"') && !matches!(c.peek(), Some('\'' | '"')) {
                    self.inside_string = false;
                    break;
                }
            }
            Some(Kind::String)
        } else {
            self.code(c, start)
        };
        // The column is significant only in the fixed-format source area.
        for ch in c.line[start..c.pos].chars() {
            if self.column >= 80 {
                break;
            }
            self.column += if ch == '\t' {
                self.tab_width - self.column % self.tab_width
            } else {
                ch.len_utf16()
            };
        }
        style
    }

    fn code(&mut self, c: &mut Cursor<'_>, start: usize) -> Option<Kind> {
        let ch = c.next()?;
        let col = self.column;
        Some(match col {
            0..=4 => Kind::Definition,
            5 if ch.len_utf16() == 2 => return None,
            5 => Kind::Definition,
            71 if ch.len_utf16() == 2 => {
                self.inside_scalar = true;
                c.end();
                Kind::Heading
            }
            72..=79 => {
                c.end();
                Kind::Heading
            }
            6 if ch == '*' => {
                c.end();
                Kind::Comment
            }
            _ if matches!(ch, '"' | '\'') => {
                self.inside_string = true;
                Kind::String
            }
            _ if ch == '.' => Kind::Link,
            _ if number(c, ch) => Kind::Number,
            _ => {
                if symbol(ch) && col < 71 {
                    let end = c.pos
                        + c.rest()
                            .bytes()
                            .take(71 - col)
                            .take_while(|&b| b.is_ascii() && symbol(b as char))
                            .count();
                    c.pos = end;
                }
                let word = &c.line[start..c.pos];
                let upper;
                let word = if word.bytes().any(|b| b.is_ascii_lowercase()) {
                    upper = word.to_ascii_uppercase();
                    upper.as_str()
                } else {
                    word
                };
                if KEYWORDS.contains(word) {
                    Kind::Global
                } else if matches!(
                    word,
                    "-" | "*" | "**" | "/" | "+" | "<" | "<=" | "=" | ">" | ">="
                ) {
                    Kind::Meta
                } else if matches!(
                    word,
                    "TRUE"
                        | "FALSE"
                        | "ZEROES"
                        | "ZEROS"
                        | "ZERO"
                        | "SPACES"
                        | "SPACE"
                        | "LOW-VALUE"
                        | "LOW-VALUES"
                ) {
                    Kind::Atom
                } else {
                    return None;
                }
            }
        })
    }
}

fn symbol(ch: char) -> bool {
    super::ascii_word(ch) || matches!(ch, '*' | '+' | '-')
}

fn number(c: &mut Cursor<'_>, mut ch: char) -> bool {
    if ch == '0' && (c.eat("x") || c.eat("X")) {
        c.take(|ch| ch.is_ascii_hexdigit());
        return true;
    }
    if matches!(ch, '+' | '-') && c.peek().is_some_and(|ch| ch.is_ascii_digit()) {
        ch = c.next().unwrap();
    }
    if !ch.is_ascii_digit() {
        return false;
    }
    c.take(|ch| ch.is_ascii_digit());
    if c.eat(".") {
        c.take(|ch| ch.is_ascii_digit());
    }
    if c.eat("e") || c.eat("E") {
        let _ = c.eat("+") || c.eat("-");
        c.take(|ch| ch.is_ascii_digit());
    }
    true
}
