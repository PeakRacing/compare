use super::{Cursor, Kind, ascii_word, quoted, whitespace};
use std::{collections::HashSet, sync::LazyLock};

static KEYWORDS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "DEFINITIONS OBJECTS IF DERIVED INFORMATION ACTION REPLY ANY NAMED CHARACTERIZED
     BEHAVIOUR REGISTERED WITH AS IDENTIFIED CONSTRAINED BY PRESENT BEGIN IMPORTS FROM UNITS
     SYNTAX MIN-ACCESS MAX-ACCESS MINACCESS MAXACCESS REVISION STATUS DESCRIPTION SEQUENCE
     SET COMPONENTS OF CHOICE DistinguishedName ENUMERATED SIZE MODULE END INDEX AUGMENTS
     EXTENSIBILITY IMPLIED EXPORTS"
        .split_ascii_whitespace()
        .collect()
});
static ATOMS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "OPTIONAL DEFAULT MANAGED MODULE-TYPE MODULE_IDENTITY MODULE-COMPLIANCE OBJECT-TYPE
     OBJECT-IDENTITY OBJECT-COMPLIANCE MODE CONFIRMED CONDITIONAL SUBORDINATE SUPERIOR CLASS
     TRUE FALSE NULL TEXTUAL-CONVENTION"
        .split_ascii_whitespace()
        .collect()
});
static MODIFIERS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "BOOLEAN INTEGER OBJECT IDENTIFIER BIT OCTET STRING UTCTime InterfaceIndex IANAifType
     CMIP-Attribute REAL PACKAGE PACKAGES IpAddress PhysAddress NetworkAddress BITS BMPString
     TimeStamp TimeTicks TruthValue RowStatus DisplayString GeneralString GraphicString
     IA5String NumericString PrintableString SnmpAdminString TeletexString UTF8String
     VideotexString VisibleString StringStore ISO646String T61String UniversalString
     Unsigned32 Integer32 Gauge Gauge32 Counter Counter32 Counter64 ATTRIBUTE ATTRIBUTES
     MANDATORY-GROUP MANDATORY-GROUPS GROUP GROUPS ELEMENTS EQUALITY ORDERING SUBSTRINGS
     DEFINED not-accessible accessible-for-notify read-only read-create read-write"
        .split_ascii_whitespace()
        .collect()
});

pub(super) fn token(c: &mut Cursor<'_>, quote: &mut Option<char>) -> Option<Kind> {
    if whitespace(c) {
        return None;
    }
    let start = c.pos;
    let ch = match *quote {
        Some(ch) => ch,
        None => c.next()?,
    };
    Some(match ch {
        '"' | '\'' => {
            if quoted(c, ch) {
                *quote = None;
                if c.peek()
                    .is_some_and(|v| matches!(v, 'b' | 'B' | 'h' | 'H' | 'o' | 'O'))
                {
                    c.next();
                }
            } else {
                *quote = Some(ch);
            }
            Kind::String
        }
        '[' | ']' | '(' | ')' | '{' | '}' | ':' | '=' | ',' | ';' => Kind::Punctuation,
        '-' if c.eat("-") => {
            c.end();
            Kind::Comment
        }
        '0'..='9' => {
            c.take(|v| ascii_word(v) || v == '.');
            Kind::Number
        }
        '|' | '^' => {
            c.take(|v| v == '|' || v == '^');
            Kind::Operator
        }
        _ => {
            c.take(|v| ascii_word(v) || v == '-');
            let word = &c.line[start..c.pos];
            match word {
                "current" | "deprecated" | "mandatory" | "obsolete" => Kind::Comment,
                "APPLICATION" | "AUTOMATIC" | "EXPLICIT" | "IMPLICIT" | "PRIVATE" | "TAGS"
                | "UNIVERSAL" => Kind::Type,
                _ if KEYWORDS.contains(word) => Kind::Global,
                _ if ATOMS.contains(word) => Kind::Atom,
                _ if MODIFIERS.contains(word) => Kind::Modifier,
                _ => Kind::Word,
            }
        }
    })
}
