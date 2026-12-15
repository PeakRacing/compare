//! Markdown list and quote editing. Large documents prepare their block tree
//! in the background. Each edit remains one native undo transaction.

use std::{
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use ccmp_service::{DocumentVersion, LineEndingEdit, Utf8Edit};
use gpui_kit::{
    App, AppContext as _, Context, EntityId, EntityInputHandler as _, KeyBinding, Task, Window,
    component::input::{Rope, RopeExt},
};
use smallvec::SmallVec;
use tree_sitter::{InputEdit, Node, Tree};

use super::{
    Grammar, PARSE_LIMIT, PARSE_SLICE, Repair,
    markdown::{block_bytes, parse_blocks},
    parse_document_language,
};
use crate::{Side, Workspace, delta::same_snapshot, display_workspace, geometry};

const INLINE_SOURCE: usize = 128 * 1024;
const MAX_PREFIX: usize = 256;
const MAX_DEPTH: usize = 32;
const BUDGET: Duration = Duration::from_millis(5);

gpui_kit::actions!(ccmp_native, [MarkdownBackspace]);

pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(
        "backspace",
        MarkdownBackspace,
        Some("NativeComparison > (Input && mode == editor)"),
    )]);
}

#[derive(Clone, Copy)]
pub(crate) enum Key {
    Enter,
    Backspace,
}

struct Plan {
    replacement: Utf8Edit,
    caret: usize,
    endings: Option<LineEndingEdit>,
}

pub(super) struct BlockCache {
    pub(super) editor: EntityId,
    document: DocumentVersion,
    pub(super) tree: Option<Tree>,
    repair: Repair,
    pending: Option<BlockTask>,
}

struct BlockTask {
    cancel: Arc<AtomicBool>,
    _task: Task<()>,
}

impl Drop for BlockTask {
    fn drop(&mut self) {
        self.cancel.store(true, Relaxed);
    }
}

impl BlockCache {
    pub(super) fn record(
        &mut self,
        before: DocumentVersion,
        after: DocumentVersion,
        edits: impl ExactSizeIterator<Item = InputEdit>,
    ) -> bool {
        if self.document != before || before.id != after.id || !self.repair.record(edits) {
            return false;
        }
        self.document = after;
        true
    }

    fn take_previous_tree(&mut self) -> Option<(Tree, Repair)> {
        if self.repair.edits.is_empty() {
            return None;
        }
        self.tree
            .take()
            .map(|tree| (tree, std::mem::take(&mut self.repair)))
    }
}

impl Workspace {
    pub(crate) fn warm_markdown_blocks(
        &mut self,
        side: Side,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = self.pane(side);
        let Some(doc) = pane.doc.as_ref() else { return };
        let editor = pane.editor.entity_id();
        if doc.byte_length <= INLINE_SOURCE
            || display_workspace::fast_view(doc)
            || doc.lossy
            || !super::newline::is_markdown(&pane.editor.read(cx).language_name())
        {
            if self
                .structure
                .markdown_blocks
                .as_ref()
                .is_some_and(|cache| cache.editor == editor)
            {
                self.structure.clear_markdown_blocks(cx);
            }
            return;
        }
        if !self.visible || self.command_side(window, cx) != side {
            return;
        }
        let document = DocumentVersion::from(doc);
        let text = pane.committed.clone();
        if let Some(cache) = self
            .structure
            .markdown_blocks
            .as_mut()
            .filter(|cache| cache.editor == editor && cache.document == document)
        {
            // While a worker holds the tree, later edits accumulate for the
            // next repair instead of starting competing parses.
            if let Some(seed) = cache.take_previous_tree() {
                self.parse_markdown_blocks(text, Some(seed), window, cx);
            }
            return;
        }
        self.structure.clear_markdown_blocks(cx);
        self.structure.markdown_blocks = Some(BlockCache {
            editor,
            document,
            tree: None,
            repair: Repair::default(),
            pending: None,
        });
        self.parse_markdown_blocks(text, None, window, cx);
    }

    fn parse_markdown_blocks(
        &mut self,
        text: Rope,
        seed: Option<(Tree, Repair)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cancel = Arc::new(AtomicBool::new(false));
        let work = cx.background_spawn({
            let cancel = cancel.clone();
            async move {
                let mut deadline = Instant::now() + PARSE_LIMIT;
                let old = if let Some((mut tree, edits)) = seed {
                    edits.apply(&mut tree, &cancel, deadline)?;
                    Some(tree)
                } else {
                    None
                };
                parse_document_language(
                    Grammar::Markdown.language(),
                    |offset, _| block_bytes(&text, offset),
                    old.as_ref(),
                    &cancel,
                    &mut deadline,
                    PARSE_SLICE,
                )
                .await
            }
        });
        let task = cx.spawn_in(window, {
            let token = cancel.clone();
            async move |this, cx| {
                let parsed = work.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    let Some(cache) = this.structure.markdown_blocks.as_mut().filter(|cache| {
                        cache
                            .pending
                            .as_ref()
                            .is_some_and(|job| Arc::ptr_eq(&job.cancel, &token))
                    }) else {
                        cx.background_spawn(async move { drop(parsed) }).detach();
                        return;
                    };
                    let Ok(tree) = parsed else {
                        this.structure.clear_markdown_blocks(cx);
                        return;
                    };
                    if cache.repair.edits.is_empty() {
                        cache.tree = Some(tree);
                        cache.pending = None;
                        return;
                    }
                    // Edits made during parsing can change a large region,
                    // such as the contents of a code fence. Repair the tree
                    // on the worker before offering it to an input command.
                    let repair = std::mem::take(&mut cache.repair);
                    let editor = cache.editor;
                    let document = cache.document;
                    let text = this.side_of_editor(editor).and_then(|side| {
                        let pane = this.pane(side);
                        (pane.doc.as_ref().map(DocumentVersion::from) == Some(document))
                            .then(|| pane.committed.clone())
                    });
                    if let Some(text) = text {
                        this.parse_markdown_blocks(text, Some((tree, repair)), window, cx);
                    } else {
                        this.structure.clear_markdown_blocks(cx);
                        cx.background_spawn(async move { drop(tree) }).detach();
                    }
                });
            }
        });
        self.structure
            .markdown_blocks
            .as_mut()
            .expect("active Markdown block request")
            .pending = Some(BlockTask {
            cancel,
            _task: task,
        });
    }

    pub(crate) fn markdown_edit(
        &mut self,
        key: Key,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(side) = self.focused_editor(window, cx) else {
            return false;
        };
        let pane = &self.panes[side.index()];
        let Some(doc) = pane.doc.as_ref() else {
            return false;
        };
        let editor = pane.editor.read(cx);
        if display_workspace::fast_view(doc)
            || doc.lossy
            || !super::newline::is_markdown(&editor.language_name())
        {
            return false;
        }
        if pane.readonly() || geometry::composing(&pane.editor, window, cx) {
            return true;
        }
        let editor = pane.editor.read(cx);
        if pane.cursors.may_have_more || !editor.selected_range().is_empty() {
            return false;
        }
        let at = editor.cursor();
        let text = editor.text();
        let line = Line::at(text, at);
        if (matches!(key, Key::Enter) && line.span.is_empty())
            || !candidate(text, &line, at, key)
            || !same_snapshot(text, &pane.committed)
        {
            return false;
        }
        let deadline = Instant::now() + BUDGET;
        let stop = || Instant::now() >= deadline;
        let plan = if text.len() <= INLINE_SOURCE {
            prepare(&pane.committed, line, at, key, &stop)
        } else {
            let document = DocumentVersion::from(doc);
            let tree = self
                .structure
                .markdown_blocks
                .as_ref()
                .filter(|cache| {
                    cache.editor == pane.editor.entity_id()
                        && cache.document == document
                        && cache.repair.edits.is_empty()
                })
                .and_then(|cache| cache.tree.as_ref());
            let Some(tree) = tree else {
                self.warm_markdown_blocks(side, window, cx);
                return false;
            };
            prepare_from_blocks(&pane.committed, tree.root_node(), line, at, key, &stop)
        };
        let Some(plan) = plan else {
            return false;
        };
        let endings = if doc.mixed_eol {
            if let Some(layout) = plan.endings {
                match self.state.plan_line_edit_endings(
                    DocumentVersion::from(doc),
                    &plan.replacement,
                    Some(layout),
                ) {
                    Ok(endings) => endings,
                    Err(_) => return false,
                }
            } else {
                None
            }
        } else {
            None
        };
        let pane = &mut self.panes[side.index()];
        pane.edit_endings.stage(endings);
        let edit = plan.replacement;
        let after = pane.editor.update(cx, |editor, cx| {
            // The explicit range keeps the original caret for Undo.
            let from = editor.text().byte_to_utf16_idx(edit.from);
            let to = editor.text().byte_to_utf16_idx(edit.to);
            editor.replace_text_in_range(Some(from..to), &edit.insert, window, cx);
            editor.set_selected_range(plan.caret..plan.caret, cx);
            editor.text().clone()
        });
        if edit.from + edit.insert.len() != plan.caret {
            // GPUI records the end of the replacement in Redo; for a
            // packed renumbering the caret belongs on the inserted item.
            pane.selections.remember_replacement_caret(
                pane.committed.clone(),
                after,
                edit.from + edit.insert.len(),
                plan.caret,
            );
        }
        self.active = side;
        self.reset_occurrences(Some(side));
        true
    }
}

struct Line {
    row: usize,
    span: Range<usize>,
}

impl Line {
    fn at(text: &Rope, at: usize) -> Self {
        Self::row(text, text.offset_to_point(at).row)
    }

    fn row(text: &Rope, row: usize) -> Self {
        Self {
            row,
            span: text.line_start_offset(row)..text.line_end_offset(row),
        }
    }
}

fn candidate(text: &Rope, line: &Line, at: usize, key: Key) -> bool {
    match key {
        Key::Enter => matches!(
            text.get_byte(line.span.start),
            Some(b' ' | b'\t' | b'>' | b'+' | b'-' | b'*' | b'0'..=b'9')
        ),
        Key::Backspace => {
            at > line.span.start
                && at - line.span.start <= MAX_PREFIX
                && text.slice(line.span.start..at).bytes().all(|b| {
                    matches!(
                        b,
                        b' ' | b'\t' | b'>' | b'+' | b'-' | b'*' | b'.' | b')' | b'0'
                            ..=b'9' | b'[' | b']' | b'x' | b'X'
                    )
                })
        }
    }
}

fn prepare(text: &Rope, line: Line, at: usize, key: Key, stop: &impl Fn() -> bool) -> Option<Plan> {
    let tree = parse_blocks(text, stop)?;
    prepare_from_blocks(text, tree.root_node(), line, at, key, stop)
}

fn prepare_from_blocks(
    text: &Rope,
    root: Node<'_>,
    line: Line,
    at: usize,
    key: Key,
    stop: &impl Fn() -> bool,
) -> Option<Plan> {
    let left = if at > line.span.start { at - 1 } else { at };
    let node = root.descendant_for_byte_range(left, left + 1)?;
    let layers = contexts(node, text, &line, at, stop)?;
    let last = layers.last()?;
    let mut pieces = Vec::new();
    let caret = match key {
        Key::Enter => insert_line(text, &line, at, &layers, &mut pieces, stop)?,
        Key::Backspace => delete_markup(text, &line, at, last, &mut pieces, stop)?,
    };
    pack(text, pieces, caret, stop)
}

#[derive(Clone)]
struct Marker {
    token: usize,
    end: usize,
    digits: Option<(Range<usize>, u32)>,
    punctuation: char,
    task: bool,
    space: usize,
}

fn list_marker(text: &Rope, start: usize, end: usize) -> Option<Marker> {
    let mut token = start;
    while token < end && matches!(text.get_byte(token), Some(b' ' | b'\t')) {
        if token - start >= MAX_PREFIX {
            return None;
        }
        token += 1;
    }
    let mut sep = token;
    let mut value = 0u32;
    while let Some(b @ b'0'..=b'9') = text.get_byte(sep).filter(|_| sep < end) {
        if sep - token == 9 {
            return None;
        }
        value = value * 10 + u32::from(b - b'0');
        sep += 1;
    }
    let punct = text.get_byte(sep).filter(|_| sep < end)?;
    let ordered = sep != token;
    if !(if ordered {
        matches!(punct, b')' | b'.')
    } else {
        matches!(punct, b'-' | b'+' | b'*')
    }) {
        return None;
    }
    let mut mark_end = sep + 1;
    let first_gap = spaces(text, mark_end, end)?;
    if (!ordered && first_gap == 0)
        || (first_gap == 0 && mark_end < end && text.get_byte(mark_end) != Some(b'\t'))
    {
        return None;
    }
    if ordered && text.get_byte(mark_end) == Some(b'\t') {
        return None;
    }
    if !ordered && (1..=4).contains(&first_gap) {
        let box_at = mark_end + first_gap;
        if box_at + 3 < end
            && text.get_byte(box_at) == Some(b'[')
            && matches!(text.get_byte(box_at + 1), Some(b' ' | b'x' | b'X'))
            && text.get_byte(box_at + 2) == Some(b']')
            && text.get_byte(box_at + 3) == Some(b' ')
        {
            mark_end = box_at + 3;
        }
    }
    let task = mark_end != sep + 1;
    let mut space = spaces(text, mark_end, end)?;
    // In Markdown, padding beyond the marker is code content when there
    // are four extra spaces. Match the installed language's marker width.
    if space >= (if ordered { 4 } else { 5 }) {
        space -= 4
    }
    Some(Marker {
        token,
        end: mark_end,
        digits: ordered.then_some((token..sep, value)),
        punctuation: char::from(punct),
        task,
        space,
    })
}

fn spaces(text: &Rope, start: usize, end: usize) -> Option<usize> {
    let mut at = start;
    while at < end && text.get_byte(at) == Some(b' ') {
        if at - start >= MAX_PREFIX {
            return None;
        }
        at += 1;
    }
    Some(at - start)
}

fn column(text: &Rope, range: Range<usize>, limit: usize) -> usize {
    let mut column = 0;
    for ch in text.slice(range).chars() {
        if column >= limit {
            return limit;
        }
        column += if ch == '\t' {
            4 - column % 4
        } else {
            ch.len_utf16()
        };
    }
    column.min(limit)
}

fn at_column(text: &Rope, line: &Line, target: usize) -> Option<usize> {
    let mut pos = line.span.start;
    let mut col = 0;
    for b in text.slice(line.span.clone()).bytes() {
        if col == target {
            break;
        }
        if !b.is_ascii() {
            return None;
        }
        col += if b == b'\t' { 4 - col % 4 } else { 1 };
        pos += 1;
    }
    (col == target).then_some(pos)
}

struct Layer<'a> {
    item: Option<Node<'a>>,
    list: Option<Node<'a>>,
    row: usize,
    start_col: usize,
    end_col: usize,
    marker: Marker,
}

impl Layer<'_> {
    fn quote(&self) -> bool {
        self.marker.punctuation == '>'
    }
    fn continued(&self, line: &Line) -> bool {
        !self.quote() && self.row < line.row
    }

    fn append_blank(&self, out: &mut String, target: usize) {
        if self.quote() {
            out.push('>');
        }
        out.extend(std::iter::repeat_n(' ', target.saturating_sub(out.len())));
    }

    fn next_marker(&self, text: &Rope, out: &mut String) {
        let marker = &self.marker;
        if !self.quote() {
            let token_col = self.end_col - (marker.end - marker.token + marker.space);
            out.extend(std::iter::repeat_n(
                ' ',
                token_col.saturating_sub(out.len()),
            ));
        }
        if let Some((_, number)) = &marker.digits {
            out.push_str(&(number + 1).to_string());
        }
        out.push(marker.punctuation);
        if marker.task {
            // Keep the author's spacing, but a new task starts unchecked.
            let start = marker.token + 1;
            let pad = text.slice(start..marker.end - 3).len();
            out.extend(std::iter::repeat_n(' ', pad));
            out.push_str("[ ]");
        }
        out.extend(std::iter::repeat_n(' ', marker.space));
    }
}

fn contexts<'a>(
    mut node: Node<'a>,
    text: &Rope,
    line: &Line,
    at: usize,
    stop: &impl Fn() -> bool,
) -> Option<SmallVec<[Layer<'a>; 4]>> {
    let mut path = SmallVec::<[Node<'a>; 8]>::new();
    loop {
        if stop() || path.len() >= MAX_DEPTH {
            return None;
        }
        match node.kind() {
            "fenced_code_block" | "html_block" | "minus_metadata" | "plus_metadata" => return None,
            "list_item" | "block_quote" => path.push(node),
            _ => {}
        }
        let Some(parent) = node.parent() else { break };
        node = parent;
    }
    // Markers can only start in the prefix. The caret may be at the end of a long paragraph.
    let caret_col = column(text, line.span.start..at, MAX_PREFIX);
    let mut layers = SmallVec::<[Layer<'a>; 4]>::new();
    for node in path.into_iter().rev() {
        let Some(child) = node.named_child(0) else {
            break;
        };
        let opener = Line::at(text, child.start_byte());
        let list = node.kind() == "list_item";
        let marker = if list {
            let Some(marker) = list_marker(text, child.start_byte(), opener.span.end) else {
                continue;
            };
            marker
        } else {
            let token = child.start_byte() + spaces(text, child.start_byte(), child.end_byte())?;
            if text.get_byte(token) != Some(b'>') {
                continue;
            }
            Marker {
                token,
                end: token + 1,
                digits: None,
                punctuation: '>',
                task: false,
                space: usize::from(text.get_byte(token + 1) == Some(b' ')),
            }
        };
        let token_col = column(text, opener.span.start..marker.token, MAX_PREFIX + 1);
        let start_col = if list {
            layers
                .last()
                .map_or(0, |parent| parent.end_col)
                .min(token_col)
        } else {
            token_col
        };
        if start_col > caret_col || token_col > MAX_PREFIX {
            break;
        }
        let end_col = token_col + marker.end - marker.token + marker.space;
        layers.push(Layer {
            item: list.then_some(node),
            list: node.parent().filter(|p| list && p.kind() == "list"),
            row: opener.row,
            start_col,
            end_col,
            marker,
        });
    }
    // Some incomplete nested ordered markers stay in the parent's paragraph
    // in Tree-sitter. Recognize only a fully empty marker under a real list
    // item, after its required indentation, and outside fenced/HTML content.
    if let Some(outer) = layers.last()
        && outer.continued(line)
        && let Some(start) = at_column(text, line, outer.end_col)
        && text
            .slice(line.span.start..start)
            .bytes()
            .all(|b| matches!(b, b' ' | b'\t' | b'>'))
        && let Some(marker) = list_marker(text, start, line.span.end)
        && marker.token - start <= 3
        && marker.end <= at
        && blank(text, marker.end..line.span.end, false, stop)
    {
        let end_col = column(text, line.span.start..marker.end, usize::MAX) + marker.space;
        let start_col = outer.end_col;
        layers.push(Layer {
            item: None,
            list: None,
            row: line.row,
            start_col,
            end_col,
            marker,
        });
    }
    Some(layers)
}

fn blank(text: &Rope, range: Range<usize>, quotes: bool, stop: &impl Fn() -> bool) -> bool {
    text.slice(range).chunks().all(|chunk| {
        !stop()
            && chunk
                .chars()
                .all(|ch| (quotes && ch == '>') || whitespace(ch))
    })
}

fn whitespace(ch: char) -> bool {
    ch == '\u{feff}' || (ch.is_whitespace() && ch != '\u{85}')
}

fn edit(range: Range<usize>, insert: String) -> Utf8Edit {
    Utf8Edit {
        from: range.start,
        to: range.end,
        insert,
    }
}

fn insert_line(
    text: &Rope,
    line: &Line,
    at: usize,
    layers: &[Layer<'_>],
    changes: &mut Vec<Utf8Edit>,
    stop: &impl Fn() -> bool,
) -> Option<usize> {
    let inner = layers.last()?;
    let continued = inner.continued(line);
    let marker_col = inner.end_col - inner.marker.space;
    if column(text, line.span.start..at, marker_col) < marker_col {
        return None;
    }
    let tail = at_column(text, line, inner.end_col).unwrap_or(line.span.end);
    let empty = blank(text, tail..line.span.end, false, stop);
    let first_two = inner.list.and_then(|list| {
        let first = list.named_child(0)?;
        let second = next_item(first, stop)?;
        Some((first, second))
    });
    let previous = line.row.checked_sub(1).map(|row| Line::row(text, row));
    if !inner.quote() && empty {
        if continued
            && (!blank(text, line.span.start..tail, true, stop)
                || inner
                    .item
                    .is_some_and(|item| item.end_byte() <= line.span.end + 1))
        {
            return None;
        }
        let is_second = first_two.is_some_and(|(_, second)| inner.item == Some(second));
        if is_second
            && previous
                .as_ref()
                .is_some_and(|row| !blank(text, row.span.clone(), true, stop))
        {
            let mut newline = outer_prefix(&layers[..layers.len() - 1], true);
            newline.push('\n');
            let caret = at + newline.len();
            changes.push(edit(line.span.start..line.span.start, newline));
            return Some(caret);
        }
        let parent = layers.iter().rev().nth(1);
        let mut insert = String::new();
        let from = match parent {
            None => line.span.start,
            Some(parent) if parent.quote() => at_column(text, line, parent.end_col)?.min(at),
            Some(parent) => {
                // The remaining prefix will already occupy parent.start_col.
                insert.extend(std::iter::repeat_n(' ', parent.start_col));
                parent.next_marker(text, &mut insert);
                insert.drain(..parent.start_col);
                renumber(text, parent, 1, changes, stop)?;
                at_column(text, line, parent.start_col)?
            }
        };
        let caret = from + insert.len();
        changes.push(edit(from..at, insert));
        renumber(text, inner, -1, changes, stop)?;
        return Some(caret);
    }
    if inner.quote()
        && empty
        && let Some(previous) = &previous
    {
        let earlier = at_column(text, previous, inner.start_col);
        let current = at_column(text, line, inner.start_col);
        if let (Some(earlier), Some(current)) = (earlier, current)
            && text.get_byte(earlier) == Some(b'>')
            && text.get_byte(current) == Some(b'>')
            && blank(text, earlier + 1..previous.span.end, false, stop)
        {
            changes.push(edit(earlier..previous.span.end, String::new()));
            changes.push(edit(current..line.span.end, String::new()));
            return Some(current - (previous.span.end - earlier));
        }
    }
    let mut insert = String::from("\n");
    if let Some((_, second)) = first_two {
        let row = text.offset_to_point(second.start_byte()).row;
        if row > 0 && blank(text, Line::row(text, row - 1).span, true, stop) {
            insert.push_str(&outer_prefix(&layers[..layers.len() - 1], true));
            insert.push('\n');
        }
    }
    let has_indent = at_column(text, line, inner.end_col).is_some_and(|indent_end| {
        text.slice(line.span.start..indent_end).bytes().all(|b| {
            matches!(
                b,
                b' ' | b'\t' | b'>' | b'0'..=b'9' | b'.' | b')' | b'-' | b'+' | b'*'
            )
        })
    });
    if !continued || has_indent {
        let mut prefix = outer_prefix(&layers[..layers.len() - 1], false);
        if let Some(parent) = layers.iter().rev().nth(1) {
            prefix.extend(std::iter::repeat_n(
                ' ',
                inner
                    .start_col
                    .max(parent.end_col)
                    .saturating_sub(prefix.len()),
            ));
        }
        if continued {
            inner.append_blank(&mut prefix, inner.end_col)
        } else {
            inner.next_marker(text, &mut prefix)
        }
        insert.push_str(&prefix);
    }
    let mut from = at;
    let prefix = text.slice(line.span.start..at);
    let mut chars = prefix.chars_at(prefix.len());
    while let Some(ch) = chars.prev().filter(|ch| whitespace(*ch)) {
        if stop() {
            return None;
        }
        from -= ch.len_utf8();
    }
    let caret = from + insert.len();
    changes.push(edit(from..at, insert));
    renumber(text, inner, 1, changes, stop)?;
    Some(caret)
}

fn outer_prefix(layers: &[Layer<'_>], trim_last: bool) -> String {
    let mut out = String::new();
    for (index, layer) in layers.iter().enumerate() {
        let columns = layers.get(index + 1).map_or_else(
            || {
                if trim_last && layer.quote() {
                    out.len() + 1
                } else {
                    layer.end_col
                }
            },
            |next| next.start_col,
        );
        layer.append_blank(&mut out, columns);
    }
    out
}

fn next_item<'a>(node: Node<'a>, stop: &impl Fn() -> bool) -> Option<Node<'a>> {
    let mut next = node.next_named_sibling();
    while let Some(node) = next {
        if stop() {
            return None;
        }
        if node.kind() == "list_item" {
            return Some(node);
        }
        next = node.next_named_sibling();
    }
    None
}

fn renumber(
    text: &Rope,
    layer: &Layer<'_>,
    by: i32,
    changes: &mut Vec<Utf8Edit>,
    stop: &impl Fn() -> bool,
) -> Option<()> {
    let (Some((_, mut previous)), Some(mut item)) = (layer.marker.digits.clone(), layer.item)
    else {
        return Some(());
    };
    while let Some(next) = next_item(item, stop) {
        let token = next.named_child(0)?.start_byte();
        let marker_row = Line::at(text, token);
        let Some(marker) = list_marker(text, token, marker_row.span.end) else {
            break;
        };
        let Some((digits, number)) = marker.digits else {
            break;
        };
        if number != previous + 1 || marker.punctuation != layer.marker.punctuation {
            break;
        }
        changes.push(edit(digits, number.checked_add_signed(by)?.to_string()));
        item = next;
        previous = number;
    }
    (!stop()).then_some(())
}

fn delete_markup(
    text: &Rope,
    line: &Line,
    at: usize,
    inner: &Layer<'_>,
    changes: &mut Vec<Utf8Edit>,
    stop: &impl Fn() -> bool,
) -> Option<usize> {
    let start = at_column(text, line, inner.start_col)?;
    let after_mark = inner.end_col - inner.marker.space + usize::from(inner.marker.space > 0);
    let mark = at_column(text, line, after_mark)?;
    if mark < at && blank(text, mark..at, false, stop) {
        changes.push(edit(mark..at, String::new()));
        return Some(mark);
    }
    let end = at_column(text, line, inner.end_col).unwrap_or(line.span.end);
    let continuation = blank(text, line.span.start..end, true, stop);
    if mark != at || ((!inner.quote() && inner.continued(line) || inner.quote()) && !continuation) {
        if !inner.quote()
            || mark != at
            || !blank(text, line.span.start..start, true, stop)
            || text.get_byte(start) != Some(b'>')
        {
            return None;
        }
    }
    if !inner.quote()
        && !inner.continued(line)
        && let Some(item) = inner.item
        && item
            .prev_named_sibling()
            .is_some_and(|previous| previous.kind() == "list_item")
        && !blank(text, start..end, false, stop)
    {
        let spaces = " ".repeat(inner.end_col - inner.start_col);
        let caret = start + spaces.len();
        changes.push(edit(start..end, spaces));
        return Some(caret);
    }
    if start < at {
        changes.push(edit(start..at, String::new()));
        return Some(start);
    }
    None
}

fn pack(
    text: &Rope,
    mut changes: Vec<Utf8Edit>,
    caret: usize,
    stop: &impl Fn() -> bool,
) -> Option<Plan> {
    if stop() {
        return None;
    }
    changes.sort_unstable_by_key(|edit| edit.from);
    let first = changes.first()?.from;
    let last = changes.last()?.to;
    let mut cursor = first;
    let mut insert = String::with_capacity(last - first);
    let mut added = 0;
    for change in changes {
        if stop() || change.from < cursor {
            return None;
        }
        // These commands edit markers, no physical line endings are removed.
        debug_assert_eq!(
            text.offset_to_point(change.from).row,
            text.offset_to_point(change.to).row
        );
        if change.from == first {
            added = change.insert.bytes().filter(|&b| b == b'\n').count();
        }
        for chunk in text.slice(cursor..change.from).chunks() {
            if stop() {
                return None;
            }
            insert.push_str(chunk);
        }
        insert.push_str(&change.insert);
        cursor = change.to;
    }
    let source = text.offset_to_point(first).row..text.offset_to_point(last).row;
    let endings = (added > 0 && !source.is_empty()).then_some(LineEndingEdit::Copy {
        source,
        insert_at: added,
    });
    (!stop()).then_some(Plan {
        replacement: edit(first..last, insert),
        caret,
        endings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Side, workspace_tests::Harness};
    use gpui_kit::TestAppContext;

    const UNDO: &str = if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    };
    const REDO: &str = if cfg!(target_os = "macos") {
        "cmd-shift-z"
    } else {
        "ctrl-y"
    };
    const ADD_BELOW: &str = if cfg!(target_os = "macos") {
        "cmd-alt-down"
    } else {
        "ctrl-alt-down"
    };

    fn unmark(text: &str) -> (String, usize) {
        (text.replacen('|', "", 1), text.find('|').unwrap())
    }

    #[test]
    fn installed_codemirror_list_and_quote_fixtures() {
        // Recorded with the Tauri workspace's resolved Markdown language.
        for (before, after) in [
            ("+  甲🧪|", "+  甲🧪\n+  |"),
            ("- [X] done|", "- [X] done\n- [ ] |"),
            ("- [ ] |", "|"),
            ("- a| bc", "- a\n- | bc"),
            (
                "9. 一  |\n10. 二\n11. 三\n14. 指定",
                "9. 一\n10. |\n11. 二\n12. 三\n14. 指定",
            ),
            ("4) alpha|\n5) beta", "4) alpha\n5) |\n6) beta"),
            ("1. |\n2. second\n3. third", "|\n1. second\n2. third"),
            ("1. a\n2. |", "1. a\n\n2. |"),
            ("1. a\n\n2. |", "1. a\n\n|"),
            ("8. first|\n\n9. next", "8. first\n\n9. |\n\n10. next"),
            (
                "- parent\n  - child|\n- next",
                "- parent\n  - child\n  - |\n- next",
            ),
            ("- parent\n  - |\n- next", "- parent\n- |\n- next"),
            ("1. parent\n   1. |\n2. next", "1. parent\n2. |\n3. next"),
            ("- List\n  continuation|", "- List\n  continuation\n  |"),
            ("- List\ncontinuation|", "- List\ncontinuation\n|"),
            ("> > quoted|", "> > quoted\n> > |"),
            (">   \n>  |", "\n|"),
            ("> - item|", "> - item\n> - |"),
            ("- > quote|", "- > quote\n  > |"),
            (">  1. a|\n>  2. b", ">  1. a\n>  2. |\n>  3. b"),
            ("-  > 1. a|\n   > 2. b", "-  > 1. a\n   > 2. |\n   > 3. b"),
        ] {
            check(before, after, Key::Enter);
        }
        for (before, after) in [
            ("- |foo", "|foo"),
            ("-   |foo", "- |foo"),
            ("- a\n- |foo", "- a\n  |foo"),
            ("1. a\n2. |b", "1. a\n   |b"),
            ("- [x] |done", "|done"),
            ("- a\n- [x] |done", "- a\n      |done"),
            ("- a\n  |foo", "- a\n|foo"),
            ("> > |foo", "> |foo"),
            ("  > |foo", "  |foo"),
            (">   |foo", "> |foo"),
            ("- a\n  - b\n  - |foo", "- a\n  - b\n    |foo"),
        ] {
            check(before, after, Key::Backspace);
        }
        let body = "段落 🧪 ".repeat(650) + "尾";
        check(
            &format!("1. {body}\n   continuation|\n2. next"),
            &format!("1. {body}\n   continuation\n   |\n3. next"),
            Key::Enter,
        );
        check(
            &format!("1. 前一项\n2. |{body}"),
            &format!("1. 前一项\n   |{body}"),
            Key::Backspace,
        );
        let long_fence = format!("```txt\n- {body}|\n```");
        for before in [
            "```txt\n- |foo\n```",
            "- foo\n  ```txt\n  - |bar\n  ```",
            "    - |code",
            "<div>\n- |HTML\n</div>",
            "-\t|text",
            &long_fence,
        ] {
            let (source, at) = unmark(before);
            let text = Rope::from(source.as_str());
            for key in [Key::Enter, Key::Backspace] {
                assert!(
                    prepare(&text, Line::at(&text, at), at, key, &|| false).is_none(),
                    "{before}"
                );
            }
        }
    }

    fn check(before: &str, after: &str, key: Key) {
        let (mut source, at) = unmark(before);
        let (result, caret) = unmark(after);
        let text = Rope::from(source.as_str());
        let plan = prepare(&text, Line::at(&text, at), at, key, &|| false)
            .unwrap_or_else(|| panic!("no plan for {before:?}"));
        source.replace_range(
            plan.replacement.from..plan.replacement.to,
            &plan.replacement.insert,
        );
        assert_eq!((source, plan.caret), (result, caret), "{before:?}");
    }

    fn assert_long_text(h: &Harness, cx: &mut TestAppContext, expected: &str, prefix: usize) {
        h.update(cx, |view, _, cx| {
            let text = view.pane(Side::Left).editor.read(cx).text();
            assert!(text.slice(..prefix).bytes().eq(expected[..prefix].bytes()));
            assert_eq!(text.slice(prefix..).to_string(), &expected[prefix..]);
        });
    }

    #[gpui_test_core::test]
    fn ordered_edit_is_one_undo_and_preserves_the_original_endings(cx: &mut TestAppContext) {
        let initial = "\u{feff}9. 甲\r\n10. 🧪\n11. 三\r12. 四\r\n15. 保持";
        let h = Harness::open_named(cx, ["left.MD", "right.md"], [initial.as_bytes(), b""]);
        let (before, caret) = unmark("9. 甲|\n10. 🧪\n11. 三\n12. 四\n15. 保持");
        start(&h, cx, caret);
        h.press(cx, "enter");
        let (after, next) = unmark("9. 甲\n10. |\n11. 🧪\n12. 三\n13. 四\n15. 保持");
        h.assert_text(cx, Side::Left, &after);
        point(&h, cx, next);
        let save = |cx: &mut TestAppContext| {
            h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
            h.frame(cx);
            std::fs::read_to_string(&h.paths[0]).unwrap()
        };
        let bytes = "\u{feff}9. 甲\r\n10. \r\n11. 🧪\n12. 三\r13. 四\r\n15. 保持";
        assert_eq!(save(cx), bytes);
        h.press(cx, UNDO);
        h.assert_text(cx, Side::Left, &before);
        point(&h, cx, caret);
        assert_eq!(save(cx), initial);
        h.press(cx, REDO);
        h.assert_text(cx, Side::Left, &after);
        point(&h, cx, next);
        assert_eq!(save(cx), bytes);
    }

    #[gpui_test_core::test]
    fn markdown_shortcuts_edit_long_lines_and_keep_mixed_endings(cx: &mut TestAppContext) {
        let prefix = "# Intro\r\n\r\n".to_owned()
            + &"padding paragraph with fixed text\r\n\r\n".repeat(5000);
        let body = "段落 🧪 ".repeat(650) + "尾";
        let initial = format!("\u{feff}{prefix}1. {body}\r\n2. 第二\n3. 第三\r\n\r\n>   {body}");
        let normalized = prefix.replace("\r\n", "\n");
        let before = format!("{normalized}1. {body}\n2. 第二\n3. 第三\n\n>   {body}");
        let h = Harness::open_named(cx, ["left.MD", "right.md"], [initial.as_bytes(), b""]);
        let caret = normalized.len() + "1. ".len() + body.len();
        start(&h, cx, caret);
        h.frame(cx);
        h.update(cx, |view, _, _| {
            let cache = view
                .structure
                .markdown_blocks
                .as_ref()
                .expect("warm Markdown cache");
            assert!(cache.tree.is_some() && cache.repair.edits.is_empty());
            let text = &view.pane(Side::Left).committed;
            assert!(
                prepare_from_blocks(
                    text,
                    cache.tree.as_ref().unwrap().root_node(),
                    Line::at(text, caret),
                    caret,
                    Key::Enter,
                    &|| false
                )
                .is_some()
            );
        });
        h.press(cx, "enter");
        let after = format!("{normalized}1. {body}\n2. \n3. 第二\n4. 第三\n\n>   {body}");
        assert_long_text(&h, cx, &after, normalized.len());
        point(&h, cx, caret + "\n2. ".len());

        let quote = after.rfind('>').unwrap();
        start(&h, cx, quote + 4);
        h.frame(cx);
        h.update(cx, |view, _, _| {
            let cache = view
                .structure
                .markdown_blocks
                .as_ref()
                .expect("updated Markdown cache");
            assert!(cache.tree.is_some() && cache.repair.edits.is_empty());
            let text = &view.pane(Side::Left).committed;
            assert!(
                prepare_from_blocks(
                    text,
                    cache.tree.as_ref().unwrap().root_node(),
                    Line::at(text, quote + 4),
                    quote + 4,
                    Key::Backspace,
                    &|| false
                )
                .is_some()
            );
        });
        h.press(cx, "backspace");
        let trimmed = format!("{normalized}1. {body}\n2. \n3. 第二\n4. 第三\n\n> {body}");
        assert_long_text(&h, cx, &trimmed, normalized.len());
        point(&h, cx, quote + 2);
        h.press(cx, UNDO);
        assert_long_text(&h, cx, &after, normalized.len());

        h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
        h.frame(cx);
        let expected =
            format!("\u{feff}{prefix}1. {body}\r\n2. \r\n3. 第二\n4. 第三\r\n\r\n>   {body}");
        let saved = std::fs::read_to_string(&h.paths[0]).unwrap();
        let prefix_end = '\u{feff}'.len_utf8() + prefix.len();
        assert!(saved.starts_with(&expected[..prefix_end]));
        assert_eq!(&saved[prefix_end..], &expected[prefix_end..]);
        h.press(cx, UNDO);
        assert_long_text(&h, cx, &before, normalized.len());
        point(&h, cx, caret);
        h.press(cx, REDO);
        assert_long_text(&h, cx, &after, normalized.len());
        point(&h, cx, caret + "\n2. ".len());
    }

    #[gpui_test_core::test]
    fn markdown_shortcuts_do_not_continue_lists_inside_a_long_fence(cx: &mut TestAppContext) {
        let mut text = "```text\n".to_owned();
        text.push_str(&"fixed line inside the active fence\n".repeat(5000));
        let caret = text.len() + "- item".len();
        text.push_str("- item\n```\n");
        let h = Harness::open_named(cx, ["left.md", "right.txt"], [text.as_bytes(), b"right"]);
        start(&h, cx, caret);
        h.frame(cx);
        h.press(cx, "enter");
        text.insert(caret, '\n');
        let item = caret - "- item".len();
        assert_long_text(&h, cx, &text, item);
        point(&h, cx, caret + 1);

        let end_fence = "```\n";
        h.update(cx, |view, window, cx| {
            view.structure.clear_markdown_blocks(cx);
            view.warm_markdown_blocks(Side::Left, window, cx);
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                let at = editor.text().byte_to_utf16_idx(item);
                editor.replace_text_in_range(Some(at..at), end_fence, window, cx);
            });
        });
        text.insert_str(item, end_fence);
        let caret = caret + end_fence.len();
        h.frame(cx);
        h.update(cx, |view, _, _| {
            let cache = view
                .structure
                .markdown_blocks
                .as_ref()
                .expect("repaired Markdown cache");
            assert!(cache.tree.is_some() && cache.repair.edits.is_empty());
        });
        start(&h, cx, caret);
        h.press(cx, "enter");
        text.insert_str(caret, "\n- ");
        assert_long_text(&h, cx, &text, item);
        point(&h, cx, caret + 3);
    }

    #[gpui_test_core::test]
    fn keys_only_edit_markdown_when_the_pane_is_editable_and_at_one_cursor(
        cx: &mut TestAppContext,
    ) {
        let h = Harness::open_named(cx, ["left.md", "right.txt"], [b"> word\n> more", b"> word"]);
        start(&h, cx, 2);
        h.press(cx, "shift-backspace");
        h.assert_text(cx, Side::Left, ">word\n> more");
        h.press(cx, UNDO);
        h.press(cx, "backspace");
        h.assert_text(cx, Side::Left, "word\n> more");
        point(&h, cx, 0);
        h.press(cx, UNDO);
        point(&h, cx, 2);
        h.update(cx, |view, window, cx| view.toggle_lock(Side::Left, window, cx));
        h.press(cx, "enter");
        h.press(cx, "backspace");
        h.assert_text(cx, Side::Left, "> word\n> more");
        h.update(cx, |view, window, cx| view.toggle_lock(Side::Left, window, cx));
        start(&h, cx, 6);
        h.press(cx, "shift-enter");
        h.assert_text(cx, Side::Left, "> word\n\n> more");
        h.press(cx, UNDO);
        start(&h, cx, 2);
        h.press(cx, ADD_BELOW);
        h.press(cx, "enter");
        h.assert_text(cx, Side::Left, "> \nword\n> \nmore");
        h.press(cx, "escape");
        h.press(cx, UNDO);
        h.assert_text(cx, Side::Left, "> word\n> more");
        h.press(cx, "enter");
        h.assert_text(cx, Side::Left, "> \nword\n> \nmore");
        h.press(cx, UNDO);
        h.press(cx, "escape");
        start(&h, cx, 6);
        h.press(cx, "enter");
        h.assert_text(cx, Side::Left, "> word\n> \n> more");
        h.assert_text(cx, Side::Right, "> word");
    }

    fn start(h: &Harness, cx: &mut TestAppContext, at: usize) {
        h.update(cx, |view, window, cx| {
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                editor.set_selected_range(at..at, cx);
            });
        });
    }

    fn point(h: &Harness, cx: &mut TestAppContext, at: usize) {
        h.update(cx, |view, _, cx| {
            assert_eq!(
                view.pane(Side::Left).editor.read(cx).selected_range(),
                at..at
            );
        });
    }
}
