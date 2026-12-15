//! On-demand concrete syntax navigation, independent of syntax coloring.

use std::{
    ops::{ControlFlow, Range},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use ccmp_service::{DocMeta, DocumentVersion, Utf8Edit};
use gpui_kit::{
    component::input::{InputEdit as EditorEdit, Rope},
    *,
};
use tree_sitter::{InputEdit, Language, Node, ParseOptions, Parser, Point, Tree};

use super::{Side, Workspace, delta::same_snapshot, display_workspace, geometry};

mod html;
mod html_overlay;
mod indent;
mod markdown;
pub(super) use markdown::paste::LinkDestination;
pub(super) mod markdown_edit;
pub(crate) mod newline;
mod php;
mod sql;
mod stream;
pub(super) mod word_context;
pub(crate) use stream::{
    Armor, ClojureState, GherkinState, KotlinState, LegacyDialect, LegacyLexer, MlDialect, MlState,
    MscDialect, MscState, RLexer, visit_clojure_scopes, visit_cypher_scopes, visit_gherkin_scopes,
    visit_hxml_scopes, visit_interchange_scopes, visit_kotlin_scopes, visit_legacy_scopes,
    visit_ml_scopes, visit_msc_scopes, visit_r_scopes, visit_vhdl_scopes,
};
mod stylesheet;
pub(super) mod tag_input;
mod template;
pub(super) use html::{HtmlCommentLanguage, html_comment_languages};
pub(super) use indent::manual as manual_indent;

const MAX_STEPS: usize = 32;
const PARSE_SLICE: Duration = Duration::from_millis(20);
const PARSE_LIMIT: Duration = Duration::from_secs(3);
const TIME_LIMIT: Duration = Duration::from_millis(250);
const MAX_CACHED_EDITS: usize = 64;
const MAX_CACHED_EDIT_BYTES: usize = 256 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Action)]
#[action(namespace = ccmp_native, no_json)]
pub(super) enum Command {
    Parent,
    Left,
    Right,
    SelectLeft,
    SelectRight,
    Indent,
}

pub(super) fn bind_keys(cx: &mut App) {
    let [parent, left, right, select_left, select_right] = if cfg!(target_os = "macos") {
        [
            "cmd-i",
            "ctrl-left",
            "ctrl-right",
            "ctrl-shift-left",
            "ctrl-shift-right",
        ]
    } else {
        [
            "ctrl-i",
            "alt-left",
            "alt-right",
            "alt-shift-left",
            "alt-shift-right",
        ]
    };
    let editor = Some("NativeComparison > (Input && mode == editor)");
    cx.bind_keys([
        KeyBinding::new(parent, Command::Parent, editor),
        KeyBinding::new(left, Command::Left, editor),
        KeyBinding::new(right, Command::Right, editor),
        KeyBinding::new(select_left, Command::SelectLeft, editor),
        KeyBinding::new(select_right, Command::SelectRight, editor),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-alt-\\"
            } else {
                "ctrl-alt-\\"
            },
            Command::Indent,
            editor,
        ),
    ]);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Grammar {
    Bash,
    COrCpp,
    Cpp,
    Css,
    Less,
    Sass,
    Scss,
    Go,
    Html,
    Vue,
    Java,
    JavaScript,
    Jinja,
    Json,
    JsonLd,
    Liquid,
    Lua,
    Markdown,
    Php,
    Python,
    Rust,
    Sql(sql::Dialect),
    Toml,
    TypeScript,
    Tsx,
    Wast,
    Xml,
    Yaml,
}

impl Grammar {
    fn is_javascript(self) -> bool {
        matches!(self, Self::JavaScript | Self::TypeScript | Self::Tsx)
    }

    fn for_name(name: &str) -> Option<Self> {
        use Grammar::*;
        let name = name.to_ascii_lowercase();
        if name.ends_with(".vue") {
            return Some(Vue);
        }
        let ext = super::syntax::language_alias(&name)
            .or_else(|| name.rsplit_once('.').map(|(_, ext)| ext));
        Some(match ext {
            Some("bash" | "sh" | "ksh") => Bash,
            Some("c" | "h") => COrCpp,
            Some("c++" | "cc" | "cpp" | "cxx" | "h++" | "hh" | "hpp" | "hxx" | "ino") => Cpp,
            Some("css") => Css,
            Some("less") => Less,
            Some("sass") => Sass,
            Some("scss") => Scss,
            Some("go") => Go,
            Some("html" | "htm") => Html,
            Some("java") => Java,
            Some("cjs" | "js" | "jsx" | "mjs") => JavaScript,
            Some("json" | "map") => Json,
            Some("jsonld") => JsonLd,
            Some("jinja" | "jinja2" | "j2") => Jinja,
            Some("liquid") => Liquid,
            Some("lua") => Lua,
            Some("markdown" | "md" | "mkd") => Markdown,
            Some("php") => Php,
            Some("bzl" | "py" | "pyw") => Python,
            Some("rs") => Rust,
            Some("sql") => Sql(sql::Dialect::Standard),
            Some("cql") => Sql(sql::Dialect::Cassandra),
            Some("pls") => Sql(sql::Dialect::PlSql),
            Some("toml") => Toml,
            Some("cts" | "mts" | "ts") => TypeScript,
            Some("tsx") => Tsx,
            Some("wat" | "wast") => Wast,
            Some("svg" | "xml" | "xsd" | "xsl") => Xml,
            Some("yaml" | "yml") => Yaml,
            _ => return None,
        })
    }

    fn language(self) -> Language {
        use Grammar::*;
        match self {
            Bash => tree_sitter_bash::LANGUAGE.into(),
            COrCpp | Cpp => tree_sitter_cpp::LANGUAGE.into(),
            Css => tree_sitter_css::LANGUAGE.into(),
            Less => tree_sitter_less::language(),
            Sass => {
                unsafe extern "C" {
                    fn tree_sitter_sass() -> *const ();
                }
                // Static language descriptor from sass-syntax/parser.c.
                unsafe { tree_sitter_language::LanguageFn::from_raw(tree_sitter_sass) }.into()
            }
            Scss => tree_sitter_scss::language(),
            Go => tree_sitter_go::LANGUAGE.into(),
            Html | Vue => tree_sitter_html::LANGUAGE.into(),
            Java => tree_sitter_java::LANGUAGE.into(),
            JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            Jinja | Liquid => {
                unsafe extern "C" {
                    fn tree_sitter_jinja() -> *const ();
                    fn tree_sitter_liquid() -> *const ();
                }
                let language = if self == Jinja {
                    tree_sitter_jinja
                } else {
                    tree_sitter_liquid
                };
                // Each linked grammar exports an immutable Tree-sitter descriptor.
                unsafe { tree_sitter_language::LanguageFn::from_raw(language) }.into()
            }
            Json | JsonLd => tree_sitter_json::LANGUAGE.into(),
            Lua => tree_sitter_lua::LANGUAGE.into(),
            Markdown => tree_sitter_md::LANGUAGE.into(),
            Php => tree_sitter_php::LANGUAGE_PHP.into(),
            Python => tree_sitter_python::LANGUAGE.into(),
            Rust => tree_sitter_rust::LANGUAGE.into(),
            Sql(dialect) => dialect.language(),
            Toml => tree_sitter_toml_ng::LANGUAGE.into(),
            TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Wast => {
                unsafe extern "C" {
                    fn tree_sitter_ccmp_wast() -> *const ();
                }
                // tree-sitter generate emits this immutable language descriptor.
                unsafe { tree_sitter_language::LanguageFn::from_raw(tree_sitter_ccmp_wast) }.into()
            }
            Xml => tree_sitter_xml::LANGUAGE_XML.into(),
            Yaml => tree_sitter_yaml::LANGUAGE.into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Selection {
    pub(super) anchor: usize,
    pub(super) head: usize,
}

impl Selection {
    pub(super) fn forward(range: Range<usize>) -> Self {
        Self {
            anchor: range.start,
            head: range.end,
        }
    }

    pub(super) fn range(self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }
}

// The editor coalesces touching selections. Do the same between queued
// commands, retaining the original active cursor and each remaining head.
pub(super) fn coalesce(primary: Selection, others: &mut Vec<Selection>) -> Selection {
    if others.is_empty() {
        return primary;
    }
    let main = primary.range();
    others.push(primary);
    others.sort_by_key(|selection| selection.range().start);
    let mut last = 0;
    for i in 1..others.len() {
        let previous = others[last].range();
        let next = others[i].range();
        if next.start <= previous.end {
            let merged = previous.start..previous.end.max(next.end);
            let direction = if merged.start <= main.start && main.end <= merged.end {
                primary
            } else {
                others[i]
            };
            others[last] = if direction.head < direction.anchor {
                Selection {
                    anchor: merged.end,
                    head: merged.start,
                }
            } else {
                Selection::forward(merged)
            };
        } else {
            last += 1;
            others[last] = others[i];
        }
    }
    others.truncate(last + 1);
    let active = others
        .iter()
        .position(|s| {
            let range = s.range();
            range.start <= main.start && main.end <= range.end
        })
        .expect("active range is present");
    others.remove(active)
}

fn parse(grammar: Grammar, text: &Rope, stop: impl Fn() -> bool) -> Option<Tree> {
    parse_ranges(grammar, text, &[], stop)
}

fn parse_ranges(
    grammar: Grammar,
    text: &Rope,
    ranges: &[tree_sitter::Range],
    stop: impl Fn() -> bool,
) -> Option<Tree> {
    parse_language_ranges(grammar.language(), text, ranges, stop)
}

fn parse_language_ranges(
    language: Language,
    text: &Rope,
    ranges: &[tree_sitter::Range],
    stop: impl Fn() -> bool,
) -> Option<Tree> {
    parse_input(
        language,
        ranges,
        |offset, _| rope_bytes(text, offset, text.len()),
        stop,
    )
}

fn rope_bytes(text: &Rope, offset: usize, end: usize) -> &[u8] {
    if offset >= end {
        return &[];
    }
    let (chunk, start) = text.chunk(offset);
    &chunk.as_bytes()[offset - start..chunk.len().min(end - start)]
}

fn parse_input<'a>(
    language: Language,
    ranges: &[tree_sitter::Range],
    read: impl FnMut(usize, Point) -> &'a [u8],
    stop: impl Fn() -> bool,
) -> Option<Tree> {
    if stop() {
        return None;
    }
    let mut parser = parser(&language, ranges)?;
    let tree = parse_slice(&mut parser, read, None, || {
        if stop() {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    });
    tree.filter(|_| !stop())
}

fn parser(language: &Language, ranges: &[tree_sitter::Range]) -> Option<Parser> {
    let mut parser = Parser::new();
    parser.set_language(language).ok()?;
    if !ranges.is_empty() {
        parser.set_included_ranges(ranges).ok()?;
    }
    Some(parser)
}

fn parse_slice<'a>(
    parser: &mut Parser,
    mut read: impl FnMut(usize, Point) -> &'a [u8],
    old: Option<&Tree>,
    mut progress: impl FnMut() -> ControlFlow<()>,
) -> Option<Tree> {
    let mut on_progress = |_: &tree_sitter::ParseState| progress();
    // Tree-sitter reads Rope chunks directly. Offsets and points are UTF-8
    // bytes, the same coordinate system used by the native editor.
    #[cfg(target_os = "linux")]
    let _locale = scanner_locale::enter();
    parser.parse_with_options(
        &mut read,
        old,
        Some(ParseOptions::new().progress_callback(&mut on_progress)),
    )
}

#[cfg(target_os = "linux")]
mod scanner_locale {
    struct Locale(libc::locale_t);

    impl Drop for Locale {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { libc::freelocale(self.0) };
            }
        }
    }

    // The HTML and XML scanners call iswalnum/iswalpha. A Rust process
    // starts in the C locale even when the user's environment selects UTF-8.
    thread_local! {
        static UTF8: Locale = Locale(unsafe {
            libc::newlocale(libc::LC_CTYPE_MASK, c"C.UTF-8".as_ptr(), std::ptr::null_mut())
        });
    }

    pub(super) struct Restore(libc::locale_t);

    impl Drop for Restore {
        fn drop(&mut self) {
            // A null handle queries the thread locale and leaves it intact.
            unsafe { libc::uselocale(self.0) };
        }
    }

    pub(super) fn enter() -> Restore {
        UTF8.with(|locale| Restore(unsafe { libc::uselocale(locale.0) }))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stopped {
    Canceled,
    TimeLimit,
    Parser,
}

fn check_budget(cancel: &AtomicBool, deadline: Instant) -> Result<(), Stopped> {
    if cancel.load(Relaxed) {
        Err(Stopped::Canceled)
    } else if Instant::now() >= deadline {
        Err(Stopped::TimeLimit)
    } else {
        Ok(())
    }
}

async fn parse_document(
    grammar: Grammar,
    text: &Rope,
    old: Option<&Tree>,
    cancel: &AtomicBool,
    deadline: Instant,
    slice: Duration,
) -> Result<Tree, Stopped> {
    let read = |offset, _| rope_bytes(text, offset, text.len());
    let mut deadline = deadline;
    let primary =
        parse_document_language(grammar.language(), read, old, cancel, &mut deadline, slice)
            .await?;
    if grammar == Grammar::COrCpp && primary.root_node().has_error() {
        // CodeMirror uses its C++ grammar for both extensions. Keep valid
        // C-only declarations (e.g. a parameter named 'class') navigable.
        match parse_document_language(
            tree_sitter_c::LANGUAGE.into(),
            read,
            old,
            cancel,
            &mut deadline,
            slice,
        )
        .await
        {
            Ok(c) if !c.root_node().has_error() => return Ok(c),
            Err(Stopped::Canceled) => return Err(Stopped::Canceled),
            _ => {}
        }
    }
    Ok(primary)
}

async fn parse_document_language<'a>(
    language: Language,
    mut read: impl FnMut(usize, Point) -> &'a [u8],
    old: Option<&Tree>,
    cancel: &AtomicBool,
    deadline: &mut Instant,
    slice: Duration,
) -> Result<Tree, Stopped> {
    let old = old.filter(|tree| *tree.language() == language);
    let mut parser = parser(&language, &[]).ok_or(Stopped::Parser)?;
    loop {
        check_budget(cancel, *deadline)?;
        let slice_end = (Instant::now() + slice).min(*deadline);
        let mut interrupted = false;
        let tree = parse_slice(&mut parser, &mut read, old, || {
            if cancel.load(Relaxed) || Instant::now() >= slice_end {
                interrupted = true;
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        });
        check_budget(cancel, *deadline)?;
        if let Some(tree) = tree {
            return Ok(tree);
        }
        if !interrupted {
            return Err(Stopped::Parser);
        }
        // The parser retains its stack when its progress callback stops it.
        // Resume the same immutable snapshot after giving other work a turn.
        // Waiting to be polled again does not consume the parser's work budget.
        let parked = Instant::now();
        futures_lite::future::yield_now().await;
        *deadline += parked.elapsed();
    }
}

fn contains(node: Node<'_>, range: &Range<usize>) -> bool {
    node.start_byte() <= range.start && range.end <= node.end_byte()
}

fn is_literal(node: Node<'_>) -> bool {
    matches!(
        node.kind(),
        "string" | "string_literal" | "raw_string_literal" | "char_literal" | "character_literal"
    )
}

fn literal(node: Node<'_>) -> Node<'_> {
    // CodeMirror treats a quoted literal as one construct. In particular,
    // Tree-sitter's internal JSON string_content and escape_sequence nodes
    // should not add selection stops. Keep interpolation expressions.
    let original = node;
    let mut node = node;
    while let Some(parent) = node.parent() {
        if is_literal(parent) {
            return parent;
        }
        if !matches!(
            node.kind(),
            "\"" | "'"
                | "string_content"
                | "string_fragment"
                | "escape_sequence"
                | "escape_interpolation"
        ) {
            break;
        }
        node = parent;
    }
    original
}

fn enclosing(
    root: Node<'_>,
    range: &Range<usize>,
    stop: &impl Fn() -> bool,
) -> Option<Range<usize>> {
    enclosing_with(root, range, |node| node.byte_range(), stop)
}

fn enclosing_with<'a>(
    root: Node<'a>,
    range: &Range<usize>,
    span_for: impl Fn(Node<'a>) -> Range<usize>,
    stop: &impl Fn() -> bool,
) -> Option<Range<usize>> {
    let mut node = root.descendant_for_byte_range(range.start, range.end)?;
    if range.is_empty()
        && let Some(before) = range.start.checked_sub(1)
        && let Some(left) = root.descendant_for_byte_range(before, range.start)
        && contains(node, &left.byte_range())
    {
        node = left;
    }
    node = literal(node);
    while node != root && !stop() {
        let span = span_for(node);
        if span.start <= range.start
            && range.end <= span.end
            && span != *range
            && !node.is_error()
            && !node.is_missing()
        {
            return Some(span);
        }
        node = node.parent()?;
    }
    None
}

fn cpp_parent(root: Node<'_>, selection: Selection, stop: &impl Fn() -> bool) -> Selection {
    let range = selection.range();
    let Some(mut best) = enclosing(root, &range, stop) else {
        return selection;
    };
    let mut node = root
        .descendant_for_byte_range(best.start, best.end)
        .unwrap_or(root);
    // Tree-sitter nests A::B::C<T> on the right. CodeMirror grows the
    // selection from the left: A::B, then A::B::C, then A::B::C<T>.
    while node.kind() != "qualified_identifier" && !stop() {
        let Some(parent) = node.parent() else {
            return Selection::forward(best);
        };
        node = parent;
    }
    while let Some(parent) = node.parent()
        && parent.kind() == "qualified_identifier"
        && parent.child_by_field_name("name") == Some(node)
        && !stop()
    {
        node = parent;
    }
    let start = node.start_byte();
    // A suffix such as C<T> or B::C<T> is not a standalone parent here.
    let mut prefix = None;
    while node.kind() == "qualified_identifier" && !stop() {
        let name = node.child_by_field_name("name");
        for part in [node.child_by_field_name("scope"), name]
            .into_iter()
            .flatten()
        {
            if Some(part) == name && part.child_count() > 0 && best == part.byte_range() {
                best.start = start;
            }
            if part.kind() == "qualified_identifier" {
                continue;
            }
            let bare_name = part.child_by_field_name("name");
            for end in bare_name
                .map(|n| n.end_byte())
                .into_iter()
                .chain([part.end_byte()])
            {
                if start <= range.start && range.end <= end && (start..end) != range {
                    prefix = Some(prefix.map_or(end, |old: usize| old.min(end)));
                }
            }
        }
        let Some(next) = name else { break };
        node = next;
    }
    if let Some(end) = prefix
        && end - start < best.len()
    {
        best = start..end;
    }
    Selection::forward(best)
}

fn interesting(node: Node<'_>) -> bool {
    !node.is_missing()
        && !node.byte_range().is_empty()
        && (!matches!(node.kind(), "," | "." | ";" | ":") || node.child_count() > 0)
}

fn matching_end<'tree>(
    token: Node<'tree>,
    forward: bool,
    stop: &impl Fn() -> bool,
) -> Option<Node<'tree>> {
    if token.is_named() {
        return None;
    }
    let (open, close) = match (token.kind(), forward) {
        ("(", true) | (")", false) => ("(", ")"),
        ("[", true) | ("]", false) => ("[", "]"),
        ("{", true) | ("}", false) => ("{", "}"),
        _ => return None,
    };
    let parent = token.parent()?;
    let mut cursor = parent.walk();
    if forward {
        cursor.goto_last_child()
    } else {
        cursor.goto_first_child()
    };
    let edge = cursor.node();
    let matching = if forward { close } else { open };
    if edge.kind() == matching && !edge.is_named() && !edge.is_missing() {
        return Some(edge);
    }
    // Some rules (e.g. a C do/while statement) have other children after
    // the closing delimiter. Check siblings in the same grammatical rule.
    let mut cursor = parent.walk();
    cursor.goto_first_child_for_byte(token.start_byte())?;
    let mut depth = 0;
    for _ in 0..1024 {
        if stop()
            || !(if forward {
                cursor.goto_next_sibling()
            } else {
                cursor.goto_previous_sibling()
            })
        {
            break;
        }
        let node = cursor.node();
        if node.is_named() || node.is_missing() {
            continue;
        }
        if node.kind() == matching {
            if depth == 0 {
                return Some(node);
            }
            depth -= 1;
        } else if node.kind() == (if forward { open } else { close }) {
            depth += 1;
        }
    }
    None
}

fn boundary(root: Node<'_>, head: usize, forward: bool, stop: &impl Fn() -> bool) -> Option<usize> {
    boundary_with_root(root, head, forward, false, stop)
}

fn boundary_with_root(
    root: Node<'_>,
    head: usize,
    forward: bool,
    descend_on_boundary: bool,
    stop: &impl Fn() -> bool,
) -> Option<usize> {
    // The cursor is adjacent to the delimiter, possibly at the start/end
    // of the enclosing node. Resolve that token before collapsing the
    // boundary to its parent, otherwise "]" at the end of a member may
    // jump to the start of the entire member instead of its array.
    let near = if forward {
        head.checked_add(1).map(|end| head..end)
    } else {
        head.checked_sub(1).map(|start| start..head)
    };
    if let Some(near) = near
        && let Some(token) = root.descendant_for_byte_range(near.start, near.end)
        && token.byte_range() == near
        && let Some(end) = matching_end(token, forward, stop)
    {
        return Some(if forward {
            end.end_byte()
        } else {
            end.start_byte()
        });
    }
    let mut node = root.descendant_for_byte_range(head, head).unwrap_or(root);
    while node != root && !(node.start_byte() < head && head < node.end_byte()) {
        if stop() {
            return None;
        }
        node = node.parent()?;
    }
    let literal = literal(node);
    if is_literal(literal) {
        let edge = if forward {
            literal.end_byte()
        } else {
            literal.start_byte()
        };
        if (forward && edge > head) || (!forward && edge < head) {
            return Some(edge);
        }
    }
    let descend = descend_on_boundary && node == root;
    let mut cursor = node.walk();
    let child = child_toward(&mut cursor, head, forward);
    if child {
        loop {
            if stop() {
                return None;
            }
            let next = cursor.node();
            if interesting(next) {
                // A script's grammar may begin after leading space and end
                // at the closing HTML tag. At those edges enter the nearest
                // token instead of jumping across the containing statement.
                // When entering an object member across a separator, stop on
                // its key (or value in reverse), as CodeMirror's child walk
                // does. Jumping to the end of the pair skips its value too.
                let member = node.kind() == "object" && next.kind() == "pair";
                node = descend_boundary(next, head, forward, descend || member, stop);
                break;
            }
            if !(if forward {
                cursor.goto_next_sibling()
            } else {
                cursor.goto_previous_sibling()
            }) {
                break;
            }
        }
    }
    let to = if forward {
        node.end_byte()
    } else {
        node.start_byte()
    };
    ((forward && to > head) || (!forward && to < head)).then_some(to)
}

fn descend_boundary<'a>(
    mut node: Node<'a>,
    head: usize,
    forward: bool,
    descend: bool,
    stop: &impl Fn() -> bool,
) -> Node<'a> {
    loop {
        if let Some(matching) = matching_end(node, forward, stop) {
            return matching;
        }
        if !descend || stop() || is_literal(node) {
            break;
        }
        let mut cursor = node.walk();
        let mut child = child_toward(&mut cursor, head, forward);
        while child && !interesting(cursor.node()) && !stop() {
            child = if forward {
                cursor.goto_next_sibling()
            } else {
                cursor.goto_previous_sibling()
            };
        }
        if !child || stop() {
            break;
        }
        node = cursor.node();
    }
    node
}

fn child_toward(cursor: &mut tree_sitter::TreeCursor<'_>, head: usize, forward: bool) -> bool {
    if forward {
        cursor.goto_first_child_for_byte(head).is_some()
    } else if let Some(byte) = head.checked_sub(1) {
        if cursor.goto_first_child_for_byte(byte).is_some() {
            cursor.node().start_byte() < head || cursor.goto_previous_sibling()
        } else {
            cursor.goto_last_child()
        }
    } else {
        false
    }
}

// Resolve the neutral cursor position, then enter successive interesting
// children, as CodeMirror does. Languages supply their visible token spans
// and any delimiters that move as a matched pair.
fn token_motion<'a>(
    root: Node<'a>,
    selection: Selection,
    command: Command,
    stop: &impl Fn() -> bool,
    visible: impl Fn(Node<'a>) -> bool,
    matched: impl Fn(Node<'a>, bool) -> Option<Node<'a>>,
    span: impl Fn(Node<'a>) -> Range<usize>,
) -> Selection {
    token_motion_with_target(
        root,
        selection,
        command,
        stop,
        visible,
        |n, forward| {
            let range = span(matched(n, forward).unwrap_or(n));
            if forward { range.end } else { range.start }
        },
        &span,
    )
}

fn token_motion_with_target<'a>(
    root: Node<'a>,
    selection: Selection,
    command: Command,
    stop: &impl Fn() -> bool,
    visible: impl Fn(Node<'a>) -> bool,
    target: impl Fn(Node<'a>, bool) -> usize,
    span: impl Fn(Node<'a>) -> Range<usize>,
) -> Selection {
    let head = selection.head;
    let forward = matches!(command, Command::Right | Command::SelectRight);
    let mut node = root.descendant_for_byte_range(head, head).unwrap_or(root);
    while node != root {
        let range = span(node);
        if visible(node) && range.start < head && head < range.end {
            break;
        }
        if stop() {
            return selection;
        }
        node = node.parent().unwrap_or(root);
    }
    let mut cursor = node.walk();
    'descend: while child_toward(&mut cursor, head, forward) {
        loop {
            if stop() {
                return selection;
            }
            let child = cursor.node();
            let range = span(child);
            if visible(child)
                && interesting(child)
                && if forward {
                    range.end > head
                } else {
                    range.start < head
                }
            {
                node = child;
                break;
            }
            if !(if forward {
                cursor.goto_next_sibling()
            } else {
                cursor.goto_previous_sibling()
            }) {
                break 'descend;
            }
        }
    }
    let head = target(node, forward);
    Selection {
        anchor: if matches!(command, Command::SelectLeft | Command::SelectRight) {
            selection.anchor
        } else {
            head
        },
        head,
    }
}

fn step(
    root: Node<'_>,
    selection: Selection,
    command: Command,
    stop: &impl Fn() -> bool,
) -> Selection {
    debug_assert!(command != Command::Indent);
    if command == Command::Parent {
        return enclosing(root, &selection.range(), stop)
            .map(|range| Selection {
                anchor: range.start,
                head: range.end,
            })
            .unwrap_or(selection);
    }
    let forward = matches!(command, Command::Right | Command::SelectRight);
    let extend = matches!(command, Command::SelectLeft | Command::SelectRight);
    boundary(root, selection.head, forward, stop)
        .map(|head| Selection {
            anchor: if extend { selection.anchor } else { head },
            head,
        })
        .unwrap_or(selection)
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Stamp {
    editor: EntityId,
    document: DocumentVersion,
    pub(super) selection: Selection,
    pub(super) additional: Option<Arc<[Selection]>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Tree(Grammar),
    Stream(stream::Language),
}

impl Mode {
    fn for_name(name: &str) -> Option<Self> {
        match Grammar::for_name(name) {
            Some(Grammar::JsonLd) => Some(Self::Stream(stream::Language::JsonLd)),
            Some(grammar) => Some(Self::Tree(grammar)),
            None => stream::Language::for_name(name).map(Self::Stream),
        }
    }
}

pub(super) fn document_language_name(doc: &DocMeta) -> &str {
    // The desktop checks Nginx against the full path before trying basenames.
    if LegacyDialect::is_nginx_path(&doc.path) {
        "nginx.conf"
    } else {
        &doc.name
    }
}

struct Request {
    stamp: Stamp,
    grammar: Mode,
    commands: Vec<Command>,
    tab_width: usize,
}

enum Output {
    Selection(Selection, Option<Arc<[Selection]>>),
    Indent(indent::Edit, Option<Arc<[Selection]>>),
}

struct Flight {
    stamp: Stamp,
    cancel: Arc<AtomicBool>,
    computing: Arc<AtomicBool>,
}

struct Cached {
    editor: EntityId,
    document: DocumentVersion,
    grammar: Mode,
    lexical_tab_width: Option<usize>,
    repair: Repair,
    syntax: Parsed,
}

enum Parsed {
    Tree(Box<Concrete>),
    Stream(stream::Index),
}

struct Concrete {
    tree: Tree,
    mixed_html: html::Navigation,
    mixed_markdown: markdown::Navigation,
    php_template: Option<php::Template>,
    template: Option<template::Template>,
}

#[derive(Default)]
struct Repair {
    edits: Vec<InputEdit>,
    bytes: usize,
}

impl Repair {
    fn record(&mut self, edits: impl ExactSizeIterator<Item = InputEdit>) -> bool {
        if edits.len() == 0 || edits.len() > MAX_CACHED_EDITS - self.edits.len() {
            return false;
        }
        for edit in edits {
            let (Some(removed), Some(inserted)) = (
                edit.old_end_byte.checked_sub(edit.start_byte),
                edit.new_end_byte.checked_sub(edit.start_byte),
            ) else {
                return false;
            };
            self.bytes = self.bytes.saturating_add(removed.max(inserted));
            if self.bytes > MAX_CACHED_EDIT_BYTES {
                return false;
            }
            self.edits.push(edit);
        }
        true
    }

    fn apply(self, tree: &mut Tree, cancel: &AtomicBool, deadline: Instant) -> Result<(), Stopped> {
        for edit in self.edits {
            check_budget(cancel, deadline)?;
            tree.edit(&edit);
        }
        Ok(())
    }
}

fn tree_edit(edit: &EditorEdit) -> InputEdit {
    let point = |p: gpui_kit::component::input::Point| Point::new(p.row, p.column);
    InputEdit {
        start_byte: edit.start_byte,
        old_end_byte: edit.old_end_byte,
        new_end_byte: edit.new_end_byte,
        start_position: point(edit.start_position),
        old_end_position: point(edit.old_end_position),
        new_end_position: point(edit.new_end_position),
    }
}

struct Finished {
    cache: Option<Cached>,
    output: Result<Output, Stopped>,
}

fn belongs_to(cache: &Cached, stamp: &Stamp, grammar: Mode) -> bool {
    cache.editor == stamp.editor && cache.document == stamp.document && cache.grammar == grammar
}

async fn evaluate(
    request: Request,
    text: Rope,
    cached: Option<Cached>,
    cancel: &AtomicBool,
) -> Finished {
    let Request {
        stamp,
        grammar,
        commands,
        tab_width,
    } = request;
    let lexical_tab_width = matches!(
        grammar,
        Mode::Stream(stream::Language::Legacy(dialect)) if dialect.uses_lexical_tab_width()
    )
    .then_some(tab_width);
    let mut cache = cached.filter(|cache| {
        belongs_to(cache, &stamp, grammar) && cache.lexical_tab_width == lexical_tab_width
    });
    let output = async {
        let parse_deadline = Instant::now() + PARSE_LIMIT;
        check_budget(cancel, parse_deadline)?;
        if cache
            .as_ref()
            .is_none_or(|base| !base.repair.edits.is_empty())
        {
            let old = cache.take();
            let syntax = match grammar {
                Mode::Tree(language) => {
                    let old = if let Some(Cached {
                        syntax: Parsed::Tree(mut base),
                        repair,
                        ..
                    }) = old
                    {
                        repair.apply(&mut base.tree, cancel, parse_deadline)?;
                        Some(base.tree)
                    } else {
                        None
                    };
                    let tree = parse_document(
                        language,
                        &text,
                        old.as_ref(),
                        cancel,
                        parse_deadline,
                        PARSE_SLICE,
                    )
                    .await?;
                    Parsed::Tree(Box::new(Concrete {
                        tree,
                        mixed_html: html::Navigation::new(language),
                        mixed_markdown: markdown::Navigation::default(),
                        php_template: None,
                        template: None,
                    }))
                }
                Mode::Stream(language) => {
                    let mut index = match old {
                        Some(Cached {
                            syntax: Parsed::Stream(mut index),
                            repair,
                            ..
                        }) => {
                            if let Some(row) =
                                repair.edits.iter().map(|e| e.start_position.row).min()
                            {
                                index.invalidate(row);
                            }
                            index
                        }
                        _ => stream::Index::default(),
                    };
                    index.parse(language, &text, tab_width, cancel, parse_deadline)?;
                    Parsed::Stream(index)
                }
            };
            cache = Some(Cached {
                editor: stamp.editor,
                document: stamp.document,
                grammar,
                lexical_tab_width,
                syntax,
                repair: Repair::default(),
            });
        }
        let syntax = &mut cache.as_mut().expect("document syntax ready").syntax;
        let deadline = Instant::now() + TIME_LIMIT;
        let stop = || check_budget(cancel, deadline).is_err();
        let mut selection = stamp.selection;
        let mut additional = stamp.additional.as_deref().unwrap_or_default().to_vec();
        for command in commands {
            check_budget(cancel, deadline)?;
            let (grammar, cache) = match (grammar, &mut *syntax) {
                (Mode::Tree(grammar), Parsed::Tree(cache)) => (grammar, cache),
                (Mode::Stream(language), Parsed::Stream(index)) => {
                    if command == Command::Indent {
                        if let Some(mut edit) = stream::indentation::prepare(
                            language,
                            &text,
                            selection,
                            &mut additional,
                            tab_width,
                            &stop,
                        ) {
                            check_budget(cancel, deadline)?;
                            edit.selection = coalesce(edit.selection, &mut additional);
                            return Ok(Output::Indent(
                                edit,
                                (!additional.is_empty()).then(|| additional.into()),
                            ));
                        }
                        continue;
                    }
                    selection = index.step(selection, command);
                    for other in &mut additional {
                        check_budget(cancel, deadline)?;
                        *other = index.step(*other, command);
                    }
                    selection = coalesce(selection, &mut additional);
                    continue;
                }
                _ => return Err(Stopped::Parser),
            };
            let root = cache.tree.root_node();
            if matches!(grammar, Grammar::Jinja | Grammar::Liquid) && cache.template.is_none() {
                cache.template = template::Template::parse(root, &text, grammar, &stop);
                check_budget(cancel, deadline)?;
            }
            if command == Command::Indent {
                if let Some(mut edit) = indent::prepare(
                    root,
                    cache.template.as_ref(),
                    grammar,
                    &text,
                    selection,
                    &mut additional,
                    tab_width,
                    &stop,
                ) {
                    check_budget(cancel, deadline)?;
                    // Further commands must use the edited document's version.
                    edit.selection = coalesce(edit.selection, &mut additional);
                    return Ok(Output::Indent(
                        edit,
                        (!additional.is_empty()).then(|| additional.into()),
                    ));
                }
                continue;
            }
            let mut advance = |selection| match grammar {
                Grammar::COrCpp | Grammar::Cpp if command == Command::Parent => {
                    cpp_parent(root, selection, &stop)
                }
                Grammar::Html | Grammar::Vue => cache
                    .mixed_html
                    .step(root, &text, selection, command, &stop),
                Grammar::Markdown => cache
                    .mixed_markdown
                    .step(root, &text, selection, command, &stop),
                Grammar::Sql(_) => sql::step(root, text.len(), selection, command, &stop),
                Grammar::Less | Grammar::Sass | Grammar::Scss => {
                    stylesheet::step(grammar, root, &text, selection, command, &stop)
                }
                Grammar::Wast if command != Command::Parent => token_motion(
                    root,
                    selection,
                    command,
                    &stop,
                    |_| true,
                    |node, forward| matching_end(node, forward, &stop),
                    |node| {
                        if node == root {
                            0..text.len()
                        } else {
                            node.byte_range()
                        }
                    },
                ),
                Grammar::Php => {
                    if cache.php_template.is_none() {
                        cache.php_template = php::Template::parse(root, &text, &stop);
                    }
                    cache.php_template.as_mut().map_or(selection, |template| {
                        template.step(root, &text, selection, command, &stop)
                    })
                }
                Grammar::Jinja | Grammar::Liquid => {
                    cache.template.as_mut().map_or(selection, |template| {
                        template.step(root, &text, selection, command, &stop)
                    })
                }
                _ => step(root, selection, command, &stop),
            };
            selection = advance(selection);
            for other in &mut additional {
                check_budget(cancel, deadline)?;
                *other = advance(*other);
            }
            selection = coalesce(selection, &mut additional);
        }
        check_budget(cancel, deadline)?;
        Ok(Output::Selection(
            selection,
            (!additional.is_empty()).then(|| additional.into()),
        ))
    }
    .await;
    Finished { cache, output }
}

#[derive(Default)]
pub(super) struct Navigation {
    // One document tree and its most recent embedded region per visible
    // comparison. Hidden tabs release their trees.
    cached: Option<Cached>,
    enter: Option<EnterCache>,
    markdown_blocks: Option<markdown_edit::BlockCache>,
    queued: Option<Request>,
    running: Option<Flight>,
}

struct EnterCache {
    editor: EntityId,
    document: DocumentVersion,
    width: usize,
    language: stream::Language,
    points: stream::indentation::Checkpoints,
}

impl Navigation {
    pub(super) fn computing(&self) -> bool {
        self.running
            .as_ref()
            .is_some_and(|job| !job.cancel.load(Relaxed) && job.computing.load(Relaxed))
    }

    fn edited(
        &mut self,
        editor: EntityId,
        before: DocumentVersion,
        after: DocumentVersion,
        edits: impl ExactSizeIterator<Item = InputEdit>,
        cx: &App,
    ) {
        self.cancel_editor(editor);
        if let Some(cache) = self.cached.as_mut().filter(|cache| cache.editor == editor) {
            if cache.document == before
                && cache.document.id == after.id
                && cache.repair.record(edits)
            {
                // Revision now describes the bytes after applying the queued
                // edits. The old tree is never queried until it is repaired.
                cache.document = after;
            } else {
                self.forget_editor(editor, cx);
            }
        }
    }

    pub(super) fn edited_event(
        &mut self,
        editor: EntityId,
        before: DocumentVersion,
        after: DocumentVersion,
        edits: &[(EditorEdit, Rope)],
        cx: &App,
    ) {
        if let Some(cache) = self.enter.as_mut().filter(|c| c.editor == editor) {
            if cache.document == before && before.id == after.id {
                if let Some(row) = edits.iter().map(|(edit, _)| edit.start_position.row).min() {
                    cache.points.invalidate(row);
                }
                cache.document = after;
            } else {
                self.enter = None;
            }
        }
        self.edited(
            editor,
            before,
            after,
            edits.iter().map(|(edit, _)| tree_edit(edit)),
            cx,
        );
        if let Some(blocks) = self
            .markdown_blocks
            .as_mut()
            .filter(|cache| cache.editor == editor)
            && !blocks.record(before, after, edits.iter().map(|(edit, _)| tree_edit(edit)))
        {
            self.clear_markdown_blocks(cx);
        }
    }

    pub(super) fn cancel_editor(&mut self, editor: EntityId) {
        if self
            .queued
            .as_ref()
            .is_some_and(|q| q.stamp.editor == editor)
        {
            self.queued = None;
        }
        if let Some(job) = &self.running
            && job.stamp.editor == editor
        {
            job.cancel.store(true, Relaxed);
        }
    }

    pub(super) fn forget_editor(&mut self, editor: EntityId, cx: &App) {
        if self.enter.as_ref().is_some_and(|c| c.editor == editor) {
            self.enter = None;
        }
        self.cancel_editor(editor);
        if self.cached.as_ref().is_some_and(|c| c.editor == editor) {
            let cache = self.cached.take();
            cx.background_spawn(async move { drop(cache) }).detach();
        }
        if self
            .markdown_blocks
            .as_ref()
            .is_some_and(|cache| cache.editor == editor)
        {
            self.clear_markdown_blocks(cx);
        }
    }

    fn clear_markdown_blocks(&mut self, cx: &App) {
        if let Some(cache) = self.markdown_blocks.take()
            && let Some(tree) = cache.tree
        {
            cx.background_spawn(async move { drop(tree) }).detach();
        }
    }

    fn cancel(&mut self) {
        self.queued = None;
        if let Some(job) = &self.running {
            job.cancel.store(true, Relaxed);
        }
    }

    pub(super) fn clear(&mut self, cx: &App) {
        self.enter = None;
        self.cancel();
        self.clear_markdown_blocks(cx);
        if let Some(cache) = self.cached.take() {
            cx.background_spawn(async move { drop(cache) }).detach();
        }
    }
}

impl Drop for Navigation {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Workspace {
    pub(super) fn editor_selection_stamp(&self, side: Side, cx: &App) -> Option<Stamp> {
        let pane = self.pane(side);
        let document = DocumentVersion::from(pane.doc.as_ref()?);
        let editor = pane.editor.read(cx);
        if pane.frozen || pane.desynced || !same_snapshot(editor.text(), &pane.committed) {
            return None;
        }
        let range = editor.selected_range();
        let (anchor, head) = if editor.is_selection_reversed() {
            (range.end, range.start)
        } else {
            (range.start, range.end)
        };
        Some(Stamp {
            editor: pane.editor.entity_id(),
            document,
            selection: Selection { anchor, head },
            additional: if pane.cursors.may_have_more {
                Some(pane.cursors.structure_others(editor)?)
            } else {
                None
            },
        })
    }

    fn structure_target(&self, window: &mut Window, cx: &mut App) -> Option<(Side, Stamp, Mode)> {
        let side = self.focused_editor(window, cx)?;
        let pane = self.pane(side);
        let doc = pane.doc.as_ref()?;
        let grammar = Mode::for_name(document_language_name(doc))?;
        if doc.lossy || display_workspace::fast_view(doc) {
            return None;
        }
        let stamp = self.editor_selection_stamp(side, cx)?;
        (!geometry::composing(&pane.editor, window, cx)).then_some((side, stamp, grammar))
    }

    pub(super) fn observe_structure(&mut self, side: Side, cx: &App) {
        let editor = self.pane(side).editor.entity_id();
        let target = self
            .structure
            .queued
            .as_ref()
            .map(|q| &q.stamp)
            .or_else(|| self.structure.running.as_ref().map(|r| &r.stamp));
        if let Some(target) = target
            && target.editor == editor
            && self.editor_selection_stamp(side, cx).as_ref() != Some(target)
        {
            self.structure.cancel_editor(editor);
        }
    }

    pub(super) fn structure_command(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(side) = self.focused_editor(window, cx) else {
            cx.propagate();
            return;
        };
        if command == Command::Indent && (self.pane(side).readonly() || self.busy.is_some()) {
            return;
        }
        let Some((_, stamp, grammar)) = self.structure_target(window, cx) else {
            // Keep Go to line on plain text and in the large-file view.
            // An arrow in an editor can never become a full-file copy.
            if command == Command::Parent
                && self.editor_selection_stamp(side, cx).is_some()
                && !geometry::composing(&self.pane(side).editor, window, cx)
            {
                cx.propagate();
            }
            return;
        };
        if let Some(job) = &self.structure.running
            && job.stamp != stamp
        {
            job.cancel.store(true, Relaxed);
        }
        if command == Command::Indent
            && !(match grammar {
                Mode::Tree(g) => indent::supported(g),
                Mode::Stream(l) => l.has_indent(),
            })
        {
            return;
        }
        let tab_width = self.display.tab_width as usize;
        if let Some(request) = &mut self.structure.queued
            && request.stamp == stamp
            && request.grammar == grammar
            && request.tab_width == tab_width
        {
            if request.commands.len() < MAX_STEPS {
                request.commands.push(command);
            }
            return;
        }
        self.structure.queued = Some(Request {
            stamp,
            grammar,
            commands: vec![command],
            tab_width,
        });
        self.drive_structure(window, cx);
    }

    fn drive_structure(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.structure.running.is_some() {
            return;
        }
        let Some(request) = self.structure.queued.take() else {
            return;
        };
        let Some((side, current, grammar)) = self.structure_target(window, cx) else {
            return;
        };
        let tab_width = request.tab_width;
        if current != request.stamp || grammar != request.grammar {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let computing = Arc::new(AtomicBool::new(false));
        self.structure.running = Some(Flight {
            stamp: request.stamp.clone(),
            cancel: cancel.clone(),
            computing: computing.clone(),
        });
        let text = self.pane(side).committed.clone();
        let cached = self.structure.cached.take();
        let needs_parse = cached.as_ref().is_none_or(|cache| {
            !belongs_to(cache, &request.stamp, grammar) || !cache.repair.edits.is_empty()
        });
        let slow = needs_parse || request.commands.contains(&Command::Indent);
        let stamp = request.stamp.clone();
        let work =
            cx.background_spawn(async move { evaluate(request, text, cached, &cancel).await });
        // A cached jump usually finishes before this timer. Show progress
        // only for slower work, without blocking typing or the diff controls.
        let pending = slow.then(|| {
            let delay = cx.background_executor().timer(Duration::from_millis(150));
            cx.spawn_in(window, async move |this, cx| {
                delay.await;
                let _ = this.update_in(cx, |this, _, cx| {
                    if this.structure.running.as_ref().is_some_and(|job| {
                        Arc::ptr_eq(&job.computing, &computing) && !job.cancel.load(Relaxed)
                    }) {
                        computing.store(true, Relaxed);
                        cx.notify();
                    }
                });
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let Finished { cache, output } = work.await;
            drop(pending);
            let _ = this.update_in(cx, |this, window, cx| {
                let flight = this.structure.running.take().expect("one structure worker");
                if flight.computing.load(Relaxed) {
                    cx.notify();
                }
                let target = this.structure_target(window, cx);
                if !flight.cancel.load(Relaxed)
                    && let Some((side, current, _)) = target
                    && current == stamp
                {
                    this.structure.cached = cache;
                    if let Ok(Output::Indent(edit, additional)) = output {
                        if this.display.tab_width as usize == tab_width
                            && this.busy.is_none()
                            && !this.pane(side).readonly()
                        {
                            this.apply_indent(side, &stamp, edit, additional, window, cx);
                        }
                    } else if let Ok(Output::Selection(selection, ref additional)) = output
                        && (selection != stamp.selection || additional != &stamp.additional)
                    {
                        if this.install_editor_selections(side, selection, additional.clone(), cx) {
                            this.reset_occurrences(Some(side));
                            if let Some(next) = &mut this.structure.queued
                                && next.stamp == stamp
                            {
                                next.stamp.selection = selection;
                                next.stamp.additional = additional.clone();
                            }
                        }
                    } else if let Err(reason) = output
                        && this.notice.is_none()
                    {
                        let message = match reason {
                            Stopped::Canceled => None,
                            Stopped::TimeLimit => {
                                Some(tr!("语法分析超时。", "Syntax analysis timed out."))
                            }
                            Stopped::Parser => Some(tr!(
                                "无法完成此文件的语法分析。",
                                "Could not analyze the syntax of this file."
                            )),
                        };
                        if let Some(message) = message {
                            this.set_notice(super::Notice::Info(message.into()), cx);
                        }
                    }
                } else if let Some(cache) = cache {
                    cx.background_spawn(async move { drop(cache) }).detach();
                }
                this.drive_structure(window, cx);
            });
        })
        .detach();
    }

    pub(super) fn install_editor_selections(
        &mut self,
        side: Side,
        primary: Selection,
        additional: Option<Arc<[Selection]>>,
        cx: &mut Context<Self>,
    ) -> bool {
        let active = primary.range();
        let others: Vec<_> = additional
            .as_deref()
            .unwrap_or_default()
            .iter()
            .map(|s| s.range())
            .collect();
        let editor = &self.panes[side.index()].editor;
        let text = editor.read(cx).text();
        if !std::iter::once(&active)
            .chain(&others)
            .all(|r| text.is_char_boundary(r.start) && text.is_char_boundary(r.end))
        {
            return false;
        }
        editor.update(cx, |editor, cx| {
            editor.set_selected_range_with_direction(
                active.clone(),
                primary.head < primary.anchor,
                cx,
            );
            if !others.is_empty() {
                let scroll = editor.scroll_offset();
                for range in &others {
                    editor.add_selection(range.clone(), cx);
                }
                editor.set_scroll_offset(scroll, cx);
            }
        });
        self.remember_projected_selections(side, active, others, additional, cx);
        true
    }

    fn apply_indent(
        &mut self,
        side: Side,
        stamp: &Stamp,
        edit: indent::Edit,
        additional: Option<Arc<[Selection]>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = &mut self.panes[side.index()];
        let Utf8Edit { from, to, insert } = edit.replacement;
        let preserve_selection = insert.contains('\n') || from != to;
        pane.cursors.mark(false);
        pane.editor.update(cx, |editor, cx| {
            if preserve_selection {
                // An explicit input range captures the original selection for
                // Undo and avoids fanning out over other cursors.
                let first = editor.text().byte_to_utf16_idx(from);
                let last = editor.text().byte_to_utf16_idx(to);
                editor.replace_text_in_range(Some(first..last), &insert, window, cx);
            } else {
                // GPUI groups an empty-range insertion of spaces with typing
                // unless it is made through the explicit replace API.
                editor.set_selected_range(from..to, cx);
                editor.replace(insert, window, cx);
            }
        });
        self.install_editor_selections(side, edit.selection, additional, cx);
        self.active = side;
        self.structure.cancel_editor(stamp.editor);
        self.reset_occurrences(Some(side));
    }
}

#[cfg(test)]
mod tests {
    use std::{
        hint::black_box,
        ops::Range,
        sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
        time::{Duration, Instant},
    };

    use gpui_kit::{
        TestAppContext,
        component::input::{InputEdit as EditorEdit, Rope, RopeExt},
    };

    use super::{
        Command, Grammar, PARSE_LIMIT, PARSE_SLICE, Repair, Selection, Stopped, parse,
        parse_document, step, tree_edit,
    };
    use crate::{Side, workspace_tests::Harness};

    const PARENT: &str = if cfg!(target_os = "macos") {
        "cmd-i"
    } else {
        "ctrl-i"
    };
    const RIGHT: &str = if cfg!(target_os = "macos") {
        "ctrl-right"
    } else {
        "alt-right"
    };
    const SELECT_LEFT: &str = if cfg!(target_os = "macos") {
        "ctrl-shift-left"
    } else {
        "alt-shift-left"
    };

    #[test]
    fn filename_aliases_use_the_tauri_language_for_structure_commands() {
        for (name, grammar, source) in [
            ("BUCK", Grammar::Python, "target(name='demo')\n"),
            ("library.BUILD", Grammar::Python, "target(name='demo')\n"),
            ("PKGBUILD", Grammar::Bash, "build() { echo ok; }\n"),
            ("entry.hbs", Grammar::Html, "<main><b>demo</b></main>"),
            ("entry.handlebars", Grammar::Html, "<main>{{name}}</main>"),
        ] {
            let selected = Grammar::for_name(name).unwrap();
            assert!(selected == grammar, "incorrect language for {name}");
            let rope = Rope::from(source);
            assert!(
                !parse(selected, &rope, || false)
                    .unwrap()
                    .root_node()
                    .has_error(),
                "{name}"
            );
        }
        assert!(Grammar::for_name("BUCK.txt").is_none());
    }

    #[test]
    fn parent_ranges_agree_with_codemirror_for_nested_code() {
        // Expected snippets were recorded from selectParentSyntax in the
        // Tauri workspace's installed language packages.
        for (name, text, caret, expected) in [
            (
                "x.json",
                r#"{"甲": ["🧪", {"n": 4}]}"#,
                "🧪",
                &[
                    "\"🧪\"",
                    "[\"🧪\", {\"n\": 4}]",
                    "\"甲\": [\"🧪\", {\"n\": 4}]",
                    r#"{"甲": ["🧪", {"n": 4}]}"#,
                ][..],
            ),
            (
                "x.rs",
                "fn f() { let v = Some(3); }",
                "Some",
                &[
                    "Some",
                    "Some(3)",
                    "let v = Some(3);",
                    "{ let v = Some(3); }",
                ][..],
            ),
            (
                "x.cpp",
                "int f() { return call(foo, 4); }",
                "foo",
                &["foo", "(foo, 4)", "call(foo, 4)", "return call(foo, 4);"][..],
            ),
            (
                "x.py",
                "def f():\n    return call(x, 4)",
                "call",
                &["call", "call(x, 4)", "return call(x, 4)"][..],
            ),
        ] {
            let rope = Rope::from(text);
            let tree = parse(Grammar::for_name(name).unwrap(), &rope, || false).unwrap();
            assert!(
                !tree.root_node().has_error(),
                "{name}: {}",
                tree.root_node().to_sexp()
            );
            let head = text.find(caret).unwrap();
            let mut selection = Selection { anchor: head, head };
            for snippet in expected {
                selection = step(tree.root_node(), selection, Command::Parent, &|| false);
                assert_eq!(&text[selection.range()], *snippet, "{name}");
            }
        }
    }

    #[test]
    fn parser_reads_multiple_rope_chunks_and_honors_cancellation() {
        let text = Rope::from(format!(
            "{}fn tail() {{ call(1); }}",
            "fn f() { let s = \"🧪\"; }\n".repeat(4096)
        ));
        let steps = AtomicUsize::new(0);
        assert!(parse(Grammar::Rust, &text, || steps.fetch_add(1, Relaxed) > 8).is_none());
        let tree = parse(Grammar::Rust, &text, || false).unwrap();
        assert!(!tree.root_node().has_error());
        assert_eq!(tree.root_node().end_byte(), text.len());
        let head = text.len() - "1); }".len();
        let range = step(
            tree.root_node(),
            Selection { anchor: head, head },
            Command::Parent,
            &|| false,
        )
        .range();
        assert_eq!(text.slice(range), "1");
    }

    const DENSE_ROW: &str =
        "<section><script>const other = fnCall(1);</script><p>xx</p></section>\n";
    const DENSE_TAIL: &str = "<script>\n  const v = call(1, y);\n</script>";

    #[test]
    fn parked_parser_resumes_after_the_original_deadline() {
        use futures_lite::future::{block_on, poll_once};

        let text = Rope::from(DENSE_ROW.repeat(2048).as_str());
        let cancel = AtomicBool::new(false);
        let deadline = Instant::now() + Duration::from_millis(200);
        let mut parse = std::pin::pin!(parse_document(
            Grammar::Html,
            &text,
            None,
            &cancel,
            deadline,
            Duration::ZERO,
        ));
        assert!(block_on(poll_once(parse.as_mut())).is_none());
        std::thread::sleep(
            deadline.saturating_duration_since(Instant::now()) + Duration::from_millis(10),
        );
        assert!(block_on(poll_once(parse.as_mut())).is_none());
        cancel.store(true, Relaxed);
        assert_eq!(block_on(parse).err(), Some(Stopped::Canceled));
    }

    #[test]
    fn interrupted_parse_resumes_the_same_snapshot_and_can_be_canceled() {
        use futures_lite::future::{block_on, poll_once};

        let mut src = DENSE_ROW.repeat(2048);
        src.push_str(DENSE_TAIL);
        let text = Rope::from(src.as_str());
        let cancel = AtomicBool::new(false);
        let deadline = Instant::now() + PARSE_LIMIT;
        // A zero-length first slice deterministically interrupts at the first
        // progress callback. Later calls can yield and resume in tiny slices.
        let mut interrupted = std::pin::pin!(parse_document(
            Grammar::Html,
            &text,
            None,
            &cancel,
            deadline,
            Duration::ZERO,
        ));
        assert!(block_on(poll_once(interrupted.as_mut())).is_none());
        cancel.store(true, Relaxed);
        assert_eq!(
            block_on(interrupted.as_mut()).err(),
            Some(Stopped::Canceled)
        );

        let cancel = AtomicBool::new(false);
        let resumed = block_on(parse_document(
            Grammar::Html,
            &text,
            None,
            &cancel,
            Instant::now() + PARSE_LIMIT,
            Duration::from_millis(1),
        ))
        .unwrap();
        let original = parse(Grammar::Html, &text, || false).unwrap();
        assert!(!resumed.root_node().has_error());
        assert_eq!(resumed.root_node().end_byte(), src.len());
        assert_eq!(
            resumed.root_node().to_sexp(),
            original.root_node().to_sexp()
        );
        assert_eq!(
            block_on(parse_document(
                Grammar::Html,
                &text,
                None,
                &cancel,
                Instant::now(),
                PARSE_SLICE,
            ))
            .err(),
            Some(Stopped::TimeLimit)
        );
    }

    #[test]
    #[ignore = "manual dense HTML syntax timing; no GPUI paint or file I/O"]
    fn benchmark_dense_html_navigation() {
        use futures_lite::future::block_on;

        const RUNS: usize = 20;
        let mut html = DENSE_ROW.repeat(30_000);
        html.push_str(DENSE_TAIL);
        let original = Rope::from(html.as_str());
        let at = html.rfind("call").unwrap();
        let mut edited = original.clone();
        edited.replace(at..at + 4, "otherFn");
        let edit = tree_edit(&EditorEdit {
            start_byte: at,
            old_end_byte: at + 4,
            new_end_byte: at + 7,
            start_position: original.offset_to_point(at),
            old_end_position: original.offset_to_point(at + 4),
            new_end_position: edited.offset_to_point(at + 7),
        });
        let cancel = AtomicBool::new(false);
        let mut cold = Vec::new();
        let mut warm = Vec::new();
        let check = |tree: &tree_sitter::Tree, text: &Rope, range: Range<usize>| {
            assert!(!tree.root_node().has_error());
            let head = range.start + 1;
            let found = super::html::Navigation::default().step(
                tree.root_node(),
                text,
                Selection { anchor: head, head },
                Command::Parent,
                &|| false,
            );
            assert_eq!(found.range(), range);
            black_box(found);
        };
        for _ in 0..RUNS {
            let start = Instant::now();
            let deadline = start + PARSE_LIMIT;
            let mut tree = block_on(parse_document(
                Grammar::Html,
                &original,
                None,
                &cancel,
                deadline,
                PARSE_SLICE,
            ))
            .unwrap();
            check(&tree, &original, at..at + 4);
            cold.push(start.elapsed().as_secs_f64() * 1000.0);

            let start = Instant::now();
            let deadline = start + PARSE_LIMIT;
            let mut repair = Repair::default();
            assert!(repair.record(std::iter::once(edit)));
            repair.apply(&mut tree, &cancel, deadline).unwrap();
            let next = block_on(parse_document(
                Grammar::Html,
                &edited,
                Some(&tree),
                &cancel,
                deadline,
                PARSE_SLICE,
            ))
            .unwrap();
            drop(tree);
            check(&next, &edited, at..at + 7);
            warm.push(start.elapsed().as_secs_f64() * 1000.0);
        }
        let summarize = |times: &mut Vec<f64>| {
            times.sort_by(f64::total_cmp);
            (
                (times[RUNS / 2 - 1] + times[RUNS / 2]) / 2.0,
                times[(RUNS * 95).div_ceil(100) - 1],
            )
        };
        println!("dense HTML ({} bytes, {RUNS} runs), ms", original.len());
        println!("cold raw ms: {cold:.3?}");
        println!("edited raw ms: {warm:.3?}");
        println!("cold median/P95: {:.3?}", summarize(&mut cold));
        println!("edited median/P95: {:.3?}", summarize(&mut warm));
    }

    fn select(h: &Harness, cx: &mut TestAppContext, range: Range<usize>) {
        h.update(cx, |view, window, cx| {
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                editor.set_selected_range(range, cx);
            });
        });
        cx.run_until_parked();
    }

    fn assert_selection(h: &Harness, cx: &mut TestAppContext, range: Range<usize>, reversed: bool) {
        h.update(cx, |view, _, cx| {
            let editor = view.pane(Side::Left).editor.read(cx);
            let notice = match &view.notice {
                Some(crate::Notice::Error(message) | crate::Notice::Info(message)) => Some(message),
                _ => None,
            };
            assert_eq!(editor.selected_range(), range, "editor notice: {notice:?}");
            assert_eq!(editor.is_selection_reversed(), reversed);
        });
    }

    #[gpui_test_core::test]
    fn sql_shortcuts_match_the_desktop_language_loader(cx: &mut TestAppContext) {
        check_structure_shortcuts(cx, include_str!("../../../tests/fixtures/editor-sql.json"));
    }

    #[gpui_test_core::test]
    fn php_shortcuts_match_the_desktop_language_loader(cx: &mut TestAppContext) {
        check_structure_shortcuts(cx, include_str!("../../../tests/fixtures/editor-php.json"));
    }

    #[gpui_test_core::test]
    fn wast_shortcuts_match_the_desktop_language_loader(cx: &mut TestAppContext) {
        check_structure_shortcuts(cx, include_str!("../../../tests/fixtures/editor-wast.json"));
    }

    #[gpui_test_core::test]
    fn changing_sass_indentation_reparents_the_cached_selection(cx: &mut TestAppContext) {
        let source = ".甲\n  .child\n    color: red\n.footer\n  width: 0";
        let h = Harness::open_named(cx, ["theme.sass", "other.sass"], [source.as_bytes(), b""]);
        let property = source.find("color").unwrap();
        let check_parent = |cx: &mut TestAppContext, property: usize, block: Range<usize>| {
            select(&h, cx, property + 1..property + 1);
            for _ in 0..3 {
                h.press(cx, PARENT);
            }
            assert_selection(&h, cx, block, false);
        };
        check_parent(
            cx,
            property,
            source.find(".child").unwrap() + 6..source.find(".footer").unwrap(),
        );
        h.update(cx, |view, window, cx| {
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.set_selected_range(property - 2..property, cx);
                editor.replace("", window, cx);
            });
        });
        cx.run_until_parked();
        check_parent(
            cx,
            property - 2,
            ".甲".len()..source.find(".footer").unwrap() - 2,
        );
        h.press(
            cx,
            if cfg!(target_os = "macos") {
                "cmd-z"
            } else {
                "ctrl-z"
            },
        );
        h.assert_text(cx, Side::Left, source);
        check_parent(
            cx,
            property,
            source.find(".child").unwrap() + 6..source.find(".footer").unwrap(),
        );
    }

    #[gpui_test_core::test]
    fn stream_checkpoints_follow_multiline_edits_and_undo(cx: &mut TestAppContext) {
        let prefix = "int x;\n".repeat(125);
        let source = format!("{prefix}/* 跨行\n甲\n乙\nfield.Target\n*/");
        let h = Harness::open_named(cx, ["sample.cs", "other.txt"], [source.as_bytes(), b""]);
        let word = source.find("Target").unwrap();
        let check = |cx: &mut TestAppContext, at: usize, expected: Range<usize>| {
            select(&h, cx, at..at);
            h.press(cx, PARENT);
            assert_selection(&h, cx, expected, false);
        };
        check(cx, word + 1, word - 6..word + 6);
        // The first query after the edit resumes from inside the comment at
        // row 128. Closing it here changes the token under the original caret.
        let change = source.find("field.").unwrap();
        select(&h, cx, change..change);
        h.update(cx, |view, window, cx| {
            view.pane(Side::Left)
                .editor
                .update(cx, |editor, cx| editor.replace("*/ ", window, cx));
        });
        cx.run_until_parked();
        check(cx, word + 4, word + 3..word + 9);
        h.press(
            cx,
            if cfg!(target_os = "macos") {
                "cmd-z"
            } else {
                "ctrl-z"
            },
        );
        h.assert_text(cx, Side::Left, &source);
        check(cx, word + 1, word - 6..word + 6);
    }

    #[gpui_test_core::test]
    fn perl_heredoc_navigation_updates_after_editing_the_terminator(cx: &mut TestAppContext) {
        let payload = "中文🧪 $value\n".repeat(130);
        let body = format!("my $example = <<PAYLOAD;\n{payload}");
        let source = format!("{body}END\nprint 42;");
        let h = Harness::open_named(cx, ["example.pl", "other.txt"], [source.as_bytes(), b""]);
        let check = |cx: &mut TestAppContext, print: usize, token_len: usize| {
            select(&h, cx, print + 1..print + 1);
            h.press(cx, PARENT);
            assert_selection(&h, cx, print..print + token_len, false);
        };
        check(cx, body.len() + "END\n".len(), "print 42;".len());
        select(&h, cx, body.len()..body.len() + "END".len());
        h.update(cx, |view, window, cx| {
            view.pane(Side::Left)
                .editor
                .update(cx, |editor, cx| editor.replace("PAYLOAD", window, cx));
        });
        cx.run_until_parked();
        h.assert_text(cx, Side::Left, &format!("{body}PAYLOAD\nprint 42;"));
        check(cx, body.len() + "PAYLOAD\n".len(), "print".len());
        h.press(
            cx,
            if cfg!(target_os = "macos") {
                "cmd-z"
            } else {
                "ctrl-z"
            },
        );
        h.assert_text(cx, Side::Left, &source);
        check(cx, body.len() + "END\n".len(), "print 42;".len());
    }

    #[test]
    fn desktop_filename_navigation_coverage() {
        // The desktop comment-command test loads the actual language for every
        // one of these names, including special basenames and mixed-case aliases.
        let groups: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/editor-language-defaults.json"
        ))
        .unwrap();
        let mut missing = Vec::new();
        let mut trees = 0;
        let mut streams = 0;
        for group in groups.as_array().unwrap() {
            for name in group["files"].as_array().unwrap() {
                let name = name.as_str().unwrap();
                match super::Mode::for_name(name) {
                    Some(super::Mode::Tree(_)) => trees += 1,
                    Some(super::Mode::Stream(_)) => streams += 1,
                    None => missing.push(name),
                }
            }
        }
        missing.sort_unstable();
        println!(
            "Structured: {trees}, stream: {streams}, pending: {}",
            missing.len()
        );
        assert!(
            missing.is_empty(),
            "missing syntax navigation for {missing:?}"
        );
    }

    #[gpui_test_core::test]
    fn stream_shortcuts_match_the_desktop_language_loader(cx: &mut TestAppContext) {
        check_structure_shortcuts(
            cx,
            include_str!("../../../tests/fixtures/editor-stream-navigation.json"),
        );
    }

    #[gpui_test_core::test]
    fn plain_json_keeps_object_navigation(cx: &mut TestAppContext) {
        let source = r#"{"@id":[{"label":"x"}]}"#;
        let h = Harness::open_named(cx, ["nested.json", "other.txt"], [source.as_bytes(), b""]);
        select(&h, cx, 0..0);
        h.press(cx, RIGHT);
        assert_selection(&h, cx, source.len()..source.len(), false);
    }

    #[gpui_test_core::test]
    fn legacy_shortcuts_match_the_desktop_language_loader(cx: &mut TestAppContext) {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/editor-legacy-modes.json"
        ))
        .unwrap();
        check_structure_shortcuts(cx, &fixture["navigation"].to_string());
    }

    #[gpui_test_core::test]
    fn changing_cython_tab_width_rebuilds_navigation_and_highlighting(cx: &mut TestAppContext) {
        let source = "if test:\n  if flag:\n    keep()\n\t '甲''乙'";
        let h = Harness::open_named(cx, ["tabs.pyx", "other.txt"], [source.as_bytes(), b""]);
        let start = source.find("'甲'").unwrap();
        for (width, end) in [
            (4, source.len()),
            (2, start + "'甲'".len()),
            (4, source.len()),
        ] {
            h.update(cx, |view, window, cx| {
                let mut display = view.display;
                display.tab_width = width;
                view.apply_display(display, window, cx);
                assert_eq!(view.pane(Side::Left).syntax_tab_width, Some(width));
            });
            cx.run_until_parked();
            select(&h, cx, start + 1..start + 1);
            h.press(cx, PARENT);
            assert_selection(&h, cx, start..end, false);
        }
        h.assert_text(cx, Side::Left, source);
    }

    #[gpui_test_core::test]
    fn changing_cobol_tab_width_reclassifies_fixed_columns(cx: &mut TestAppContext) {
        let source = "\tDISPLAY \"中文🧪\".";
        let h = Harness::open_named(cx, ["hello.cob", "other.txt"], [source.as_bytes(), b""]);
        for (width, end) in [(4, 3), (8, 8), (4, 3)] {
            h.update(cx, |view, window, cx| {
                let mut display = view.display;
                display.tab_width = width;
                view.apply_display(display, window, cx);
                assert_eq!(view.pane(Side::Left).syntax_tab_width, Some(width));
            });
            cx.run_until_parked();
            select(&h, cx, 2..2);
            h.press(cx, PARENT);
            assert_selection(&h, cx, 1..end, false);
        }
        h.assert_text(cx, Side::Left, source);
    }

    #[gpui_test_core::test]
    fn template_shortcuts_match_the_desktop_language_loader(cx: &mut TestAppContext) {
        check_structure_shortcuts(
            cx,
            include_str!("../../../tests/fixtures/editor-template-navigation.json"),
        );
    }

    #[gpui_test_core::test]
    fn indented_sass_shortcuts_match_the_desktop_language_loader(cx: &mut TestAppContext) {
        check_structure_shortcuts(cx, include_str!("../../../tests/fixtures/editor-sass.json"));
    }

    #[gpui_test_core::test]
    fn stylesheet_shortcuts_match_the_desktop_language_loader(cx: &mut TestAppContext) {
        check_structure_shortcuts(
            cx,
            include_str!("../../../tests/fixtures/editor-stylesheet.json"),
        );
    }

    fn check_structure_shortcuts(cx: &mut TestAppContext, fixture: &str) {
        let cases: serde_json::Value = serde_json::from_str(fixture).unwrap();
        for case in cases.as_array().unwrap() {
            let doc = case["doc"].as_str().unwrap();
            let file = case["file"].as_str().unwrap();
            let rope = Rope::from(doc);
            let byte = |value: &serde_json::Value| {
                rope.utf16_to_byte_idx(value.as_u64().unwrap() as usize)
            };
            let start = byte(&case["start"]);
            let h = Harness::open_named(cx, [file, "other.txt"], [doc.as_bytes(), b"other"]);
            for (key, field, extend) in [
                (PARENT, "parents", false),
                (RIGHT, "right", false),
                (
                    if cfg!(target_os = "macos") {
                        "ctrl-left"
                    } else {
                        "alt-left"
                    },
                    "left",
                    false,
                ),
                (SELECT_LEFT, "left", true),
                (
                    if cfg!(target_os = "macos") {
                        "ctrl-shift-right"
                    } else {
                        "alt-shift-right"
                    },
                    "right",
                    true,
                ),
            ] {
                select(&h, cx, start..start);
                let mut expected = start..start;
                for position in case[field].as_array().unwrap() {
                    let (anchor, head) = if field == "parents" {
                        (byte(&position[0]), byte(&position[1]))
                    } else {
                        let head = byte(position);
                        (if extend { start } else { head }, head)
                    };
                    let next = anchor.min(head)..anchor.max(head);
                    // A CodeMirror stop inside a UTF-16 surrogate pair can
                    // project to the range already selected in the UTF-8 rope.
                    if next == expected {
                        continue;
                    }
                    expected = next;
                    h.press(cx, key);
                    h.update(cx, |view, _, cx| {
                        let editor = view.pane(Side::Left).editor.read(cx);
                        assert_eq!(editor.selected_range(), expected, "{file} {key}: {doc}");
                        assert_eq!(editor.is_selection_reversed(), head < anchor);
                    });
                }
                if field == "parents" {
                    h.press(cx, key);
                    assert_selection(&h, cx, expected, false);
                }
            }
            h.update(cx, |view, _, cx| assert!(!view.has_unsaved(cx)));
        }
    }

    #[gpui_test_core::test]
    fn c_family_parent_shortcut_matches_the_desktop_language_loader(cx: &mut TestAppContext) {
        let cases: serde_json::Value =
            serde_json::from_str(include_str!("../../../tests/fixtures/editor-c-family.json"))
                .unwrap();
        for case in cases.as_array().unwrap() {
            let doc = case["doc"].as_str().unwrap();
            let caret = doc.find(case["caret"].as_str().unwrap()).unwrap() + 1;
            for file in case["files"].as_array().unwrap() {
                let file = file.as_str().unwrap();
                let h = Harness::open_named(cx, [file, "plain.txt"], [doc.as_bytes(), b"other"]);
                select(&h, cx, caret..caret);
                for parent in case["parents"].as_array().unwrap() {
                    h.press(cx, PARENT);
                    let expected = parent.as_str().unwrap();
                    h.update(cx, |view, _, cx| {
                        let editor = view.pane(Side::Left).editor.read(cx);
                        assert_eq!(&doc[editor.selected_range()], expected, "{file}");
                        assert!(!view.has_unsaved(cx));
                    });
                }
            }
        }
    }

    #[test]
    fn c_only_keywords_remain_navigable_in_a_shared_header_after_a_language_change() {
        let parse_header = |src: &str, old: Option<&tree_sitter::Tree>| {
            futures_lite::future::block_on(parse_document(
                Grammar::COrCpp,
                &Rope::from(src),
                old,
                &AtomicBool::new(false),
                Instant::now() + PARSE_LIMIT,
                PARSE_SLICE,
            ))
            .unwrap()
        };
        let c = "int get(int class) { int template = class; return template; }";
        let cpp = "template<class T> struct Port { T read() const; };";
        let mut tree = parse_header(c, None);
        assert!(!tree.root_node().has_error());
        assert_eq!(*tree.language(), tree_sitter_c::LANGUAGE.into());
        for (before, after) in [(c, cpp), (cpp, c)] {
            tree.edit(&tree_sitter::InputEdit {
                start_byte: 0,
                old_end_byte: before.len(),
                new_end_byte: after.len(),
                start_position: tree_sitter::Point::new(0, 0),
                old_end_position: tree_sitter::Point::new(0, before.len()),
                new_end_position: tree_sitter::Point::new(0, after.len()),
            });
            tree = parse_header(after, Some(&tree));
            let fresh = parse_header(after, None);
            assert!(!tree.root_node().has_error());
            assert_eq!(*tree.language(), *fresh.language());
            assert_eq!(tree.root_node().to_sexp(), fresh.root_node().to_sexp());
        }
    }

    #[gpui_test_core::test]
    fn vue_template_selection_matches_the_tauri_single_cursor_commands(cx: &mut TestAppContext) {
        let src = r#"<template><p :title="user.name" @click="save(item)" v-if="shown">甲 {{ format(user.name) }} 乙 {{ next }}</p></template>"#;
        let h = Harness::open_named(cx, ["Panel.VUE", "right.txt"], [src.as_bytes(), b"right"]);
        // Generated with the installed Vue language, the default single selection
        // and five consecutive selectParentSyntax commands. All offsets are UTF-8.
        for (word, ranges) in [
            ("user.name", [21..25, 21..30, 20..31, 13..31, 10..65]),
            ("item", [45..49, 44..50, 40..50, 39..51, 32..51]),
            ("shown", [58..63, 57..64, 52..64, 10..65, 10..111]),
            ("format", [72..78, 72..89, 71..90, 69..92, 65..107]),
            ("next", [100..104, 99..105, 97..107, 65..107, 10..111]),
        ] {
            let at = src.find(word).unwrap() + 1;
            select(&h, cx, at..at);
            for range in ranges {
                h.press(cx, PARENT);
                assert_selection(&h, cx, range, false);
            }
        }
        // Replacing a binding must invalidate both the HTML and expression tree.
        let at = src.find("item").unwrap();
        select(&h, cx, at..at + 4);
        h.visual(cx).simulate_input("newValue");
        h.frame(cx);
        select(&h, cx, at + 1..at + 1);
        h.press(cx, PARENT);
        assert_selection(&h, cx, at..at + 8, false);
        h.assert_text(cx, Side::Right, "right");
    }

    #[gpui_test_core::test]
    fn select_all_occurrences_can_expand_and_replace_both_arrays(cx: &mut TestAppContext) {
        let text = r#"{"甲":[123,456],"🧪":[123,234]}"#;
        let h = Harness::open_named(cx, ["left.json", "right.json"], [text.as_bytes(); 2]);
        select(&h, cx, 25..28);
        h.press(
            cx,
            if cfg!(target_os = "macos") {
                "cmd-shift-l"
            } else {
                "ctrl-shift-l"
            },
        );
        h.press(cx, PARENT);
        h.update(cx, |view, _, cx| {
            let s = view.editor_selection_stamp(Side::Left, cx).unwrap();
            assert_eq!(s.selection.range(), 24..33);
            assert_eq!(s.additional.unwrap()[0].range(), 7..16);
        });
        h.visual(cx).simulate_input("0");
        h.frame(cx);
        h.assert_text(cx, Side::Left, r#"{"甲":0,"🧪":0}"#);
        h.press(
            cx,
            if cfg!(target_os = "macos") {
                "cmd-z"
            } else {
                "ctrl-z"
            },
        );
        h.assert_text(cx, Side::Left, text);
        h.assert_text(cx, Side::Right, text);
    }

    #[gpui_test_core::test]
    fn multi_cursor_indent_changes_selected_lines_once_and_keeps_mixed_endings(
        cx: &mut TestAppContext,
    ) {
        let source = "{\r\n\"甲\":1,\r\"skip\":2,\n\"🧪\":3\r\n}\n";
        let original = "{\n\"甲\":1,\n\"skip\":2,\n\"🧪\":3\n}\n";
        let formatted = "{\n  \"甲\":1,\n\"skip\":2,\n  \"🧪\":3\n}\n";
        let h = Harness::open_named(cx, ["left.json", "right.json"], [source.as_bytes(); 2]);
        let last = original.find('3').unwrap();
        let first = original.find('1').unwrap();
        select(&h, cx, last..last);
        h.update(cx, |view, _, cx| {
            view.add_editor_selection(Side::Left, first..first, cx);
        });
        let key = if cfg!(target_os = "macos") {
            "cmd-alt-\\"
        } else {
            "ctrl-alt-\\"
        };
        h.press(cx, key);
        h.assert_text(cx, Side::Left, formatted);
        h.update(cx, |view, window, cx| {
            let state = view
                .editor_selection_stamp(Side::Left, cx)
                .expect("mapped selections");
            assert_eq!(state.selection.range(), 32..32);
            assert_eq!(state.additional.unwrap()[0].range(), 10..10);
            assert!(view.save_all(window, cx));
        });
        h.frame(cx);
        assert_eq!(
            std::fs::read_to_string(&h.paths[0]).unwrap(),
            source
                .replace("\"甲\"", "  \"甲\"")
                .replace("\"🧪\"", "  \"🧪\"")
        );
        h.press(
            cx,
            if cfg!(target_os = "macos") {
                "cmd-z"
            } else {
                "ctrl-z"
            },
        );
        h.assert_text(cx, Side::Left, original);
        h.assert_text(cx, Side::Right, original);
    }

    #[gpui_test_core::test]
    fn multiple_syntax_selections_match_codemirror_in_both_editor_layouts(cx: &mut TestAppContext) {
        // UTF-8 equivalents of CodeMirror's anchor/head pairs. The rightmost
        // cursor is primary; the emoji before it occupies two UTF-16 units.
        let text = r#"{"甲":[123,456],"🧪":[789,234]}"#;
        let h = Harness::open_named(cx, ["left.json", "right.json"], [text.as_bytes(); 2]);
        let reset = |cx: &mut TestAppContext| {
            select(&h, cx, 26..26);
            h.update(cx, |view, _, cx| {
                view.panes[Side::Left.index()].cursors.mark(false);
                view.add_editor_selection(Side::Left, 9..9, cx);
            });
        };
        let check = |cx: &mut TestAppContext, primary, other: Option<(usize, usize)>| {
            h.update(cx, |view, _, cx| {
                let state = view
                    .editor_selection_stamp(Side::Left, cx)
                    .expect("complete selection set");
                assert_eq!((state.selection.anchor, state.selection.head), primary);
                let ranges = state
                    .additional
                    .iter()
                    .flat_map(|set| set.iter().map(|s| (s.anchor, s.head)))
                    .collect::<Vec<_>>();
                assert_eq!(ranges, other.into_iter().collect::<Vec<_>>());
            });
        };
        for aligned in [true, false] {
            h.update(cx, |view, window, cx| {
                let mut display = view.display;
                display.align_changes = aligned;
                view.apply_display(display, window, cx);
            });
            reset(cx);
            for (primary, other) in [
                ((25, 28), Some((8, 11))),
                ((24, 33), Some((7, 16))),
                ((17, 33), Some((1, 16))),
                ((0, 34), None),
            ] {
                h.press(cx, PARENT);
                check(cx, primary, other);
            }
            reset(cx);
            let extend_right = if cfg!(target_os = "macos") {
                "ctrl-shift-right"
            } else {
                "alt-shift-right"
            };
            for (key, primary, other) in [
                (SELECT_LEFT, (26, 25), (9, 8)),
                (SELECT_LEFT, (26, 24), (9, 7)),
                (extend_right, (26, 33), (9, 16)),
                (RIGHT, (34, 34), (23, 23)),
            ] {
                h.press(cx, key);
                check(cx, primary, Some(other));
            }
            reset(cx);
            h.update(cx, |view, window, cx| {
                view.structure_command(Command::Parent, window, cx);
                view.add_editor_selection(Side::Left, 13..13, cx);
            });
            h.frame(cx);
            h.update(cx, |view, _, cx| {
                let s = view.editor_selection_stamp(Side::Left, cx).unwrap();
                assert_eq!(s.selection.range(), 26..26);
                assert_eq!(s.additional.unwrap().len(), 2);
                assert!(!view.has_unsaved(cx));
            });
        }
    }

    #[gpui_test_core::test]
    fn editor_shortcuts_expand_readonly_unicode_and_never_copy_at_a_boundary(
        cx: &mut TestAppContext,
    ) {
        let src = r#"{"甲": ["🧪", {"n": 4}]}"#;
        let h = Harness::open_named(cx, ["left.JSON", "right.txt"], [src.as_bytes(), b"keep me"]);
        let start = src.find("🧪").unwrap() - 1;
        let after = start + "\"🧪\"".len();
        let array = src.find('[').unwrap()..src.find(']').unwrap() + 1;
        h.update(cx, |view, window, cx| {
            let mut display = view.display;
            display.syntax_highlight = false;
            view.apply_display(display, window, cx);
            view.toggle_lock(Side::Left, window, cx);
        });
        select(&h, cx, start + 1..start + 1);
        h.press(cx, PARENT);
        assert_selection(&h, cx, start..after, false);
        h.press(cx, PARENT);
        assert_selection(&h, cx, array.clone(), false);
        h.update(cx, |view, _, _| assert!(view.structure.cached.is_some()));
        select(&h, cx, array.start..array.start);
        h.press(cx, RIGHT);
        assert_selection(&h, cx, array.end..array.end, false);
        h.press(cx, SELECT_LEFT);
        assert_selection(&h, cx, array, true);
        select(&h, cx, src.len()..src.len());
        h.press(cx, RIGHT);
        assert_selection(&h, cx, src.len()..src.len(), false);
        h.assert_text(cx, Side::Left, src);
        h.assert_text(cx, Side::Right, "keep me");
        h.update(cx, |view, _, cx| assert!(!view.has_unsaved(cx)));
    }

    #[gpui_test_core::test]
    fn html_shortcuts_move_between_scripts_and_tags_and_reject_stale_regions(
        cx: &mut TestAppContext,
    ) {
        let src = "甲🧪<main><script>\n  const v = call(1, y);\n</script><p>tail</p></main>";
        let h = Harness::open_named(cx, ["page.HTML", "right.txt"], [src.as_bytes(), b"other"]);
        let open = src.find("(1").unwrap();
        let close = src.find(");").unwrap() + 1;
        select(&h, cx, open..open);
        h.press(cx, RIGHT);
        assert_selection(&h, cx, close..close, false);
        h.press(cx, SELECT_LEFT);
        assert_selection(&h, cx, open..close, true);
        let closing_tag = src.find("</script>").unwrap();
        let body = src.find('\n').unwrap();
        select(&h, cx, body..body);
        h.press(cx, RIGHT);
        let keyword_end = src.find("const").unwrap() + "const".len();
        assert_selection(&h, cx, keyword_end..keyword_end, false);
        select(&h, cx, closing_tag..closing_tag);
        h.press(cx, SELECT_LEFT);
        assert_selection(&h, cx, open..closing_tag, true);
        select(&h, cx, closing_tag..closing_tag);
        h.press(cx, RIGHT);
        let after_tag = closing_tag + "</script>".len();
        assert_selection(&h, cx, after_tag..after_tag, false);
        h.assert_text(cx, Side::Right, "other");

        let call = src.find("call").unwrap();
        select(&h, cx, call + 1..call + 1);
        h.update(cx, |view, window, cx| {
            view.structure_command(Command::Parent, window, cx);
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.replace("X", window, cx);
            });
        });
        cx.run_until_parked();
        let edited = src.replacen("call", "cXall", 1);
        h.assert_text(cx, Side::Left, &edited);
        assert_selection(&h, cx, call + 2..call + 2, false);
        h.press(cx, PARENT);
        assert_selection(&h, cx, call..call + "cXall".len(), false);
    }

    #[gpui_test_core::test]
    fn markdown_shortcut_uses_only_the_current_versions_inline_tree(cx: &mut TestAppContext) {
        let src = "甲🧪 **bold** and `word`.\n";
        let h = Harness::open_named(cx, ["left.MD", "right.txt"], [src.as_bytes(), b"other"]);
        let bold = src.find("bold").unwrap();
        select(&h, cx, bold + 1..bold + 1);
        h.press(cx, PARENT);
        assert_selection(&h, cx, bold - 2..bold + 6, false);
        h.press(cx, PARENT);
        assert_selection(&h, cx, 0..src.len() - 1, false);

        select(&h, cx, bold..bold);
        h.update(cx, |view, window, cx| {
            view.structure_command(Command::Parent, window, cx);
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.replace("新🧪", window, cx);
            });
        });
        cx.run_until_parked();
        let added = "新🧪".len();
        assert_selection(&h, cx, bold + added..bold + added, false);
        h.press(cx, PARENT);
        assert_selection(&h, cx, bold - 2..bold + 6 + added, false);
        h.press(cx, PARENT);
        assert_selection(&h, cx, 0..src.len() - 1 + added, false);
        h.assert_text(cx, Side::Left, "甲🧪 **新🧪bold** and `word`.\n");
        h.assert_text(cx, Side::Right, "other");
    }

    #[gpui_test_core::test]
    fn dense_html_first_navigation_and_unicode_edits_repair_the_cached_tree(
        cx: &mut TestAppContext,
    ) {
        let mut original = DENSE_ROW.repeat(30_000);
        original.push_str(DENSE_TAIL);
        let h = Harness::open_named(cx, ["left.html", "right.html"], [original.as_bytes(); 2]);
        h.update(cx, |view, window, cx| {
            let mut display = view.display;
            display.syntax_highlight = false;
            view.apply_display(display, window, cx);
        });
        let at = original.rfind("call").unwrap();
        select(&h, cx, at + 1..at + 1);
        h.press(cx, PARENT);
        assert_selection(&h, cx, at..at + 4, false);

        let opener = original.find("<script>").unwrap();
        let added = "甲🧪\n";
        h.update(cx, |view, window, cx| {
            let editor = &view.pane(Side::Left).editor;
            editor.update(cx, |editor, cx| {
                editor.set_selected_range(opener..opener, cx);
                editor.add_selection(at..at, cx);
                editor.replace(added, window, cx);
            });
        });
        cx.run_until_parked();
        let mut changed = original;
        changed.insert_str(at, added);
        changed.insert_str(opener, added);
        h.assert_text(cx, Side::Left, &changed);
        h.update(cx, |view, _, _| {
            let pane = view.pane(Side::Left);
            let cache = view.structure.cached.as_ref().unwrap();
            assert_eq!(
                cache.document,
                ccmp_service::DocumentVersion::from(pane.doc.as_ref().unwrap())
            );
            assert_eq!(cache.repair.edits.len(), 2);
        });
        let at = at + 2 * added.len();
        select(&h, cx, at + 1..at + 1);
        h.press(cx, PARENT);
        assert_selection(&h, cx, at..at + 4, false);
        h.update(cx, |view, _, _| {
            assert!(
                view.structure
                    .cached
                    .as_ref()
                    .unwrap()
                    .repair
                    .edits
                    .is_empty()
            );
        });
        // Replacing the buffer exceeds the delta budget; the old tree
        // must not be paired with a later document of the same name.
        h.update(cx, |view, window, cx| {
            let editor = &view.pane(Side::Left).editor;
            editor.update(cx, |editor, cx| {
                editor.set_selected_range(0..changed.len(), cx);
                editor.replace("<script>wrap(a)</script>", window, cx);
            });
        });
        cx.run_until_parked();
        h.update(cx, |view, _, _| assert!(view.structure.cached.is_none()));
        let at = "<script>".len();
        select(&h, cx, at + 1..at + 1);
        h.press(cx, PARENT);
        assert_selection(&h, cx, at..at + "wrap".len(), false);
    }

    #[gpui_test_core::test]
    fn queued_selection_is_rebased_but_an_edit_or_focus_change_cancels_it(cx: &mut TestAppContext) {
        let src = "fn f() { let v = Some(3); }";
        let h = Harness::open_named(cx, ["left.rs", "right.txt"], [src.as_bytes(), b"other"]);
        let start = src.find("Some").unwrap();
        select(&h, cx, start..start);
        h.update(cx, |view, window, cx| {
            view.structure_command(Command::Parent, window, cx);
            view.structure_command(Command::Parent, window, cx);
        });
        cx.run_until_parked();
        assert_selection(&h, cx, start..start + "Some(3)".len(), false);

        h.update(cx, |view, window, cx| {
            view.structure_command(Command::Parent, window, cx);
            view.pane(Side::Right)
                .editor
                .update(cx, |editor, cx| editor.focus(window, cx));
        });
        cx.run_until_parked();
        assert_selection(&h, cx, start..start + "Some(3)".len(), false);

        select(&h, cx, start..start);
        h.update(cx, |view, window, cx| {
            view.structure_command(Command::Parent, window, cx);
            view.pane(Side::Left)
                .editor
                .update(cx, |editor, cx| editor.replace("X", window, cx));
        });
        cx.run_until_parked();
        let edited = "fn f() { let v = XSome(3); }";
        h.assert_text(cx, Side::Left, edited);
        assert_selection(&h, cx, start + 1..start + 1, false);
        h.press(cx, PARENT);
        assert_selection(&h, cx, start..start + "XSome".len(), false);
    }
}
