//! Flat token navigation for CodeMirror stream modes. Offsets stay in the GPUI
//! document's UTF-8 coordinates; a checkpoint restores the lexical state of
//! multiline strings and comments when an edit changes a later line.
use super::{Command, Rope, Selection, Stopped, check_budget};
use editor_rope::LineType;
use regex::Regex;
use std::{sync::atomic::AtomicBool, time::Instant};

mod clojure;
mod cmake;
mod csharp;
mod cypher;
mod dockerfile;
mod gas;
mod gherkin;
mod groovy;
mod hdl;
mod hxml;
pub(super) mod indentation;
mod interchange;
mod jsonld;
mod kotlin;
mod legacy;
mod ml;
mod msc;
mod nsis;
mod powershell;
mod protobuf;
mod r;
mod ruby;
mod scientific;
mod troff;
pub(crate) use clojure::State as ClojureState;
pub(crate) use gherkin::State as GherkinState;
pub(crate) use interchange::Armor;
pub(crate) use kotlin::State as KotlinState;
pub(crate) use legacy::{Dialect as LegacyDialect, Lexer as LegacyLexer};
pub(crate) use ml::{Dialect as MlDialect, State as MlState};
pub(crate) use msc::{Dialect as MscDialect, State as MscState};
pub(crate) use r::Lexer as RLexer;

macro_rules! scope {
    ($name:literal) => {{
        static SCOPE: std::sync::LazyLock<syntect::parsing::Scope> =
            std::sync::LazyLock::new(|| syntect::parsing::Scope::new($name).expect("static scope"));
        *SCOPE
    }};
}

/// VHDL stream tokens are line-local. Painting and bracket matching use the
/// same boundaries as keyboard navigation, including for incomplete strings.
pub(crate) fn visit_vhdl_scopes(
    line: &str,
    mut visit: impl FnMut(std::ops::Range<usize>, syntect::parsing::Scope),
) {
    let mut cursor = Cursor {
        line: line.strip_suffix('\n').unwrap_or(line),
        pos: 0,
        regex_starts: None,
    };
    while cursor.pos < cursor.line.len() {
        let start = cursor.pos;
        let scope = match hdl::vhdl(&mut cursor) {
            Some(Kind::Global) => scope!("keyword.control.vhdl"),
            Some(Kind::Word) => scope!("variable.other.vhdl"),
            Some(Kind::String | Kind::Value) => scope!("string.quoted.vhdl"),
            Some(Kind::Number) => scope!("constant.numeric.vhdl"),
            Some(Kind::Comment) => scope!("comment.line.vhdl"),
            Some(Kind::Operator) => scope!("keyword.operator.vhdl"),
            Some(Kind::Meta) => scope!("variable.language.vhdl"),
            _ => continue,
        };
        visit(start..cursor.pos, scope);
    }
}

pub(crate) fn visit_r_scopes(
    line: &str,
    state: &mut RLexer,
    mut visit: impl FnMut(std::ops::Range<usize>, syntect::parsing::Scope),
) {
    let mut cursor = Cursor {
        line: line.strip_suffix('\n').unwrap_or(line),
        pos: 0,
        regex_starts: None,
    };
    while cursor.pos < cursor.line.len() {
        let start = cursor.pos;
        let scope = match state.token(&mut cursor).0 {
            Some(Kind::Global) => scope!("keyword.control.r"),
            Some(Kind::Property) => scope!("support.function.r"),
            Some(Kind::Word | Kind::Regex) => scope!("variable.other.r"),
            Some(Kind::Atom) => scope!("constant.language.r"),
            Some(Kind::Value) => scope!("string.character.r"),
            Some(Kind::String) => scope!("string.quoted.r"),
            Some(Kind::Comment) => scope!("comment.r"),
            Some(Kind::Number) => scope!("constant.numeric.r"),
            Some(Kind::Operator) => scope!("keyword.operator.r"),
            Some(Kind::Meta) => scope!("punctuation.terminator.r"),
            _ => continue,
        };
        visit(start..cursor.pos, scope);
    }
}

fn visit_lexical_scopes(
    language: Language,
    line: &str,
    mut scope_at: impl FnMut(&mut Cursor<'_>) -> Option<syntect::parsing::Scope>,
    mut visit: impl FnMut(std::ops::Range<usize>, syntect::parsing::Scope),
) {
    let mut cursor = Cursor {
        line: line.strip_suffix('\n').unwrap_or(line),
        pos: 0,
        regex_starts: None,
    };
    let mut units = 0;
    while cursor.pos < cursor.line.len() {
        let start = cursor.pos;
        let scope = scope_at(&mut cursor);
        if let Some(scope) = scope {
            visit(start..cursor.pos, scope);
        }
        if cursor.line.len() > STREAM_LIMIT
            && past_line_limit(
                &mut units,
                &cursor.line[start..cursor.pos],
                language,
                scope.is_none(),
            )
        {
            break;
        }
    }
}

pub(crate) fn visit_ml_scopes(
    line: &str,
    dialect: MlDialect,
    state: &mut MlState,
    visit: impl FnMut(std::ops::Range<usize>, syntect::parsing::Scope),
) {
    visit_lexical_scopes(
        Language::Ml(dialect),
        line,
        |c| {
            Some(match state.token(c, dialect)? {
                Kind::Global => scope!("keyword.control.ml"),
                Kind::Meta => scope!("support.function.ml"),
                Kind::Atom => scope!("support.type.ml"),
                Kind::Word => scope!("variable.other.ml"),
                Kind::Property => scope!("variable.language.ml"),
                Kind::Value => scope!("constant.other.ml"),
                Kind::String => scope!("string.quoted.ml"),
                Kind::Number => scope!("constant.numeric.ml"),
                Kind::Operator => scope!("keyword.operator.ml"),
                Kind::Comment => scope!("comment.ml"),
                _ => return None,
            })
        },
        visit,
    );
}

pub(crate) fn visit_legacy_scopes(
    line: &str,
    lexer: &mut LegacyLexer,
    visit: impl FnMut(std::ops::Range<usize>, syntect::parsing::Scope),
) {
    if line.is_empty() || line == "\n" {
        lexer.blank_line();
        return;
    }
    visit_lexical_scopes(
        Language::Legacy(lexer.dialect()),
        line,
        |c| {
            Some(match lexer.token(c)? {
                Kind::Global | Kind::ControlKeyword => scope!("keyword.control"),
                Kind::Meta | Kind::Definition => scope!("support.function"),
                Kind::Directive | Kind::Attribute => scope!("entity.other.attribute-name"),
                Kind::Type => scope!("support.type"),
                Kind::ClassName => scope!("entity.name.class"),
                Kind::Modifier => scope!("storage.modifier"),
                Kind::Atom => scope!("constant.language"),
                Kind::Word | Kind::Local => scope!("variable.other"),
                Kind::Member => scope!("variable.other.member"),
                Kind::SelfRef => scope!("variable.language"),
                Kind::MacroName | Kind::FunctionName => scope!("entity.name.function"),
                Kind::Property if lexer.dialect() == LegacyDialect::Apl => {
                    scope!("entity.name.function")
                }
                Kind::Property => scope!("variable.language"),
                Kind::Value | Kind::Character => scope!("string.character"),
                Kind::String | Kind::StringProperty | Kind::DocString => scope!("string.quoted"),
                Kind::LinkedString => scope!("string.quoted.link.legacy"),
                Kind::Link => scope!("markup.underline.link"),
                Kind::Tag | Kind::ProcessingInstruction => scope!("entity.name.tag"),
                Kind::Heading => scope!("markup.heading"),
                Kind::Textile(style) => match style.paint() {
                    legacy::textile::Paint::Plain => return None,
                    legacy::textile::Paint::Heading => scope!("markup.heading"),
                    legacy::textile::Paint::Strong => scope!("markup.bold"),
                    legacy::textile::Paint::Emphasis | legacy::textile::Paint::Quote => {
                        scope!("markup.italic")
                    }
                    legacy::textile::Paint::Literal => scope!("markup.raw"),
                    legacy::textile::Paint::Addition => scope!("markup.inserted"),
                    legacy::textile::Paint::Deletion => scope!("markup.deleted"),
                    legacy::textile::Paint::Keyword => scope!("keyword.operator"),
                    legacy::textile::Paint::Special => scope!("variable.language"),
                    legacy::textile::Paint::Atom => scope!("constant.language"),
                },
                Kind::Strong => scope!("markup.bold"),
                Kind::Deleted => scope!("markup.deleted"),
                Kind::Number | Kind::NumberProperty | Kind::Integer => scope!("constant.numeric"),
                Kind::Constant => scope!("constant.other"),
                Kind::Operator | Kind::OperatorKeyword => scope!("keyword.operator"),
                Kind::Comment | Kind::DocComment => scope!("comment"),
                Kind::Error => scope!("invalid.illegal.legacy"),
                Kind::Regex if lexer.dialect() == LegacyDialect::LiveScript => {
                    scope!("string.regexp")
                }
                Kind::Bracket
                | Kind::Punctuation
                | Kind::Regex
                | Kind::Unnamed
                | Kind::Null
                | Kind::Content => {
                    return None;
                }
            })
        },
        visit,
    );
}

pub(crate) fn visit_gherkin_scopes(
    line: &str,
    state: &mut GherkinState,
    visit: impl FnMut(std::ops::Range<usize>, syntect::parsing::Scope),
) {
    visit_lexical_scopes(
        Language::Gherkin,
        line,
        |c| {
            Some(match state.token(c)? {
                Kind::Global => scope!("keyword.control.gherkin"),
                Kind::Property => scope!("entity.name.tag.gherkin"),
                Kind::Word => scope!("variable.other.gherkin"),
                Kind::Meta => scope!("entity.name.section.gherkin"),
                Kind::Value => scope!("punctuation.section.gherkin"),
                Kind::String => scope!("string.quoted.gherkin"),
                Kind::Comment => scope!("comment.line.gherkin"),
                _ => return None,
            })
        },
        visit,
    );
}

pub(crate) fn visit_hxml_scopes(
    line: &str,
    quoted: &mut bool,
    visit: impl FnMut(std::ops::Range<usize>, syntect::parsing::Scope),
) {
    visit_lexical_scopes(
        Language::Hxml,
        line,
        |c| {
            Some(match hxml::token(c, quoted)? {
                Kind::Global | Kind::Meta => scope!("keyword.control.hxml"),
                Kind::Property => scope!("variable.other.hxml"),
                Kind::String => scope!("string.quoted.single.hxml"),
                Kind::Comment => scope!("comment.line.hxml"),
                _ => return None,
            })
        },
        visit,
    );
}

pub(crate) fn visit_cypher_scopes(
    line: &str,
    visit: impl FnMut(std::ops::Range<usize>, syntect::parsing::Scope),
) {
    visit_lexical_scopes(
        Language::Cypher,
        line,
        |c| {
            Some(match cypher::token(c)? {
                Kind::Global => scope!("keyword.control.cypher"),
                Kind::Meta => scope!("support.function.cypher"),
                Kind::Property => scope!("entity.name.function.cypher"),
                Kind::Value => scope!("punctuation.section.cypher"),
                Kind::Word => scope!("variable.other.cypher"),
                Kind::Atom => scope!("constant.language.cypher"),
                Kind::String => scope!("string.quoted.cypher"),
                Kind::Comment => scope!("comment.line.cypher"),
                _ => return None,
            })
        },
        visit,
    );
}

pub(crate) fn visit_msc_scopes(
    line: &str,
    dialect: MscDialect,
    state: &mut MscState,
    visit: impl FnMut(std::ops::Range<usize>, syntect::parsing::Scope),
) {
    visit_lexical_scopes(
        Language::Msc(dialect),
        line,
        |cursor| {
            Some(match state.token(cursor, dialect)? {
                Kind::Global => scope!("keyword.control.msc"),
                Kind::Property => scope!("entity.other.attribute-name.msc"),
                Kind::Value => scope!("punctuation.section.msc"),
                Kind::Word => scope!("variable.other.msc"),
                Kind::Operator => scope!("keyword.operator.msc"),
                Kind::String => scope!("string.quoted.double.msc"),
                Kind::Comment => scope!("comment.msc"),
                _ => return None,
            })
        },
        visit,
    );
}

pub(crate) fn visit_clojure_scopes(
    line: &str,
    state: &mut ClojureState,
    mut visit: impl FnMut(std::ops::Range<usize>, syntect::parsing::Scope),
) {
    let mut cursor = Cursor {
        line: line.strip_suffix('\n').unwrap_or(line),
        pos: 0,
        regex_starts: None,
    };
    while cursor.pos < cursor.line.len() {
        let start = cursor.pos;
        let scope = match state.token(&mut cursor).0 {
            Some(Kind::Global) => scope!("keyword.control.clojure"),
            Some(Kind::Property) => scope!("support.function.clojure"),
            Some(Kind::Word) => scope!("variable.other.clojure"),
            Some(Kind::Atom) => scope!("constant.language.clojure"),
            Some(Kind::Value) => scope!("string.character.clojure"),
            Some(Kind::String) => scope!("string.quoted.clojure"),
            Some(Kind::Comment) => scope!("comment.clojure"),
            Some(Kind::Number) => scope!("constant.numeric.clojure"),
            Some(Kind::Meta) => scope!("keyword.operator.clojure"),
            Some(Kind::Error) => scope!("invalid.illegal.clojure"),
            _ => continue,
        };
        visit(start..cursor.pos, scope);
    }
}

pub(crate) fn visit_kotlin_scopes(
    line: &str,
    state: &mut KotlinState,
    mut visit: impl FnMut(std::ops::Range<usize>, syntect::parsing::Scope),
) {
    let mut cursor = Cursor {
        line: line.strip_suffix('\n').unwrap_or(line),
        pos: 0,
        regex_starts: None,
    };
    while cursor.pos < cursor.line.len() {
        let start = cursor.pos;
        let scope = match state.token(&mut cursor) {
            Some(Kind::Global) => scope!("keyword.control.kotlin"),
            Some(Kind::Value) => scope!("entity.name.type.kotlin"),
            Some(Kind::Word | Kind::Property) => scope!("variable.other.kotlin"),
            Some(Kind::Atom) => scope!("constant.language.kotlin"),
            Some(Kind::String) => scope!("string.quoted.kotlin"),
            Some(Kind::Comment) => scope!("comment.kotlin"),
            Some(Kind::Number) => scope!("constant.numeric.kotlin"),
            Some(Kind::Operator) => scope!("keyword.operator.kotlin"),
            Some(Kind::Meta) => scope!("entity.other.attribute-name.kotlin"),
            _ => continue,
        };
        visit(start..cursor.pos, scope);
    }
}

/// Reuse the keyboard tokenizer for highlighting and bracket exclusions.
pub(crate) fn visit_interchange_scopes(
    line: &str,
    mut armor: Option<&mut Armor>,
    mut visit: impl FnMut(std::ops::Range<usize>, syntect::parsing::Scope),
) {
    let line = line.strip_suffix('\n').unwrap_or(line);
    if line.is_empty() {
        if let Some(state) = armor {
            state.blank_line();
        }
        return;
    }
    let mut cursor = Cursor {
        line,
        pos: 0,
        regex_starts: None,
    };
    while cursor.pos < line.len() {
        let start = cursor.pos;
        let kind = match armor.as_deref_mut() {
            Some(state) => state.token(&mut cursor),
            None => interchange::ntriples(&mut cursor),
        };
        let scope = match kind {
            Some(Kind::Meta) => scope!("entity.name.tag"),
            Some(Kind::Atom) => scope!("constant.language"),
            Some(Kind::Word) => scope!("variable.other"),
            Some(Kind::Property) => scope!("markup.underline.link"),
            Some(Kind::String | Kind::Value) => scope!("string.quoted"),
            Some(Kind::Global) => scope!("support.function"),
            Some(Kind::Error) => scope!("invalid.illegal.asciiarmor"),
            _ => continue,
        };
        visit(start..cursor.pos, scope);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Language {
    Ml(MlDialect),
    Legacy(LegacyDialect),
    Gherkin,
    Hxml,
    JsonLd,
    Cypher,
    Msc(MscDialect),
    Ruby,
    CSharp,
    Properties,
    Diff,
    CMake,
    Dockerfile,
    PowerShell,
    Fortran,
    Pascal,
    Verilog,
    Vhdl,
    Gas,
    Protobuf,
    Troff,
    Groovy,
    Kotlin,
    Nsis,
    Clojure,
    R,
    AsciiArmor,
    NTriples,
}

impl Language {
    pub(super) fn has_indent(self) -> bool {
        matches!(
            self,
            Self::Ruby
                | Self::Cypher
                | Self::CSharp
                | Self::Verilog
                | Self::Vhdl
                | Self::Groovy
                | Self::Kotlin
                | Self::Nsis
                | Self::Clojure
                | Self::R
                | Self::JsonLd
        ) || matches!(self, Self::Legacy(dialect) if dialect.has_indent())
    }
    pub(super) fn for_name(name: &str) -> Option<Self> {
        match name {
            "CMakeLists.txt" => return Some(Self::CMake),
            "Dockerfile" => return Some(Self::Dockerfile),
            "Jenkinsfile" => return Some(Self::Groovy),
            _ => {}
        }
        if matches!(name, "Gemfile" | "Rakefile") {
            return Some(Self::Ruby);
        }
        if let Some(dialect) = LegacyDialect::for_filename(name) {
            return Some(Self::Legacy(dialect));
        }
        match name.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
            "rb" => Some(Self::Ruby),
            "feature" => Some(Self::Gherkin),
            "hxml" => Some(Self::Hxml),
            "jsonld" => Some(Self::JsonLd),
            "cyp" | "cypher" => Some(Self::Cypher),
            "cs" => Some(Self::CSharp),
            "ini" | "properties" | "in" => Some(Self::Properties),
            "patch" | "diff" => Some(Self::Diff),
            "cmake" => Some(Self::CMake),
            "ps1" | "psm1" | "psd1" => Some(Self::PowerShell),
            "f" | "for" | "f77" | "f90" | "f95" => Some(Self::Fortran),
            "p" | "pas" => Some(Self::Pascal),
            "v" | "sv" | "svh" => Some(Self::Verilog),
            "vhd" | "vhdl" => Some(Self::Vhdl),
            "s" => Some(Self::Gas),
            "proto" => Some(Self::Protobuf),
            "gradle" | "groovy" => Some(Self::Groovy),
            "kt" | "kts" => Some(Self::Kotlin),
            "nsi" | "nsh" => Some(Self::Nsis),
            "clj" | "cljc" | "cljx" | "cljs" | "edn" => Some(Self::Clojure),
            "r" => Some(Self::R),
            "asc" | "pgp" | "sig" => Some(Self::AsciiArmor),
            "nt" | "nq" => Some(Self::NTriples),
            "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" => Some(Self::Troff),
            ext => MlDialect::for_extension(ext)
                .map(Self::Ml)
                .or_else(|| MscDialect::for_extension(ext).map(Self::Msc)),
        }
    }
}

// StreamLanguage stops after reading the first token starting beyond this UTF-16 column.
const STREAM_LIMIT: usize = 10_000;

fn past_line_limit(units: &mut usize, token: &str, language: Language, unstyled: bool) -> bool {
    // HXML consumes each unstyled UTF-16 unit separately. An astral scalar at
    // the boundary includes its final token, even though Rust reads it in one step.
    if *units > STREAM_LIMIT
        || (*units == STREAM_LIMIT
            && language == Language::Hxml
            && unstyled
            && token.as_bytes()[0] >= 0xf0)
    {
        return true;
    }
    *units += if token.is_ascii() {
        token.len()
    } else {
        token.encode_utf16().count()
    };
    false
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Word,
    MacroName,
    FunctionName,
    Local,
    Member,
    SelfRef,
    Number,
    NumberProperty,
    Integer,
    Constant,
    Operator,
    OperatorKeyword,
    String,
    StringProperty,
    DocString,
    LinkedString,
    Character,
    Atom,
    Regex,
    Comment,
    DocComment,
    Meta,
    Directive,
    Attribute,
    Type,
    ClassName,
    Modifier,
    Bracket,
    Punctuation,
    Definition,
    Tag,
    ProcessingInstruction,
    Unnamed,
    Null,
    Content,
    Heading,
    Textile(legacy::textile::Style),
    Strong,
    Deleted,
    Link,
    Property,
    Global,
    ControlKeyword,
    Value,
    Error,
}

struct Token {
    start: u32,
    end: u32,
    interesting: bool,
    starts_inside_scalar: bool,
}

#[derive(Clone, Default)]
struct State {
    ml: MlState,
    legacy: Option<LegacyLexer>,
    gherkin: GherkinState,
    hxml_quoted: bool,
    jsonld: jsonld::Navigation,
    msc: MscState,
    cs: csharp::State,
    ruby: ruby::State,
    continued_property: bool,
    cmake_quote: Option<char>,
    docker: dockerfile::State,
    ps: powershell::State,
    scientific: scientific::State,
    verilog: hdl::State,
    gas_comment: bool,
    groovy: groovy::State,
    kotlin: kotlin::State,
    nsis: nsis::State,
    clojure: clojure::State,
    r: RLexer,
    armor: interchange::Armor,
}

struct Checkpoint {
    row: usize,
    offset: usize,
    count: usize,
    state: State,
}

#[derive(Default)]
pub(super) struct Index {
    tokens: Vec<Token>,
    checkpoints: Vec<Checkpoint>,
    len: u32,
}

impl Index {
    pub(super) fn invalidate(&mut self, row: usize) {
        let n = self.checkpoints.partition_point(|c| c.row <= row);
        self.checkpoints.truncate(n);
    }

    pub(super) fn parse(
        &mut self,
        language: Language,
        text: &Rope,
        tab_width: usize,
        cancel: &AtomicBool,
        deadline: Instant,
    ) -> Result<(), Stopped> {
        self.len = u32::try_from(text.len()).map_err(|_| Stopped::Parser)?;
        let (row, mut offset, mut state) = if let Some(c) = self.checkpoints.pop() {
            self.tokens.truncate(c.count);
            (c.row, c.offset, c.state)
        } else {
            self.tokens.clear();
            (0, 0, State::default())
        };
        if let Language::Legacy(dialect) = language {
            state
                .legacy
                .get_or_insert_with(|| LegacyLexer::new(dialect, tab_width));
        }
        let mut scratch = String::new();
        for (i, line) in text.lines_at(row, LineType::LF).enumerate() {
            check_budget(cancel, deadline)?;
            // Deeply nested interpolation should not duplicate the entire stack at every checkpoint.
            if (row + i) % 128 == 0
                && state.ruby.checkpointable()
                && state.ps.checkpointable()
                && state.groovy.checkpointable()
                && state.jsonld.checkpointable()
                && state
                    .legacy
                    .as_ref()
                    .is_none_or(LegacyLexer::checkpointable)
            {
                self.checkpoints.push(Checkpoint {
                    row: row + i,
                    offset,
                    count: self.tokens.len(),
                    state: state.clone(),
                });
            }
            let mut chunks = line.chunks();
            let first = chunks.next().unwrap_or_default();
            let src = if first.len() == line.len() {
                first
            } else {
                scratch.clear();
                scratch.push_str(first);
                scratch.extend(chunks);
                &scratch
            };
            self.line(
                language,
                src.strip_suffix('\n').unwrap_or(src),
                offset,
                &mut state,
                cancel,
                deadline,
            )?;
            offset += src.len();
        }
        Ok(())
    }

    fn line(
        &mut self,
        language: Language,
        line: &str,
        offset: usize,
        state: &mut State,
        cancel: &AtomicBool,
        deadline: Instant,
    ) -> Result<(), Stopped> {
        let mut c = Cursor {
            line,
            pos: 0,
            regex_starts: None,
        };
        let mut previous = None;
        let mut docker_parts = dockerfile::Parts::default();
        let mut units = 0;
        let stop = || check_budget(cancel, deadline).is_err();
        let mut section = true;
        let mut property = if state.continued_property {
            Kind::Value
        } else {
            Kind::Word
        };
        if !line.is_empty() {
            state.continued_property = false;
        } else if language == Language::AsciiArmor {
            state.armor.blank_line();
        } else if let Some(lexer) = &mut state.legacy {
            lexer.blank_line();
        }
        while c.pos < line.len() {
            let start = c.pos;
            let r_split_escape = language == Language::R && state.r.split_escape;
            let kind = match language {
                Language::Msc(dialect) => state.msc.token(&mut c, dialect),
                Language::Cypher => cypher::token(&mut c),
                Language::Gherkin => state.gherkin.token(&mut c),
                Language::Ml(dialect) => state.ml.token(&mut c, dialect),
                Language::Legacy(_) => state
                    .legacy
                    .as_mut()
                    .expect("legacy parser is initialized with the language")
                    .token(&mut c),
                Language::Hxml => hxml::token(&mut c, &mut state.hxml_quoted),
                Language::JsonLd => {
                    let Some((_, kind)) = state.jsonld.token(&mut c, &stop) else {
                        check_budget(cancel, deadline)?;
                        return Err(Stopped::Parser);
                    };
                    kind
                }
                Language::R => state.r.token(&mut c).0,
                Language::AsciiArmor => state.armor.token(&mut c),
                Language::NTriples => interchange::ntriples(&mut c),
                Language::Groovy => groovy::token(&mut c, &mut state.groovy),
                Language::Kotlin => state.kotlin.token(&mut c),
                Language::Nsis => state.nsis.token(&mut c).0,
                Language::Clojure => state.clojure.token(&mut c).0,
                Language::Ruby => ruby::token(&mut c, &mut state.ruby),
                Language::CSharp => csharp::token(&mut c, &mut state.cs),
                Language::Properties => properties(
                    &mut c,
                    &mut property,
                    &mut section,
                    &mut state.continued_property,
                ),
                Language::Diff => diff(&mut c),
                Language::Verilog => hdl::verilog(&mut c, &mut state.verilog),
                Language::Vhdl => hdl::vhdl(&mut c),
                Language::Gas => gas::token(&mut c, &mut state.gas_comment),
                Language::Protobuf => protobuf::token(&mut c),
                Language::Troff => troff::token(&mut c),
                Language::CMake => cmake::token(&mut c, &mut state.cmake_quote),
                Language::PowerShell => powershell::token(&mut c, &mut state.ps),
                Language::Fortran | Language::Pascal => {
                    scientific::token(language, &mut c, &mut state.scientific)
                }
                Language::Dockerfile => {
                    dockerfile::token(&mut c, &mut state.docker, &mut docker_parts)
                }
            };
            debug_assert!(c.pos > start);
            let source = &line[start..c.pos];
            let leading_unit = match (language, kind) {
                (Language::Groovy, Some(_)) => state.groovy.leading_surrogate,
                (Language::Cypher, Some(Kind::Atom)) if source.as_bytes()[0] >= 0xf0 => {
                    Some(Kind::Word)
                }
                // Turtle checks for a colon after each UTF-16 token. With
                // an emoji before a prefix, its high surrogate is a keyword
                // while the low surrogate joins the prefixed name.
                (Language::Legacy(LegacyDialect::Turtle), Some(Kind::Property))
                    if source.as_bytes()[0] >= 0xf0 =>
                {
                    Some(Kind::Global)
                }
                (Language::Legacy(LegacyDialect::XQuery | LegacyDialect::Haxe), Some(_))
                | (Language::Legacy(LegacyDialect::Nginx | LegacyDialect::Sas), _) => state
                    .legacy
                    .as_ref()
                    .and_then(LegacyLexer::leading_surrogate),
                _ => None,
            };
            let split = leading_unit.is_some_and(|leading| Some(leading) != kind);
            if split && previous != leading_unit {
                let at = (offset + start) as u32;
                self.tokens.push(Token {
                    start: at,
                    end: at,
                    interesting: true,
                    starts_inside_scalar: false,
                });
            }
            if let Some(k) = kind {
                // CMake and DTD can begin an identifier at an emoji's low
                // surrogate. Motions snap left, but the preceding caret is
                // outside the reference token.
                let starts_inside_scalar = split
                    || r_split_escape
                    || source.as_bytes()[0] >= 0xf0
                        && matches!(
                            (language, k),
                            (Language::CMake, Kind::Property)
                                | (Language::Legacy(LegacyDialect::Dtd), Kind::Tag)
                        )
                    || matches!(
                        language,
                        Language::Legacy(
                            LegacyDialect::Cobol
                                | LegacyDialect::Crystal
                                | LegacyDialect::Gss
                                | LegacyDialect::Nginx
                                | LegacyDialect::Sas
                        )
                    ) && state
                        .legacy
                        .as_ref()
                        .is_some_and(LegacyLexer::starts_inside_scalar);
                let end = (offset + c.pos) as u32;
                let interesting = source.len() > 2 && source.encode_utf16().take(3).count() > 2
                    || source
                        .chars()
                        .any(|ch| !js_space(ch) && !",.;:".contains(ch));
                if previous == Some(k) && !starts_inside_scalar {
                    let last = self.tokens.last_mut().expect("adjacent token");
                    last.end = end;
                    last.interesting = last.interesting
                        || interesting
                        || line[(last.start as usize - offset)..c.pos]
                            .encode_utf16()
                            .take(3)
                            .count()
                            > 2;
                } else {
                    self.tokens.push(Token {
                        start: (offset + start) as u32,
                        end,
                        interesting,
                        starts_inside_scalar,
                    });
                }
            }
            previous = kind;
            if line.len() > STREAM_LIMIT
                && past_line_limit(&mut units, source, language, kind.is_none())
            {
                break;
            }
            if start / 4096 != c.pos / 4096 {
                check_budget(cancel, deadline)?;
            }
        }
        Ok(())
    }

    pub(super) fn step(&self, selection: Selection, command: Command) -> Selection {
        let at = selection.head as u32;
        if command == Command::Parent {
            let r = selection.range();
            let i = self.tokens.partition_point(|t| t.end as usize <= r.start);
            let right = self.tokens.get(i).filter(|t| {
                (t.start as usize) < r.start
                    || (t.start as usize == r.start && !t.starts_inside_scalar)
            });
            // At the first offset, CodeMirror also resolves to the left. When
            // the leaf spans the entire document, the equal-sized root wins.
            if r.is_empty() && r.start == 0 && right.is_some_and(|t| t.end == self.len) {
                return selection;
            }
            let left = i
                .checked_sub(1)
                .and_then(|i| self.tokens.get(i))
                .filter(|t| t.end as usize == r.start);
            return right
                .or_else(|| if r.is_empty() { left } else { None })
                .map(|t| t.start as usize..t.end as usize)
                .filter(|span| span.end >= r.end && *span != r)
                .map(Selection::forward)
                .unwrap_or(selection);
        }
        let forward = matches!(command, Command::Right | Command::SelectRight);
        let head = if forward {
            let i = self.tokens.partition_point(|t| t.end <= at);
            self.tokens[i..]
                .iter()
                .find(|t| t.interesting || t.start < at)
                .map_or(self.len, |t| t.end)
        } else {
            let i = self.tokens.partition_point(|t| t.start < at);
            self.tokens[..i]
                .iter()
                .rev()
                .find(|t| t.interesting || t.end > at)
                .map_or(0, |t| t.start)
        } as usize;
        Selection {
            head,
            anchor: if matches!(command, Command::SelectLeft | Command::SelectRight) {
                selection.anchor
            } else {
                head
            },
        }
    }
}

struct Cursor<'a> {
    line: &'a str,
    regex_starts: Option<Vec<usize>>,
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn rest(&self) -> &'a str {
        &self.line[self.pos..]
    }
    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }
    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }
    fn eat(&mut self, s: &str) -> bool {
        if self.rest().starts_with(s) {
            self.pos += s.len();
            true
        } else {
            false
        }
    }
    fn take(&mut self, pred: impl Fn(char) -> bool) {
        while self.peek().is_some_and(&pred) {
            self.next();
        }
    }
    fn end(&mut self) {
        self.pos = self.line.len();
    }
    fn regex(&mut self, re: &Regex) -> bool {
        if let Some(m) = re.find(self.rest()) {
            self.pos += m.end();
            true
        } else {
            false
        }
    }
}

fn word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c as u32 >= 0xa1
}

fn js_space(ch: char) -> bool {
    (ch.is_whitespace() && ch != '\u{85}') || ch == '\u{feff}'
}
fn properties(
    c: &mut Cursor<'_>,
    kind: &mut Kind,
    section: &mut bool,
    cont: &mut bool,
) -> Option<Kind> {
    if std::mem::take(section) {
        c.take(char::is_whitespace);
        if c.peek().is_some_and(|v| "#!;".contains(v)) {
            c.end();
            return Some(Kind::Comment);
        }
        if c.eat("[") {
            if let Some(end) = c.rest().find(']') {
                c.pos += end + 1;
            }
            *section = true;
            return Some(Kind::Meta);
        }
    }
    let ch = c.next();
    if matches!(ch, Some('=' | ':')) {
        *kind = Kind::Value;
        return None;
    }
    c.take(|v| v != '=' && v != ':');
    *cont = *kind == Kind::Value && c.rest().is_empty() && c.line.ends_with('\\');
    Some(*kind)
}

fn diff(c: &mut Cursor<'_>) -> Option<Kind> {
    let start = c.pos;
    let trailing = c.line.trim_end_matches([' ', '\t']).len();
    if start != 0 || trailing == 0 {
        c.end();
        return Some(Kind::Error);
    }
    c.pos = trailing;
    matches!(c.line.as_bytes()[0], b'+' | b'-' | b'@').then_some(Kind::Meta)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{hint::black_box, time::Duration};

    #[test]
    fn jsonld_navigation_observes_the_utf16_line_limit() {
        let indent = " ".repeat(10_001);
        for (source, expected) in [
            (format!("{indent}[\"@id\",\"tail\"]\n123"), &[10_019][..]),
            (format!("{indent}\"@id\"\"@type\"\n123"), &[10_006, 10_017]),
            (
                format!("\"{}\"\"next\"\n123", "🧪".repeat(5000)),
                &[10_008, 10_012],
            ),
            (
                format!("{indent}/* unterminated\n  comment */\"after\""),
                &[10_016, 10_029, 10_036],
            ),
        ] {
            let rope = Rope::from(source.as_str());
            let mut index = Index::default();
            index
                .parse(
                    Language::JsonLd,
                    &rope,
                    4,
                    &AtomicBool::new(false),
                    Instant::now() + Duration::from_secs(3),
                )
                .unwrap();
            let mut caret = Selection::forward(0..0);
            for &offset in expected {
                caret = index.step(caret, Command::Right);
                assert_eq!(rope.byte_to_utf16_idx(caret.head), offset);
            }
            assert_eq!(index.step(caret, Command::Right), caret);
        }
    }

    #[test]
    fn unfinished_xquery_eqname_leaves_following_lines_editable() {
        let source = "let $\"未闭合🧪\nreturn $value";
        let rope = Rope::from(source);
        let mut index = Index::default();
        index
            .parse(
                Language::Legacy(LegacyDialect::XQuery),
                &rope,
                4,
                &AtomicBool::new(false),
                Instant::now() + Duration::from_secs(3),
            )
            .unwrap();
        let variable = source.find('$').unwrap();
        let newline = source.find('\n').unwrap();
        let keyword = newline + 1;
        for (at, expected) in [
            (variable + 2, variable..newline),
            (keyword + 1, keyword..keyword + "return".len()),
        ] {
            assert_eq!(
                index
                    .step(Selection::forward(at..at), Command::Parent)
                    .range(),
                expected
            );
        }
    }

    #[test]
    fn r_escapes_project_reference_offsets_to_editable_unicode_boundaries() {
        let source = r#""a\🧪rest""#;
        let slash = source.find('\\').unwrap();
        let emoji = source.find('🧪').unwrap();
        let mut index = Index::default();
        index
            .parse(
                Language::R,
                &Rope::from(source),
                4,
                &AtomicBool::new(false),
                Instant::now() + Duration::from_secs(3),
            )
            .unwrap();
        let first = index.step(Selection::forward(slash..slash), Command::Right);
        assert_eq!(first.head, emoji);
        assert_eq!(index.step(first, Command::Parent).range(), slash..emoji);
        assert_eq!(index.step(first, Command::Right).head, source.len());
    }

    #[test]
    fn groovy_label_navigation_projects_surrogates_to_editable_boundaries() {
        let source = "prefix🧪:rest";
        let emoji = source.find('🧪').unwrap();
        let mut index = Index::default();
        index
            .parse(
                Language::Groovy,
                &Rope::from(source),
                4,
                &AtomicBool::new(false),
                Instant::now() + Duration::from_secs(3),
            )
            .unwrap();
        let first = index.step(Selection::forward(0..0), Command::Right);
        assert_eq!(first.head, emoji);
        let label = index.step(first, Command::Right);
        assert_eq!(label.head, source.find(':').unwrap() + 1);
        assert_eq!(index.step(label, Command::Left).head, emoji);
    }

    #[test]
    fn incomplete_troff_color_projects_its_endpoint_before_an_emoji() {
        let source = r"prefix \m[🧪tail";
        let start = source.find('\\').unwrap();
        let emoji = source.find('🧪').unwrap();
        let mut index = Index::default();
        index
            .parse(
                Language::Troff,
                &Rope::from(source),
                4,
                &AtomicBool::new(false),
                Instant::now() + Duration::from_secs(3),
            )
            .unwrap();
        let caret = Selection::forward(start + 1..start + 1);
        assert_eq!(index.step(caret, Command::Parent).range(), start..emoji);
    }

    #[test]
    fn changing_a_multiline_opener_invalidates_later_navigation_checkpoints() {
        let prefix = "# header\n".repeat(132);
        let inner = "\n".repeat(150);
        for (language, open, plain, tail) in [
            (Language::CMake, "set(X \"", "set(X Y)", "marker here"),
            (Language::Dockerfile, "RUN [", "RUN echo", "\"marker\""),
            (Language::PowerShell, "<#", "Write-Output 1", "marker here"),
            (Language::Pascal, "(*", "()", "marker here"),
            (Language::Verilog, "/*", "//", "marker here"),
            (Language::Gas, "/*", "#", "marker here"),
            (Language::Groovy, "/*", "//", "marker here"),
            (Language::JsonLd, "/*", "//", "marker here"),
            (Language::Kotlin, "/* /* nested */", "//", "marker here"),
            (Language::Nsis, "/*", "#", "marker here"),
            (Language::Clojure, "(comment", "nil", "marker here"),
            (Language::R, "'open", "TRUE", "marker here"),
            (Language::Hxml, "-lib 'open", "-lib closed", "marker here"),
            (
                Language::Ml(MlDialect::OCaml),
                "(* outer (* inner *)",
                "(*)",
                "marker here",
            ),
            (
                Language::Ml(MlDialect::FSharp),
                "{|raw",
                "{}",
                "marker here",
            ),
            (
                Language::Gherkin,
                "Feature: test\nScenario: A\n Given text\n  \"\"\"",
                "Feature: test",
                "marker here",
            ),
            (
                Language::AsciiArmor,
                "invalid opener",
                "-----BEGIN DATA-----",
                "YWJjZA==",
            ),
            (Language::Fortran, "'a\\", "a", "marker here"),
            (
                Language::Legacy(LegacyDialect::Asn1),
                "'open",
                "BEGIN",
                "marker here",
            ),
            (
                Language::Legacy(LegacyDialect::CommonLisp),
                "#| open",
                "nil",
                "marker here",
            ),
            (
                Language::Legacy(LegacyDialect::Sparql),
                "\"open",
                "SELECT",
                "?marker ?other",
            ),
            (
                Language::Legacy(LegacyDialect::Turtle),
                "\"open",
                "@base",
                "ex:marker at",
            ),
            (
                Language::Legacy(LegacyDialect::WebIdl),
                "/* open",
                "// comment",
                "marker here",
            ),
        ] {
            let mut index = Index::default();
            for opener in [open, plain, open] {
                let source = format!("{prefix}{opener}{inner}{tail}");
                let start = source.len() - tail.len();
                index.invalidate(132);
                let rope = Rope::from(source.as_str());
                let stop = AtomicBool::new(false);
                let deadline = Instant::now() + Duration::from_secs(3);
                index.parse(language, &rope, 4, &stop, deadline).unwrap();
                let mut fresh = Index::default();
                fresh.parse(language, &rope, 4, &stop, deadline).unwrap();
                let caret = Selection::forward(start + 2..start + 2);
                let parent = index.step(caret, Command::Parent).range();
                assert_eq!(parent, fresh.step(caret, Command::Parent).range());
                assert_eq!(parent == (start..source.len()), opener == open);
            }
        }
    }

    #[test]
    fn forth_checkpoint_keeps_definitions_until_a_preceding_edit() {
        let prefix: String = (0..130).map(|i| format!("VARIABLE count{i}\n")).collect();
        let between = "\n".repeat(136);
        let tail = "COUNT129 IF";
        let mut index = Index::default();
        for (definition, was_defined) in [
            ("VARIABLE IF\n", true),
            ("VARIABLE ELSE\n", false),
            ("VARIABLE IF\n", true),
        ] {
            let text = format!("{prefix}{definition}{between}{tail}");
            let at = text.len() - tail.len() + 2;
            index.invalidate(130);
            index
                .parse(
                    Language::Legacy(LegacyDialect::Forth),
                    &Rope::from(text.as_str()),
                    4,
                    &AtomicBool::new(false),
                    Instant::now() + Duration::from_secs(3),
                )
                .unwrap();
            let range = index
                .step(Selection::forward(at..at), Command::Parent)
                .range();
            let expected = if was_defined { tail } else { "COUNT129 " };
            assert_eq!(&text[range], expected);
        }
    }

    #[test]
    fn latex_blank_line_resets_math_when_an_edit_invalidates_checkpoints() {
        let initial = "\\documentclass{article}\n".repeat(130);
        let continuation = "x+1\n".repeat(130);
        let tail = "example text";
        let language = Language::Legacy(LegacyDialect::Latex);
        let mut index = Index::default();
        let stop = AtomicBool::new(false);
        for (separator, in_math) in [("\n", false), (" \n", true), ("\n", false)] {
            let doc = format!("{initial}$$ x\n{separator}{continuation}{tail}");
            let start = doc.len() - tail.len();
            let rope = Rope::from(doc.as_str());
            let deadline = Instant::now() + Duration::from_secs(3);
            index.invalidate(131);
            index.parse(language, &rope, 4, &stop, deadline).unwrap();
            let selection = Selection::forward(start + 1..start + 1);
            let range = index.step(selection, Command::Parent).range();
            let expected = if in_math {
                start..start + "example".len()
            } else {
                selection.range()
            };
            assert_eq!(range, expected);
        }
    }

    #[test]
    #[ignore = "release benchmark for the stream navigation index"]
    fn benchmark_stream_navigation_at_90k_lines() {
        measure_navigation(
            "OCaml",
            Language::Ml(MlDialect::OCaml),
            "let field = List.map f items\n",
            "field",
            "other",
        );
        measure_navigation(
            "Gherkin",
            Language::Gherkin,
            "@desktop # editor\n",
            "@desktop",
            "@editing",
        );
        measure_navigation(
            "HXML",
            Language::Hxml,
            "-lib 'display'\n",
            "'display'",
            "'library'",
        );
        measure_navigation(
            "Cypher",
            Language::Cypher,
            "MATCH (n:User) RETURN n.name\n",
            "name",
            "role",
        );
        measure_navigation(
            "MSCGen",
            Language::Msc(MscDialect::MscGen),
            "left -> right [label=\"field\"];\n",
            "label",
            "idurl",
        );
        measure_navigation(
            "R",
            Language::R,
            "field <- function(x) x + 1L\n",
            "field",
            "value",
        );
        measure_navigation(
            "Clojure",
            Language::Clojure,
            "(defn field [x] (+ x 1))\n",
            "field",
            "value",
        );
        measure_navigation(
            "Kotlin",
            Language::Kotlin,
            "val field = Pair(1, 2) // note\n",
            "field",
            "value",
        );
        measure_navigation(
            "C#",
            Language::CSharp,
            "class Test { int field = 3; }\n",
            "field",
            "value",
        );
        measure_navigation(
            "CMake",
            Language::CMake,
            "field(DEST \"${HOME}\")\n",
            "field",
            "value",
        );
        measure_navigation(
            "Dockerfile",
            Language::Dockerfile,
            "LABEL name=\"sample\"\n",
            "LABEL",
            "SHELL",
        );
        measure_navigation(
            "PowerShell",
            Language::PowerShell,
            "field = $env:PATH | Get-Item\n",
            "field",
            "value",
        );
        measure_navigation(
            "SystemVerilog",
            Language::Verilog,
            "assign field = bus[7:0] + 8'h2A;\n",
            "field",
            "value",
        );
        measure_navigation(
            "VHDL",
            Language::Vhdl,
            "signal field : bit_vector(7 downto 0);\n",
            "field",
            "value",
        );
    }

    fn measure_navigation(
        label: &str,
        language: Language,
        row: &str,
        original: &str,
        alternate: &str,
    ) {
        let mut source = row.repeat(90_000);
        let word_in_row = row.find(original).unwrap();
        let word_len = original.len();
        assert_eq!(word_len, alternate.len());
        let tail = source.len() - row.len() + word_in_row;
        let cancel = AtomicBool::new(false);
        let mut index = Index::default();
        let mut builds = Vec::new();
        let mut repairs = Vec::new();
        let mut jumps = Vec::new();
        for run in 0..20 {
            let rope = Rope::from(source.as_str());
            let started = Instant::now();
            index = Index::default();
            index
                .parse(
                    language,
                    &rope,
                    4,
                    &cancel,
                    started + Duration::from_secs(3),
                )
                .unwrap();
            builds.push(started.elapsed().as_secs_f64() * 1000.);
            source.replace_range(
                tail..tail + word_len,
                if run % 2 == 0 { alternate } else { original },
            );
            let changed = Rope::from(source.as_str());
            let started = Instant::now();
            index.invalidate(89_999);
            index
                .parse(
                    language,
                    &changed,
                    4,
                    &cancel,
                    started + Duration::from_secs(3),
                )
                .unwrap();
            repairs.push(started.elapsed().as_secs_f64() * 1000.);
            // Spread lookups across the document so one hot token does not
            // dominate the timings. Each jump must still select the identifier.
            let started = Instant::now();
            for i in 0..1000 {
                let word = (i * 83 + run * 971) % 90_000 * row.len() + word_in_row;
                let sel = Selection::forward(word + 1..word + 1);
                assert_eq!(
                    black_box(&index).step(sel, Command::Parent).range(),
                    word..word + word_len
                );
            }
            jumps.push(started.elapsed().as_secs_f64() * 1000. / 1000.);
        }
        println!(
            "{label}, 90000 lines, {} bytes, {} tokens, {} checkpoints",
            source.len(),
            index.tokens.len(),
            index.checkpoints.len()
        );
        for (name, mut samples) in [
            ("initial_ms", builds),
            ("tail_edit_ms", repairs),
            ("cached_selection_ms", jumps),
        ] {
            println!("{name} samples {samples:?}");
            samples.sort_by(f64::total_cmp);
            println!(
                "{name} median {:.6} P95 {:.6}",
                (samples[9] + samples[10]) / 2.,
                samples[18]
            );
        }
    }
}
