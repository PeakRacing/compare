//! Syntect syntax rules through GPUI's public editor adapter. Text remains in
//! the editor rope; parsing and reuse of line checkpoints happen off the UI thread.

use std::{
    cell::RefCell,
    collections::HashMap,
    ops::Range,
    rc::{Rc, Weak},
    sync::{
        Arc, LazyLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use editor_rope::LineType;
use gpui_kit::{
    App, Context, Global, HighlightStyle, SharedString, Task, Window,
    base::input::{
        EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter,
        InputHighlighterFactory, Rope, RopeExt,
    },
};
use syntect::parsing::{ParseState, Scope, ScopeStack, ScopeStackOp, SyntaxReference, SyntaxSet};

use super::{delta::same_snapshot, display_workspace::fast_view_size};

const BLOCK_LINES: usize = 48;
const MAX_LINE_BYTES: usize = 16 * 1024;
const MAX_LINE_RUNS: usize = 512;
const MAX_SCOPE_DEPTH: usize = 128;
static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);
static NEXT_EDITOR: AtomicU64 = AtomicU64::new(0);

pub(super) fn factory(
    name: Option<Arc<str>>,
    tab_width: u8,
) -> (InputHighlighterFactory, Option<VisibleSyntax>) {
    let Some(name) = name else {
        return (Rc::new(|_| None), None);
    };
    let reader = VisibleSyntax::default();
    let active = reader.clone();
    let factory: InputHighlighterFactory = Rc::new(move |_| {
        let id = NEXT_EDITOR.fetch_add(1, Ordering::Relaxed);
        let state = Rc::new(RefCell::new(Queue::default()));
        *active.0.borrow_mut() = Some((id, Rc::downgrade(&state)));
        Some(Box::new(Highlighter {
            id,
            name: name.clone(),
            tab_width,
            state,
            generation: Arc::default(),
            task: None,
            worker: None,
        }) as Box<dyn InputHighlighter>)
    });
    (factory, Some(reader))
}

type ActiveHighlighter = Option<(u64, Weak<RefCell<Queue>>)>;

/// A drawing surface can read the editor's index without creating a second
/// parser or keeping the editor's highlighter alive after it is replaced.
#[derive(Clone, Default)]
pub(super) struct VisibleSyntax(Rc<RefCell<ActiveHighlighter>>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PaintStamp {
    owner: u64,
    generation: u64,
    through: usize,
}

pub(super) struct VisiblePaint {
    pub(super) stamp: PaintStamp,
    index: Rc<PaintIndex>,
}

impl VisibleSyntax {
    pub(super) fn paint(&self, text: &Rope) -> Option<VisiblePaint> {
        let (owner, queue) = self.0.borrow().clone()?;
        let queue = queue.upgrade()?;
        let queue = queue.borrow();
        if queue.paint_until == 0 || !same_snapshot(queue.text.as_ref()?, text) {
            return None;
        }
        let (generation, index) = queue.index.as_ref()?;
        index.syntax?;
        Some(VisiblePaint {
            stamp: PaintStamp {
                owner,
                generation: *generation,
                through: queue.paint_until,
            },
            index: index.clone(),
        })
    }
}

impl VisiblePaint {
    pub(super) fn styles(
        &self,
        range: Range<usize>,
        resolver: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        styles(Some(&self.index), range, self.stamp.through, resolver)
    }
}

struct Highlighter {
    id: u64,
    name: Arc<str>,
    tab_width: u8,
    state: Rc<RefCell<Queue>>,
    generation: Arc<AtomicU64>,
    task: Option<Task<()>>,
    worker: Option<async_channel::Sender<Command>>,
}

#[derive(Default)]
struct Queue {
    text: Option<Rope>,
    index: Option<(u64, Rc<PaintIndex>)>,
    unchanged: Unchanged,
    paint_until: usize,
    queued: bool,
    running: bool,
}

/// Lengths of byte-identical edges in the indexed and current snapshots.
#[derive(Default, Clone, Copy)]
struct Unchanged {
    prefix: usize,
    suffix: usize,
}

impl Unchanged {
    fn record(&mut self, edit: Option<InputEdit>, old_len: usize, new_len: usize) {
        if let Some(edit) = edit
            && edit.start_byte <= edit.old_end_byte
            && edit.start_byte <= edit.new_end_byte
            && edit.old_end_byte <= old_len
            && edit.new_end_byte <= new_len
            && old_len - edit.old_end_byte == new_len - edit.new_end_byte
        {
            self.prefix = self.prefix.min(edit.start_byte);
            self.suffix = self.suffix.min(old_len - edit.old_end_byte);
        } else {
            *self = Self::default();
        }
    }
}

impl Highlighter {
    fn enqueue<'a>(
        &mut self,
        edits: impl IntoIterator<Item = (Option<InputEdit>, &'a Rope)>,
        window: &mut Window,
        cx: &mut Context<EditorState>,
    ) {
        {
            let mut state = self.state.borrow_mut();
            let mut latest = None;
            let mut previous = state.text.as_ref();
            let mut unchanged = state.unchanged;
            for (edit, text) in edits {
                if previous.is_some_and(|old| same_snapshot(old, text)) {
                    continue;
                }
                unchanged.record(edit, previous.map_or(0, Rope::len), text.len());
                latest = Some(text);
                previous = latest;
            }
            let Some(text) = latest else { return };
            self.generation.fetch_add(1, Ordering::Relaxed);
            if fast_view_size(text.len(), text.lines_len()) {
                state.text = None;
                state.index = None;
                state.unchanged = Unchanged::default();
                state.paint_until = 0;
                state.queued = false;
                return;
            }
            // A match may depend on text later on the same line. Keep only
            // complete unchanged lines colored while the new result is pending.
            state.paint_until = text.line_start_offset(text.offset_to_point(unchanged.prefix).row);
            state.text = Some(text.clone());
            state.unchanged = unchanged;
            state.queued = true;
            if state.running {
                return;
            }
            state.running = true;
        }

        let state = self.state.clone();
        let generation = self.generation.clone();
        let name = self.name.clone();
        let tab_width = self.tab_width;
        let id = self.id;
        let worker = worker(id, cx);
        self.worker = Some(worker.clone());
        self.task = Some(cx.spawn_in(window, async move |editor, cx| {
            loop {
                let (text, base, unchanged, stamp) = {
                    let mut state = state.borrow_mut();
                    if !std::mem::take(&mut state.queued) {
                        state.running = false;
                        break;
                    }
                    (
                        state.text.as_ref().expect("queued syntax snapshot").clone(),
                        state.index.as_ref().map(|(stamp, _)| *stamp),
                        state.unchanged,
                        generation.load(Ordering::Relaxed),
                    )
                };
                let (reply, response) = async_channel::bounded(1);
                if worker
                    .try_send(Command::Parse(Request {
                        id,
                        name: name.clone(),
                        tab_width,
                        text,
                        base,
                        unchanged,
                        stamp,
                        generation: generation.clone(),
                        reply,
                    }))
                    .is_err()
                {
                    state.borrow_mut().running = false;
                    break;
                }

                if let Ok(Some(index)) = response.recv().await
                    && generation.load(Ordering::Relaxed) == stamp
                {
                    let len = index.len;
                    {
                        let mut state = state.borrow_mut();
                        state.index = Some((stamp, Rc::new(index)));
                        state.unchanged = Unchanged {
                            prefix: len,
                            suffix: len,
                        };
                        state.paint_until = len;
                    }
                    let _ = editor.update(cx, |_, cx| cx.notify());
                }
            }
        }));
    }
}

impl Drop for Highlighter {
    fn drop(&mut self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
        if let Some(worker) = &self.worker {
            let _ = worker.try_send(Command::Forget(self.id));
        }
    }
}

impl InputHighlighter for Highlighter {
    fn language(&self) -> SharedString {
        self.state
            .borrow()
            .index
            .as_ref()
            .and_then(|(_, index)| index.syntax)
            .map_or_else(|| "text".into(), |syntax| syntax.name().into())
    }

    fn update(
        &mut self,
        edit: Option<InputEdit>,
        text: &Rope,
        _: bool,
        window: &mut Window,
        cx: &mut Context<EditorState>,
    ) {
        self.enqueue([(edit, text)], window, cx);
    }

    fn update_batch(
        &mut self,
        edits: &[(InputEdit, Rope)],
        _: bool,
        window: &mut Window,
        cx: &mut Context<EditorState>,
    ) {
        self.enqueue(
            edits.iter().map(|(edit, text)| (Some(*edit), text)),
            window,
            cx,
        );
    }

    fn styles(
        &self,
        range: &Range<usize>,
        resolver: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let state = self.state.borrow();
        styles(
            state.index.as_ref().map(|(_, index)| index.as_ref()),
            range.clone(),
            state.paint_until,
            resolver,
        )
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        // Keep every diff row available to the comparison geometry.
        Vec::new()
    }
}

struct Request {
    id: u64,
    name: Arc<str>,
    tab_width: u8,
    text: Rope,
    base: Option<u64>,
    unchanged: Unchanged,
    stamp: u64,
    generation: Arc<AtomicU64>,
    reply: async_channel::Sender<Option<PaintIndex>>,
}

enum Command {
    Parse(Request),
    Forget(u64),
}

#[derive(Default)]
struct Workers([Option<Worker>; 2]);

impl Global for Workers {}

struct Worker {
    sender: async_channel::Sender<Command>,
    _task: Task<()>,
}

fn worker(id: u64, cx: &mut App) -> async_channel::Sender<Command> {
    // Syntect's Oniguruma capture state cannot cross threads. Each pane's
    // checkpoints stay on one of two shared workers; only ranges come back.
    let executor = cx.background_executor().scheduler_executor();
    let Workers(shards) = cx.default_global::<Workers>();
    let shard = id as usize % shards.len();
    shards[shard]
        .get_or_insert_with(|| {
            let (sender, incoming) = async_channel::unbounded();
            let task = executor.spawn_dedicated(move |_| work(incoming));
            Worker {
                sender,
                _task: task,
            }
        })
        .sender
        .clone()
}

async fn work(incoming: async_channel::Receiver<Command>) {
    let mut indexes = HashMap::<u64, Vec<(u64, Index)>>::new();
    while let Ok(command) = incoming.recv().await {
        match command {
            Command::Forget(id) => {
                indexes.remove(&id);
            }
            Command::Parse(request) => {
                let canceled = || request.generation.load(Ordering::Relaxed) != request.stamp;
                let mut result = None;
                if !canceled() {
                    let cache = indexes.entry(request.id).or_default();
                    // Keep the last accepted index as well as the new result.
                    // The UI may discard this result if an edit arrives first.
                    cache.retain(|(stamp, _)| Some(*stamp) == request.base);
                    let syntax =
                        detect_with_tab_width(&request.name, &request.text, request.tab_width);
                    if let Some(index) = build(
                        syntax,
                        &request.text,
                        cache.first().map(|(_, index)| index),
                        request.unchanged,
                        canceled,
                    ) && !canceled()
                    {
                        result = Some(index.paint());
                        cache.push((request.stamp, index));
                    }
                }
                let _ = request.reply.try_send(result);
            }
        }
    }
}

// CodeMirror assigns these names to an existing language, even without a
// shebang. Also keep the native editor's Bazel and shell dotfile aliases.
pub(super) fn language_alias(name: &str) -> Option<&'static str> {
    let (_, ext) = name.rsplit_once('.').unwrap_or(("", ""));
    if ["hbs", "handlebars", "vue"]
        .iter()
        .any(|alias| ext.eq_ignore_ascii_case(alias))
    {
        Some("html")
    } else if ["php", "php3", "php4", "php5", "php7", "phtml"]
        .iter()
        .any(|alias| ext.eq_ignore_ascii_case(alias))
    {
        Some("php")
    } else if ext.eq_ignore_ascii_case("build")
        || [
            "buck",
            "build",
            "build.bazel",
            "workspace",
            "workspace.bazel",
        ]
        .iter()
        .any(|alias| name.eq_ignore_ascii_case(alias))
    {
        Some("py")
    } else if ["PKGBUILD", ".bashrc", ".bash_profile", ".profile"]
        .iter()
        .any(|alias| name.eq_ignore_ascii_case(alias))
    {
        Some("sh")
    } else {
        None
    }
}

#[derive(Clone, Copy)]
enum Syntax {
    Ml(super::structure::MlDialect),
    Legacy(super::structure::LegacyDialect, u8),
    Gherkin,
    Hxml,
    Cypher,
    Msc(super::structure::MscDialect),
    Syntect(&'static SyntaxReference),
    Vhdl,
    AsciiArmor,
    NTriples,
    Kotlin,
    Clojure,
    R,
}

impl Syntax {
    fn name(self) -> &'static str {
        match self {
            Self::Ml(dialect) => dialect.name(),
            Self::Legacy(dialect, _) => dialect.name(),
            Self::Cypher => "Cypher",
            Self::Gherkin => "Gherkin",
            Self::Hxml => "HXML",
            Self::Msc(dialect) => dialect.name(),
            Self::Syntect(syntax) => &syntax.name,
            Self::Vhdl => "VHDL",
            Self::AsciiArmor => "ASCII Armor",
            Self::NTriples => "N-Triples",
            Self::Kotlin => "Kotlin",
            Self::Clojure => "Clojure",
            Self::R => "R",
        }
    }

    fn parser(self) -> LineParser {
        match self {
            Self::Ml(dialect) => LineParser::Ml(dialect, Default::default()),
            Self::Legacy(dialect, tab_width) => LineParser::Legacy(
                super::structure::LegacyLexer::new(dialect, usize::from(tab_width)),
            ),
            Self::Cypher => LineParser::Cypher,
            Self::Gherkin => LineParser::Gherkin(Default::default()),
            Self::Hxml => LineParser::Hxml(false),
            Self::Msc(dialect) => LineParser::Msc(dialect, Default::default()),
            Self::Syntect(syntax) => LineParser::Syntect(ParseState::new(syntax)),
            Self::Vhdl => LineParser::Vhdl,
            Self::AsciiArmor => LineParser::Interchange(Some(Default::default())),
            Self::NTriples => LineParser::Interchange(None),
            Self::Kotlin => LineParser::Kotlin(Default::default()),
            Self::Clojure => LineParser::Clojure(Default::default()),
            Self::R => LineParser::R(Default::default()),
        }
    }

    fn same(self, other: Self) -> bool {
        match (self, other) {
            (Self::Ml(a), Self::Ml(b)) => a == b,
            (Self::Legacy(a, width_a), Self::Legacy(b, width_b)) => {
                a == b && (!a.uses_lexical_tab_width() || width_a == width_b)
            }
            (Self::Msc(a), Self::Msc(b)) => a == b,
            (Self::Syntect(a), Self::Syntect(b)) => std::ptr::eq(a, b),
            (Self::Gherkin, Self::Gherkin)
            | (Self::Hxml, Self::Hxml)
            | (Self::Cypher, Self::Cypher)
            | (Self::Vhdl, Self::Vhdl)
            | (Self::Kotlin, Self::Kotlin)
            | (Self::Clojure, Self::Clojure)
            | (Self::R, Self::R)
            | (Self::AsciiArmor, Self::AsciiArmor)
            | (Self::NTriples, Self::NTriples) => true,
            _ => false,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
enum LineParser {
    Ml(super::structure::MlDialect, super::structure::MlState),
    Legacy(super::structure::LegacyLexer),
    Gherkin(super::structure::GherkinState),
    Hxml(bool),
    Cypher,
    Msc(super::structure::MscDialect, super::structure::MscState),
    Syntect(ParseState),
    Vhdl,
    Interchange(Option<super::structure::Armor>),
    Kotlin(super::structure::KotlinState),
    Clojure(super::structure::ClojureState),
    R(super::structure::RLexer),
}

impl LineParser {
    fn parse(&mut self, line: &str) -> Result<Vec<(usize, ScopeStackOp)>, ()> {
        let mut ops = Vec::new();
        let push = |range: Range<usize>, scope| {
            ops.push((range.start, ScopeStackOp::Push(scope)));
            ops.push((range.end, ScopeStackOp::Pop(1)));
        };
        match self {
            Self::Msc(dialect, state) => {
                super::structure::visit_msc_scopes(line, *dialect, state, push)
            }
            Self::Syntect(parser) => return parser.parse_line(line, &SYNTAXES).map_err(|_| ()),
            Self::Vhdl => super::structure::visit_vhdl_scopes(line, push),
            Self::Cypher => super::structure::visit_cypher_scopes(line, push),
            Self::Ml(dialect, state) => {
                super::structure::visit_ml_scopes(line, *dialect, state, push)
            }
            Self::Legacy(lexer) => super::structure::visit_legacy_scopes(line, lexer, push),
            Self::Gherkin(state) => super::structure::visit_gherkin_scopes(line, state, push),
            Self::Hxml(quoted) => super::structure::visit_hxml_scopes(line, quoted, push),
            Self::Kotlin(state) => super::structure::visit_kotlin_scopes(line, state, push),
            Self::Clojure(state) => super::structure::visit_clojure_scopes(line, state, push),
            Self::R(state) => super::structure::visit_r_scopes(line, state, push),
            Self::Interchange(armor) => {
                super::structure::visit_interchange_scopes(line, armor.as_mut(), push)
            }
        }
        Ok(ops)
    }
}

fn detect(name: &str, text: &Rope) -> Option<Syntax> {
    detect_with_tab_width(
        name,
        text,
        ccmp_config::native::TextPreferences::default().tab_width,
    )
}

fn detect_with_tab_width(name: &str, text: &Rope, tab_width: u8) -> Option<Syntax> {
    if let Some(dialect) = super::structure::LegacyDialect::for_filename(name) {
        return Some(Syntax::Legacy(dialect, tab_width));
    }
    if let Some((_, ext)) = name.rsplit_once('.') {
        if ext.eq_ignore_ascii_case("feature") {
            return Some(Syntax::Gherkin);
        }
        if ext.eq_ignore_ascii_case("hxml") {
            return Some(Syntax::Hxml);
        }
        if ext.eq_ignore_ascii_case("cyp") || ext.eq_ignore_ascii_case("cypher") {
            return Some(Syntax::Cypher);
        }
        if let Some(dialect) = super::structure::MlDialect::for_extension(ext) {
            return Some(Syntax::Ml(dialect));
        }
        if let Some(dialect) = super::structure::MscDialect::for_extension(ext) {
            return Some(Syntax::Msc(dialect));
        }
        if ext.eq_ignore_ascii_case("r") {
            return Some(Syntax::R);
        }
        if ["clj", "cljc", "cljx", "cljs", "edn"]
            .iter()
            .any(|name| ext.eq_ignore_ascii_case(name))
        {
            return Some(Syntax::Clojure);
        }
        if ext.eq_ignore_ascii_case("kt") || ext.eq_ignore_ascii_case("kts") {
            return Some(Syntax::Kotlin);
        }
        if ext.eq_ignore_ascii_case("vhd") || ext.eq_ignore_ascii_case("vhdl") {
            return Some(Syntax::Vhdl);
        }
        if ext.eq_ignore_ascii_case("svh") {
            return SYNTAXES.find_syntax_by_extension("sv").map(Syntax::Syntect);
        }
        if ["asc", "pgp", "sig"]
            .iter()
            .any(|name| ext.eq_ignore_ascii_case(name))
        {
            return Some(Syntax::AsciiArmor);
        }
        if ext.eq_ignore_ascii_case("nt") || ext.eq_ignore_ascii_case("nq") {
            return Some(Syntax::NTriples);
        }
    }
    detect_syntect(name, text).map(Syntax::Syntect)
}

fn detect_syntect(name: &str, text: &Rope) -> Option<&'static SyntaxReference> {
    // The desktop language loader uses C++ for these three suffixes.
    // Syntect's default for .h is Objective-C; .ino has no default.
    if let Some((_, ext)) = name.rsplit_once('.')
        && ["c", "h", "ino"]
            .iter()
            .any(|suffix| ext.eq_ignore_ascii_case(suffix))
    {
        return SYNTAXES.find_syntax_by_extension("cpp");
    }
    // Basenames like Makefile and Dockerfile are recognized as extensions by
    // the grammar set. Try the longest suffix before shorter ones.
    let mut token = name;
    loop {
        if let Some(syntax) = SYNTAXES.find_syntax_by_extension(token) {
            return (syntax.name != "Plain Text").then_some(syntax);
        }
        let Some((_, suffix)) = token.split_once('.') else {
            break;
        };
        token = suffix;
    }
    if let Some(syntax) =
        language_alias(name).and_then(|ext| SYNTAXES.find_syntax_by_extension(ext))
    {
        return Some(syntax);
    }
    let line = text.line(0, LineType::LF);
    if line.len() > 1024 {
        return None;
    }
    let line = line.to_string();
    (line.starts_with("#!") || line.contains("-*-"))
        .then(|| SYNTAXES.find_syntax_by_first_line(&line))
        .flatten()
        .filter(|syntax| syntax.name != "Plain Text")
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum EmbeddedWebLanguage {
    Script,
    Style,
    Php,
}

pub(super) fn embedded_web_languages(
    name: &str,
    text: &Rope,
    offsets: [usize; 2],
) -> Result<[Option<EmbeddedWebLanguage>; 2], ()> {
    // At EOF CodeMirror resolves the outer language of the document.
    let mut found = offsets.map(|at| {
        (at == text.len() && language_alias(name) == Some("php"))
            .then_some(EmbeddedWebLanguage::Php)
    });
    let [first, last] = offsets;
    let end = if last < text.len() {
        last + text.char(last).len_utf8()
    } else {
        last
    };
    visit_scopes(detect(name, text), text, first..end, |range, scopes| {
        if !offsets.iter().any(|at| range.contains(at)) {
            return;
        }
        let language = scopes.iter().rev().find_map(|scope| {
            let source = scope.build_string();
            if source.starts_with("punctuation.section.embedded.") && source.ends_with(".php") {
                return Some(EmbeddedWebLanguage::Php);
            }
            let language = source.split('.').nth(1)?;
            if !source.starts_with("source.") {
                return None;
            }
            match language {
                "js" | "jsx" | "ts" | "tsx" => Some(EmbeddedWebLanguage::Script),
                "css" | "scss" | "sass" => Some(EmbeddedWebLanguage::Style),
                "php" => Some(EmbeddedWebLanguage::Php),
                _ => None,
            }
        });
        for (i, at) in offsets.iter().enumerate() {
            if range.contains(at) {
                found[i] = language;
            }
        }
    })?;
    Ok(found)
}

const SCOPE_SCAN_BYTES: usize = 8 * 1024 * 1024;

/// Inspect lexical context for an explicit editor command, independently of
/// whether highlighting is enabled. Incomplete context is not safe to use
/// for embedded-language edits or bracket jumps.
fn visit_scopes(
    syntax: Option<Syntax>,
    text: &Rope,
    range: Range<usize>,
    mut visit: impl FnMut(Range<usize>, &[Scope]),
) -> Result<(), ()> {
    if range.is_empty() {
        return Ok(());
    }
    let Some(syntax) = syntax else {
        visit(range, &[]);
        return Ok(());
    };
    if range.end > SCOPE_SCAN_BYTES {
        return Err(());
    }
    let deadline = Instant::now() + Duration::from_millis(500);
    let mut parser = syntax.parser();
    let mut scopes = ScopeStack::new();
    let mut scratch = String::new();
    let mut offset = 0;
    for line in text.lines(LineType::LF) {
        if offset >= range.end {
            break;
        }
        if line.len() > MAX_LINE_BYTES || Instant::now() >= deadline {
            return Err(());
        }
        let mut chunks = line.chunks();
        let first = chunks.next().unwrap_or_default();
        let source = if first.len() == line.len() {
            first
        } else {
            scratch.clear();
            scratch.push_str(first);
            scratch.extend(chunks);
            &scratch
        };
        let mut start = offset;
        let mut emit = |from: usize, to: usize, scopes: &ScopeStack| {
            let clipped = from.max(range.start)..to.min(range.end);
            if clipped.start < clipped.end {
                visit(clipped, &scopes.scopes);
            }
        };
        for (at, op) in parser.parse(source)? {
            if !source.is_char_boundary(at) {
                return Err(());
            }
            let at = offset + at;
            emit(start, at, &scopes);
            if at >= range.end {
                return Ok(());
            }
            scopes.apply(&op).map_err(|_| ())?;
            if scopes.len() > MAX_SCOPE_DEPTH {
                return Err(());
            }
            start = at;
        }
        offset += line.len();
        emit(start, offset, &scopes);
    }
    Ok(())
}

const BRACKETS: [u8; 6] = *b"()[]{}";
const BRACKET_DISTANCE: usize = 10_000;

/// Resolve all heads against the same lexical snapshot. Only inspect the
/// union of their bounded windows, pairing each bracket once in its scope.
pub(super) fn matching_brackets(
    name: &str,
    text: &Rope,
    heads: &[usize],
    tab_width: u8,
) -> Vec<Option<usize>> {
    let mut queries = Vec::new();
    let mut results = vec![None; heads.len()];
    let mut partners = HashMap::new();
    let len = text.len_utf16();
    for (index, &head) in heads.iter().enumerate() {
        let kind = |at: usize| {
            (at < text.len() && text.is_char_boundary(at))
                .then(|| text.char(at))
                .filter(|c| c.is_ascii())
                .and_then(|c| BRACKETS.iter().position(|&b| b == c as u8))
                .map(|kind| (at, kind))
        };
        let previous = head.checked_sub(1).and_then(kind);
        let next = kind(head);
        let Some((at, _)) = previous
            .filter(|(_, k)| k % 2 == 1)
            .or(next.filter(|(_, k)| k % 2 == 0))
            .or(previous)
            .or(next)
        else {
            continue;
        };
        let unit = text.byte_to_utf16_idx(head);
        let bounds = unit.saturating_sub(BRACKET_DISTANCE)..(unit + BRACKET_DISTANCE).min(len);
        // The rope maps a UTF-16 position inside a surrogate pair to a
        // character boundary. Bracket bytes themselves are always ASCII.
        let window = text.utf16_to_byte_idx(bounds.start)..text.utf16_to_byte_idx(bounds.end);
        partners.insert(at, None);
        queries.push((window, index, at));
    }
    queries.sort_unstable_by_key(|(window, _, _)| window.start);
    let mut windows: Vec<Range<usize>> = Vec::new();
    for (window, _, _) in &queries {
        if let Some(last) = windows.last_mut()
            && window.start <= last.end
        {
            last.end = last.end.max(window.end);
        } else {
            windows.push(window.clone());
        }
    }
    let Some(span) = windows
        .first()
        .zip(windows.last())
        .map(|(a, b)| a.start..b.end)
    else {
        return results;
    };
    // The desktop editor removes its language extension in performance mode.
    // In that mode only the bounded caret windows need to be read.
    let syntax = if fast_view_size(text.len(), text.lines_len()) {
        None
    } else {
        detect_with_tab_width(name, text, tab_width)
    };
    let comment = Scope::new("comment").expect("static scope");
    let string = Scope::new("string").expect("static scope");
    let mut stacks: HashMap<Option<Scope>, Vec<usize>> = HashMap::new();
    let mut active = 0;
    let mut scanned_to = 0;
    let _ = visit_scopes(syntax, text, span, |range, scopes| {
        scanned_to = range.end;
        let context = scopes
            .iter()
            .rev()
            .copied()
            .find(|&s| comment.is_prefix_of(s) || string.is_prefix_of(s));
        while let Some(window) = windows.get(active) {
            if range.end <= window.start {
                break;
            }
            let from = range.start.max(window.start);
            let to = range.end.min(window.end);
            if from < to {
                let stack = stacks.entry(context).or_default();
                let mut offset = from;
                for part in text.slice(from..to).chunks() {
                    for (i, b) in part.bytes().enumerate() {
                        let at = offset + i;
                        match b {
                            b'(' | b'[' | b'{' => stack.push(at),
                            b')' | b']' | b'}' => {
                                if let Some(open) = stack.pop() {
                                    if let Some(end) = partners.get_mut(&open) {
                                        *end = Some(at);
                                    }
                                    if let Some(start) = partners.get_mut(&at) {
                                        *start = Some(open);
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    offset += part.len();
                }
            }
            if range.end < window.end {
                break;
            }
            active += 1;
            stacks.clear();
        }
    });
    for (window, index, at) in queries {
        if window.end <= scanned_to
            && let Some(other) = partners[&at].filter(|pos| window.contains(pos))
        {
            results[index] = Some(other + usize::from(at == heads[index]));
        }
    }
    results
}

struct Index {
    syntax: Option<Syntax>,
    len: usize,
    blocks: Vec<Block>,
}

impl Index {
    fn paint(&self) -> PaintIndex {
        PaintIndex {
            syntax: self.syntax,
            len: self.len,
            blocks: self
                .blocks
                .iter()
                .map(|block| PaintBlock {
                    start: block.start,
                    data: block.data.clone(),
                })
                .collect(),
        }
    }
}

#[derive(Clone)]
struct Block {
    start: usize,
    data: Arc<BlockData>,
    end_context: Rc<LexContext>,
}

impl Block {
    fn end(&self) -> usize {
        self.start + self.data.len
    }
}

struct BlockData {
    len: usize,
    runs: Vec<Run>,
}

struct PaintIndex {
    syntax: Option<Syntax>,
    len: usize,
    blocks: Vec<PaintBlock>,
}

struct PaintBlock {
    start: usize,
    data: Arc<BlockData>,
}

#[derive(Clone, PartialEq, Eq)]
struct LexContext {
    parser: LineParser,
    scopes: ScopeStack,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Run {
    start: u32,
    end: u32,
    class: u8,
}

fn build(
    syntax: Option<Syntax>,
    text: &Rope,
    base: Option<&Index>,
    unchanged: Unchanged,
    canceled: impl Fn() -> bool,
) -> Option<Index> {
    if canceled() {
        return None;
    }
    let mut index = Index {
        syntax,
        len: text.len(),
        blocks: Vec::new(),
    };
    let Some(syntax) = syntax else {
        return Some(index);
    };
    let initial = LexContext {
        parser: syntax.parser(),
        scopes: ScopeStack::new(),
    };
    let mut context = initial.clone();
    let mut offset = 0;
    let mut tail = &[][..];
    let mut tail_shift = 0;
    let mut tail_from = 0;
    let mut previous = &initial;
    if let Some(base) = base.filter(|base| base.syntax.is_some_and(|old| old.same(syntax))) {
        // Don't reuse the block ending exactly at the edit: an unterminated
        // last line can gain more content at that position.
        let prefix = base
            .blocks
            .partition_point(|block| block.end() < unchanged.prefix);
        index.blocks.extend_from_slice(&base.blocks[..prefix]);
        if let Some(block) = index.blocks.last() {
            offset = block.end();
            context = (*block.end_context).clone();
        }
        tail_from = base.len - unchanged.suffix;
        let first = base
            .blocks
            .partition_point(|block| block.start < tail_from)
            .max(prefix);
        tail = &base.blocks[first..];
        tail_shift = text.len() - unchanged.suffix;
        previous = first
            .checked_sub(1)
            .map_or(&initial, |i| &base.blocks[i].end_context);
    }

    let mut start = offset;
    let mut rows = 0;
    let mut runs = Vec::new();
    let mut class_cache = HashMap::new();
    let mut scratch = String::new();
    let start_row = text.byte_to_line_idx(offset, LineType::LF);
    for line in text.lines_at(start_row, LineType::LF) {
        if canceled() {
            return None;
        }
        let shifted = |block: &Block| tail_shift + (block.start - tail_from);
        while let Some((block, rest)) = tail.split_first() {
            if shifted(block) >= offset {
                break;
            }
            tail = rest;
            previous = &block.end_context;
        }
        if tail.first().is_some_and(|block| shifted(block) == offset) && context == *previous {
            push_block(&mut index, start, offset, &context, runs);
            index.blocks.extend(tail.iter().map(|block| Block {
                start: shifted(block),
                data: block.data.clone(),
                end_context: block.end_context.clone(),
            }));
            return Some(index);
        }
        if line.len() <= MAX_LINE_BYTES {
            let mut chunks = line.chunks();
            let first = chunks.next().unwrap_or_default();
            let source = if first.len() == line.len() {
                first
            } else {
                scratch.clear();
                scratch.push_str(first);
                scratch.extend(chunks);
                &scratch
            };
            if !parse_line(
                source,
                offset - start,
                &mut context,
                &mut runs,
                &mut class_cache,
            ) {
                context = initial.clone();
            }
        } else {
            // Avoid expensive rules on unusually long or minified lines.
            context = initial.clone();
        }
        offset += line.len();
        rows += 1;
        if rows >= BLOCK_LINES
            && !matches!(&context.parser, LineParser::Legacy(lexer) if !lexer.checkpointable())
        {
            push_block(
                &mut index,
                start,
                offset,
                &context,
                std::mem::take(&mut runs),
            );
            start = offset;
            rows = 0;
        }
    }
    push_block(&mut index, start, offset, &context, runs);
    Some(index)
}

fn push_block(index: &mut Index, start: usize, end: usize, context: &LexContext, runs: Vec<Run>) {
    if start < end {
        index.blocks.push(Block {
            start,
            end_context: Rc::new(context.clone()),
            data: Arc::new(BlockData {
                len: end - start,
                runs,
            }),
        });
    }
}

const CLASSES: &[(&str, Option<&str>)] = &[
    ("punctuation.definition.comment", None),
    ("punctuation.definition.string", None),
    ("comment", Some("comment")),
    ("constant.character.escape", Some("string.escape")),
    ("string.quoted.link.legacy", Some("link_uri")),
    ("string.regexp", Some("string.regex")),
    ("string", Some("string")),
    ("constant.numeric", Some("number")),
    ("constant.language.boolean", Some("boolean")),
    ("constant", Some("constant")),
    ("keyword.operator", Some("operator")),
    ("keyword", Some("keyword")),
    ("storage.modifier", Some("keyword")),
    ("storage.type", Some("keyword")),
    ("entity.name.function", Some("function")),
    ("support.function", Some("function")),
    ("entity.name.type", Some("type")),
    ("entity.name.class", Some("type")),
    ("entity.name.struct", Some("type")),
    ("support.type", Some("type")),
    ("entity.name.tag", Some("tag")),
    ("entity.other.attribute-name", Some("attribute")),
    ("variable.language", Some("variable.special")),
    ("variable.other.member", Some("property")),
    ("variable.other.property", Some("property")),
    ("variable", Some("variable")),
    ("markup.heading", Some("title")),
    ("entity.name.section", Some("title")),
    ("markup.bold", Some("emphasis.strong")),
    ("markup.italic", Some("emphasis")),
    ("markup.underline.link", Some("link_uri")),
    ("markup.raw", Some("text.literal")),
    ("markup.inserted", Some("text.literal")),
    ("markup.deleted", Some("keyword")),
    ("invalid.illegal.asciiarmor", Some("punctuation.special")),
    ("invalid.illegal.legacy", Some("punctuation.special")),
];

static SCOPE_CLASSES: LazyLock<Vec<Scope>> = LazyLock::new(|| {
    CLASSES
        .iter()
        .map(|(scope, _)| Scope::new(scope).expect("static scope"))
        .collect()
});

fn parse_line(
    source: &str,
    base: usize,
    context: &mut LexContext,
    runs: &mut Vec<Run>,
    class_cache: &mut HashMap<Scope, Option<u8>>,
) -> bool {
    let Ok(ops) = context.parser.parse(source) else {
        return false;
    };
    let mark = runs.len();
    let mut start = 0;
    // Append this line atomically, so a malformed scope sequence leaves no
    // half-colored line. Merging runs is limited to the current line.
    let mut append = |end, scopes: &ScopeStack| {
        if end > start
            && runs.len() - mark < MAX_LINE_RUNS
            && let Some(class) = scopes.scopes.iter().rev().find_map(|scope| {
                *class_cache.entry(*scope).or_insert_with(|| {
                    SCOPE_CLASSES
                        .iter()
                        .position(|prefix| prefix.is_prefix_of(*scope))
                        .and_then(|i| CLASSES[i].1.map(|_| i as u8))
                })
            })
        {
            let run = Run {
                start: (base + start) as u32,
                end: (base + end) as u32,
                class,
            };
            if runs.len() > mark
                && let Some(prev) = runs.last_mut()
                && prev.end == run.start
                && prev.class == run.class
            {
                prev.end = run.end;
            } else {
                runs.push(run);
            }
        }
        start = end;
    };
    for (at, op) in ops {
        if !source.is_char_boundary(at) {
            runs.truncate(mark);
            return false;
        }
        append(at, &context.scopes);
        if context.scopes.apply(&op).is_err() || context.scopes.len() > MAX_SCOPE_DEPTH {
            runs.truncate(mark);
            return false;
        }
    }
    append(source.len(), &context.scopes);
    true
}

fn styles(
    index: Option<&PaintIndex>,
    range: Range<usize>,
    paint_until: usize,
    resolver: &dyn HighlightStyleResolver,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut styles = Vec::new();
    let mut cursor = range.start;
    let limit = range.end.min(paint_until);
    if let Some(index) = index.filter(|_| cursor < limit) {
        let blocks = &index.blocks[index
            .blocks
            .partition_point(|block| block.start + block.data.len <= cursor)..];
        let mut palette = [None; CLASSES.len()];
        for block in blocks.iter().take_while(|block| block.start < limit) {
            let runs = &block.data.runs;
            for run in &runs[runs.partition_point(|run| block.start + run.end as usize <= cursor)..]
            {
                let start = (block.start + run.start as usize).max(cursor);
                if start >= limit {
                    break;
                }
                let end = (block.start + run.end as usize).min(limit);
                let class = run.class as usize;
                let style = palette[class]
                    .get_or_insert_with(|| CLASSES[class].1.and_then(|name| resolver.style(name)));
                let Some(style) = *style else { continue };
                if cursor < start {
                    styles.push((cursor..start, HighlightStyle::default()));
                }
                styles.push((start..end, style));
                cursor = end;
            }
        }
    }
    if cursor < range.end {
        styles.push((cursor..range.end, HighlightStyle::default()));
    }
    styles
}

#[cfg(test)]
mod tests {
    #[test]
    fn batched_brackets_keep_each_utf16_distance_limit_and_skip_gaps() {
        let text = format!("({}){}[🧪]", "🧪".repeat(5000), " ".repeat(30000));
        let close = text.find(')').unwrap();
        let open = text.find('[').unwrap();
        let rope = super::Rope::from(text.as_str());
        assert_eq!(
            super::matching_brackets("plain.txt", &rope, &[0, close + 1, open, text.len(), 1], 4),
            [None, None, Some(text.len()), Some(open), None]
        );
    }
    use super::*;
    use gpui_kit::component::highlighter::HighlightTheme;

    fn index(name: &str, text: &Rope) -> Index {
        build(detect(name, text), text, None, Unchanged::default(), || {
            false
        })
        .unwrap()
    }

    fn runs(index: &Index) -> Vec<(Range<usize>, &'static str)> {
        index
            .blocks
            .iter()
            .flat_map(|block| {
                block.data.runs.iter().map(move |run| {
                    (
                        block.start + run.start as usize..block.start + run.end as usize,
                        CLASSES[run.class as usize].1.unwrap(),
                    )
                })
            })
            .collect()
    }

    #[test]
    fn recognizes_common_extensions_special_names_and_shebangs() {
        let blank = Rope::from("");
        for name in [
            "左.RS",
            "code.C",
            "code.cpp",
            "code.py",
            "code.lua",
            "page.tsx",
            "数据.json",
            "Cargo.toml",
            "Makefile",
            "Dockerfile",
            "CMakeLists.txt",
            "config.yaml",
            "readme.md",
            "test.ps1",
            "PKGBUILD",
            "BUCK",
            "library.BUILD",
            "entry.hbs",
            "entry.handlebars",
        ] {
            assert!(detect(name, &blank).is_some(), "missing rules for {name}");
        }
        assert!(detect("notes.txt", &blank).is_none());
        assert!(detect("unrecognized.format", &blank).is_none());
        let shell = Rope::from("#!/usr/bin/env bash\nprintf '%s' 中文\n");
        assert!(detect("script", &shell).is_some());
        let powershell = Rope::from("$x = '中文' # comment\n");
        let tokens = runs(&index("test.ps1", &powershell));
        assert!(tokens.iter().any(|(_, style)| *style == "string"));
        assert!(tokens.iter().any(|(_, style)| *style == "comment"));
    }

    #[test]
    fn headers_and_arduino_sketches_highlight_the_same_tokens_as_cpp() {
        let text = Rope::from("// 传感器🧪\ntemplate<class T> T read(T value) { return value; }");
        let expected = runs(&index("board.cpp", &text));
        assert!(!expected.is_empty());
        for name in ["pins.h", "测量.INO", "sample.c", "driver.config.H"] {
            assert_eq!(detect(name, &text).unwrap().name(), "C++", "{name}");
            assert_eq!(runs(&index(name, &text)), expected, "{name}");
        }
    }

    #[test]
    fn ml_dialects_preserve_their_keywords_and_ignore_quoted_brackets() {
        let source =
            "(let x = {| raw ) |} (* outer (* nested ) *) *) int signature List // tail\n)";
        let rope = Rope::from(source);
        for (file, int, signature, list) in [
            ("source.ML", "type", "variable", "function"),
            ("source.FS", "function", "variable", "function"),
            ("source.SML", "function", "keyword", "variable"),
        ] {
            let actual = runs(&index(file, &rope));
            for (word, class) in [
                ("let", "keyword"),
                ("int", int),
                ("signature", signature),
                ("List", list),
                ("{| raw ) |}", "string"),
                ("(* outer (* nested ) *) *)", "comment"),
            ] {
                let at = source.find(word).unwrap();
                assert!(
                    actual.contains(&(at..at + word.len(), class)),
                    "{file} {word}: {actual:?}"
                );
            }
            let comment = source.find("//").unwrap()..source.find('\n').unwrap();
            assert_eq!(actual.contains(&(comment, "comment")), file != "source.ML");
            assert_eq!(
                matching_brackets(file, &rope, &[0], 4),
                [Some(source.len())]
            );
        }
        assert_eq!(detect("public.sig", &rope).unwrap().name(), "ASCII Armor");
    }

    #[test]
    fn localized_feature_steps_and_hxml_multiline_arguments_keep_their_scopes() {
        let feature = "@登录\n功能: 登录\n 场景大纲: 输入\n  假如 用户 <账户>\n  那么 \"完成\"";
        let hxml = "-Dflag=1\n-lib 'first\n#comment\nsecond'\n--next";
        for (name, doc, spans) in [
            (
                "login.FEATURE",
                feature,
                &[
                    ("@登录", "tag"),
                    ("功能:", "keyword"),
                    (" 场景大纲:", "keyword"),
                    ("  假如", "keyword"),
                    ("<账户>", "variable"),
                    ("\"完成\"", "string"),
                ][..],
            ),
            (
                "app.HXML",
                hxml,
                &[
                    ("-Dflag", "keyword"),
                    ("'first", "string"),
                    ("#comment", "comment"),
                    ("second'", "string"),
                    ("--next", "keyword"),
                ][..],
            ),
        ] {
            let actual = runs(&index(name, &Rope::from(doc)));
            for &(token, class) in spans {
                let at = doc.find(token).unwrap();
                assert!(
                    actual.iter().any(|(range, kind)| *kind == class
                        && range.contains(&at)
                        && range.end >= at + token.len()),
                    "{name} {token}: {actual:?}"
                );
            }
        }
    }

    #[test]
    fn long_hxml_option_does_not_open_a_string_past_the_desktop_token_limit() {
        for (width, expected) in [(9_999, "tail'"), (10_000, "'")] {
            let doc = format!("{}🧪'before\n#header\ntail'", "x".repeat(width));
            let actual = runs(&index("build.hxml", &Rope::from(doc.as_str())));
            assert!(
                actual.contains(&(doc.len() - expected.len()..doc.len(), "string")),
                "{actual:?}"
            );
        }
        let doc =
            "Feature: X\nScenario: Q\n Given text\n \"\"\"\n A\u{2028}\"\"\"\n Then \"after\"";
        let at = doc.find(" Then ").unwrap();
        assert!(runs(&index("test.feature", &Rope::from(doc))).contains(&(at..at + 6, "keyword")));
    }

    #[test]
    fn cypher_labels_builtins_and_quoted_brackets_use_query_scopes() {
        let source = "MATCH (n:User {key: '})'}) RETURN count(n) // )";
        let rope = Rope::from(source);
        for name in ["query.cyp", "query.CYPHER"] {
            let actual = runs(&index(name, &rope));
            for (text, class) in [
                ("MATCH", "keyword"),
                ("n:User", "constant"),
                ("count", "function"),
                ("'})'", "string"),
                ("// )", "comment"),
            ] {
                let at = source.find(text).unwrap();
                assert!(
                    actual.contains(&(at..at + text.len(), class)),
                    "{name} {text}: {actual:?}"
                );
            }
            assert_eq!(
                matching_brackets(name, &rope, &[source.find('(').unwrap()], 4),
                [Some(source.find(" RETURN").unwrap())]
            );
        }
    }

    #[test]
    fn chart_dialects_color_arrows_and_apply_their_own_attribute_rules() {
        let text = "msc { left -> right [title=\"}中文\",label=auto]; /* } */ }";
        let rope = Rope::from(text);
        for (name, title, label, auto) in [
            ("test.MSC", false, true, false),
            ("test.mscin", false, true, false),
            ("test.MSCGEN", false, true, false),
            ("test.xu", true, true, true),
            ("test.msgenny", false, false, true),
        ] {
            let tokens = runs(&index(name, &rope));
            let has = |needle: &str, style| {
                let at = text.find(needle).unwrap();
                tokens.contains(&(at..at + needle.len(), style))
            };
            assert!(has("->", "keyword"), "{name} {tokens:?}");
            assert_eq!(has("title", "attribute"), title, "{name}");
            assert_eq!(has("label", "attribute"), label, "{name}");
            assert_eq!(has("auto", "variable"), auto, "{name}");
            assert_eq!(
                matching_brackets(name, &rope, &[text.find('{').unwrap()], 4),
                [Some(text.len())],
                "{name}"
            );
        }
    }

    #[test]
    fn armor_and_rdf_paint_the_same_lexical_units_used_for_navigation() {
        for (name, source, expected) in [
            (
                "密钥.SIG",
                "-----BEGIN T-----\nHint: 中文\n\nZm8=?\n-----END T-----",
                vec![
                    ("-----BEGIN T-----", "tag"),
                    ("Hint:", "constant"),
                    (" 中文", "string"),
                    ("?", "punctuation.special"),
                    ("-----END T-----", "tag"),
                ],
            ),
            (
                "数据.NQ",
                "<urn:s#片段> <p> \"字🧪\"@zh .",
                vec![
                    ("<urn:s", "variable"),
                    ("#片段", "link_uri"),
                    ("\"字🧪\"@zh ", "string"),
                ],
            ),
        ] {
            let actual = runs(&index(name, &Rope::from(source)));
            for (token, style) in expected {
                let start = source.find(token).unwrap();
                assert!(
                    actual.contains(&(start..start + token.len(), style)),
                    "{name} {token}: {actual:?}"
                );
            }
        }
    }

    #[test]
    fn large_code_bracket_jumps_use_the_desktop_performance_mode() {
        // With a language, the string's closing paren is skipped. With the
        // language disabled, CodeMirror jumps to the first closing paren.
        let tail = r#"(")" x)"#;
        assert_eq!(
            matching_brackets("sample.clj", &Rope::from(tail), &[0], 4),
            [Some(7)]
        );
        for prefix in ["x\n".repeat(99_999), " ".repeat(10 * 1024 * 1024) + "\n"] {
            let at = prefix.len();
            let rope = Rope::from((prefix + tail).as_str());
            assert_eq!(
                matching_brackets("sample.clj", &rope, &[at, at + 3], 4),
                [Some(at + 3), Some(at)]
            );
        }
    }

    #[test]
    fn r_bracket_navigation_keeps_backticks_escapes_and_quoted_text_separate() {
        let text = Rope::from(r#"(f(`a)b`, "x)", y))"#);
        for name in ["model.R", "model.r"] {
            assert_eq!(
                matching_brackets(name, &text, &[0, 2, 5, 12, 18, 19], 4),
                [Some(19), Some(18), None, None, Some(2), Some(0)]
            );
        }
        let escapes = Rope::from(r#"(f("a\)b(", 2))"#);
        assert_eq!(
            matching_brackets("escaped.R", &escapes, &[0, 6, 8, 14], 4),
            [Some(15), None, None, Some(2)]
        );
    }

    #[test]
    fn clojure_dialects_share_reader_forms_and_bracket_boundaries() {
        // A character literal and a quoted string have distinct CodeMirror token types.
        let mixed = Rope::from(r#"(str \( "text)" \))"#);
        assert_eq!(
            matching_brackets("chars.edn", &mixed, &[0, 6, 13, 17], 4),
            [Some(19), Some(18), None, Some(7)]
        );
        let source = "(defn run [] (call \"中文🧪)\" \\) 1/2)) ; end";
        let rope = Rope::from(source);
        for name in [
            "form.CLJ",
            "form.cljc",
            "form.cljs",
            "form.cljx",
            "data.edn",
        ] {
            let actual = runs(&index(name, &rope));
            for (value, class) in [
                ("defn", "keyword"),
                ("1/2", "number"),
                ("; end", "comment"),
                ("\\)", "string"),
            ] {
                let start = source.find(value).unwrap();
                assert!(
                    actual.contains(&(start..start + value.len(), class)),
                    "{name} {value}: {actual:?}"
                );
            }
            assert_eq!(
                matching_brackets(name, &rope, &[0], 4),
                [Some(source.rfind(')').unwrap() + 1)]
            );
        }
    }

    #[test]
    fn kotlin_names_nested_comments_and_brackets_use_one_lexer() {
        let source = "fun f(arg: Int) { /* outer /* ) */ note\n end */ println(\"中🧪)\") }";
        let rope = Rope::from(source);
        for name in ["app.KT", "build.gradle.kts"] {
            let actual = runs(&index(name, &rope));
            for (value, class) in [
                ("fun", "keyword"),
                ("Int", "type"),
                ("/* outer /* ) */ note", "comment"),
                ("end */", "comment"),
                ("\"中🧪)\"", "string"),
            ] {
                let start = source.find(value).unwrap();
                assert!(
                    actual.contains(&(start..start + value.len(), class)),
                    "{name}: {actual:?}"
                );
            }
            assert_eq!(
                matching_brackets(name, &rope, &[source.rfind('(').unwrap()], 4),
                [Some(source.rfind(')').unwrap() + 1)]
            );
        }
    }

    #[test]
    fn legacy_modes_paint_operators_types_and_multiline_literals() {
        for (file, source, expected) in [
            (
                "shape.APL",
                "n←⍳3 ⍝ 中文🧪",
                &[
                    ("←", "operator"),
                    ("⍳", "function"),
                    ("⍝ 中文🧪", "comment"),
                ][..],
            ),
            (
                "data.asn1",
                "Code ::= [APPLICATION 1] INTEGER",
                &[("APPLICATION", "type"), ("INTEGER", "keyword")],
            ),
            (
                "run.bf",
                "++ [>.<] 中文🧪",
                &[("++", "keyword"), ("中文🧪", "comment")],
            ),
            (
                "read.lisp",
                "(defun f () #| 🧪\n|# \"值\")",
                &[
                    ("defun", "keyword"),
                    ("|#", "comment"),
                    ("\"值\"", "string"),
                ],
            ),
            (
                "test.fth",
                "VARIABLE count\nCOUNT IF",
                &[
                    ("VARIABLE count", "function"),
                    ("COUNT ", "variable"),
                    ("IF", "keyword"),
                ],
            ),
            (
                "graph.rq",
                "SELECT ?汉字 WHERE { ?汉字 :p \"x\n  值\" }",
                &[
                    ("SELECT", "keyword"),
                    ("?汉字", "variable"),
                    ("值\"", "string"),
                ],
            ),
            (
                "graph.ttl",
                "@prefix ex: <urn:x> .\nex:s a ex:t",
                &[("ex", "variable.special"), ("<urn:x>", "constant")],
            ),
            (
                "window.webidl",
                "interface App {\n  /* 中文🧪\n     ) */ attribute DOMString name;\n}",
                &[
                    ("App", "function"),
                    ("DOMString", "type"),
                    (") */", "comment"),
                ],
            ),
        ] {
            let actual = runs(&index(file, &Rope::from(source)));
            for &(token, class) in expected {
                let start = source.find(token).unwrap();
                assert!(
                    actual.iter().any(|(r, s)| r.start <= start
                        && r.end >= start + token.len()
                        && *s == class),
                    "{file} {token}: {actual:?}"
                );
            }
        }
    }

    #[test]
    fn document_and_source_modes_color_their_own_tokens() {
        for (file, name, source, expected) in [
            (
                "book.DTD",
                "DTD",
                "<!ELEMENT title (#PCDATA)>",
                &[
                    ("<!ELEMENT", "keyword"),
                    ("title", "tag"),
                    ("#PCDATA", "constant"),
                ][..],
            ),
            (
                "main.hs",
                "Haskell",
                "module Main where\nf = pure \"值\" {- 注释🧪 -}",
                &[
                    ("module", "keyword"),
                    ("pure", "function"),
                    ("\"值\"", "string"),
                    ("{- 注释🧪 -}", "comment"),
                ],
            ),
            (
                "paper.LTX",
                "LaTeX",
                "\\usepackage{amsmath}\n$$x^2\n\nplain",
                &[
                    ("\\usepackage", "tag"),
                    ("amsmath", "constant"),
                    ("x", "variable.special"),
                    ("2", "number"),
                ],
            ),
            (
                "mail.mbox",
                "Mbox",
                "From alpha@example.test Monday\nSubject: 中文🧪\nTo: <alpha@example.test>\n\nX-Custom: text",
                &[
                    ("alpha@example.test", "link_uri"),
                    ("中文🧪", "title"),
                    ("<alpha@example.test>", "link_uri"),
                ],
            ),
            (
                "app.spec",
                "RPM Spec",
                "Name: foo\n%if 3 > 1\n%attr(0755,root,root) # comment",
                &[("Name:", "title"), ("%if", "keyword"), ("0755", "number")],
            ),
            (
                "model.m",
                "Mathematica",
                "Out[3] := #1 + 16^^ff\n(* 注释🧪 *)",
                &[
                    ("Out[3]", "constant"),
                    ("#1", "constant"),
                    ("16^^ff", "number"),
                ],
            ),
            (
                "boot.Z80",
                "Z80",
                "  ld a, $17\n  jr NZ, start\n  .db \"字节🧪\"",
                &[
                    ("ld", "keyword"),
                    ("$17", "number"),
                    ("NZ", "variable.special"),
                    ("\"字节🧪\"", "string"),
                ],
            ),
        ] {
            let rope = Rope::from(source);
            let syntax = index(file, &rope);
            assert_eq!(syntax.syntax.unwrap().name(), name);
            let actual = runs(&syntax);
            for &(word, class) in expected {
                let start = source.find(word).unwrap();
                assert!(
                    actual.iter().any(|(r, s)| r.start <= start
                        && r.end >= start + word.len()
                        && *s == class),
                    "{file} {word}: {actual:?}"
                );
            }
            if file == "paper.LTX" || file == "mail.mbox" {
                let start = source.rfind("\n\n").unwrap() + 2;
                assert!(actual.iter().all(|(r, _)| r.end <= start));
            }
        }
    }

    #[test]
    fn source_modes_paint_definitions_members_and_nested_comments() {
        for (filename, source, expected) in [
            (
                "test.D",
                "@safe unittest { int count = 0xff; /+ 注释🧪 +/ }",
                &[
                    ("@safe", "attribute"),
                    ("unittest", "keyword"),
                    ("0xff", "number"),
                    ("/+ 注释🧪 +/", "comment"),
                ][..],
            ),
            (
                "point.mo",
                "model Point\n  Real x = sin(1.25e-2);\nend Point;",
                &[
                    ("model", "keyword"),
                    ("Real", "constant"),
                    ("sin", "function"),
                    ("1.25e-2", "number"),
                ],
            ),
            (
                "test.swift",
                "@main struct Preview { /* 外层 /* 内层 */ 🧪 */ let value = item.field }",
                &[
                    ("@main", "attribute"),
                    ("Preview", "function"),
                    ("/* 外层 /* 内层 */ 🧪 */", "comment"),
                    (".field", "property"),
                ],
            ),
            (
                "defs.PXD",
                "@cython.cfunc\ncdef class Thing:\n  def get(self):\n    return f\"数值 {self.value}\"",
                &[
                    ("@cython", "attribute"),
                    ("Thing", "function"),
                    ("数值 ", "string"),
                    ("self", "variable.special"),
                    ("value", "property"),
                ],
            ),
            (
                "sample.SCM",
                "(define value #x2a) #;[nil]\n|| (list \"中文\")",
                &[
                    ("define", "function"),
                    ("#x2a", "number"),
                    ("#;[nil]", "comment"),
                    ("\"中文\"", "string"),
                ],
            ),
            (
                "reply.SIV",
                "if size :over 5M {\n  vacation text: # header\n中文🧪\n.\n;\n}",
                &[
                    ("if", "keyword"),
                    (":over", "operator"),
                    ("5M", "number"),
                    ("# header", "comment"),
                    ("中文🧪", "string"),
                ],
            ),
            (
                "format.FACTOR",
                "USING: kernel sequences ;\n: render ( x -- y )\n  0xfa u\"内容🧪\" ;",
                &[
                    ("USING:", "keyword"),
                    ("sequences", "tag"),
                    ("render", "function"),
                    ("0xfa", "number"),
                    ("u\"内容🧪\"", "string"),
                ],
            ),
            (
                "document.XQM",
                "return <p role=\"primary\">{fn:doc() => 1.2E-3}</p> <?meta?>",
                &[
                    ("return", "keyword"),
                    ("<p", "tag"),
                    ("role", "attribute"),
                    ("\"primary\"", "string"),
                    ("fn:doc", "function"),
                    ("1.2E-3", "constant"),
                    ("<?meta?>", "tag"),
                ],
            ),
            (
                "checker.TTCN3",
                "module Checker { @try { const octetstring data := 'ff'H; } }",
                &[
                    ("module", "keyword"),
                    ("@try", "keyword"),
                    ("octetstring", "type"),
                    ("'ff'H", "string"),
                ],
            ),
            (
                "logging.CFG",
                "[LOGGING]\nLogFile := \"运行日志\"\nBeginTestCase := \"prepare\"",
                &[
                    ("[LOGGING]", "number"),
                    ("LogFile", "keyword"),
                    ("BeginTestCase", "keyword"),
                    ("\"prepare\"", "string"),
                ],
            ),
            (
                "project.TCL",
                "set result $::app::name\n#* 中文\n完成 *#",
                &[
                    ("set", "keyword"),
                    ("$::app::name", "function"),
                    ("#* 中文", "comment"),
                    ("完成 *#", "comment"),
                ],
            ),
            (
                "panel.HX",
                "class Panel {\n  function render(arg:String) { var value = arg.label; }\n}",
                &[
                    ("render", "function"),
                    ("String", "type"),
                    ("value", "function"),
                    ("label", "property"),
                ],
            ),
            (
                "message.dart",
                "@meta.immutable\nString label(Item item) => \"值 🧪 ${item.name}\";\n/* outer /* nested */ end */",
                &[
                    ("@meta.immutable", "attribute"),
                    ("String", "function"),
                    ("Item", "type"),
                    ("值 🧪 ", "string"),
                    ("/* outer /* nested */ end */", "comment"),
                ],
            ),
            (
                "render.SCALA",
                "object Render {\n  def paint(value: String) = \"\"\"中文🧪\n内容\"\"\"\n}",
                &[
                    ("Render", "function"),
                    ("paint", "function"),
                    ("String", "type"),
                    ("\"\"\"中文🧪", "string"),
                    ("内容\"\"\"", "string"),
                ],
            ),
            (
                "plugin.NUT",
                "#define BUILD 2\nfunction setup() { local enabled = true; return 1.5; }",
                &[
                    ("#define BUILD 2", "attribute"),
                    ("setup", "function"),
                    ("enabled", "function"),
                    ("true", "constant"),
                    ("1.5", "number"),
                ],
            ),
            (
                "bridge.MM",
                "@interface Bridge : NSObject\n@end\nauto raw = u8R\"id(中文🧪\nid)id\";",
                &[
                    ("@interface", "keyword"),
                    ("Bridge", "function"),
                    ("u8R\"id(中文🧪", "string"),
                    ("id)id\"", "string"),
                ],
            ),
            (
                "EXTENSIONS.CONF",
                "[incoming]\nexten => _X.,1,NoOp(${CALLERID(num)})",
                &[
                    ("[incoming]", "title"),
                    ("=>", "emphasis.strong"),
                    ("NoOp", "function"),
                    ("${CALLERID(num)}", "variable.special"),
                ],
            ),
            (
                "example.CPY",
                "000100     DISPLAY \"中文🧪\".\n000200* 注释🧪",
                &[
                    ("000100", "function"),
                    ("DISPLAY", "keyword"),
                    ("\"中文🧪\"", "string"),
                    ("* 注释🧪", "comment"),
                ],
            ),
            (
                "transform.ecl",
                "#OPTION(\"trace\", 1);\nEXPORT dataset := DATASET([], { INTEGER4 id; STRING12 label });",
                &[
                    ("#OPTION", "attribute"),
                    ("EXPORT", "keyword"),
                    ("INTEGER4", "type"),
                    ("STRING12", "type"),
                ],
            ),
            (
                "node.e",
                "class ITEM_NODE\nfeature\n  value := 0b101\n  Result := \"中文 %\" literal\"",
                &[
                    ("class", "keyword"),
                    ("ITEM_NODE", "tag"),
                    ("0b101", "number"),
                    ("\"中文 %\" literal\"", "string"),
                ],
            ),
            (
                "Main.ELM",
                "module Main exposing (view)\nrender = {- 外层 {- inner -} -} Just 0x2a",
                &[
                    ("Main", "type"),
                    ("render", "function"),
                    ("{- 外层 {- inner -} -}", "comment"),
                    ("0x2a", "number"),
                ],
            ),
            (
                "routine.MPS",
                "START(x) set place=$piece(x,1) ; 中文🧪",
                &[
                    ("START", "tag"),
                    ("set", "keyword"),
                    ("$piece", "function"),
                    ("; 中文🧪", "comment"),
                ],
            ),
            (
                "score.pig",
                "raw = LOAD 'rows.txt' AS (name:chararray); total = SUM(raw);",
                &[
                    ("LOAD", "keyword"),
                    ("'rows.txt'", "punctuation.special"),
                    ("chararray", "type"),
                    ("SUM", "function"),
                ],
            ),
            (
                "trades.Q",
                "select price from trades where sym=\u{60}item / 中文🧪",
                &[
                    ("select", "keyword"),
                    ("\u{60}item", "function"),
                    ("/ 中文🧪", "comment"),
                ],
            ),
            (
                "counter.ST",
                "[ | temp | temp := self value. \"中文🧪\" ^#label ]",
                &[
                    ("temp", "variable"),
                    ("self", "keyword"),
                    ("\"中文🧪\"", "comment"),
                    ("#label", "string"),
                ],
            ),
            (
                "content.VTL",
                "#set($title = \"中文🧪 $item.name\")\n#[[ $raw ]]#",
                &[
                    ("#set", "keyword"),
                    ("\"中文🧪 ", "string"),
                    ("$item.name", "function"),
                    ("#[[ $raw ]]#", "attribute"),
                ],
            ),
            (
                "series.YS",
                "未知🧪 10 # Rule(f, x_pattern) True x+1.2e-3;",
                &[
                    ("未知🧪", "punctuation.special"),
                    ("10 #", "keyword"),
                    ("Rule", "function"),
                    ("x_pattern", "variable.special"),
                    ("1.2e-3", "number"),
                ],
            ),
            (
                "sample.ERL",
                "-spec count(Value) -> integer().\ncount(Value) when is_atom(Value) -> erlang:put(?MODULE, Value).",
                &[
                    ("-spec", "function"),
                    ("count", "tag"),
                    ("when", "keyword"),
                    ("is_atom", "function"),
                    ("?MODULE", "function"),
                ],
            ),
            (
                "layout.jl",
                "function Shapes.paint(values::Vector{Tuple{Int,String}})\n  #= 深层 #= nested =# end =#\n  @inline render(:arrow, values[end:1])\nend",
                &[
                    ("paint", "function"),
                    ("::Vector{Tuple{Int,String}}", "function"),
                    ("#= 深层 #= nested =# end =#", "comment"),
                    ("@inline", "attribute"),
                    (":arrow", "function"),
                ],
            ),
            (
                "script.PL",
                "my $doc = <<PAYLOAD;\n中文🧪\nPAYLOAD\n$text =~ s/old/new/g;\nreturn $^X;",
                &[
                    ("my", "function"),
                    ("<<PAYLOAD;", "string"),
                    ("中文🧪", "string"),
                    ("s/old/new/g", "string"),
                    ("$^X", "function"),
                ],
            ),
            (
                "model.intr",
                "define class <point>\n  slot value = #xFA;\nend;\nvalue :+1",
                &[
                    ("define", "function"),
                    ("<point>", "tag"),
                    ("slot", "keyword"),
                    ("#xFA", "number"),
                    (":+", "operator"),
                ],
            ),
            (
                "account.OZ",
                "class Model\n  meth init\n    fun {Show X} ~0Xab end\n  end\nend",
                &[
                    ("Model", "type"),
                    ("init", "function"),
                    ("Show", "function"),
                    ("~0Xab", "number"),
                ],
            ),
            (
                "startup.MRC",
                "alias welcome { echo $chan %name }\n;(( raw 中文🧪\n))  ; echo done",
                &[
                    ("alias", "keyword"),
                    ("$chan", "keyword"),
                    ("%name", "string"),
                    (";(( raw 中文🧪", "attribute"),
                ],
            ),
            (
                "image.pro",
                "PRO view\n  PRINT, \"中文🧪, \"\"image\"\"\", -1.25d-3\nEND ; done",
                &[
                    ("PRO", "keyword"),
                    ("PRINT", "function"),
                    ("\"中文🧪, \"\"image\"\"\"", "string"),
                    ("-1.25d-3", "number"),
                    ("; done", "comment"),
                ],
            ),
            (
                "site.PP",
                "class demo::web {\n  include demo::basic\n  package { \"curl\": ensure => \"中文🧪 $user\", }\n}",
                &[
                    ("demo::web", "function"),
                    ("demo::basic", "function"),
                    ("ensure", "tag"),
                    ("$user", "variable.special"),
                ],
            ),
            (
                "render.COFFEE",
                "class Panel\n  constructor: (@title) ->\n    \"中文🧪\"\n  ### comment\n  end ###",
                &[
                    ("class", "keyword"),
                    ("@title", "property"),
                    ("->", "operator"),
                    ("\"中文🧪\"", "string"),
                    ("end ###", "comment"),
                ],
            ),
            (
                "item.cr",
                "@[AlwaysInline]\nstruct Item\n  def get(value)\n    \"#{value.name}\"\n  end\nend",
                &[
                    ("@[", "attribute"),
                    ("AlwaysInline", "tag"),
                    ("struct", "keyword"),
                    ("Item", "function"),
                    ("get", "function"),
                    ("#{", "attribute"),
                    ("name", "property"),
                ],
            ),
            (
                "example.ls",
                "square = (n) -> n * n\ntext = \"中文🧪 #{square 2}\"\nregexp = // ^value (\\d+) //g",
                &[
                    ("->", "operator"),
                    ("\"中文🧪 #{square 2}\"", "string"),
                    ("// ^value (\\d+) //g", "string.regex"),
                ],
            ),
            (
                "report.SAS",
                "%macro summary(data);\n  set &data;\n  label = \"中文🧪\";\n/* preliminary\n   report */",
                &[
                    ("%macro", "function"),
                    ("summary", "variable.special"),
                    ("\"中文🧪\"", "string"),
                    ("report */", "comment"),
                ],
            ),
            (
                "view.VB",
                "Public Function Render() As String\n  Return \"中文🧪\"\nEnd Function",
                &[
                    ("Public", "keyword"),
                    ("Return", "keyword"),
                    ("\"中文🧪\"", "string"),
                ],
            ),
            (
                "check.VBS",
                "Option Explicit\nIf ready Then\n  MsgBox \"中文🧪\"\nEnd If\nRem 说明",
                &[
                    ("Option Explicit", "keyword"),
                    ("MsgBox", "function"),
                    ("\"中文🧪\"", "string"),
                    ("Rem 说明", "comment"),
                ],
            ),
            (
                "style.GSS",
                "@def PRIMARY #036;\n.badge { color: #036; background: url(\"图标.svg\"); }",
                &[
                    ("@def", "function"),
                    ("PRIMARY", "tag"),
                    (".badge", "keyword"),
                    ("color", "property"),
                    ("\"图标.svg\"", "string"),
                ],
            ),
            (
                "theme.styl",
                ".badge\n  border-radius 4px\n  content \"中文🧪\"\n  // 备注",
                &[
                    (".badge", "keyword"),
                    ("border-radius", "property"),
                    ("4px", "number"),
                    ("\"中文🧪\"", "string"),
                    ("// 备注", "comment"),
                ],
            ),
            (
                "guide.TEXTILE",
                "h2. Intro\n\nA *bold* and _italic_ item at @place@.\n\n\"Guide\":/chapter",
                &[
                    ("h2.", "title"),
                    ("*bold*", "emphasis.strong"),
                    ("_italic_", "emphasis"),
                    ("@place@", "text.literal"),
                    ("\"Guide\":/chapter", "link_uri"),
                ],
            ),
            (
                "panel.JADE",
                "div.card(class=item.kind)= item.title\n  - const note = \"中文🧪\"",
                &[
                    ("div", "tag"),
                    (".card", "type"),
                    ("class", "attribute"),
                    ("kind", "property"),
                    ("title", "property"),
                    ("\"中文🧪\"", "string"),
                ],
            ),
            (
                "NGINX/sites/site.CONF",
                "server {\n  proxy_set_header Host \"中文🧪\";\n  # note\n}",
                &[
                    ("server", "keyword"),
                    ("proxy_set_header", "keyword"),
                    ("\"中文🧪\"", "string"),
                    ("# note", "comment"),
                ],
            ),
        ] {
            let actual = runs(&index(filename, &Rope::from(source)));
            for &(token, style) in expected {
                let start = source.find(token).unwrap();
                assert!(
                    actual.iter().any(|(span, class)| {
                        span.start <= start && span.end >= start + token.len() && *class == style
                    }),
                    "{filename} {token}: {actual:?}"
                );
            }
        }
    }

    #[test]
    fn cython_tab_width_reclassifies_an_inconsistent_indent_without_changing_text() {
        let source = "if test:\n  if flag:\n    keep()\n\t '甲''乙'";
        let text = Rope::from(source);
        let start = source.find("'甲'").unwrap();
        let wide = index("tabs.pyx", &text);
        assert!(runs(&wide).contains(&(start..source.len(), "string")));
        let narrow = build(
            detect_with_tab_width("tabs.pyx", &text, 2),
            &text,
            Some(&wide),
            Unchanged {
                prefix: text.len(),
                suffix: text.len(),
            },
            || false,
        )
        .unwrap();
        let styles = runs(&narrow);
        assert!(styles.contains(&(start..start + "'甲'".len(), "punctuation.special")));
        assert!(styles.contains(&(start + "'甲'".len()..source.len(), "string")));
    }

    #[test]
    fn hardware_sources_highlight_and_vhdl_brackets_respect_strings_and_comments() {
        let source = "SIGNAL 数据 : integer := 12; -- 注释🙂\ncall(\")\", x);";
        let rope = Rope::from(source);
        for filename in ["顶层.VHD", "top.vhdl"] {
            let tokens = runs(&index(filename, &rope));
            for (token, expected) in [
                ("SIGNAL", "keyword"),
                ("12", "number"),
                ("-- 注释🙂", "comment"),
                ("\")\"", "string"),
            ] {
                let start = source.find(token).unwrap();
                assert!(
                    tokens.contains(&(start..start + token.len(), expected)),
                    "{filename}: {token}"
                );
            }
            assert_eq!(
                matching_brackets(filename, &rope, &[source.find('(').unwrap()], 4),
                [Some(source.rfind(')').unwrap() + 1)]
            );
        }
        let rtl = Rope::from("module top; // note\nendmodule");
        for filename in ["top.v", "top.sv", "header.SVH"] {
            assert!(
                runs(&index(filename, &rtl))
                    .iter()
                    .any(|(_, style)| *style == "comment"),
                "{filename}"
            );
        }
    }

    #[test]
    fn paint_covers_unicode_and_uses_the_current_theme() {
        let text = "fn main() {\n    let s = \"中文🙂\"; // 注释\n}";
        let rope = Rope::from(text);
        let index = index("test.rs", &rope);
        let tokens = runs(&index);
        for name in ["keyword", "function", "string", "comment"] {
            assert!(
                tokens.iter().any(|(_, style)| *style == name),
                "missing {name}"
            );
        }
        let start = text.find('文').unwrap();
        let end = text.find("//").unwrap() + 2;
        let light = HighlightTheme::default_light();
        let dark = HighlightTheme::default_dark();
        let index = index.paint();
        let paints = styles(Some(&index), start..end, text.len(), light.as_ref());
        let night = styles(Some(&index), start..end, text.len(), dark.as_ref());
        assert_eq!(paints.first().unwrap().0.start, start);
        assert_eq!(paints.last().unwrap().0.end, end);
        assert!(paints.iter().any(|(_, style)| style.color.is_some()));
        assert_ne!(paints, night);
        for (range, _) in &paints {
            assert!(text.is_char_boundary(range.start) && text.is_char_boundary(range.end));
        }
        assert!(paints.windows(2).all(|p| p[0].0.end == p[1].0.start));
        assert_eq!(
            styles(Some(&index), start..end, start, light.as_ref()),
            vec![(start..end, HighlightStyle::default())]
        );
    }

    #[test]
    fn reuses_unchanged_blocks_after_multi_edit_and_reparses_multiline_context() {
        let original = "let x = 42;\n".repeat(BLOCK_LINES * 6);
        let before = Rope::from(original.as_str());
        let base = index("test.rs", &before);
        let from = before.line_start_offset(BLOCK_LINES + 7);
        let close = before.line_start_offset(BLOCK_LINES * 3 + 2);
        let mut edited = original;
        // Apply in reverse order, as a multi-cursor transaction would. The
        // intervening formerly unstyled identifiers are now in a comment.
        let mut unchanged = Unchanged {
            prefix: before.len(),
            suffix: before.len(),
        };
        for (at, insert) in [(close, "*/\n"), (from, "/* 中文🙂\n")] {
            let old_len = edited.len();
            edited.insert_str(at, insert);
            unchanged.record(
                Some(InputEdit {
                    start_byte: at,
                    old_end_byte: at,
                    new_end_byte: at + insert.len(),
                    start_position: before.offset_to_point(at),
                    old_end_position: before.offset_to_point(at),
                    new_end_position: before.offset_to_point(at),
                }),
                old_len,
                edited.len(),
            );
        }
        let after = Rope::from(edited.as_str());
        let incremental = build(base.syntax, &after, Some(&base), unchanged, || false).unwrap();
        assert_eq!(runs(&incremental), runs(&index("test.rs", &after)));
        assert!(Arc::ptr_eq(
            &base.blocks[0].data,
            &incremental.blocks[0].data
        ));
        assert!(Arc::ptr_eq(
            &base.blocks.last().unwrap().data,
            &incremental.blocks.last().unwrap().data
        ));
        let middle = after.line_start_offset(BLOCK_LINES * 2);
        assert!(
            runs(&incremental)
                .iter()
                .any(|(range, style)| range.contains(&middle) && *style == "comment")
        );
    }

    #[test]
    fn appending_to_unterminated_final_line_and_canceling_a_scan() {
        let before = Rope::from("let s = \"中文");
        let old = index("test.rs", &before);
        let after = Rope::from("let s = \"中文🙂\"; // end");
        let updated = build(
            old.syntax,
            &after,
            Some(&old),
            Unchanged {
                prefix: before.len(),
                suffix: 0,
            },
            || false,
        )
        .unwrap();
        assert_eq!(runs(&updated), runs(&index("test.rs", &after)));
        assert!(!Arc::ptr_eq(&old.blocks[0].data, &updated.blocks[0].data));

        let many = Rope::from("let x = 42;\n".repeat(BLOCK_LINES * 3).as_str());
        let lines = std::cell::Cell::new(0);
        assert!(
            build(old.syntax, &many, None, Unchanged::default(), || {
                lines.set(lines.get() + 1);
                lines.get() >= BLOCK_LINES + 3
            })
            .is_none()
        );
    }

    #[gpui_test_core::test]
    async fn worker_reuses_last_accepted_snapshot_and_ignores_canceled_work(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        let id = NEXT_EDITOR.fetch_add(1, Ordering::Relaxed);
        let worker = cx.update(|cx| worker(id, cx));
        let generation = Arc::new(AtomicU64::new(1));
        let body = "let value = 1;\n".repeat(BLOCK_LINES * 4);
        let at = body.find('1').unwrap();
        let submit = |stamp, base, value| {
            let (reply, response) = async_channel::bounded(1);
            let mut text = body.clone();
            text.replace_range(at..at + 1, value);
            let unchanged = Unchanged {
                prefix: at,
                suffix: body.len() - at - 1,
            };
            assert!(
                worker
                    .try_send(Command::Parse(Request {
                        id,
                        name: "main.rs".into(),
                        tab_width: 4,
                        text: Rope::from(text.as_str()),
                        base,
                        unchanged,
                        stamp,
                        generation: generation.clone(),
                        reply,
                    }))
                    .is_ok()
            );
            response
        };
        let accepted = submit(1, None, "1").recv().await.unwrap().unwrap();
        generation.store(2, Ordering::Relaxed);
        assert!(submit(1, Some(1), "2").recv().await.unwrap().is_none());
        assert!(submit(2, Some(1), "2").recv().await.unwrap().is_some());

        // The second result was produced but the UI still uses version 1.
        generation.store(3, Ordering::Relaxed);
        let latest = submit(3, Some(1), "300").recv().await.unwrap().unwrap();
        assert_eq!(latest.len, accepted.len + 2);
        assert!(Arc::ptr_eq(
            &latest.blocks.last().unwrap().data,
            &accepted.blocks.last().unwrap().data
        ));
        assert!(worker.try_send(Command::Forget(id)).is_ok());
    }
}
