//! GNU assembler stream navigation, matching the x86 mode selected for .s by CodeMirror (MIT).
use super::{Cursor, Kind, js_space};

fn symbol(word: &str) -> Option<Kind> {
    // Directives and register names are ASCII. No assembly label needs to be
    // allocated just to rule it out as an instruction operand.
    let mut buffer = [0u8; 32];
    let lower = buffer.get_mut(..word.len())?;
    lower.copy_from_slice(word.as_bytes());
    lower.make_ascii_lowercase();
    Some(match std::str::from_utf8(lower).ok()? {
        ".abort" | ".align" | ".altmacro" | ".ascii" | ".asciz" | ".balign" | ".balignw"
        | ".balignl" | ".bundle_align_mode" | ".bundle_lock" | ".bundle_unlock" | ".byte"
        | ".cfi_startproc" | ".comm" | ".data" | ".def" | ".desc" | ".dim" | ".double"
        | ".eject" | ".else" | ".elseif" | ".end" | ".endef" | ".endfunc" | ".endif" | ".equ"
        | ".equiv" | ".eqv" | ".err" | ".error" | ".exitm" | ".extern" | ".fail" | ".file"
        | ".fill" | ".float" | ".func" | ".global" | ".gnu_attribute" | ".hidden" | ".hword"
        | ".ident" | ".if" | ".incbin" | ".include" | ".int" | ".internal" | ".irp" | ".irpc"
        | ".lcomm" | ".lflags" | ".line" | ".linkonce" | ".list" | ".ln" | ".loc"
        | ".loc_mark_labels" | ".local" | ".long" | ".macro" | ".mri" | ".noaltmacro"
        | ".nolist" | ".octa" | ".offset" | ".org" | ".p2align" | ".popsection" | ".previous"
        | ".print" | ".protected" | ".psize" | ".purgem" | ".pushsection" | ".quad" | ".reloc"
        | ".rept" | ".sbttl" | ".scl" | ".section" | ".set" | ".short" | ".single" | ".size"
        | ".skip" | ".sleb128" | ".space" | ".stab" | ".string" | ".struct" | ".subsection"
        | ".symver" | ".tag" | ".text" | ".title" | ".type" | ".uleb128" | ".val" | ".version"
        | ".vtable_entry" | ".vtable_inherit" | ".warning" | ".weak" | ".weakref" | ".word" => {
            Kind::Meta
        }
        "al" | "ah" | "ax" | "bl" | "bh" | "bx" | "cl" | "ch" | "cx" | "dl" | "dh" | "dx"
        | "si" | "di" | "sp" | "bp" | "ip" => Kind::Word,
        "eax" | "rax" | "ebx" | "rbx" | "ecx" | "rcx" | "edx" | "rdx" | "esi" | "rsi" | "edi"
        | "rdi" | "esp" | "rsp" | "ebp" | "rbp" | "eip" | "rip" => Kind::Property,
        "cs" | "ds" | "ss" | "es" | "fs" | "gs" => Kind::Global,
        _ => return None,
    })
}

pub(super) fn token(c: &mut Cursor<'_>, comment: &mut bool) -> Option<Kind> {
    if *comment || c.eat("/*") {
        if let Some(end) = c.rest().find("*/") {
            c.pos += end + 2;
            *comment = false;
        } else {
            c.end();
            *comment = true;
        }
        return Some(Kind::Comment);
    }
    let start = c.pos;
    let ch = c.next()?;
    let word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    match ch {
        ch if js_space(ch) => {
            c.take(js_space);
            None
        }
        '#' => {
            c.end();
            Some(Kind::Comment)
        }
        '"' => {
            let mut escaped = false;
            while let Some(ch) = c.next() {
                if ch == '"' && !escaped {
                    break;
                }
                escaped = ch == '\\' && !escaped;
            }
            Some(Kind::String)
        }
        '=' => {
            c.take(word);
            Some(Kind::Value)
        }
        '{' | '}' => Some(Kind::Atom),
        '0' if c.eat("x") => {
            c.take(|ch| ch.is_ascii_hexdigit());
            Some(Kind::Number)
        }
        '0'..='9' => {
            c.take(|ch| ch.is_ascii_digit());
            Some(Kind::Number)
        }
        ch if ch == '.' || word(ch) => {
            c.take(word);
            if ch != '.' && c.eat(":") {
                Some(Kind::Value)
            } else {
                symbol(&c.line[start..c.pos])
            }
        }
        _ => None,
    }
}
