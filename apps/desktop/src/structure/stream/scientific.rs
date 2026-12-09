//! Fortran and Pascal stream rules from the CodeMirror legacy modes (MIT).
use super::{Cursor, Kind, Language, js_space};
use std::{collections::HashMap, sync::LazyLock};

#[derive(Clone, Copy, Default)]
pub(super) enum State {
    #[default]
    Code,
    Quote(char),
    Comment(&'static str),
}

struct Vocabulary(HashMap<&'static str, Kind>);

impl Vocabulary {
    fn new(keywords: &'static str, builtins: &'static str) -> Self {
        let mut entries = HashMap::new();
        for (words, kind) in [(builtins, Kind::Global), (keywords, Kind::Meta)] {
            entries.extend(words.split_ascii_whitespace().map(|word| (word, kind)));
        }
        Self(entries)
    }

    fn classify(&self, word: &str) -> Kind {
        let lookup = |key: &str| self.0.get(key).copied().unwrap_or(Kind::Word);
        if !word.is_ascii() {
            return lookup(&word.to_lowercase());
        }
        if !word.bytes().any(|b| b.is_ascii_uppercase()) {
            return lookup(word);
        }
        // Keep the common uppercase Fortran keyword lookup off the heap.
        let mut buffer = [0; 32];
        let Some(lower) = buffer.get_mut(..word.len()) else {
            return lookup(&word.to_ascii_lowercase());
        };
        lower.copy_from_slice(word.as_bytes());
        lower.make_ascii_lowercase();
        lookup(std::str::from_utf8(lower).expect("ASCII word"))
    }
}

static FORTRAN: LazyLock<Vocabulary> =
    LazyLock::new(|| Vocabulary::new(FORTRAN_KEYWORDS, FORTRAN_BUILTINS));
static PASCAL: LazyLock<Vocabulary> = LazyLock::new(|| Vocabulary::new(PASCAL_KEYWORDS, ""));

fn quoted(c: &mut Cursor<'_>, state: &mut State, delimiter: char) -> Kind {
    let mut escaped = false;
    while let Some(ch) = c.next() {
        if ch == delimiter && !escaped {
            *state = State::Code;
            return Kind::String;
        }
        escaped = ch == '\\' && !escaped;
    }
    if !escaped {
        *state = State::Code;
    }
    Kind::String
}

fn comment(c: &mut Cursor<'_>, state: &mut State, delimiter: &'static str) -> Kind {
    if let Some(end) = c.rest().find(delimiter) {
        c.pos += end + delimiter.len();
        *state = State::Code;
    } else {
        c.end();
    }
    Kind::Comment
}

pub(super) fn token(language: Language, c: &mut Cursor<'_>, state: &mut State) -> Option<Kind> {
    if c.peek().is_some_and(js_space) {
        c.take(js_space);
        return None;
    }
    match *state {
        State::Quote(delimiter) => return Some(quoted(c, state, delimiter)),
        State::Comment(delimiter) => return Some(comment(c, state, delimiter)),
        State::Code => {}
    }
    let start = c.pos;
    let ch = c.next()?;
    let pascal = language == Language::Pascal;
    if ch == '"' || ch == '\'' {
        *state = State::Quote(ch);
        return Some(quoted(c, state, ch));
    }
    if pascal && (ch == '{' || (ch == '(' && c.eat("*"))) {
        let end = if ch == '{' { "}" } else { "*)" };
        *state = State::Comment(end);
        return Some(comment(c, state, end));
    }
    if (!pascal && ch == '!') || (pascal && ch == '/' && c.eat("/")) {
        c.end();
        return Some(Kind::Comment);
    }
    if !pascal
        && ch == '.'
        && let Some(end) = c.rest().bytes().take(5).position(|b| b == b'.')
        && [
            "and", "or", "eq", "lt", "le", "gt", "ge", "ne", "not", "eqv", "neqv",
        ]
        .iter()
        .any(|op| c.rest()[..end].eq_ignore_ascii_case(op))
    {
        c.pos += end + 1;
        return Some(Kind::Operator);
    }
    if "[](),".contains(ch) || (pascal && ";:.".contains(ch)) {
        return None;
    }
    if ch.is_ascii_digit() {
        c.take(|v| v.is_ascii_alphanumeric() || v == '_' || v == '.');
        return Some(Kind::Number);
    }
    let operators = if pascal { "+-*&%=<>!?|/" } else { "+-*&=<>/:" };
    if operators.contains(ch) {
        c.take(|v| operators.contains(v));
        return Some(Kind::Operator);
    }
    c.take(|v| v.is_ascii_alphanumeric() || v == '_' || v == '$');
    let word = &c.line[start..c.pos];
    Some(if pascal && word.eq_ignore_ascii_case("null") {
        Kind::Atom
    } else if pascal {
        PASCAL.classify(word)
    } else {
        FORTRAN.classify(word)
    })
}

const FORTRAN_KEYWORDS: &str = "
abstract accept allocatable allocate array assign asynchronous backspace bind block byte call
case class close common contains continue cycle data deallocate decode deferred dimension do
elemental else encode end endif entry enumerator equivalence exit external extrinsic final
forall format function generic go goto if implicit import include inquire intent interface
intrinsic module namelist non_intrinsic non_overridable none nopass nullify open optional
options parameter pass pause pointer print private program protected public pure read recursive
result return rewind save select sequence stop subroutine target then to type use value
volatile where while write";

const FORTRAN_BUILTINS: &str = "
abort abs access achar acos adjustl adjustr aimag aint alarm all allocated alog amax amin amod
and anint any asin associated atan besj besjn besy besyn bit_size btest c_alert c_associated
c_backspace c_bool c_carriage_return c_char c_double c_double_complex c_f_pointer c_float
c_float_complex c_form_feed c_funloc c_funptr c_horizontal_tab c_int c_int16_t c_int32_t
c_int64_t c_int8_t c_int_fast16_t c_int_fast32_t c_int_fast64_t c_int_fast8_t c_int_least16_t
c_int_least32_t c_int_least64_t c_int_least8_t c_intmax_t c_intptr_t c_loc c_long c_long_double
c_long_double_complex c_long_long c_new_line c_null_char c_null_funptr c_null_ptr c_ptr c_short
c_signed_char c_size_t c_vertical_tab cabs ccos ceiling cexp char character chdir chmod clog
cmplx command_argument_count complex conjg cos cosh count cpu_time cshift csin csqrt ctime dabs
dacos dasin datan date_and_time dbesj dbesjn dbesy dbesyn dble dcos dcosh ddim derf derfc dexp
digits dim dint dlog dmax dmin dmod dnint dot_product double dprod dsign dsin dsinh dsqrt dtan
dtanh dtime eoshift epsilon erf erfc etime exit exp exponent extends_type_of fdate fget fgetc
float floor flush fnum fput fputc fraction fseek fstat ftell gerror get_command
get_command_argument get_environment_variable getarg getcwd getenv getgid getlog getpid getuid
gmtime hostnm huge iabs iachar iand iargc ibclr ibits ibset ichar idate idim idint idnint ieor
ierrno ifix imag imagpart index int integer ior irand is_iostat_end is_iostat_eor isatty ishft
ishftc isign iso_c_binding itime kill kind lbound len len_trim lge lgt link lle llt lnblnk loc
log logical long lshift lstat ltime matmul max maxexponent maxloc maxval mclock merge min
minexponent minloc minval mod modulo move_alloc mvbits nearest new_line nint not or pack perror
precision present product radix rand random_number random_seed range real realpart rename
repeat reshape rrspacing rshift same_type_as scale scan second selected_int_kind
selected_real_kind set_exponent shape short sign signal sin sinh sleep sngl spacing spread sqrt
srand stat sum symlnk system system_clock tan tanh time tiny transfer transpose trim ttynam
ubound umask unlink unpack verify xor zabs zcos zexp zlog zsin zsqrt";

const PASCAL_KEYWORDS: &str = "
absolute abstract alias and array as asm assembler begin bitpacked break case cdecl class const
constructor continue cppdecl cvar default deprecated destructor dispinterface div do downto
dynamic else end enumerator except experimental export exports external far far16 file
finalization finally for forward function generic goto helper if implementation implements in
index inherited initialization inline interface interrupt iocheck is label library local
message mod name near nil nodefault noreturn nostackframe not object of oldfpccall on operator
or otherwise out overload override packed pascal platform private procedure program property
protected public published raise read record register reintroduce repeat resourcestring result
safecall saveregisters self set shl shr softfloat specialize static stdcall stored strict
string then threadvar to try type unaligned unimplemented unit until uses var varargs virtual
while with write xor";
