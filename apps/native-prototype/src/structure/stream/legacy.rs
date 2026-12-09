//! CodeMirror legacy modes (MIT), shared by navigation and syntax coloring.

use super::{Cursor, Kind, js_space};
use std::borrow::Cow;

mod asn1;
mod asterisk;
pub(super) mod clike;
mod cobol;
mod coffee;
mod crystal;
mod css;
pub(super) mod cython;
pub(super) mod d;
pub(super) mod dtd;
mod dylan;
mod eiffel;
mod elm;
mod erlang;
mod factor;
mod forth;
mod gss;
mod haskell;
pub(super) mod haxe;
mod idl;
mod julia;
mod latex;
pub(super) mod lisp;
mod livescript;
mod mbox;
mod mirc;
pub(super) mod modelica;
mod mumps;
mod nginx;
mod oz;
mod perl;
mod pig_ecl;
mod pug;
mod puppet;
mod q;
pub(super) mod rdf;
mod rpm;
mod sas;
pub(super) mod scheme;
pub(super) mod sieve;
mod smalltalk;
mod stylus;
pub(super) mod swift;
mod tcl;
pub(super) mod textile;
mod ttcn;
mod vb;
mod velocity;
mod webidl;
mod wolfram;
mod xquery;
mod yacas;
mod z80;

// The whitespace class used by JavaScript's \s in the reference stream modes.
const JS_SPACE_CLASS: &str =
    r"\x09-\x0d \u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Dialect {
    Apl,
    Asn1,
    Asterisk,
    Brainfuck,
    Cobol,
    CoffeeScript,
    CommonLisp,
    Crystal,
    Cython,
    D,
    Dart,
    Dtd,
    Dylan,
    Ecl,
    Eiffel,
    Elm,
    Erlang,
    Factor,
    Forth,
    Gss,
    Haskell,
    Haxe,
    Idl,
    Julia,
    Latex,
    LiveScript,
    Mbox,
    Mirc,
    Modelica,
    Mumps,
    Nginx,
    ObjectiveCpp,
    Oz,
    Perl,
    Pig,
    Pug,
    Puppet,
    Q,
    RpmSpec,
    Sas,
    Scala,
    Scheme,
    Sieve,
    Smalltalk,
    Sparql,
    Squirrel,
    Stylus,
    Swift,
    Tcl,
    Textile,
    Ttcn,
    TtcnCfg,
    Turtle,
    VbNet,
    VbScript,
    Velocity,
    WebIdl,
    Wolfram,
    XQuery,
    Yacas,
    Z80,
}

impl Dialect {
    pub(crate) fn for_filename(name: &str) -> Option<Self> {
        if Self::is_nginx_path(name) {
            return Some(Self::Nginx);
        }
        let name = name.rsplit(['/', '\\']).next()?;
        if name.eq_ignore_ascii_case("extensions.conf") {
            return Some(Self::Asterisk);
        }
        let (_, ext) = name.rsplit_once('.')?;
        [
            (&["apl", "dyalog"][..], Self::Apl),
            (&["asn", "asn1"][..], Self::Asn1),
            (&["b", "bf"][..], Self::Brainfuck),
            (&["cob", "cpy"][..], Self::Cobol),
            (&["coffee"][..], Self::CoffeeScript),
            (&["cl", "el", "lisp"][..], Self::CommonLisp),
            (&["cr"][..], Self::Crystal),
            (&["pxd", "pxi", "pyx"][..], Self::Cython),
            (&["d"][..], Self::D),
            (&["dart"][..], Self::Dart),
            (&["dtd"][..], Self::Dtd),
            (&["dyl", "dylan", "intr"][..], Self::Dylan),
            (&["ecl"][..], Self::Ecl),
            (&["e"][..], Self::Eiffel),
            (&["elm"][..], Self::Elm),
            (&["erl"][..], Self::Erlang),
            (&["factor"][..], Self::Factor),
            (&["4th", "forth", "fth"][..], Self::Forth),
            (&["gss"][..], Self::Gss),
            (&["hs"][..], Self::Haskell),
            (&["hx"][..], Self::Haxe),
            (&["pro"][..], Self::Idl),
            (&["jl"][..], Self::Julia),
            (&["tex", "ltx", "text"][..], Self::Latex),
            (&["ls"][..], Self::LiveScript),
            (&["mbox"][..], Self::Mbox),
            (&["mrc"][..], Self::Mirc),
            (&["mo"][..], Self::Modelica),
            (&["mps"][..], Self::Mumps),
            (&["mm"][..], Self::ObjectiveCpp),
            (&["oz"][..], Self::Oz),
            (&["pl", "pm"][..], Self::Perl),
            (&["pig"][..], Self::Pig),
            (&["jade", "pug"][..], Self::Pug),
            (&["pp"][..], Self::Puppet),
            (&["q"][..], Self::Q),
            (&["spec"][..], Self::RpmSpec),
            (&["sas"][..], Self::Sas),
            (&["scala"][..], Self::Scala),
            (&["scm", "ss"][..], Self::Scheme),
            (&["siv", "sieve"][..], Self::Sieve),
            (&["st"][..], Self::Smalltalk),
            (&["rq", "sparql"][..], Self::Sparql),
            (&["nut"][..], Self::Squirrel),
            (&["styl"][..], Self::Stylus),
            (&["swift"][..], Self::Swift),
            (&["tcl"][..], Self::Tcl),
            (&["textile"][..], Self::Textile),
            (&["ttcn", "ttcn3", "ttcnpp"][..], Self::Ttcn),
            (&["cfg"][..], Self::TtcnCfg),
            (&["ttl"][..], Self::Turtle),
            (&["vb"][..], Self::VbNet),
            (&["vbs"][..], Self::VbScript),
            (&["vtl"][..], Self::Velocity),
            (&["webidl"][..], Self::WebIdl),
            (&["m", "nb", "wl", "wls"][..], Self::Wolfram),
            (&["xq", "xqm", "xquery", "xqy", "xy"][..], Self::XQuery),
            (&["ys"][..], Self::Yacas),
            (&["z80"][..], Self::Z80),
        ]
        .into_iter()
        .find_map(|(names, dialect)| {
            names
                .iter()
                .any(|s| ext.eq_ignore_ascii_case(s))
                .then_some(dialect)
        })
    }

    pub(crate) fn is_nginx_path(path: &str) -> bool {
        path.rsplit_once('.').is_some_and(|(stem, ext)| {
            ext.eq_ignore_ascii_case("conf")
                && stem.rsplit(line_end).next().is_some_and(|stem| {
                    stem.as_bytes()
                        .windows(b"nginx".len())
                        .any(|part| part.eq_ignore_ascii_case(b"nginx"))
                })
        })
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Apl => "APL",
            Self::Asn1 => "ASN.1",
            Self::Asterisk => "Asterisk",
            Self::Brainfuck => "Brainfuck",
            Self::Cobol => "COBOL",
            Self::CoffeeScript => "CoffeeScript",
            Self::CommonLisp => "Common Lisp",
            Self::Crystal => "Crystal",
            Self::Cython => "Cython",
            Self::D => "D",
            Self::Dart => "Dart",
            Self::Dtd => "DTD",
            Self::Dylan => "Dylan",
            Self::Ecl => "ECL",
            Self::Eiffel => "Eiffel",
            Self::Elm => "Elm",
            Self::Erlang => "Erlang",
            Self::Factor => "Factor",
            Self::Forth => "Forth",
            Self::Gss => "GSS",
            Self::Haskell => "Haskell",
            Self::Haxe => "Haxe",
            Self::Idl => "IDL",
            Self::Julia => "Julia",
            Self::Latex => "LaTeX",
            Self::LiveScript => "LiveScript",
            Self::Mbox => "Mbox",
            Self::Mirc => "mIRC",
            Self::Modelica => "Modelica",
            Self::Mumps => "MUMPS",
            Self::Nginx => "Nginx",
            Self::ObjectiveCpp => "Objective-C++",
            Self::Oz => "Oz",
            Self::Perl => "Perl",
            Self::Pig => "Pig",
            Self::Pug => "Pug",
            Self::Puppet => "Puppet",
            Self::Q => "Q",
            Self::RpmSpec => "RPM Spec",
            Self::Sas => "SAS",
            Self::Scala => "Scala",
            Self::Scheme => "Scheme",
            Self::Sieve => "Sieve",
            Self::Smalltalk => "Smalltalk",
            Self::Sparql => "SPARQL",
            Self::Squirrel => "Squirrel",
            Self::Stylus => "Stylus",
            Self::Swift => "Swift",
            Self::Tcl => "Tcl",
            Self::Textile => "Textile",
            Self::Ttcn => "TTCN",
            Self::TtcnCfg => "TTCN_CFG",
            Self::Turtle => "Turtle",
            Self::VbNet => "VB.NET",
            Self::VbScript => "VBScript",
            Self::Velocity => "Velocity",
            Self::WebIdl => "Web IDL",
            Self::Wolfram => "Mathematica",
            Self::XQuery => "XQuery",
            Self::Yacas => "Yacas",
            Self::Z80 => "Z80",
        }
    }

    pub(crate) fn uses_lexical_tab_width(self) -> bool {
        matches!(self, Self::Cobol | Self::CoffeeScript | Self::Cython)
    }

    pub(super) fn has_indent(self) -> bool {
        matches!(
            self,
            Self::Cobol
                | Self::CoffeeScript
                | Self::CommonLisp
                | Self::Crystal
                | Self::Cython
                | Self::D
                | Self::Dart
                | Self::Dtd
                | Self::Ecl
                | Self::Erlang
                | Self::Gss
                | Self::Haxe
                | Self::Julia
                | Self::LiveScript
                | Self::Nginx
                | Self::Modelica
                | Self::ObjectiveCpp
                | Self::Oz
                | Self::Q
                | Self::Scala
                | Self::Scheme
                | Self::Sieve
                | Self::Smalltalk
                | Self::Stylus
                | Self::Sparql
                | Self::Squirrel
                | Self::Swift
                | Self::Turtle
                | Self::VbNet
                | Self::VbScript
                | Self::Yacas
        )
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Lexer {
    dialect: Dialect,
    state: State,
}

#[derive(Clone, PartialEq, Eq)]
enum State {
    Apl,
    Asn1(Option<char>),
    Asterisk(asterisk::State),
    Brainfuck(bool),
    CLike(clike::State),
    Cobol(cobol::State),
    Coffee(coffee::State),
    CommonLisp(lisp::State),
    Crystal(crystal::State),
    Cython(cython::State),
    D(d::State),
    Dtd(dtd::State),
    Dylan(dylan::State),
    Eiffel(Option<char>),
    Elm(elm::State),
    Erlang(erlang::State),
    Factor(factor::State),
    Forth(forth::State),
    Gss(gss::State),
    Haskell(haskell::State),
    Haxe(haxe::State),
    Idl,
    Julia(julia::State),
    Latex(latex::State),
    LiveScript(livescript::State),
    Mbox(mbox::State),
    Mirc(mirc::State),
    Modelica(modelica::State),
    Mumps(mumps::State),
    Nginx(nginx::State),
    Oz(oz::State),
    Perl(perl::State),
    PigEcl(pig_ecl::State),
    Pug(pug::State),
    Puppet(puppet::State),
    Q(q::State),
    RpmSpec(rpm::State),
    Sas(sas::State),
    Rdf(rdf::State),
    Scheme(scheme::State),
    Sieve(sieve::State),
    Smalltalk(smalltalk::State),
    Stylus(stylus::State),
    Swift(swift::State),
    Tcl(tcl::State),
    Textile(textile::State),
    Ttcn(ttcn::State),
    Vb(vb::State),
    Velocity(velocity::State),
    WebIdl(webidl::State),
    Wolfram(wolfram::State),
    XQuery(xquery::State),
    Yacas(yacas::State),
    Z80(z80::State),
}

impl Lexer {
    pub(crate) fn new(dialect: Dialect, tab_width: usize) -> Self {
        let state = match dialect {
            Dialect::Apl => State::Apl,
            Dialect::Asn1 => State::Asn1(None),
            Dialect::Asterisk => State::Asterisk(Default::default()),
            Dialect::Brainfuck => State::Brainfuck(false),
            Dialect::Dart | Dialect::ObjectiveCpp | Dialect::Scala | Dialect::Squirrel => {
                State::CLike(clike::State::new(dialect))
            }
            Dialect::Cobol => State::Cobol(cobol::State::new(tab_width)),
            Dialect::CoffeeScript => State::Coffee(coffee::State::new(tab_width)),
            Dialect::CommonLisp => State::CommonLisp(Default::default()),
            Dialect::Crystal => State::Crystal(Default::default()),
            Dialect::Cython => State::Cython(cython::State::new(tab_width)),
            Dialect::D => State::D(Default::default()),
            Dialect::Dtd => State::Dtd(Default::default()),
            Dialect::Dylan => State::Dylan(Default::default()),
            Dialect::Eiffel => State::Eiffel(None),
            Dialect::Elm => State::Elm(Default::default()),
            Dialect::Erlang => State::Erlang(Default::default()),
            Dialect::Factor => State::Factor(Default::default()),
            Dialect::Forth => State::Forth(Default::default()),
            Dialect::Gss => State::Gss(gss::State::new(tab_width)),
            Dialect::Haskell => State::Haskell(Default::default()),
            Dialect::Haxe => State::Haxe(Default::default()),
            Dialect::Idl => State::Idl,
            Dialect::Julia => State::Julia(Default::default()),
            Dialect::Latex => State::Latex(Default::default()),
            Dialect::LiveScript => State::LiveScript(livescript::State::new(tab_width)),
            Dialect::Mbox => State::Mbox(Default::default()),
            Dialect::Mirc => State::Mirc(Default::default()),
            Dialect::Modelica => State::Modelica(Default::default()),
            Dialect::Mumps => State::Mumps(Default::default()),
            Dialect::Nginx => State::Nginx(Default::default()),
            Dialect::Oz => State::Oz(Default::default()),
            Dialect::Perl => State::Perl(Default::default()),
            Dialect::Pig | Dialect::Ecl => State::PigEcl(Default::default()),
            Dialect::Pug => State::Pug(Default::default()),
            Dialect::Puppet => State::Puppet(Default::default()),
            Dialect::Q => State::Q(Default::default()),
            Dialect::RpmSpec => State::RpmSpec(Default::default()),
            Dialect::Sas => State::Sas(Default::default()),
            Dialect::Sparql | Dialect::Turtle => State::Rdf(Default::default()),
            Dialect::Scheme => State::Scheme(Default::default()),
            Dialect::Sieve => State::Sieve(Default::default()),
            Dialect::Smalltalk => State::Smalltalk(Default::default()),
            Dialect::Stylus => State::Stylus(stylus::State::new(tab_width)),
            Dialect::Swift => State::Swift(Default::default()),
            Dialect::Tcl => State::Tcl(Default::default()),
            Dialect::Textile => State::Textile(Default::default()),
            Dialect::Ttcn | Dialect::TtcnCfg => State::Ttcn(Default::default()),
            Dialect::VbNet | Dialect::VbScript => State::Vb(Default::default()),
            Dialect::Velocity => State::Velocity(Default::default()),
            Dialect::WebIdl => State::WebIdl(Default::default()),
            Dialect::Wolfram => State::Wolfram(Default::default()),
            Dialect::XQuery => State::XQuery(Default::default()),
            Dialect::Yacas => State::Yacas(Default::default()),
            Dialect::Z80 => State::Z80(Default::default()),
        };
        Self { dialect, state }
    }

    pub(super) fn dialect(&self) -> Dialect {
        self.dialect
    }

    pub(super) fn leading_surrogate(&self) -> Option<Kind> {
        match &self.state {
            State::Haxe(state) => state.leading_surrogate(),
            State::Nginx(state) => state.leading_surrogate(),
            State::Sas(state) => state.leading_surrogate(),
            State::XQuery(state) => state.leading_surrogate(),
            _ => None,
        }
    }

    pub(super) fn starts_inside_scalar(&self) -> bool {
        match &self.state {
            State::Cobol(state) => state.starts_inside_scalar(),
            State::Crystal(state) => state.starts_inside_scalar(),
            State::Gss(state) => state.starts_inside_scalar(),
            State::Nginx(state) => state.starts_inside_scalar(),
            State::Sas(state) => state.starts_inside_scalar(),
            _ => false,
        }
    }

    pub(crate) fn checkpointable(&self) -> bool {
        match &self.state {
            State::CLike(state) => state.checkpointable(),
            State::Coffee(state) => state.checkpointable(),
            State::Crystal(state) => state.checkpointable(),
            State::Cython(state) => state.checkpointable(),
            State::Erlang(state) => state.checkpointable(),
            State::Gss(state) => state.checkpointable(),
            State::Haxe(state) => state.checkpointable(),
            State::Julia(state) => state.checkpointable(),
            State::Latex(state) => state.checkpointable(),
            State::Nginx(state) => state.checkpointable(),
            State::Perl(state) => state.checkpointable(),
            State::PigEcl(state) => state.checkpointable(),
            State::Pug(state) => state.checkpointable(),
            State::Scheme(state) => state.checkpointable(),
            State::Stylus(state) => state.checkpointable(),
            State::Swift(state) => state.checkpointable(),
            State::XQuery(state) => state.checkpointable(),
            State::Yacas(state) => state.checkpointable(),
            _ => true,
        }
    }

    pub(super) fn blank_line(&mut self) {
        match &mut self.state {
            State::Latex(state) => state.blank_line(),
            State::Mbox(state) => *state = Default::default(),
            State::Smalltalk(state) => state.blank_line(),
            State::Textile(state) => state.blank_line(),
            _ => {}
        }
    }

    pub(super) fn token(&mut self, c: &mut Cursor<'_>) -> Option<Kind> {
        self.token_at(c, None)
    }

    pub(super) fn token_at(
        &mut self,
        c: &mut Cursor<'_>,
        position: Option<(usize, usize)>,
    ) -> Option<Kind> {
        match &mut self.state {
            State::Apl => apl(c),
            State::Asn1(quote) => asn1::token(c, quote),
            State::Asterisk(state) => state.token(c),
            State::Brainfuck(comment) => brainfuck(c, comment),
            State::CLike(state) => state.token(c, None),
            State::Cobol(state) => state.token(c),
            State::Coffee(state) => state.token(c, position),
            State::CommonLisp(state) => state.token(c).0,
            State::Crystal(state) => state.token(c),
            State::Cython(state) => state.token(c, None, None, 2),
            State::D(state) => state.token(c).0,
            State::Dtd(state) => state.token(c),
            State::Dylan(state) => state.token(c),
            State::Eiffel(quote) => eiffel::token(c, quote),
            State::Elm(state) => state.token(c),
            State::Erlang(state) => state.token(c, position),
            State::Factor(state) => state.token(c),
            State::Forth(state) => state.token(c),
            State::Gss(state) => state.token(c, position),
            State::Haskell(state) => state.token(c),
            State::Haxe(state) => state.token(c, None),
            State::Idl => idl::token(c),
            State::Julia(state) => state.token(c),
            State::Latex(state) => state.token(c),
            State::LiveScript(state) => state.token(c, position),
            State::Mbox(state) => state.token(c),
            State::Mirc(state) => state.token(c),
            State::Modelica(state) => state.token(c),
            State::Mumps(state) => state.token(c),
            State::Nginx(state) => state.token(c),
            State::Oz(state) => state.token(c),
            State::Perl(state) => state.token(c),
            State::PigEcl(state) => state.token(c, self.dialect == Dialect::Ecl, position),
            State::Pug(state) => state.token(c),
            State::Puppet(state) => state.token(c),
            State::Q(state) => state.token(c),
            State::RpmSpec(state) => state.token(c),
            State::Sas(state) => state.token(c),
            State::Rdf(state) => state.token(self.dialect, c),
            State::Scheme(state) => state.token(c, None),
            State::Sieve(state) => state.token(c),
            State::Smalltalk(state) => state.token(c, position.map(|(_, indent)| indent)),
            State::Stylus(state) => state.token(c, position),
            State::Swift(state) => state.token(c),
            State::Tcl(state) => state.token(c),
            State::Textile(state) => state.token(c),
            State::Ttcn(state) => state.token(c, self.dialect == Dialect::TtcnCfg),
            State::Vb(state) => state.token(c, self.dialect == Dialect::VbScript),
            State::Velocity(state) => state.token(c),
            State::WebIdl(state) => state.token(c),
            State::Wolfram(state) => state.token(c),
            State::XQuery(state) => state.token(c),
            State::Yacas(state) => state.token(c),
            State::Z80(state) => state.token(c),
        }
    }

    pub(super) fn indent(&self, after: &str, unit: i32) -> Option<usize> {
        let column = match &self.state {
            State::Cobol(state) => state.indent(),
            State::Coffee(state) => state.indent(after),
            State::Crystal(state) => state.indent(after, unit),
            State::Erlang(state) => state.indent(after, unit)?,
            State::Julia(state) => state.indent(after, unit),
            State::LiveScript(state) => state.indent(),
            State::Gss(state) => state.indent(after, unit),
            State::Nginx(state) => state.indent(after, unit),
            State::Oz(state) => state.indent(after, unit),
            State::PigEcl(state) if self.dialect == Dialect::Ecl => state.indent(after, unit),
            State::Q(_) => 0,
            State::Smalltalk(state) => state.indent(after, unit),
            State::Stylus(state) => state.indent(after, unit),
            State::Vb(state) => state.indent(after, unit, self.dialect == Dialect::VbScript),
            State::Yacas(state) => state.indent(after, unit)?,
            _ => return None,
        };
        Some(column.max(0) as usize)
    }
}

fn brainfuck(c: &mut Cursor<'_>, comment: &mut bool) -> Option<Kind> {
    if whitespace(c) {
        return None;
    }
    if c.pos == 0 {
        *comment = false;
    }
    let ch = c.next()?;
    *comment |= !"><+-.,[]".contains(ch);
    let kind = if *comment {
        Kind::Comment
    } else {
        match ch {
            '[' | ']' => Kind::Bracket,
            '+' | '-' => Kind::Global,
            '<' | '>' => Kind::Atom,
            _ => Kind::Definition,
        }
    };
    if c.rest().is_empty() {
        *comment = false;
    }
    Some(kind)
}

fn apl(c: &mut Cursor<'_>) -> Option<Kind> {
    if whitespace(c) {
        return None;
    }
    let ch = c.next()?;
    Some(match ch {
        '"' | '\'' => {
            c.take(|v| v != ch);
            c.next();
            Kind::String
        }
        '[' | '{' | '(' | ']' | '}' | ')' => return None,
        '⍬' => Kind::Atom,
        '¯' | '0'..='9' => {
            c.take(|v| ascii_word(v) || v == '.');
            Kind::Number
        }
        '.' | '/' | '⌿' | '⍀' | '¨' | '⍣' | '←' => Kind::Operator,
        '⍝' | '#' => {
            c.end();
            Kind::Comment
        }
        '∘' if c.eat(".") => Kind::Property,
        v if "+−×÷⌈⌊∣⍳?⋆⍟○!⌹<≤=>≥≠≡≢∈⍷∪∩∼∨∧⍱⍲⍴,⍪⌽⊖⍉↑↓⊂⊃⌷⍋⍒⊤⊥⍕⍎⊣⊢".contains(v) => {
            Kind::Meta
        }
        _ => {
            c.take(|v| ascii_word(v) || v == '$');
            Kind::Global
        }
    })
}

fn ascii_word(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn ascii_word_prefix(text: &str) -> &str {
    let len = text.bytes().take_while(|&b| ascii_word(b as char)).count();
    &text[..len]
}

fn ascii_lower(text: &str) -> Cow<'_, str> {
    if text.bytes().any(|ch| ch.is_ascii_uppercase()) {
        Cow::Owned(text.to_ascii_lowercase())
    } else {
        Cow::Borrowed(text)
    }
}

fn line_end(ch: char) -> bool {
    matches!(ch, '\r' | '\n' | '\u{2028}' | '\u{2029}')
}

fn whitespace(c: &mut Cursor<'_>) -> bool {
    let from = c.pos;
    c.take(js_space);
    from != c.pos
}

fn quoted(c: &mut Cursor<'_>, quote: char) -> bool {
    let mut escaped = false;
    while let Some(ch) = c.next() {
        if ch == quote && !escaped {
            return true;
        }
        escaped = !escaped && ch == '\\';
    }
    false
}
