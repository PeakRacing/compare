//! Context stack used by the CodeMirror Verilog and VHDL modes (MIT).
use super::{Block, Kind, Language, Owner, Scanner, UNIT, closer, first_word, hdl, whitespace};

fn block_end(t: &str) -> Option<&'static str> {
    Some(match t {
        "begin" => "end",
        "case" | "casex" | "casez" => "endcase",
        "checker" => "endchecker",
        "class" => "endclass",
        "clocking" => "endclocking",
        "config" => "endconfig",
        "covergroup" => "endgroup",
        "do" => "while",
        "fork" => "join",
        "function" => "endfunction",
        "generate" => "endgenerate",
        "interface" => "endinterface",
        "module" => "endmodule",
        "package" => "endpackage",
        "primitive" => "endprimitive",
        "program" => "endprogram",
        "property" => "endproperty",
        "specify" => "endspecify",
        "sequence" => "endsequence",
        "table" => "endtable",
        "task" => "endtask",
        _ => return None,
    })
}

fn closes(block: Block, t: &str) -> bool {
    match block {
        Block::Keyword("join") => matches!(t, "join" | "join_any" | "join_none"),
        Block::Keyword(end) => t == end,
        Block::Close(ch) => t.len() == 1 && t.starts_with(ch),
        _ => false,
    }
}

fn vhdl_statement(t: &str) -> bool {
    // The VHDL mode recognizes these three spellings for block indentation.
    // Mixed-case spellings still get keyword navigation.
    let word = t.as_bytes();
    let uniform_tail =
        word.iter().skip(1).all(u8::is_ascii_lowercase) || word.iter().all(u8::is_ascii_uppercase);
    uniform_tail
        && [
            "architecture",
            "entity",
            "begin",
            "case",
            "port",
            "else",
            "elsif",
            "end",
            "for",
            "function",
            "if",
        ]
        .iter()
        .any(|word| t.eq_ignore_ascii_case(word))
}

impl Scanner {
    pub(super) fn hardware_token(&mut self, t: &str, kind: Option<Kind>, column: i32) {
        if matches!(kind, Some(Kind::Comment | Kind::Meta))
            || self.language == Language::Verilog && kind == Some(Kind::Word)
            || kind.is_none() && t.chars().all(whitespace)
        {
            return;
        }
        if self.top().aligned.is_none() {
            self.frames.last_mut().unwrap().aligned = Some(true);
        }
        let block = self.top().block;
        if self.language == Language::Vhdl {
            if matches!(t, ";" | ":") && block == Block::Statement {
                self.pop();
            } else if let Some(ch) = closer(t) {
                self.push(Block::Close(ch), column, Owner::Ordinary);
            } else if t == "}" {
                self.pop_statements();
                if self.top().block == Block::Close('}') {
                    self.pop();
                }
                self.pop_statements();
            } else if closes(block, t) {
                self.pop();
            } else if matches!(block, Block::Close('}') | Block::Top)
                || block == Block::Statement && kind == Some(Kind::Global) && vhdl_statement(t)
            {
                self.push(Block::Statement, column, Owner::Ordinary);
            }
        } else if matches!(block, Block::Close(_)) && closes(block, t) {
            self.pop();
        } else if closes(block, t) || t == ";" && block == Block::Statement {
            self.pop();
            self.pop_statements();
        } else if let Some(ch) = closer(t) {
            self.push(Block::Close(ch), column, Owner::Ordinary);
        } else if t == ":" && block == Block::Keyword("endcase")
            || matches!(
                t,
                "always"
                    | "always_comb"
                    | "always_ff"
                    | "always_latch"
                    | "assert"
                    | "assign"
                    | "assume"
                    | "else"
                    | "export"
                    | "for"
                    | "foreach"
                    | "forever"
                    | "if"
                    | "import"
                    | "initial"
                    | "repeat"
                    | "while"
            )
        {
            self.push(Block::Statement, column, Owner::Ordinary);
        } else if let Some(end) = block_end(t) {
            if matches!(t, "function" | "task") && block == Block::Statement
                || t == "function" && block == Block::Keyword("endgroup")
            {
                return;
            }
            self.push(Block::Keyword(end), column, Owner::Ordinary);
        }
    }

    pub(super) fn hardware_indent(&self, after: &str) -> Option<i32> {
        if self.language == Language::Verilog && self.verilog != hdl::State::Code {
            return None;
        }
        let mut frame = self.top();
        if self.language == Language::Verilog
            && frame.block == Block::Statement
            && after.starts_with('}')
        {
            frame = self.frames[self.frames.len() - 2];
        }
        if frame.block == Block::Statement {
            return Some(frame.indent + if after.starts_with('{') { 0 } else { UNIT });
        }
        let closing = match frame.block {
            Block::Close(ch) => after.starts_with(ch),
            block => closes(block, first_word(after)),
        };
        let align = frame.aligned == Some(true)
            && (self.language == Language::Vhdl || matches!(frame.block, Block::Close(_)));
        Some(if align {
            frame.column + i32::from(!closing)
        } else {
            frame.indent + if closing { 0 } else { UNIT }
        })
    }
}
